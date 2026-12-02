use super::*;

#[test]
fn storage_uses_available_acacia_logs_for_real_acacia_blocks() {
    let (mut state, id, slot) = fixture();
    open_plan(&mut state);
    let item = |name| {
        state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse(name).unwrap())
            .unwrap()
    };
    let acacia = item("minecraft:acacia_log");
    let cobble = item("minecraft:cobblestone");
    let chest = &mut state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots;
    chest[0] = ItemStack::new(acacia, 64);
    chest[1] = ItemStack::new(acacia, 64);
    chest[2] = ItemStack::new(cobble, 64);
    plan_until_project(&mut state, id);
    let project = &state.settlements.get(id).unwrap().projects[0];
    assert_eq!(project.blueprint, "storage");
    let log = first_log(&state, project);
    complete(&mut state, id, slot);
    let placed = state.world.block_at(log[0], log[1], log[2]).unwrap();
    assert_eq!(
        state
            .registry
            .blocks
            .by_id(mc_world::BlockStateId(placed))
            .unwrap()
            .block
            .id
            .path(),
        "acacia_log"
    );
}

#[test]
fn funded_oak_storage_survives_larger_acacia_stack_and_stock_changes() {
    for ordered in [false, true] {
        let (mut state, id, slot) = fixture();
        open_plan(&mut state);
        fund(&mut state, "storage", 1);
        let acacia_planks = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:acacia_planks").unwrap())
            .unwrap();
        let acacia_log = state
            .registry
            .items
            .id_of(&mc_data::Identifier::parse("minecraft:acacia_log").unwrap())
            .unwrap();
        state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[26] =
            ItemStack::new(acacia_planks, 64);
        state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[25] =
            ItemStack::new(acacia_planks, 64);
        if ordered {
            request_started(&mut state, id, "storage");
        } else {
            plan_until_project(&mut state, id);
        }
        let project = &state.settlements.get(id).unwrap().projects[0];
        assert_eq!(project.blueprint, "storage");
        let log = first_log(&state, project);
        state.block_entities.get_mut(&(1, 201, 1)).unwrap().slots[25] =
            ItemStack::new(acacia_log, 64);
        complete(&mut state, id, slot);
        let placed = state.world.block_at(log[0], log[1], log[2]).unwrap();
        assert_eq!(
            state
                .registry
                .blocks
                .by_id(mc_world::BlockStateId(placed))
                .unwrap()
                .block
                .id
                .path(),
            "oak_log"
        );
    }
}
