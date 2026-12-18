//! D68 admission: a split is a single native tick, never a durable half-step.
use super::*;
use crate::settlements::households::{self, HouseholdOrigin};
use crate::{CoreConfig, dimensions::Dimension};
use mc_domain::EntityId;

/// One post-split observer the test installs before the tick that splits.
type SplitObserver = Box<dyn FnOnce(&TickState)>;

thread_local! {
    static AFTER_SPLIT: std::cell::RefCell<Option<SplitObserver>> = const { std::cell::RefCell::new(None) };
}

pub(in crate::settlements) fn observe_split(state: &TickState) {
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

fn founded_household(state: &TickState, parent: SettlementId) -> String {
    let Some(founding) = state.settlements.get(parent).unwrap().founding.as_ref() else {
        panic!("the split admission took the site");
    };
    founding.household.clone()
}

#[test]
fn founding_split_selects_largest_then_lowest_key_and_keeps_an_adult() {
    // Equal families: the lowest key gives the pair.
    let (mut state, parent, key, members, _) = prepared_split();
    let (tie, tie_members) = family(&mut state, parent, 3, 2);
    assert!(key < tie);
    admit(&mut state, parent);
    let split = founded_household(&state, parent);
    assert_eq!(households::members(&state, parent, &split), members[..2]);
    assert_eq!(households::members(&state, parent, &key), members[2..]);
    assert_eq!(households::members(&state, parent, &tie), tie_members[..]);

    // A larger family is taken before the smaller tie winner.
    let (mut state, parent, key, members, _) = prepared_split();
    let (_, larger) = family(&mut state, parent, 3, 3);
    admit(&mut state, parent);
    let split = founded_household(&state, parent);
    assert_eq!(households::members(&state, parent, &split), larger[..2]);
    assert_eq!(households::members(&state, parent, &key), members[..]);

    // The larger family now has only two adults; its children cannot be left
    // without an adult, even though it has more members than either rival.
    let (mut state, parent, key, members, _) = prepared_split();
    let (larger_key, larger) = family(&mut state, parent, 3, 3);
    state
        .entities
        .row_mut(state.entities.slot_of(larger[2]).unwrap())
        .villager
        .as_mut()
        .unwrap()
        .age = -24000;
    admit(&mut state, parent);
    let split = founded_household(&state, parent);
    assert_eq!(households::members(&state, parent, &split), members[..2]);
    assert_eq!(households::members(&state, parent, &key), members[2..]);
    assert_eq!(
        households::members(&state, parent, &larger_key),
        larger[..],
        "a family that would lose its only remaining adult stays whole"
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
    admit(&mut state, parent);
    let split = founded_household(&state, parent);
    assert_eq!(
        households::members(&state, parent, &split),
        [members[1], members[2]]
    );
}

#[test]
fn founding_split_skips_wandering_builders_and_outbound_walkers() {
    for exclusion in ["wandering", "builder", "outbound"] {
        let (mut state, parent, _, members, _) = prepared_split();
        let slot = state.entities.slot_of(members[0]).unwrap();
        match exclusion {
            "wandering" => {
                state
                    .entities
                    .row_mut(slot)
                    .villager
                    .as_mut()
                    .unwrap()
                    .wandering = true
            }
            "builder" => {
                state
                    .entities
                    .row_mut(slot)
                    .villager
                    .as_mut()
                    .unwrap()
                    .data
                    .profession = Profession::Builder
            }
            "outbound" => {
                let uuid = state.entities.row(slot).uuid;
                crate::settlements::migration::founding_fixture::mark_outbound(&mut state, uuid);
                assert!(crate::settlements::migration::target(&state, uuid).is_some());
            }
            _ => unreachable!(),
        }
        admit(&mut state, parent);
        let split = founded_household(&state, parent);
        assert_eq!(
            households::members(&state, parent, &split),
            [members[1], members[2]],
            "{exclusion}"
        );
    }
}

#[test]
fn founding_split_counts_the_adult_staying_in_another_dimension() {
    let (mut state, parent, key, members, _) = prepared_split();
    state
        .entities
        .row_mut(state.entities.slot_of(members[2]).unwrap())
        .villager
        .as_mut()
        .unwrap()
        .age = -24000;
    // Two local adults cannot fund a split of three children on their own.
    admit(&mut state, parent);
    assert!(state.settlements.get(parent).unwrap().founding.is_none());
    let mut foreign = crate::settlements::allocator::tests::test_state();
    foreign.dimension = Dimension::Nether;
    foreign.entities.set_next_wire_id(100);
    let slot = crate::settlements::allocator::tests::villager(&mut foreign, [8.5, 81.0, 8.5]);
    let adult = foreign.entities.body(slot).id;
    let v = foreign.entities.row_mut(slot).villager.as_mut().unwrap();
    v.settlement = Some(parent);
    v.household = Some(key.clone());
    v.age = 0;
    state
        .other_dimensions
        .insert(Dimension::Nether, Box::new(foreign));
    households::rebuild_sizes(&mut state);
    admit(&mut state, parent);
    let split = founded_household(&state, parent);
    assert_eq!(
        households::members(&state, parent, &split),
        [members[0], members[1]]
    );
    let foreign = &state.other_dimensions[&Dimension::Nether];
    let v = foreign
        .entities
        .row(foreign.entities.slot_of(adult).unwrap())
        .villager
        .as_ref()
        .unwrap();
    assert_eq!(v.household.as_deref(), Some(key.as_str()));
    assert_eq!(v.settlement, Some(parent));
}

#[test]
fn founding_split_hungry_pair_without_bread_cannot_change_civil_state() {
    let (mut state, parent, _, members, _) = prepared_split();
    for &entity in &members[..2] {
        let v = state
            .entities
            .row_mut(state.entities.slot_of(entity).unwrap())
            .villager
            .as_mut()
            .unwrap();
        v.food_level = 0;
        v.inventory.fill(None);
    }
    let before = tests::civil_image(&state);
    let sequence = state.settlements.get(parent).unwrap().household_sequence;
    admit(&mut state, parent);
    assert_eq!(tests::civil_image(&state), before);
    assert_eq!(
        state.settlements.get(parent).unwrap().household_sequence,
        sequence
    );
    // The same fixture with the same pair fed splits: the refusal above was
    // hunger, not an unrelated default.
    let bread = state
        .registry
        .items
        .id_of(&mc_data::Identifier::parse("minecraft:bread").unwrap());
    for &entity in &members[..2] {
        let v = state
            .entities
            .row_mut(state.entities.slot_of(entity).unwrap())
            .villager
            .as_mut()
            .unwrap();
        v.food_level = 12;
        if let Some(bread) = bread {
            v.inventory[0] = Some(mc_data::ItemStack::new(bread, 3));
        }
    }
    admit(&mut state, parent);
    let split = founded_household(&state, parent);
    assert_eq!(households::members(&state, parent, &split), members[..2]);
}

#[test]
fn founding_split_surveys_each_site_once_with_multiple_households() {
    let (mut state, parent, _, _, mut expedition) = prepared_split();
    family(&mut state, parent, 3, 1);
    family(&mut state, parent, 3, 1);
    let record = state.settlements.get(parent).unwrap();
    assert_eq!(record.households.len(), 3);
    expedition.household = format!("{}-{}", parent.0, record.household_sequence + 1);
    let anchor = record.anchor;
    let distance = i32::try_from(record.radius).unwrap() + 40;
    let obsidian = crate::settlements::allocator::tests::block(&state, "minecraft:obsidian", &[]);
    let mut protected = Vec::new();
    for [dx, dz] in [[1, 0], [0, 1], [-1, 0], [0, -1]] {
        expedition.destination = [anchor[0] + dx * distance, 200, anchor[2] + dz * distance];
        tests::flat_site(&mut state, &expedition);
        protected.push([
            expedition.destination[0] + 1,
            202,
            expedition.destination[2] + 1,
        ]);
    }
    expedition.destination = [anchor[0] + distance, 200, anchor[2] + 8];
    tests::flat_site(&mut state, &expedition);
    for &[x, y, z] in &protected {
        state.world.set_block(x, y, z, obsidian);
    }
    state.world.fold_overlay();
    let before = tests::civil_image(&state);
    for face in 0..4 {
        admit(&mut state, parent);
        assert!(
            state.settlements.get(parent).unwrap().founding.is_none(),
            "compass face {face} is protected"
        );
        assert_eq!(
            tests::civil_image(&state),
            before,
            "a refusal moves the survey, never the civil state"
        );
    }
    admit(&mut state, parent);
    assert_eq!(
        state.settlements.get(parent).unwrap().founding.as_ref(),
        Some(&expedition)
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
    admit(&mut state, parent);
    let record = state.settlements.get(parent).unwrap();
    let admitted = record.founding.as_ref();
    assert!(admitted.is_some(), "the whole household admits first");
    assert_eq!(admitted.unwrap().household, whole);
    assert_eq!(record.household_sequence, sequence);
    assert_eq!(households::members(&state, parent, &key), members);
    assert_eq!(households::members(&state, parent, &whole), whole_members);
}

#[test]
fn founding_split_refused_site_has_no_household_or_membership_effect() {
    let (mut state, parent, key, members, mut expedition) = prepared_split();
    let before = tests::civil_image(&state);
    state.world.set_block(
        expedition.destination[0],
        expedition.destination[1] + 1,
        expedition.destination[2],
        state.registry.states.water,
    );
    admit(&mut state, parent);
    assert_eq!(tests::civil_image(&state), before);
    assert_eq!(
        households::members(&state, parent, &key),
        members[..],
        "a refused site leaves the family whole"
    );
    // Only the survey advanced: the next compass face is legal and the same
    // civil fixture admits there.
    state.world.set_block(
        expedition.destination[0],
        expedition.destination[1] + 1,
        expedition.destination[2],
        state.registry.states.air,
    );
    let record = state.settlements.get(parent).unwrap();
    let anchor = record.anchor;
    let distance = i32::try_from(record.radius).unwrap() + 40;
    expedition.destination = [anchor[0], 200, anchor[2] + distance];
    tests::flat_site(&mut state, &expedition);
    admit(&mut state, parent);
    assert_eq!(
        state.settlements.get(parent).unwrap().founding.as_ref(),
        Some(&expedition)
    );
    assert_eq!(
        households::members(&state, parent, &expedition.household),
        members[..2]
    );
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
        let observed = ready.recv_timeout(std::time::Duration::from_secs(90));
        assert!(
            observed.is_ok(),
            "the D68 child must reach its crash boundary"
        );
        observed.unwrap().unwrap();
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

/// Two local adults whose child lives in the Nether: the household is only
/// whole on paper, so the production tick must not take the pair for a family.
fn family_with_a_child_abroad() -> (TickState, SettlementId, String, Vec<EntityId>, EntityId) {
    let (mut state, parent, mut expedition) = tests::prepared(0);
    for entity in households::members(&state, parent, &expedition.household) {
        households::detach(&mut state, entity);
    }
    households::finish(&mut state);
    state.settlements.get_mut(parent).unwrap().founding = None;
    let (key, members) = family(&mut state, parent, 2, 0);
    let mut foreign = crate::settlements::allocator::tests::test_state();
    foreign.dimension = Dimension::Nether;
    foreign.entities.set_next_wire_id(100);
    let slot = crate::settlements::allocator::tests::villager(&mut foreign, [8.5, 81.0, 8.5]);
    let child = foreign.entities.body(slot).id;
    let v = foreign.entities.row_mut(slot).villager.as_mut().unwrap();
    v.settlement = Some(parent);
    v.household = Some(key.clone());
    v.age = -24000;
    v.food_level = 12;
    let record = state.settlements.get(parent).unwrap();
    let anchor = record.anchor;
    let distance = i32::try_from(record.radius).unwrap() + 40;
    expedition.household = key.clone();
    expedition.destination = [anchor[0] + distance, 200, anchor[2]];
    tests::flat_site(&mut state, &expedition);
    households::rebuild_sizes(&mut state);
    // The local projection holds the two adults; the child is only visible to
    // the tick's cross-dimension composition, which is the point of the test.
    assert_eq!(households::members(&state, parent, &key), members);
    assert_eq!(state.settlements.household_size(&key), 2);
    state
        .other_dimensions
        .insert(Dimension::Nether, Box::new(foreign));
    (state, parent, key, members, child)
}

/// One real planning tick: align to the plan cadence, then run it unfrozen.
fn run_planning_tick(state: &mut TickState) {
    state.tick = (state.tick / PLAN_CADENCE + 1) * PLAN_CADENCE - 1;
    state.tick_control.set_frozen(true);
    crate::tick::run_tick(state, &[]);
    state.tick_control.set_frozen(false);
    crate::tick::run_tick(state, &[]);
}

#[test]
fn founding_refuses_a_family_whose_child_is_in_another_world() {
    let (mut state, parent, key, members, child) = family_with_a_child_abroad();
    run_planning_tick(&mut state);
    assert!(
        state.settlements.get(parent).unwrap().founding.is_none(),
        "two local adults are not a whole family while the child is abroad"
    );
    assert_eq!(households::members(&state, parent, &key), members);
    let foreign = &state.other_dimensions[&Dimension::Nether];
    let slot = foreign
        .entities
        .slot_of(child)
        .expect("the child stays abroad");
    assert_eq!(
        foreign
            .entities
            .row(slot)
            .villager
            .as_ref()
            .unwrap()
            .household
            .as_deref(),
        Some(key.as_str())
    );
    // The child comes home: the same family of two adults now admits whole.
    state.other_dimensions.clear();
    households::rebuild_sizes(&mut state);
    run_planning_tick(&mut state);
    let admitted = state
        .settlements
        .get(parent)
        .unwrap()
        .founding
        .as_ref()
        .expect("the whole family admits once it is together");
    assert_eq!(admitted.household, key);
    assert_eq!(households::members(&state, parent, &key), members);
}

fn mark_outbound(state: &mut TickState, members: &[EntityId]) {
    for &entity in members {
        let uuid = state
            .entities
            .row(state.entities.slot_of(entity).unwrap())
            .uuid;
        crate::settlements::migration::founding_fixture::mark_outbound(state, uuid);
        assert!(crate::settlements::migration::target(state, uuid).is_some());
    }
}

#[test]
fn founding_refuses_a_whole_family_already_walking_to_migrate() {
    let (mut state, parent, mut expedition) = tests::prepared(0);
    let migrants = households::members(&state, parent, &expedition.household);
    state.settlements.get_mut(parent).unwrap().founding = None;
    let record = state.settlements.get(parent).unwrap();
    expedition.destination = [
        record.anchor[0] + i32::try_from(record.radius).unwrap() + 40,
        200,
        record.anchor[2],
    ];
    tests::flat_site(&mut state, &expedition);
    // Every member carries the departure target a real outbound walk sets.
    mark_outbound(&mut state, &migrants);
    // An unpaid active employment rides along: the refusal must not lose it.
    let worker = state
        .entities
        .row(state.entities.slot_of(migrants[0]).unwrap())
        .uuid;
    state
        .settlements
        .get_mut(parent)
        .unwrap()
        .economy
        .commerce
        .employments
        .insert(
            "1".into(),
            crate::settlements::commerce::Employment {
                worker,
                treasury: crate::settlements::inventory::Endpoint::VillagerCarry { uuid: worker },
                wage: 1,
                period_ticks: 100,
                next_due: 0,
                legacy_owed: 0,
                budget: 10,
                earned: 5,
                paid: 2,
                active: true,
                attempt: 0,
                settled: None,
            },
        );
    let before = tests::civil_image(&state);
    admit(&mut state, parent);
    assert!(
        state.settlements.get(parent).unwrap().founding.is_none(),
        "a family committed to migration cannot also found a daughter"
    );
    assert_eq!(
        tests::civil_image(&state),
        before,
        "the refusal keeps the family, its heirlooms and every record intact"
    );
    for &entity in &migrants {
        let uuid = state
            .entities
            .row(state.entities.slot_of(entity).unwrap())
            .uuid;
        assert!(
            crate::settlements::migration::target(&state, uuid).is_some(),
            "the walk commitment survives the refused founding"
        );
    }
}

#[test]
fn founding_plan_cancels_rather_than_hands_over_a_walking_household() {
    let (mut state, parent, expedition) = tests::prepared(4);
    let migrants = households::members(&state, parent, &expedition.household);
    mark_outbound(&mut state, &migrants);
    let before = tests::members(&state);
    assert!(!plan(&mut state, parent));
    let record = state.settlements.get(parent).unwrap();
    assert!(
        record.founding.is_none(),
        "the expedition is released instead of stealing the walking family"
    );
    assert!(
        state.settlements.find("colony_2").is_none(),
        "no daughter is founded from a migrating family"
    );
    assert_eq!(
        tests::members(&state),
        before,
        "family identity and property survive the cancellation"
    );
    for &entity in &migrants {
        let slot = state.entities.slot_of(entity).unwrap();
        let v = state.entities.row(slot).villager.as_ref().unwrap();
        assert_eq!(v.settlement, Some(parent));
        assert_eq!(v.household.as_deref(), Some(expedition.household.as_str()));
        let uuid = state.entities.row(slot).uuid;
        assert!(crate::settlements::migration::target(&state, uuid).is_some());
    }
}

#[test]
fn founding_refuses_to_split_a_family_whose_adults_are_all_walking() {
    let (mut state, parent, key, members, _) = prepared_split();
    mark_outbound(&mut state, &members[..3]);
    let before = tests::civil_image(&state);
    admit(&mut state, parent);
    assert!(
        state.settlements.get(parent).unwrap().founding.is_none(),
        "no split pair may be taken from a family already walking out"
    );
    assert_eq!(tests::civil_image(&state), before);
    assert_eq!(households::members(&state, parent, &key), members);
}
