use super::*;

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "dead non-corpse row reached checkpoint capture")]
fn capture_rejects_dead_rows_outside_the_dying_clock() {
    let (mut state, _, position) = crate::hostile_tests::setup(0.0);
    let cow = state.spawn_mob(state.registry.cow_type_id, position, 20.0);
    let slot = state.entities.slot_of(cow).unwrap();
    state.entities.body_mut(slot).alive = false;
    assert!(!state.entities.is_dying(cow));
    let _ = entity_data_record(&state, slot);
}

/// ANVIL-IMPORT-STYLED-CUSTOM-NAME-SILENTLY-DROPPED: a vanilla entity whose
/// `CustomName` is a styled text component must keep the whole component, not
/// lose it because the reader only accepted `Tag::String`. Vanilla 26.3 writes
/// exactly this compound form (`summon cow ... {CustomName:{text:"Styled",color:"red"}}`
/// keeps `{color:"red",text:"Styled"}`).
#[test]
fn an_imported_styled_custom_name_is_not_dropped() {
    let styled = mc_nbt::Tag::Compound(vec![
        ("text".into(), mc_nbt::Tag::String("Bessie".into())),
        ("color".into(), mc_nbt::Tag::String("red".into())),
    ]);
    let record = mc_data::entity_nbt::VanillaEntity {
        id: "minecraft:cow".into(),
        extra_fields: vec![("CustomName".into(), styled.clone())],
        ..Default::default()
    };
    let image = appearance_from_vanilla_entity(&record);
    let name = image
        .custom_name
        .as_ref()
        .expect("a compound CustomName must be read, not dropped");
    assert_eq!(name.text(), "Bessie");
    assert!(name.is_styled(), "the colour is kept, not flattened");
    assert_eq!(name.to_nbt(), styled, "the import re-emits the component");
}

#[test]
fn an_imported_keybind_custom_name_is_not_dropped() {
    let keybind = mc_nbt::Tag::Compound(vec![
        (
            "keybind".into(),
            mc_nbt::Tag::String("key.inventory".into()),
        ),
        ("color".into(), mc_nbt::Tag::String("red".into())),
    ]);
    let record = mc_data::entity_nbt::VanillaEntity {
        id: "minecraft:cow".into(),
        extra_fields: vec![("CustomName".into(), keybind.clone())],
        ..Default::default()
    };
    assert_eq!(
        appearance_from_vanilla_entity(&record)
            .custom_name
            .as_ref()
            .map(mc_data::Name::to_nbt),
        Some(keybind)
    );
}

#[test]
fn an_imported_bare_atlas_custom_name_is_not_dropped() {
    let sprite = mc_nbt::Tag::Compound(vec![(
        "sprite".into(),
        mc_nbt::Tag::String("block/emerald_block".into()),
    )]);
    let record = mc_data::entity_nbt::VanillaEntity {
        id: "minecraft:cow".into(),
        extra_fields: vec![("CustomName".into(), sprite.clone())],
        ..Default::default()
    };
    assert_eq!(
        appearance_from_vanilla_entity(&record)
            .custom_name
            .as_ref()
            .map(mc_data::Name::to_nbt),
        Some(sprite)
    );
}
