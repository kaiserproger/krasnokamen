//! Vanilla death components and server-side team broadcast visibility.
use crate::boundary::PlayerChange;
use crate::intent::DamageSource;
use crate::projectiles::FireballName;
use crate::tick::TickState;
use mc_command_feedback::translated;
use mc_data::Name;
use mc_domain::{EntityId, Hand};
use mc_nbt::{ListTag, Tag};
use mc_survival::DamageKind;

impl TickState {
    /// Java's damage source holds entity references. Here flight discards the
    /// projectile before merge, and a resolved owner can disappear too.
    pub(crate) fn retain_fireball_names(&mut self, projectile: EntityId, owner: Option<EntityId>) {
        let source = owner.unwrap_or(projectile);
        let name = if let Some(player) = self.connections.name_of(source) {
            FireballName::Custom(Name::plain(player))
        } else if let Some(slot) = self.entities.slot_of(source)
            && let Some(name) = &self.entities.row(slot).appearance.custom_name
        {
            FireballName::Custom(name.clone())
        } else if let Some(kind) =
            owner.and_then(|id| crate::command_execution::entity_type_name(self, id))
        {
            FireballName::EntityType(kind)
        } else {
            // An unnamed direct entity already has its type in DamageSource.
            return;
        };
        let item = owner.and_then(|id| named_main_hand(self, id));
        self.projectiles
            .fireball_names
            .insert(projectile, (name, item));
    }
}

fn named_main_hand(state: &TickState, attacker: EntityId) -> Option<Name> {
    let stack = if let Some(player) = state.players.get(&attacker) {
        &player.inventory.slots[player.held_slot(Hand::Main)]
    } else {
        let slot = state.entities.slot_of_any(attacker)?;
        let held = state.entities.row(slot).appearance.equipment[0].as_ref()?;
        crate::statistics::living_type(state, attacker)?;
        held
    };
    if stack.is_empty() {
        return None;
    }
    stack.custom_name_value()
}

/// `with` is a homogeneous compound list, even for literal or list-valued names.
fn name_component(name: &Name) -> Tag {
    match name.to_nbt() {
        literal @ Tag::String(_) => Tag::Compound(vec![("text".into(), literal)]),
        list @ Tag::List(_) => Tag::Compound(vec![
            ("text".into(), Tag::String(String::new())),
            ("extra".into(), list),
        ]),
        component => component,
    }
}

fn type_component(kind: &str) -> Tag {
    translated(format!("entity.{}", kind.replace(':', ".")), Vec::new())
}

fn source_component(name: &FireballName) -> Tag {
    match name {
        FireballName::Custom(name) => name_component(name),
        FireballName::EntityType(kind) => type_component(kind),
    }
}

fn attributed(message_id: &str, victim: Tag, attacker: Tag, item: Option<&Name>) -> Tag {
    let Some(item) = item else {
        return translated(format!("death.attack.{message_id}"), vec![victim, attacker]);
    };
    let label = Tag::Compound(vec![
        ("text".into(), Tag::String(String::new())),
        ("italic".into(), Tag::Byte(1)),
        (
            "extra".into(),
            Tag::List(ListTag {
                element_type: mc_nbt::tag_type::COMPOUND,
                elements: vec![name_component(item)],
            }),
        ),
    ]);
    translated(
        format!("death.attack.{message_id}.item"),
        vec![
            victim,
            attacker,
            translated("chat.square_brackets", vec![label]),
        ],
    )
}

pub(super) fn component(
    state: &TickState,
    victim: EntityId,
    kind: DamageKind,
    source: Option<DamageSource>,
) -> Tag {
    let victim_name = crate::command_execution::entity_name(state, victim);
    if let Some(DamageSource::Projectile {
        projectile,
        owner,
        direct_type_id,
        ..
    }) = source
        && kind == DamageKind::Fireball
        && let Some(direct @ ("minecraft:fireball" | "minecraft:small_fireball")) =
            state.registry.entity_type_name(direct_type_id)
    {
        let names = state.projectiles.fireball_names.get(&projectile);
        if owner == projectile {
            // DamageSources.fireball(null owner) uses unattributed_fireball:
            // onFire still receives the direct entity, not recent kill credit.
            let display = names.map_or_else(
                || type_component(direct),
                |(name, _)| source_component(name),
            );
            return translated("death.attack.onFire", vec![victim_name, display]);
        }
        if let Some((name, item)) = names {
            return attributed(
                "fireball",
                victim_name,
                source_component(name),
                item.as_ref(),
            );
        }
    }
    // `special_mobs::damage` uses a projectile that owns itself. Its mob
    // template still needs the second argument even without statistical credit.
    let attacker = match source {
        Some(DamageSource::Projectile { owner, .. }) => Some(owner),
        _ => crate::statistics::attacker(source),
    };
    let type_name = crate::intent::hit_type_name(
        kind,
        source,
        attacker.is_some_and(|id| state.players.contains_key(&id)),
    );
    // message_id values from the pinned 26.1.2 damage_type data.
    let message_id = match type_name
        .strip_prefix("minecraft:")
        .expect("vanilla damage identity")
    {
        "generic_kill" => "genericKill",
        "out_of_world" => "outOfWorld",
        "in_wall" => "inWall",
        "in_fire" | "campfire" => "inFire",
        "on_fire" => "onFire",
        "hot_floor" => "hotFloor",
        "sweet_berry_bush" => "sweetBerryBush",
        "ender_pearl" => "fall",
        "falling_anvil" => "anvil",
        "falling_stalactite" => "fallingStalactite",
        "lightning_bolt" => "lightningBolt",
        "fly_into_wall" => "flyIntoWall",
        "indirect_magic" => "indirectMagic",
        "dragon_breath" => "dragonBreath",
        "outside_border" => "outsideBorder",
        "player_attack" => "player",
        "mob_attack" => "mob",
        name => name,
    };
    if let Some(attacker) = attacker {
        return attributed(
            message_id,
            victim_name,
            crate::command_execution::entity_name(state, attacker),
            named_main_hand(state, attacker).as_ref(),
        );
    }
    if let Some(attacker) = state
        .entities
        .slot_of_any(victim)
        .and_then(|slot| state.entities.row(slot).loot.player_credit.as_ref())
        .filter(|credit| state.tick.saturating_sub(credit.tick) < 100)
        .map(|credit| EntityId(credit.id))
    {
        return translated(
            format!("death.attack.{message_id}.player"),
            vec![
                victim_name,
                crate::command_execution::entity_name(state, attacker),
            ],
        );
    }
    translated(format!("death.attack.{message_id}"), vec![victim_name])
}

pub(super) fn broadcast(state: &mut TickState, victim: EntityId, content: Tag) {
    if !crate::command_rules::boolean(state, crate::command_rules::BoolRule::SHOW_DEATH_MESSAGES) {
        return;
    }
    let victim_name = state.connections.name_of(victim).unwrap_or("");
    let recipients: Vec<_> = state
        .connections
        .all_connections()
        .filter(|connection| {
            state
                .connections
                .entity_of(*connection)
                .and_then(|entity| state.connections.name_of(entity))
                .is_some_and(|name| state.scoreboard.permits_death_message(victim_name, name))
        })
        .collect();
    if state.dimension_globals.active {
        let members = state
            .dimension_globals
            .roster
            .iter()
            .filter(|player| {
                state
                    .scoreboard
                    .permits_death_message(victim_name, &player.name)
            })
            .map(|player| player.name.clone())
            .collect();
        state
            .dimension_globals
            .broadcasts
            .push(crate::dimensions::globals::Broadcast::TeamChat {
                members,
                content: content.clone(),
            });
    }
    for connection in recipients {
        state.push_player(
            connection,
            PlayerChange::StyledChat {
                content: content.clone(),
            },
        );
    }
}
