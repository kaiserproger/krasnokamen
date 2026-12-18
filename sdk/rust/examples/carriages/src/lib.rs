//! The guest owns the wagon and harness recipes and the driver's kit check.
//! The world owns wagon placement, hitching, passengers and cargo.
use krasnokamen_plugin_sdk::{
    Command, Config, Event, EventContext, Failure, Plugin, StartupContribution,
    events::{OperationOutcome, OperationPayload},
    export_plugin,
    inventories::{InventoryEndpoint, InventoryResult, InventorySlot},
    lifecycle::ItemDefinition,
    message_session, query_owned_inventory,
};

const HARNESS: &str = "carriages:harness";
const HARNESS_CARRIER: &str = "minecraft:stick";
const WAGON: &str = "carriages:wagon";
const WAGON_CARRIER: &str = "minecraft:paper";
const HELP: &str = concat!(
    "Craft a wagon: P.P / PPP / ISI (P planks, . empty, I iron ingot, S stick). ",
    "Harness: leather + string + iron ingot. Face forward and place the wagon on a clear, flat 3x3. ",
    "On foot, lead one tame saddled adult horse, donkey or mule 2–3 blocks ahead of the wagon center ",
    "and use the harness on the wagon to hitch. Repeat with one led cow, sheep or chicken to board it. ",
    "Ride the draft animal to drive. Use the wagon without the harness for 27 cargo slots. ",
    "Sneak-use the harness on the wagon to unload, then again to unhitch. ",
    "Once unloaded and unhitched, the owner can break the wagon to recover it and its cargo. ",
    "/carriage check lists supplies."
);

fn kit_item(id: &str, carrier: &str, name: &str) -> ItemDefinition {
    ItemDefinition {
        id: id.into(),
        carrier: carrier.into(),
        name: name.into(),
        max_stack_size: 1,
        max_damage: None,
        weapon: false,
        attack_damage_modifier: None,
        attack_speed_modifier: None,
        equippable_slot: None,
        crafting_ingredient: None,
        physical_profile: None,
    }
}

#[derive(Default)]
struct Carriages;

impl Plugin for Carriages {
    fn configure(&mut self, _: &Config) -> Result<Option<StartupContribution>, Failure> {
        Ok(Some(StartupContribution {
            placement: None,
            trees: None,
            clay: None,
            spawning: None,
            items: Some(vec![
                kit_item(HARNESS, HARNESS_CARRIER, "Carriage harness"),
                kit_item(WAGON, WAGON_CARRIER, "Wooden wagon"),
            ]),
            work_recipes: None,
            crafting_recipes: Some(vec![
                include_str!("../recipes/harness.json").into(),
                include_str!("../recipes/wagon.json").into(),
            ]),
            block_tools: None,
            mob_blueprints: None,
        }))
    }

    fn on_events(&mut self, _: &EventContext, events: &[Event]) -> Result<Vec<Command>, Failure> {
        let mut commands = Vec::new();
        for event in events {
            let reply = match event {
                Event::CommandInvoked(c) if c.name == "carriage" => match c.arguments.as_slice() {
                    [] => message_session(c.session, HELP),
                    [arg] if arg == "check" => query_owned_inventory(
                        &format!("kit-{}", c.session),
                        InventoryEndpoint::PlayerInventory(c.session),
                        None,
                    ),
                    _ => message_session(
                        c.session,
                        "Use /carriage for instructions or /carriage check for supplies.",
                    ),
                },
                Event::OperationAnswered(answer) => {
                    let Some(session) = answer
                        .request
                        .strip_prefix("kit-")
                        .and_then(|s| s.parse().ok())
                    else {
                        continue;
                    };
                    match &answer.outcome {
                        OperationOutcome::Committed(success) => {
                            let OperationPayload::OwnedInventory(InventoryResult::Snapshot(image)) =
                                &success.payload
                            else {
                                continue;
                            };
                            if !matches!(image.endpoint, InventoryEndpoint::PlayerInventory(player) if player == session)
                            {
                                continue;
                            }
                            message_session(session, kit(&image.slots))
                        }
                        OperationOutcome::Refused(refusal) => message_session(
                            session,
                            format!("Cannot check carriage supplies: {:?}", refusal.reason),
                        ),
                    }
                }
                _ => continue,
            };
            if commands.len() == 32 {
                return Err(Failure::Budget);
            }
            commands.push(reply);
        }
        Ok(commands)
    }
}

fn kit(slots: &[InventorySlot]) -> String {
    let (mut harness, mut leads, mut wagons, mut saddles) = (false, 0_u64, 0_u64, 0_u64);
    for item in slots.iter().filter_map(|slot| slot.item.as_ref()) {
        match (item.resource_id.as_str(), item.item_model.as_deref()) {
            (HARNESS_CARRIER, Some(HARNESS)) => harness = true,
            (WAGON_CARRIER, Some(WAGON)) => wagons += u64::from(item.count),
            ("minecraft:lead", None) => leads += u64::from(item.count),
            ("minecraft:saddle", None) => saddles += u64::from(item.count),
            _ => {}
        }
    }
    let gear = if harness {
        "packed"
    } else {
        "craft with leather + string + iron ingot"
    };
    format!(
        "In your pack: harness: {gear}; leads: {leads}; wagons: {wagons}; saddles: {saddles}. Use /carriage for directions."
    )
}

export_plugin!(Carriages);

#[cfg(test)]
mod tests {
    use super::*;
    use krasnokamen_plugin_sdk::{
        MessageTarget,
        domain_operations::DomainOperation,
        events::{CommandInvoked, OperationAnswered, OperationCommitted},
        inventories::{InventoryFence, InventoryItem, InventoryOperation, OwnedInventorySnapshot},
        types::Position,
    };

    #[test]
    fn kit_check_distinguishes_plain_sticks_and_never_reports_another_pack() {
        let context = EventContext {
            tick: 1,
            first_sequence: 1,
            count: 1,
        };
        let mut guest = Carriages;
        let command = Event::CommandInvoked(CommandInvoked {
            player: "driver".into(),
            session: 17,
            username: "driver".into(),
            operator: false,
            position: Position {
                x: 0.0,
                y: 65.0,
                z: 0.0,
            },
            dimension: "minecraft:overworld".into(),
            name: "carriage".into(),
            arguments: vec!["check".into()],
            raw_arguments: "check".into(),
        });
        let commands = guest.on_events(&context, &[command]).unwrap();
        let [Command::Operation(request)] = commands.as_slice() else {
            panic!("expected a single inventory read");
        };
        let DomainOperation::Inventory(InventoryOperation::Query(query)) = &request.operation
        else {
            panic!("pack check must never transfer items");
        };
        assert!(matches!(
            query.endpoint,
            InventoryEndpoint::PlayerInventory(17)
        ));
        let mut answer = |player, carrier: &str, model: Option<&str>| {
            let image = OwnedInventorySnapshot {
                endpoint: InventoryEndpoint::PlayerInventory(player),
                fence: InventoryFence {
                    revision: 1,
                    snapshot_hash: "a".repeat(64),
                },
                slots: vec![InventorySlot {
                    slot: 36,
                    item: Some(InventoryItem {
                        resource_id: carrier.into(),
                        count: 1,
                        damage: None,
                        enchantments: Vec::new(),
                        custom_name: Some("Carriage harness".into()),
                        item_model: model.map(str::to_owned),
                        max_damage: None,
                        custom_data: None,
                        stew_effects: Vec::new(),
                    }),
                }],
            };
            let event = Event::OperationAnswered(OperationAnswered {
                request: request.request.clone(),
                operation_id: None,
                outcome: OperationOutcome::Committed(OperationCommitted {
                    revision: 1,
                    payload: OperationPayload::OwnedInventory(InventoryResult::Snapshot(image)),
                }),
            });
            guest.on_events(&context, &[event]).unwrap()
        };
        assert!(answer(18, "minecraft:stick", Some(HARNESS)).is_empty());
        for (carrier, model, expected) in [
            ("minecraft:stick", None, "craft with"),
            ("minecraft:stick", Some(HARNESS), "harness: packed"),
            ("minecraft:paper", Some(HARNESS), "craft with"),
            ("minecraft:paper", None, "wagons: 0"),
            ("minecraft:stick", Some(WAGON), "wagons: 0"),
            ("minecraft:paper", Some("carriages:wagon_body"), "wagons: 0"),
            ("minecraft:chest_minecart", None, "wagons: 0"),
            ("minecraft:paper", Some(WAGON), "wagons: 1"),
        ] {
            let replies = answer(17, carrier, model);
            let [Command::SendMessage(message)] = replies.as_slice() else {
                panic!("expected a kit report");
            };
            assert!(matches!(message.target, MessageTarget::Session(17)));
            assert!(message.text.contains(expected));
        }
    }
}
