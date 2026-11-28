//! D68 admission: a split is a single native tick, never a durable half-step.
use super::*;
use mc_domain::EntityId;
use crate::settlements::households::{self, HouseholdOrigin};
use crate::{CoreConfig, dimensions::Dimension};

thread_local! {
    static AFTER_SPLIT: std::cell::RefCell<Option<Box<dyn FnOnce(&TickState)>>> =
        std::cell::RefCell::new(None);
}

pub(super) fn observe_split(state: &TickState) {
    AFTER_SPLIT.with(|observer| {
        if let Some(observer) = observer.borrow_mut().take() {
            observer(state);
        }
    });
}

fn spare(state: &TickState, parent: SettlementId, count: usize) -> Vec<EntityId> {
    let mut members = state
        .settlements
        .member_ids(parent)
        .filter(|&entity| {
            let v = state
                .entities
                .row(state.entities.slot_of(entity).unwrap())
                .villager
                .as_ref()
                .unwrap();
            v.household.is_none() && v.data.profession != Profession::Builder
        })
        .collect::<Vec<_>>();
    members.sort_unstable();
    assert!(members.len() >= count);
    members.truncate(count);
    members
}

fn family(
    state: &mut TickState,
    parent: SettlementId,
    adults: usize,
    children: usize,
) -> (String, Vec<EntityId>) {
    let members = spare(state, parent, adults + children);
    for (index, &entity) in members.iter().enumerate() {
        let v = state
            .entities
            .row_mut(state.entities.slot_of(entity).unwrap())
            .villager
            .as_mut()
            .unwrap();
        v.age = if index < adults { 0 } else { -24000 };
        v.food_level = 12;
    }
    let key = households::form(state, parent, &members, HouseholdOrigin::Adoption).unwrap();
    (key, members)
}

fn prepared_split() -> (
    TickState,
    SettlementId,
    String,
    Vec<EntityId>,
    FoundingExpedition,
) {
    let (mut state, parent, mut expedition) = tests::prepared(0);
    state.settlements.get_mut(parent).unwrap().founding = None;
    for entity in households::members(&state, parent, &expedition.household) {
        households::detach(&mut state, entity);
    }
    households::finish(&mut state);
    let (key, members) = family(&mut state, parent, 3, 2);
    // Persist nonempty home memories and named carried items in the split family.
    for (index, &entity) in members.iter().enumerate() {
        let home = crate::boundary::BlockPos {
            x: index as i32 + 2,
            y: 201,
            z: 2,
        };
        state
            .entities
            .row_mut(state.entities.slot_of(entity).unwrap())
            .villager
            .as_mut()
            .unwrap()
            .home = Some(home);
    }
    state
        .settlements
        .get_mut(parent)
        .unwrap()
        .households
        .get_mut(&key)
        .unwrap()
        .home = Some([2, 201, 2]);
    let record = state.settlements.get(parent).unwrap();
    expedition.destination = [
        record.anchor[0] + record.radius as i32 + 40,
        200,
        record.anchor[2],
    ];
    expedition.household = format!("{}-{}", parent.0, record.household_sequence + 1);
    tests::flat_site(&mut state, &expedition);
    state.settlements.founding_cursor.insert(parent, 0);
    (state, parent, key, members, expedition)
}

/// Membership changes are the only allowed entity changes; carried components,
/// home/bed and job memories, identities, bodies and storage must stay untouched.
fn possessions(state: &TickState) -> serde_json::Value {
    let mut members = tests::members(state);
    for member in members.as_array_mut().unwrap() {
        member.as_object_mut().unwrap().remove("household");
    }
    serde_json::json!({"members": members,
        "storage": state.block_entities.iter().map(|(at, chest)| (at, &chest.slots)).collect::<Vec<_>>()})
}

#[test]
fn founding_split_selects_largest_then_lowest_key_and_keeps_an_adult() {
    let (mut state, parent, key, members, _) = prepared_split();
    let (tie, _) = family(&mut state, parent, 3, 2);
    assert!(key < tie);
    assert_eq!(
        split_members(&state, parent),
        Some([members[0], members[1]])
    );
    let (_, larger) = family(&mut state, parent, 3, 3);
    assert_eq!(split_members(&state, parent), Some([larger[0], larger[1]]));
    // The largest family now has only two adults; its children cannot be left
    // without an adult, even though it has more members than either rival.
    state
        .entities
        .row_mut(state.entities.slot_of(larger[2]).unwrap())
        .villager
        .as_mut()
        .unwrap()
        .age = -24000;
    assert_eq!(
        split_members(&state, parent),
        Some([members[0], members[1]])
    );
}

#[test]
fn founding_split_skips_reserved_adults_without_reordering_available_ids() {
    let (mut state, parent, _, members, _) = prepared_split();
    // Give the parent four adults, then reserve the lowest id for conversion.
    state
        .entities
        .row_mut(state.entities.slot_of(members[3]).unwrap())
        .villager
        .as_mut()
        .unwrap()
        .age = 0;
    state
        .entities
        .row_mut(state.entities.slot_of(members[0]).unwrap())
        .villager
        .as_mut()
        .unwrap()
        .conversion_time = Some(100);
    assert_eq!(
        split_members(&state, parent),
        Some([members[1], members[2]])
    );
}

#[test]
fn founding_split_admission_preserves_parent_children_beds_and_every_item() {
    let (mut state, parent, key, members, expedition) = prepared_split();
    let before = possessions(&state);
    let original = state.settlements.get(parent).unwrap().households[&key].clone();
    admit(&mut state, parent);
    let record = state.settlements.get(parent).unwrap();
    assert_eq!(record.founding.as_ref(), Some(&expedition));
    assert_eq!(record.households[&key].home, original.home);
    assert_eq!(
        record.households[&expedition.household].origin,
        HouseholdOrigin::Split
    );
    assert_eq!(
        households::members(&state, parent, &expedition.household),
        members[..2]
    );
    assert_eq!(households::members(&state, parent, &key), members[2..]);
    assert_eq!(state.settlements.household_size(&key), 3);
    assert_eq!(state.settlements.household_size(&expedition.household), 2);
    assert_eq!(possessions(&state), before);
    validate_claims(&state).unwrap();
    // The actual member-loss rule still cancels a split expedition.
    households::detach(&mut state, members[0]);
    assert!(!plan(&mut state, parent));
    assert!(state.settlements.get(parent).unwrap().founding.is_none());
}

#[test]
fn founding_split_whole_household_goes_first_despite_cursor_on_larger_family() {
    let (mut state, parent, key, members, _) = prepared_split();
    let (whole, whole_members) = family(&mut state, parent, 2, 0);
    let sequence = state.settlements.get(parent).unwrap().household_sequence;
    state.settlements.founding_cursor.insert(parent, 0);
    admit(&mut state, parent);
    let record = state.settlements.get(parent).unwrap();
    assert_eq!(record.founding.as_ref().unwrap().household, whole);
    assert_eq!(record.household_sequence, sequence);
    assert_eq!(households::members(&state, parent, &key), members);
    assert_eq!(households::members(&state, parent, &whole), whole_members);
}

#[test]
fn founding_split_refused_site_has_no_household_or_membership_effect() {
    let (mut state, parent, _, _, expedition) = prepared_split();
    let before = tests::civil_image(&state);
    state.world.set_block(
        expedition.destination[0],
        expedition.destination[1] + 1,
        expedition.destination[2],
        state.registry.states.water,
    );
    admit(&mut state, parent);
    assert_eq!(tests::civil_image(&state), before);
}

#[test]
fn founding_split_sigkill_recovers_whole_admission_or_unsplit_parent() {
    use crate::journal::JournalWriter;
    use std::io::{BufRead, Write};
    if let Ok(stage) = std::env::var("MC_D68_CRASH_STAGE") {
        let directory = std::path::PathBuf::from(std::env::var_os("MC_D68_CRASH_DIR").unwrap());
        let config = CoreConfig::new(directory.clone(), 42);
        let (mut state, parent, key, members, expedition) = prepared_split();
        state.tick = (state.tick / PLAN_CADENCE + 1) * PLAN_CADENCE - 1;
        state.tick_control.set_frozen(true);
        let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
        crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        tests::checkpoint(&mut state, &config);
        std::fs::write(
            directory.join("before.json"),
            serde_json::to_vec(&tests::civil_image(&state)).unwrap(),
        )
        .unwrap();
        if stage == "split" {
            AFTER_SPLIT.with(|observer| {
                *observer.borrow_mut() = Some(Box::new(move |state| {
                    let record = state.settlements.get(parent).unwrap();
                    assert!(record.founding.is_none());
                    assert!(record.households.contains_key(&expedition.household));
                    assert_eq!(households::members(state, parent, &key), members[2..]);
                    println!("READY split");
                    std::io::stdout().flush().unwrap();
                    loop {
                        std::thread::park();
                    }
                }))
            });
        }
        state.tick_control.set_frozen(false);
        let (output, _, _) = crate::tick::run_tick(&mut state, &[]);
        assert!(
            state.settlements.get(parent).unwrap().founding.is_some(),
            "actual planning tick must admit the split"
        );
        let entries = crate::core::journal_entries_for_tick(&mut state, &output).unwrap();
        std::fs::write(
            directory.join("after.json"),
            serde_json::to_vec(&tests::civil_image(&state)).unwrap(),
        )
        .unwrap();
        if stage == "unpublished" {
            *crate::journal::WAL_WRITE_OBSERVER.lock() = Some((
                directory.join("journal"),
                Box::new(|file, frame| {
                    file.write_all(&frame[..frame.len() / 2]).unwrap();
                    file.sync_all().unwrap();
                    println!("READY unpublished");
                    std::io::stdout().flush().unwrap();
                    loop {
                        std::thread::park();
                    }
                }),
            ));
        }
        let mut writer = JournalWriter::open_test(&directory, 1).unwrap();
        writer.append(output.tick, output.tick, &entries).unwrap();
        writer.flush().unwrap();
        println!("READY published");
        std::io::stdout().flush().unwrap();
        loop {
            std::thread::park();
        }
    }
    struct CrashChild(std::process::Child);
    impl Drop for CrashChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    for stage in ["split", "unpublished", "published"] {
        let directory = tempfile::tempdir().unwrap();
        let mut child = CrashChild(
            std::process::Command::new(std::env::current_exe().unwrap())
                .arg("founding_split_sigkill_recovers_whole_admission_or_unsplit_parent")
                .arg("--nocapture")
                .env("MC_D68_CRASH_STAGE", stage)
                .env("MC_D68_CRASH_DIR", directory.path())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::inherit())
                .spawn()
                .unwrap(),
        );
        let stdout = child.0.stdout.take().unwrap();
        let (sender, ready) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let observed = (|| {
                for line in std::io::BufReader::new(stdout).lines() {
                    if line.map_err(|error| error.to_string())?.trim() == format!("READY {stage}") {
                        return Ok(());
                    }
                }
                Err(format!("D68 child exited before {stage}"))
            })();
            let _ = sender.send(observed);
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(90))
            .expect("D68 crash boundary not reached")
            .unwrap();
        reader.join().unwrap();
        child.0.kill().unwrap();
        let status = child.0.wait().unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(status.signal(), Some(9));
        }
        let config = CoreConfig::new(directory.path().to_path_buf(), 42);
        let expected = if stage == "published" {
            "after.json"
        } else {
            "before.json"
        };
        let expected: serde_json::Value =
            serde_json::from_slice(&std::fs::read(directory.path().join(expected)).unwrap())
                .unwrap();
        for _ in 0..2 {
            let mut restored =
                crate::core::recover_dimension_state(&config, Dimension::Overworld).unwrap();
            assert_eq!(
                tests::civil_image(&restored),
                expected,
                "{stage}: split and admission must publish together"
            );
            // Also retain this boundary through a native checkpoint, not just a
            // second fold of the same WAL.
            tests::checkpoint(&mut restored, &config);
        }
    }
}
