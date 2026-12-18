use super::*;
use mc_plugin_host::bindings::krasnokamen::plugin::{
    commands::Command,
    domain_operations::{DomainOperation, OperationRequest},
    npcs::{NpcOperation, NpcQuery},
};
use std::num::NonZeroUsize;

// Submit the public WIT query as the registered owner and consume its targeted reply.
fn queries(state: &mut TickState) -> impl FnMut(&[&str], Option<&str>) -> ScriptEvent + '_ {
    let (boundary, mut host) =
        script_boundary_pair(NonZeroUsize::new(2).unwrap(), NonZeroUsize::MIN);
    let manifest = ScriptPluginManifest::new("owner", "Owner", "1", COMPONENT_PLUGIN_API_VERSION)
        .declare_persistent_npcs()
        .validate()
        .unwrap();
    host.register_plugin_routes(&manifest).unwrap();
    let admission = HostCommandAdmission::from_manifest(&manifest);
    state.plugin_runtime = Some(crate::plugin::PluginRuntime::with_test_boundary(
        boundary.clone(),
    ));
    move |handles, cursor| {
        let command = Command::Operation(OperationRequest {
            request: "read".into(),
            expected_plugin_storage_versions: Vec::new(),
            operation: DomainOperation::Npc(NpcOperation::Query(NpcQuery {
                handles: handles.iter().map(|h| (*h).to_owned()).collect(),
                cursor: cursor.map(str::to_owned),
            })),
        });
        let mut batch = mc_plugin_host::CommandBatch::new();
        batch
            .push(command, &mc_plugin_host::PluginLimits::default())
            .unwrap();
        let batch = mc_plugin_host::to_script_batch(
            batch,
            NonZeroUsize::MIN,
            &mc_plugin_host::NoSessions,
            admission.capabilities(),
        )
        .unwrap();
        host.try_submit_plugin_batch(&admission, batch).unwrap();
        state.tick += 1;
        let tick = state.tick;
        let revision = state.plugins.revision();
        crate::plugin::pump(state);
        assert_eq!(state.plugins.revision(), revision);
        crate::plugin::seal_events(state, tick).unwrap();
        crate::plugin::acknowledge_events(state, tick);
        assert_eq!(boundary.event_queue_depth(), 2);
        let clock = host.recv_event_blocking().unwrap();
        assert!(matches!(clock.kind(), ScriptEventKind::ServerTick { tick: t } if *t == tick));
        let reply = host.recv_event_blocking().unwrap();
        assert_eq!(reply.target_plugin_id(), Some("owner"));
        reply
    }
}

fn answer(event: &ScriptEvent) -> &ScriptOperationOutcome {
    let ScriptEventKind::OperationResult {
        request_id,
        operation_id: None,
        outcome,
    } = event.kind()
    else {
        panic!("expected a query answer: {event:?}");
    };
    assert_eq!(request_id, "read");
    outcome
}

fn page(event: &ScriptEvent) -> (&[ScriptNpcSnapshot], Option<&str>) {
    let outcome = answer(event);
    assert_eq!(
        outcome.state(),
        ScriptOperationState::Committed,
        "{outcome:?}"
    );
    let ScriptOperationPayload::Npc { result } = outcome.payload() else {
        panic!("missing NPC payload")
    };
    let ScriptNpcResult::Page { npcs, cursor } = result.as_ref() else {
        panic!("expected an NPC page")
    };
    (npcs, cursor.as_deref())
}

#[track_caller]
fn assert_refused(event: &ScriptEvent) {
    let result = answer(event);
    assert_eq!(
        result.failure(),
        Some(ScriptOperationFailure::Forbidden),
        "{result:?}"
    );
    assert_eq!(result.state(), ScriptOperationState::Rejected);
    assert_eq!(result.payload(), &ScriptOperationPayload::None);
    assert_eq!(result.revision(), None);
}

#[test]
fn absent_explicit_handle_is_refused() {
    let mut state = fixture();
    let absent = npc_handle_for_generation("owner", "never-created").unwrap();
    assert_refused(&queries(&mut state)(&[&absent], None));
}

#[test]
fn mixed_handles_do_not_return_a_partial_page() {
    let mut state = fixture();
    let npc = spawn(&mut state, "owner", "local", 2.5);
    let absent = npc_handle_for_generation("owner", "missing").unwrap();
    assert_refused(&queries(&mut state)(&[&npc.handle, &absent], None));
}

#[test]
fn cursor_cannot_hide_an_absent_handle() {
    let mut state = fixture();
    let npc = spawn(&mut state, "owner", "local", 2.5);
    let hidden = "0".repeat(MAX_NPC_HANDLE_BYTES);
    assert!(hidden < npc.handle);
    assert_refused(&queries(&mut state)(&[&hidden, &npc.handle], Some(&hidden)));
}

#[test]
fn another_owners_handle_is_indistinguishable_from_an_absent_one() {
    let mut state = fixture();
    let other = spawn(&mut state, "rival", "remote", 3.5);
    let absent = npc_handle_for_generation("owner", "missing").unwrap();
    let mut query = queries(&mut state);
    let foreign = query(&[&other.handle], None);
    let missing = query(&[&absent], None);
    assert_refused(&foreign);
    assert_eq!(answer(&foreign), answer(&missing));
}

#[test]
fn empty_selection_pages_only_this_owners_records_in_handle_order() {
    let mut state = fixture();
    spawn(&mut state, "rival", "remote", 3.5);
    let mut expected: Vec<_> = (0..=MAX_NPC_PAGE)
        .map(|i| {
            spawn(
                &mut state,
                "owner",
                &format!("local-{i}"),
                (i % 16) as f64 + 0.5,
            )
        })
        .collect();
    expected.sort_unstable_by(|a, b| a.handle.cmp(&b.handle));
    let (first, rest) = expected.split_at(MAX_NPC_PAGE);
    let mut query = queries(&mut state);
    let reply = query(&[], None);
    let (rows, cursor) = page(&reply);
    assert_eq!(rows, first);
    assert_eq!(cursor, Some(first.last().unwrap().handle.as_str()));
    assert_eq!(page(&query(&[], cursor)), (rest, None));
}

#[test]
fn explicit_query_retains_current_lifecycle_and_excludes_the_cursor() {
    let mut state = fixture();
    let live = spawn(&mut state, "owner", "live", 2.5);
    let free = spawn(&mut state, "owner", "free", 4.5);
    let dying = spawn(&mut state, "owner", "dying", 6.5);
    let release = crate::plugin::operation(
        &mut state,
        "owner",
        &request(ScriptOperation::Npc {
            operation: ScriptNpcOperation::Release {
                operation_id: "release".into(),
                handle: free.handle.clone(),
                expected_revision: free.revision,
            },
        }),
    );
    assert_eq!(release.state(), ScriptOperationState::Committed);
    let slot = owned_slot(&state, "owner", &dying.handle).unwrap();
    state.entities.body_mut(slot).alive = false;
    advance(&mut state);
    let mut query = queries(&mut state);
    let handles = [&dying.handle[..], &live.handle, &free.handle, &live.handle];
    let reply = query(&handles, None);
    let (rows, cursor) = page(&reply);
    assert_eq!(cursor, None);
    assert_eq!(rows.len(), 3);
    assert!(rows.contains(&live));
    let released = rows.iter().find(|row| row.handle == free.handle).unwrap();
    assert_eq!(released.lifecycle, ScriptNpcLifecycle::Released);
    assert_eq!(Some(released.revision), release.revision());
    assert!(released.loaded.is_none());
    let dead = rows.iter().find(|row| row.handle == dying.handle).unwrap();
    assert_eq!(dead.lifecycle, ScriptNpcLifecycle::Dead);
    assert!(dead.revision > dying.revision && dead.loaded.is_none());
    assert_eq!(
        page(&query(&handles, Some(&rows[0].handle))),
        (&rows[1..], None)
    );
}
