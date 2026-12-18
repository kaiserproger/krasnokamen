//! One connection's reliable core outbox -> packets.
//!
//! The core addresses every outbox queue by connection, so each change
//! planned here belongs to the viewer it is planned for. Changes are planned
//! in queue order: `Joined` adopts the core's entity id and a respawn or
//! dimension change resets the cached world view before later changes.

use mc_core::boundary::{
    BossBarChange, PlayerAttribute, PlayerChange, TitleChange, TravelRotation,
};
use mc_data::item_stack::ItemStack;
use mc_domain::ConnectionId;
use mc_protocol::codec::Identifier;
use mc_protocol::packets::play::{
    AttributeId, AttributeModifierOperation, BlockChangedAck, BlockUpdate, BossOperation,
    ClientboundAwardStats, ClientboundBlockDestruction, ClientboundBlockEvent,
    ClientboundBossEvent, ClientboundChangeDifficulty, ClientboundClearDialog,
    ClientboundClearTitles, ClientboundContainerClose, ClientboundContainerSetContent,
    ClientboundContainerSetData, ClientboundContainerSetSlot, ClientboundCooldown,
    ClientboundCustomPayload, ClientboundMerchantOffers, ClientboundMoveVehicle,
    ClientboundOpenScreen, ClientboundOpenSignEditor, ClientboundPlayerAbilities,
    ClientboundPlayerCombatKill, ClientboundRecipeBookAdd, ClientboundRemoveEntityEffect,
    ClientboundRespawn, ClientboundSelectAdvancementsTab, ClientboundSetActionBarText,
    ClientboundSetCursorItem, ClientboundSetEntityData, ClientboundSetExperience,
    ClientboundSetHealth, ClientboundSetSubtitleText, ClientboundSetTitleText,
    ClientboundSetTitlesAnimation, ClientboundShowDialog, ClientboundSound, ClientboundSystemChat,
    ClientboundTickingState, ClientboundTickingStep, ClientboundUpdateEntityAttributes,
    ClientboundUpdateEntityEffect, ENTITY_DATA_AIR_SUPPLY_INDEX, EntityAttributeModifier,
    EntityAttributeSnapshot, EntityDataValue as WireEntityDataValue, EntityEffectFlags,
    EntityEvent as WireEntityEvent, GameEvent, LevelEvent, MerchantItemCost, MerchantOffer,
    MobEffectId, PLAYER_DATA_ABSORPTION_INDEX, PlayDisconnect, PlayerInfoActions, PlayerInfoEntry,
    PlayerInfoRemove, PlayerInfoUpdate, SetEntityMotion, SynchronizePlayerPosition, pack_block_pos,
};

use super::{PlannedPacket, ViewerState, per_tick, push_reliable};

/// Plan one connection's drained outbox. Teleport ids come from the core's
/// connection-local movement fence, so reliable replay and independently
/// planned batches cannot reuse an id.
pub fn plan_player_changes(
    changes: &[PlayerChange],
    viewer: &mut ViewerState,
) -> Vec<PlannedPacket> {
    plan_routed_player_changes(changes, viewer).0
}

/// Route world-backed updates through the snapshot planner instead of the
/// reliable lane, which can overtake an already queued chunk packet. The
/// second result fences the previous level before any reliable frame is sent.
pub(crate) fn plan_routed_player_changes(
    changes: &[PlayerChange],
    viewer: &mut ViewerState,
) -> (Vec<PlannedPacket>, bool) {
    let mut out = Vec::new();
    let mut reset_level = false;
    for change in changes {
        if let PlayerChange::BlockEntityData { position, .. } = change {
            let chunk = (position.x.div_euclid(16), position.z.div_euclid(16));
            if viewer.loaded_chunks.contains_key(&chunk) {
                viewer.block_entity_updates.insert(chunk);
                viewer.pending_block_entities.insert(*position);
            }
        } else {
            reset_level |= plan_change(change, viewer, &mut out);
        }
    }
    (out, reset_level)
}

/// Concatenate the frames planned since `start` into one reliable packet, so a
/// bulk change occupies one slot of the bounded per-connection reliable queue.
fn merge_frames(out: &mut Vec<PlannedPacket>, start: usize) {
    if out.len() > start + 1 {
        let len = out[start..].iter().map(|packet| packet.data.len()).sum();
        let mut frames = bytes::BytesMut::with_capacity(len);
        let mut packet = out.remove(start);
        frames.extend_from_slice(&packet.data);
        for next in out.drain(start..) {
            frames.extend_from_slice(&next.data);
        }
        packet.data = frames.freeze();
        out.push(packet);
    }
}

fn plan_change(
    change: &PlayerChange,
    viewer: &mut ViewerState,
    out: &mut Vec<PlannedPacket>,
) -> bool {
    let conn = viewer.connection;
    match change {
        PlayerChange::Map { update } => push_reliable(
            out,
            conn,
            &mc_protocol::packets::play::ClientboundMapData {
                id: update.id,
                scale: update.scale,
                locked: update.locked,
                decorations: Some(
                    update
                        .markers
                        .iter()
                        .map(|d| mc_protocol::packets::play::MapDecoration {
                            kind: d.kind,
                            x: d.x,
                            z: d.z,
                            rotation: d.rotation,
                            name: d
                                .name
                                .as_ref()
                                .map(|name| mc_core::scoreboard::component(name)),
                        })
                        .collect(),
                ),
                rectangle: update.rectangle,
                colors: update.colors.clone(),
            },
        ),
        PlayerChange::Statistics { stats, .. } => push_reliable(
            out,
            conn,
            &ClientboundAwardStats {
                stats: stats.clone(),
            },
        ),
        PlayerChange::Advancements {
            reset,
            definitions,
            progress,
            ..
        } => push_reliable(
            out,
            conn,
            &viewer.advancements.update(*reset, definitions, progress),
        ),
        PlayerChange::AdvancementsTab { tab, .. } => push_reliable(
            out,
            conn,
            &ClientboundSelectAdvancementsTab {
                tab: tab.as_ref().and_then(|id| Identifier::parse(id).ok()),
            },
        ),
        PlayerChange::RecipesReloaded { reload } => {
            plan_recipes_reloaded(viewer, out, conn, reload)
        }
        PlayerChange::RecipesUnlocked {
            registry,
            recipes,
            replace,
        } => plan_recipes_unlocked(viewer, out, conn, registry, recipes, *replace),
        PlayerChange::VehicleCorrected {
            position,
            yaw,
            pitch,
            ..
        } => push_reliable(
            out,
            conn,
            &ClientboundMoveVehicle {
                x: position[0],
                y: position[1],
                z: position[2],
                yaw: *yaw,
                pitch: *pitch,
            },
        ),
        PlayerChange::PermissionLevel { level } => push_reliable(
            out,
            conn,
            // 26.3 PlayerList.sendPlayerPermissionLevel: ALL..OWNERS = 24..28.
            &WireEntityEvent {
                entity_id: viewer.entity_id.0,
                event_id: 24 + (*level).min(4) as i8,
            },
        ),
        PlayerChange::EntityStatus { entity, event, .. } => push_reliable(
            out,
            conn,
            &WireEntityEvent {
                entity_id: entity.0,
                event_id: *event,
            },
        ),
        PlayerChange::LocalLevelEvent {
            position,
            event,
            data,
            ..
        } => push_reliable(
            out,
            conn,
            &LevelEvent {
                event_id: *event,
                position: pack_block_pos(position.x, position.y, position.z),
                data: *data,
                global: false,
            },
        ),
        PlayerChange::DigCrack {
            breaker,
            position,
            stage,
        } => push_reliable(
            out,
            conn,
            &ClientboundBlockDestruction {
                breaker_entity_id: breaker.0,
                position: pack_block_pos(position.x, position.y, position.z),
                progress: *stage,
            },
        ),
        PlayerChange::MobEffect { effect, blend, .. } => push_reliable(
            out,
            conn,
            &ClientboundUpdateEntityEffect {
                entity_id: viewer.entity_id.0,
                effect_id: MobEffectId::new(effect.id as u32)
                    .expect("built-in mob-effect registry id"),
                amplifier: i32::from(effect.amplifier),
                duration_ticks: effect.duration,
                flags: EntityEffectFlags {
                    ambient: effect.ambient,
                    visible: effect.show_particles,
                    show_icon: effect.show_icon,
                    blend: *blend,
                },
            },
        ),
        PlayerChange::RemoveMobEffect { id, .. } => push_reliable(
            out,
            conn,
            &ClientboundRemoveEntityEffect {
                entity_id: viewer.entity_id.0,
                effect_id: MobEffectId::new(*id as u32).expect("built-in mob-effect registry id"),
            },
        ),
        PlayerChange::Absorption { amount, .. } => push_reliable(
            out,
            conn,
            &ClientboundSetEntityData {
                entity_id: viewer.entity_id.0,
                values: vec![WireEntityDataValue::Float {
                    index: PLAYER_DATA_ABSORPTION_INDEX,
                    value: *amount,
                }],
            },
        ),
        PlayerChange::AirSupply { air } => push_reliable(
            out,
            conn,
            &ClientboundSetEntityData {
                entity_id: viewer.entity_id.0,
                values: vec![WireEntityDataValue::Int {
                    index: ENTITY_DATA_AIR_SUPPLY_INDEX,
                    value: *air,
                }],
            },
        ),
        PlayerChange::Scoreboard { events } => plan_scoreboard_events(viewer, out, conn, events),
        PlayerChange::Roster {
            players, removed, ..
        } => plan_roster(viewer, out, players, removed),
        PlayerChange::TextBurst { lines } => return plan_text_burst(lines, viewer, out),
        PlayerChange::StyledChat { content, .. } => push_styled_chat(out, conn, content),
        PlayerChange::PluginClientSound { sound, .. } => push_reliable(
            out,
            conn,
            &ClientboundCustomPayload {
                payload: mc_protocol::packets::CustomPayload::Unknown {
                    channel: mc_loader::loader_sound_channel().clone(),
                    payload: mc_loader::sound_payload(sound),
                },
            },
        ),
        PlayerChange::PluginClientView { payload } => push_reliable(
            out,
            conn,
            &ClientboundCustomPayload {
                payload: mc_protocol::packets::CustomPayload::Unknown {
                    channel: mc_loader::loader_view_channel().clone(),
                    payload: payload.clone(),
                },
            },
        ),
        PlayerChange::ShieldCooldown { ticks, .. } => push_reliable(
            out,
            conn,
            &ClientboundCooldown {
                cooldown_group: Identifier::parse("minecraft:shield").expect("shield identifier"),
                duration: *ticks,
            },
        ),
        PlayerChange::ItemCooldown { group, ticks, .. } => {
            if let Ok(cooldown_group) = Identifier::parse(group) {
                push_reliable(
                    out,
                    conn,
                    &ClientboundCooldown {
                        cooldown_group,
                        duration: *ticks,
                    },
                );
            }
        }
        PlayerChange::Attributes { attributes, .. } => push_reliable(
            out,
            conn,
            &ClientboundUpdateEntityAttributes {
                entity_id: viewer.entity_id.0,
                attributes: attributes.iter().filter_map(attribute_snapshot).collect(),
            },
        ),
        PlayerChange::Joined {
            entity,
            dimension,
            position,
            yaw,
            pitch,
            ..
        } => plan_joined(viewer, out, *entity, *dimension, *position, *yaw, *pitch),
        PlayerChange::PositionCorrected {
            teleport_id,
            position,
            yaw,
            pitch,
            ..
        } => push_reliable(
            out,
            conn,
            &position_sync(*teleport_id, *position, *yaw, *pitch),
        ),
        PlayerChange::Motion {
            entity, velocity, ..
        } => push_reliable(
            out,
            conn,
            &SetEntityMotion {
                entity_id: entity.0,
                movement: per_tick(*velocity),
            },
        ),
        PlayerChange::BlockResynced {
            position, block, ..
        } => push_block_update(
            out,
            conn,
            pack_block_pos(position.x, position.y, position.z),
            *block,
        ),
        PlayerChange::BlockActionsAcked { sequence, .. } => push_reliable(
            out,
            conn,
            &BlockChangedAck {
                sequence: *sequence,
            },
        ),
        PlayerChange::BookOpened { hand } => push_reliable(
            out,
            conn,
            &mc_protocol::packets::play::ClientboundOpenBook {
                hand: match hand {
                    mc_domain::Hand::Main => mc_protocol::packets::play::InteractionHand::MainHand,
                    mc_domain::Hand::Off => mc_protocol::packets::play::InteractionHand::OffHand,
                },
            },
        ),
        PlayerChange::SignEditorOpened {
            position,
            front,
            block,
            ..
        } => plan_sign_editor(out, conn, *position, *front, *block),
        PlayerChange::BlockEntityData { .. } => unreachable!("routed before planning"),
        PlayerChange::BlockEvent {
            position,
            block,
            state,
            action,
            parameter,
            ..
        } => plan_block_event(out, conn, *position, *block, *state, *action, *parameter),
        PlayerChange::BellRung { position } => push_reliable(
            out,
            conn,
            &ClientboundSound {
                sound: Identifier::parse("minecraft:block.bell.use")
                    .expect("static bell sound identifier"),
                fixed_range: None,
                source: 4,
                position: [position.x * 8 + 4, position.y * 8 + 4, position.z * 8 + 4],
                volume: 2.0,
                pitch: 1.0,
                seed: 0,
            },
        ),
        PlayerChange::CommandSound {
            sound,
            fixed_range,
            source,
            position,
            volume,
            pitch,
        } => push_reliable(
            out,
            conn,
            &ClientboundSound {
                sound: sound.clone(),
                fixed_range: *fixed_range,
                source: *source,
                position: *position,
                volume: *volume,
                pitch: *pitch,
                seed: 0,
            },
        ),
        PlayerChange::CommandParticle {
            particle_id,
            position,
            delta,
            speed,
            count,
            force,
            alternative,
        } => push_reliable(
            out,
            conn,
            &mc_protocol::packets::play::ClientboundCommandParticle {
                particle_id: *particle_id,
                position: *position,
                delta: *delta,
                speed: *speed,
                count: *count,
                force: *force,
                alternative: *alternative,
            },
        ),
        PlayerChange::MenuOpened {
            window,
            menu_type,
            title,
            ..
        } => push_reliable(
            out,
            conn,
            &ClientboundOpenScreen {
                container_id: i32::from(*window),
                menu_type: *menu_type as i32,
                title_nbt: menu_title_nbt(title).unwrap_or_default(),
            },
        ),
        PlayerChange::MountMenuOpened {
            window,
            columns,
            entity,
        } => push_reliable(
            out,
            conn,
            &mc_protocol::packets::play::ClientboundMountScreenOpen {
                container_id: i32::from(*window),
                columns: i32::from(*columns),
                entity_id: entity.0,
            },
        ),
        PlayerChange::MerchantOffers {
            window,
            offers,
            level,
            xp,
            can_restock,
            ..
        } => plan_merchant_offers(out, conn, *window, offers, *level, *xp, *can_restock),
        PlayerChange::ShowDialog { dialog } => push_reliable(
            out,
            conn,
            &ClientboundShowDialog {
                dialog: dialog.clone(),
            },
        ),
        PlayerChange::ClearDialog => push_reliable(out, conn, &ClientboundClearDialog),
        PlayerChange::MenuClosed { window, .. } => push_reliable(
            out,
            conn,
            &ClientboundContainerClose {
                container_id: i32::from(*window),
            },
        ),
        PlayerChange::MenuContents {
            window,
            state_id,
            slots,
            cursor,
            ..
        } => plan_menu_contents(out, conn, *window, *state_id, slots, cursor),
        PlayerChange::MenuSlot {
            window,
            state_id,
            slot,
            item,
            ..
        } => push_reliable(
            out,
            conn,
            &ClientboundContainerSetSlot {
                container_id: i32::from(*window),
                state_id: *state_id,
                slot: *slot,
                item_stack: stack_or_empty(item),
            },
        ),
        PlayerChange::PlayerInventorySlot { slot, item } => push_reliable(
            out,
            conn,
            &mc_protocol::packets::play::ClientboundSetPlayerInventory {
                slot: i32::from(*slot),
                item_stack: stack_or_empty(item),
            },
        ),
        PlayerChange::Cursor { item, .. } => push_reliable(
            out,
            conn,
            &ClientboundSetCursorItem {
                item_stack: stack_or_empty(item),
            },
        ),
        PlayerChange::HeldSlot { slot } => push_reliable(
            out,
            conn,
            &mc_protocol::packets::play::ClientboundSetHeldSlot {
                slot: i32::from(*slot),
            },
        ),
        PlayerChange::MenuProperty {
            window,
            property,
            value,
            ..
        } => push_reliable(
            out,
            conn,
            &ClientboundContainerSetData {
                container_id: i32::from(*window),
                id: *property,
                value: *value,
            },
        ),
        PlayerChange::Experience {
            progress,
            level,
            total,
            ..
        } => push_reliable(
            out,
            conn,
            &ClientboundSetExperience {
                experience_progress: *progress,
                total_experience: *total,
                experience_level: *level,
            },
        ),
        PlayerChange::Died { message } => push_death(out, conn, viewer.entity_id.0, message),
        PlayerChange::WeatherChanged {
            raining,
            rain_level,
            thunder_level,
            ..
        } => viewer
            .weather_baseline
            .update(conn, *raining, *rain_level, *thunder_level, out),
        PlayerChange::Respawned {
            teleport_id,
            dimension,
            position,
            yaw,
            pitch,
            game_mode,
            ..
        } => {
            let respawn = Respawn {
                teleport_id: *teleport_id,
                dimension: *dimension,
                position: *position,
                rotation: TravelRotation::Absolute([*yaw, *pitch]),
                game_mode: *game_mode,
                portal_cooldown: 0,
                travel: false,
            };
            return plan_respawn(&respawn, viewer, out);
        }
        PlayerChange::DimensionChanged {
            teleport_id,
            dimension,
            position,
            rotation,
            game_mode,
            portal_cooldown,
        } => {
            let respawn = Respawn {
                teleport_id: *teleport_id,
                dimension: *dimension,
                position: *position,
                rotation: *rotation,
                game_mode: *game_mode,
                portal_cooldown: i32::from(*portal_cooldown),
                travel: true,
            };
            return plan_respawn(&respawn, viewer, out);
        }
        PlayerChange::GameModeChanged { game_mode, .. } => plan_game_mode(out, conn, *game_mode),
        PlayerChange::DifficultyChanged { difficulty, .. } => push_reliable(
            out,
            conn,
            &ClientboundChangeDifficulty {
                difficulty: *difficulty,
                locked: false,
            },
        ),
        PlayerChange::Damage {
            source_type_id,
            cause,
            direct,
            source_position,
        } => push_reliable(
            out,
            conn,
            &super::entity_events::damage_packet(
                viewer.entity_id,
                *source_type_id,
                *cause,
                *direct,
                *source_position,
            ),
        ),
        PlayerChange::Health {
            health,
            food,
            saturation,
            ..
        } => push_reliable(
            out,
            conn,
            &ClientboundSetHealth {
                health: *health,
                food: i32::from(*food),
                saturation: *saturation,
            },
        ),
        PlayerChange::Chat { message, .. } => push_chat(out, conn, message),
        // Core-overflow kick: the pump sends this packet, flushes, and closes
        // the connection (see `route_outbox`). Reliable, so it jumps the
        // queue ahead of world traffic.
        PlayerChange::Disconnect { reason, .. } => push_reliable(
            out,
            conn,
            &PlayDisconnect {
                reason_nbt: text_component_nbt(reason).unwrap_or_default(),
            },
        ),
        PlayerChange::Title(change) => match change {
            TitleChange::Title(content) => push_reliable(
                out,
                conn,
                &ClientboundSetTitleText {
                    content: content.clone(),
                },
            ),
            TitleChange::Subtitle(content) => push_reliable(
                out,
                conn,
                &ClientboundSetSubtitleText {
                    content: content.clone(),
                },
            ),
            TitleChange::ActionBar(content) => push_reliable(
                out,
                conn,
                &ClientboundSetActionBarText {
                    content: content.clone(),
                },
            ),
            TitleChange::Times {
                fade_in,
                stay,
                fade_out,
            } => push_reliable(
                out,
                conn,
                &ClientboundSetTitlesAnimation {
                    fade_in: *fade_in,
                    stay: *stay,
                    fade_out: *fade_out,
                },
            ),
            TitleChange::Clear { reset_times } => push_reliable(
                out,
                conn,
                &ClientboundClearTitles {
                    reset_times: *reset_times,
                },
            ),
        },
        PlayerChange::TickingState { rate, frozen } => push_reliable(
            out,
            conn,
            &ClientboundTickingState {
                tick_rate: *rate,
                frozen: *frozen,
            },
        ),
        PlayerChange::TickingStep { steps } => {
            push_reliable(out, conn, &ClientboundTickingStep { tick_steps: *steps })
        }
        PlayerChange::BossBar { id, change } => push_reliable(
            out,
            conn,
            &ClientboundBossEvent {
                uuid: *id,
                operation: match change {
                    BossBarChange::Add {
                        name,
                        progress,
                        color,
                        overlay,
                        flags,
                    } => BossOperation::Add {
                        name: name.clone(),
                        progress: *progress,
                        color: *color,
                        overlay: *overlay,
                        flags: *flags,
                    },
                    BossBarChange::Remove => BossOperation::Remove,
                    BossBarChange::Progress(value) => BossOperation::Progress(*value),
                    BossBarChange::Name(name) => BossOperation::Name(name.clone()),
                    BossBarChange::Style { color, overlay } => BossOperation::Style {
                        color: *color,
                        overlay: *overlay,
                    },
                    BossBarChange::Properties(flags) => BossOperation::Properties(*flags),
                },
            },
        ),
    }
    false
}

/// Adopt the core's entity id and position. As with the socket prelude,
/// inventory, health and experience come from the ordered changes after Joined.
fn plan_joined(
    viewer: &mut ViewerState,
    out: &mut Vec<PlannedPacket>,
    entity: mc_domain::EntityId,
    dimension: mc_core::dimensions::Dimension,
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
) {
    let conn = viewer.connection;
    // The pump created this viewer with an id invented from the connection;
    // the core's entity id is authoritative.
    viewer.entity_id = entity;
    viewer.dimension = dimension;
    // The initial join burst uses the connection's first teleport id.
    push_reliable(out, conn, &position_sync(1, position, yaw, pitch));
}

/// Announce the tab-list diff before admitting the corresponding player bodies.
fn plan_roster(
    viewer: &mut ViewerState,
    out: &mut Vec<PlannedPacket>,
    players: &[mc_core::dimensions::RosterPlayer],
    removed: &[uuid::Uuid],
) {
    let conn = viewer.connection;
    if !removed.is_empty() {
        push_reliable(
            out,
            conn,
            &PlayerInfoRemove {
                profile_ids: removed.to_vec(),
            },
        );
    }
    if !players.is_empty() {
        let before = out.len();
        push_reliable(
            out,
            conn,
            &PlayerInfoUpdate {
                actions: PlayerInfoActions::minimal_add_player(),
                entries: players
                    .iter()
                    .map(|player| PlayerInfoEntry {
                        profile_id: player.uuid,
                        name: player.name.clone(),
                        // Vanilla enumerates `ServerPlayer.getGameProfile()`: the login's
                        // signed `textures` property is what a client decodes its skin,
                        // cape and elytra from, so it must ride the roster entry. Keyed by
                        // the session's connection: a UUID alone is shared by a refused
                        // duplicate login.
                        properties: viewer
                            .profile_properties
                            .as_ref()
                            .and_then(|store| store.get(player.connection))
                            .map_or_else(Vec::new, |properties| properties.to_vec()),
                        listed: true,
                        latency: 0,
                        game_mode: i32::from(player.game_mode),
                        list_order: 0,
                        show_hat: true,
                    })
                    .collect(),
            },
        );
        if out.len() == before {
            return;
        }
    }
    viewer.replace_player_profiles(players);
}

/// One `Scoreboard` change can carry many events that the client must apply in
/// order; they share a single reliable queue slot through `merge_frames`.
fn plan_scoreboard_events(
    viewer: &mut ViewerState,
    out: &mut Vec<PlannedPacket>,
    conn: mc_domain::ConnectionId,
    events: &[mc_core::scoreboard::ScoreboardEvent],
) {
    let start = out.len();
    for event in events {
        crate::faction_teams::forget_for_core_team(event, viewer);
        push_scoreboard_event(out, conn, event.clone());
    }
    merge_frames(out, start);
}

/// A compacted run of chat lines: plan each line, then merge the run into one
/// reliable slot.
fn plan_text_burst(
    lines: &[PlayerChange],
    viewer: &mut ViewerState,
    out: &mut Vec<PlannedPacket>,
) -> bool {
    let start = out.len();
    let mut reset_level = false;
    for line in lines {
        reset_level |= plan_change(line, viewer, out);
    }
    merge_frames(out, start);
    reset_level
}

/// Full menu contents. Window 0 (the player inventory) is always 46 slots on
/// the wire, so a short core inventory is padded rather than rejected.
fn plan_menu_contents(
    out: &mut Vec<PlannedPacket>,
    conn: mc_domain::ConnectionId,
    window: u8,
    state_id: i32,
    slots: &[Option<ItemStack>],
    cursor: &Option<ItemStack>,
) {
    let mut items: Vec<ItemStack> = slots.iter().map(stack_or_empty).collect();
    if window == 0 {
        items.resize(46, ItemStack::EMPTY);
    }
    push_reliable(
        out,
        conn,
        &ClientboundContainerSetContent {
            container_id: i32::from(window),
            state_id,
            items,
            carried_item: stack_or_empty(cursor),
        },
    );
}

fn plan_merchant_offers(
    out: &mut Vec<PlannedPacket>,
    conn: mc_domain::ConnectionId,
    window: u8,
    offers: &[mc_villager::VillagerTradeOffer],
    level: u8,
    xp: i32,
    can_restock: bool,
) {
    let cost = |stack: &ItemStack| MerchantItemCost {
        item_id: stack.item_id,
        count: stack.count,
    };
    push_reliable(
        out,
        conn,
        &ClientboundMerchantOffers {
            container_id: i32::from(window),
            offers: offers
                .iter()
                .map(|offer| MerchantOffer {
                    cost_a: cost(&offer.cost_a),
                    result: offer.result.clone(),
                    cost_b: offer.cost_b.as_ref().map(cost),
                    out_of_stock: offer.uses >= offer.max_uses,
                    uses: offer.uses,
                    max_uses: offer.max_uses,
                    xp: offer.xp,
                    special_price: offer.special_price,
                    price_multiplier: offer.price_multiplier,
                    demand: offer.demand,
                })
                .collect(),
            villager_level: i32::from(level),
            villager_xp: xp,
            show_progress: true,
            can_restock,
        },
    );
}

/// A registry reload replaces the catalog: record it so the following book
/// entries and station menus do not resend it.
fn plan_recipes_reloaded(
    viewer: &mut ViewerState,
    out: &mut Vec<PlannedPacket>,
    conn: ConnectionId,
    reload: &mc_core::boundary::RegistryReload,
) {
    if let Some(packets) = crate::recipes::packets_for(&reload.registry) {
        viewer.advancements = std::sync::Arc::clone(&packets.advancements);
        push_reliable(out, conn, &packets.catalog.update);
        viewer.recipe_catalog = Some(std::sync::Arc::clone(&packets.catalog));
    }
}

/// Newly unlocked recipes. The catalog goes first when the viewer does not hold
/// it yet (a join racing a reload, or several lagged reloads); a replace event
/// drops the unlock toast, which joining never replays.
fn plan_recipes_unlocked(
    viewer: &mut ViewerState,
    out: &mut Vec<PlannedPacket>,
    conn: ConnectionId,
    registry: &mc_core::boundary::RecipeSource,
    recipes: &[String],
    replace: bool,
) {
    let catalog = crate::recipes::catalog(&registry.0);
    if viewer
        .recipe_catalog
        .as_ref()
        .is_none_or(|previous| !std::sync::Arc::ptr_eq(previous, &catalog))
    {
        // Catalog precedes book displays and refreshed station menus.
        push_reliable(out, conn, &catalog.update);
        viewer.recipe_catalog = Some(std::sync::Arc::clone(&catalog));
    }
    let entries = recipes
        .iter()
        .filter_map(|id| {
            let mut entry = catalog.entries.get(id)?.clone();
            if replace {
                entry.flags = 0;
            }
            Some(entry)
        })
        .collect();
    push_reliable(out, conn, &ClientboundRecipeBookAdd { entries, replace });
}

/// Install an already packed block position reliably, the precondition for
/// packets that make the client look the block up (sign editor, block event).
fn push_block_update(
    out: &mut Vec<PlannedPacket>,
    conn: ConnectionId,
    position: i64,
    state_id: u32,
) {
    push_reliable(
        out,
        conn,
        &BlockUpdate {
            position,
            state_id: state_id as i32,
        },
    );
}

/// Open the sign editor. The predicted sign may have been rolled back by an
/// ack, so its block is installed before vanilla looks up the block entity.
fn plan_sign_editor(
    out: &mut Vec<PlannedPacket>,
    conn: ConnectionId,
    block_pos: mc_core::boundary::BlockPos,
    front: bool,
    block: u32,
) {
    let position = pack_block_pos(block_pos.x, block_pos.y, block_pos.z);
    push_block_update(out, conn, position, block);
    push_reliable(
        out,
        conn,
        &ClientboundOpenSignEditor {
            position,
            is_front_text: front,
        },
    );
}

/// Transient block actions (note, bell, ...): install the action's state first.
/// Container lids are retained animation targets on the chunk FIFO instead.
fn plan_block_event(
    out: &mut Vec<PlannedPacket>,
    conn: ConnectionId,
    block_pos: mc_core::boundary::BlockPos,
    block: u32,
    state: u32,
    action: u8,
    parameter: u8,
) {
    let position = pack_block_pos(block_pos.x, block_pos.y, block_pos.z);
    push_block_update(out, conn, position, state);
    push_reliable(
        out,
        conn,
        &ClientboundBlockEvent {
            position,
            action,
            parameter,
            block_type: block as i32,
        },
    );
}

/// The death screen's combat-kill message, when the component encodes.
fn push_death(
    out: &mut Vec<PlannedPacket>,
    conn: ConnectionId,
    player_id: i32,
    message: &mc_nbt::Tag,
) {
    let mut message_nbt = Vec::new();
    if mc_nbt::write_network(&mut message_nbt, message).is_ok() {
        push_reliable(
            out,
            conn,
            &ClientboundPlayerCombatKill {
                player_id,
                message_nbt,
            },
        );
    }
}

/// A styled chat line. A component is any NBT root: a bare string
/// (`tellraw @s "text"`) and a list are valid vanilla components, so the
/// compound-only `write_network` would drop them.
fn push_styled_chat(out: &mut Vec<PlannedPacket>, conn: ConnectionId, content: &mc_nbt::Tag) {
    let mut content_nbt = Vec::new();
    if mc_nbt::write_network_value(&mut content_nbt, content).is_ok() {
        push_reliable(
            out,
            conn,
            &ClientboundSystemChat {
                content_nbt,
                overlay: false,
            },
        );
    }
}

/// The game-mode event and the abilities that go with it.
fn plan_game_mode(out: &mut Vec<PlannedPacket>, conn: ConnectionId, game_mode: u8) {
    push_reliable(
        out,
        conn,
        &GameEvent {
            event: GameEvent::EVENT_CHANGE_GAME_MODE,
            value: f32::from(game_mode),
        },
    );
    push_reliable(out, conn, &abilities_for_mode(game_mode));
}

/// A death respawn (`travel == false`) or a portal/command dimension change.
struct Respawn {
    teleport_id: i32,
    dimension: mc_core::dimensions::Dimension,
    position: [f64; 3],
    rotation: TravelRotation,
    game_mode: u8,
    portal_cooldown: i32,
    travel: bool,
}

fn plan_respawn(respawn: &Respawn, viewer: &mut ViewerState, out: &mut Vec<PlannedPacket>) -> bool {
    let conn = viewer.connection;
    // A death in another dimension can arrive as Respawned alone. Make
    // one decision for both the retained view and the writer generation.
    let reset_level = respawn.travel || viewer.dimension != respawn.dimension;
    if reset_level {
        // The client builds a new level: drop the whole cached view.
        viewer.dimension = respawn.dimension;
        viewer.loaded_chunks.clear();
        viewer.chunk_sync = None;
        viewer.chunk_repairs.clear();
        viewer.container_lids = Default::default();
        viewer.untrack_all();
        // The new level holds none of the old view: a later publish must not
        // treat the pre-travel base as delivered (entity_interest seeds a
        // retained view that the travel cleared).
        viewer.entity_interest.forget();
        viewer.seats.clear();
        viewer.wagon_displays.clear();
        viewer.entity_tick = None;
        viewer.pending_blocks.clear();
        viewer.pending_block_entities.clear();
        viewer.block_entity_updates.clear();
        viewer.light_baseline = Default::default();
        viewer.weather_baseline = Default::default();
        viewer.boss_baseline.clear(conn, out);
        viewer.border_baseline = None;
        viewer.center_sent = None;
        viewer.forget_all = false;
        crate::settlement_labels::forget_labels(viewer, out);
    } else {
        // Same-dimension death respawn: the client keeps its level, so the
        // next plan forgets everything held (see `ViewerState::forget_all`).
        viewer.forget_all = true;
        viewer.weather_baseline.reset();
    }
    viewer.clock_baseline = None;
    viewer.position = respawn.position;
    // Travel preserves player data; death never does, even when the
    // selected respawn point is in another dimension.
    push_reliable(
        out,
        conn,
        &ClientboundRespawn {
            dimension_type_id: viewer.dimension_type_ids[viewer.dimension as usize],
            dimension_name: Identifier::parse(viewer.dimension.name()).expect("static dimension"),
            hashed_seed: 0,
            game_mode: respawn.game_mode,
            previous_game_mode: -1,
            is_debug: false,
            is_flat: false,
            death_location: None,
            portal_cooldown: respawn.portal_cooldown,
            sea_level: respawn.dimension.sea_level(),
            data_to_keep: if respawn.travel { 3 } else { 0 },
        },
    );
    let [yaw, pitch] = respawn.rotation.angles();
    let mut sync = position_sync(respawn.teleport_id, respawn.position, yaw, pitch);
    if matches!(respawn.rotation, TravelRotation::EndPortal { .. }) {
        // Java 26.3 EndPortalBlock: X_ROT | DELTA_X/Y/Z | ROTATE_DELTA.
        // Respawn retained the local velocity. Do not add a server copy.
        sync.pitch = 0.0;
        sync.relative_flags = 0x1f0;
    }
    push_reliable(out, conn, &sync);
    push_reliable(out, conn, &abilities_for_mode(respawn.game_mode));
    // The 26.1.2 client's Respawn opens LevelLoadingScreen waiting for the
    // server; only this event (vanilla `sendLevelInfo`) moves it on, with no
    // timeout.
    push_reliable(
        out,
        conn,
        &GameEvent {
            event: GameEvent::EVENT_START_WAITING_FOR_CHUNKS,
            value: 0.0,
        },
    );
    reset_level
}

fn position_sync(
    teleport_id: i32,
    position: [f64; 3],
    yaw: f32,
    pitch: f32,
) -> SynchronizePlayerPosition {
    SynchronizePlayerPosition {
        teleport_id,
        x: position[0],
        y: position[1],
        z: position[2],
        dx: 0.0,
        dy: 0.0,
        dz: 0.0,
        yaw,
        pitch,
        relative_flags: 0,
    }
}

fn stack_or_empty(stack: &Option<ItemStack>) -> ItemStack {
    stack.clone().unwrap_or(ItemStack::EMPTY)
}

/// Client-tracked attributes by `minecraft:attribute` registry order in 26.3.
pub(super) fn attribute_snapshot(attribute: &PlayerAttribute) -> Option<EntityAttributeSnapshot> {
    let id = match attribute.kind {
        "armor" => 1,
        "armor_toughness" => 2,
        "attack_damage" => 3,
        "attack_speed" => 5,
        "block_interaction_range" => 8,
        "entity_interaction_range" => 13,
        "jump_strength" => 19,
        "knockback_resistance" => 20,
        "max_health" => 23,
        "mining_efficiency" => 24,
        "movement_efficiency" => 25,
        "movement_speed" => 26,
        "oxygen_bonus" => 28,
        "scale" => 30,
        "sneaking_speed" => 31,
        "step_height" => 33,
        "submerged_mining_speed" => 34,
        "water_movement_efficiency" => 37,
        _ => return None,
    };
    Some(EntityAttributeSnapshot {
        attribute_id: AttributeId::new(id).expect("vanilla attribute id"),
        base: attribute.base,
        modifiers: attribute
            .modifiers
            .iter()
            .filter_map(|modifier| {
                let operation = match modifier.operation.trim_start_matches("minecraft:") {
                    "add_value" => AttributeModifierOperation::AddValue,
                    "add_multiplied_base" => AttributeModifierOperation::AddMultipliedBase,
                    "add_multiplied_total" => AttributeModifierOperation::AddMultipliedTotal,
                    _ => return None,
                };
                Some(EntityAttributeModifier {
                    id: mc_data::Identifier::parse(&modifier.id).ok()?,
                    amount: modifier.amount,
                    operation,
                })
            })
            .collect(),
    })
}

fn abilities_for_mode(game_mode: u8) -> ClientboundPlayerAbilities {
    let (invulnerable, flying, can_fly, instabuild) = match game_mode {
        1 => (true, false, true, true),
        3 => (true, true, true, false),
        _ => (false, false, false, false),
    };
    ClientboundPlayerAbilities {
        invulnerable,
        flying,
        can_fly,
        instabuild,
        flying_speed: 0.05,
        walking_speed: 0.1,
    }
}

fn menu_title_nbt(title: &str) -> Result<Vec<u8>, mc_nbt::NbtError> {
    let mut out = Vec::new();
    mc_nbt::write_network_value(&mut out, &mc_core::scoreboard::component(title))?;
    Ok(out)
}

fn text_component_nbt(text: &str) -> Result<Vec<u8>, mc_nbt::NbtError> {
    let mut out = Vec::new();
    mc_nbt::write_network(
        &mut out,
        &mc_nbt::Tag::Compound(vec![(
            "text".to_owned(),
            mc_nbt::Tag::String(text.to_owned()),
        )]),
    )?;
    Ok(out)
}

fn push_chat(out: &mut Vec<PlannedPacket>, connection: mc_domain::ConnectionId, message: &str) {
    let content_nbt =
        text_component_nbt(message).unwrap_or_else(|_| text_component_nbt("").unwrap_or_default());
    push_reliable(
        out,
        connection,
        &ClientboundSystemChat {
            content_nbt,
            overlay: false,
        },
    );
}

/// Translate a tick-owned scoreboard event for its addressed viewer.
fn push_scoreboard_event(
    out: &mut Vec<PlannedPacket>,
    connection: mc_domain::ConnectionId,
    event: mc_core::scoreboard::ScoreboardEvent,
) {
    use mc_core::scoreboard::{ScoreboardEvent, component};
    use mc_protocol::packets::play::{
        ClientboundResetScore, ClientboundSetDisplayObjective, ClientboundSetObjective,
        ClientboundSetPlayerTeam, ClientboundSetScore, TeamParameters,
    };
    match event {
        ScoreboardEvent::Team {
            name,
            method,
            team,
            members,
        } => {
            let parameters = team.map(|team| TeamParameters {
                display_name: component(&team.display_name),
                options: u8::from(team.friendly_fire)
                    | (u8::from(team.see_friendly_invisibles) << 1),
                nametag_visibility: team.nametag_visibility,
                collision_rule: team.collision_rule,
                color: team.color,
                prefix: component(&team.prefix),
                suffix: component(&team.suffix),
            });
            push_reliable(
                out,
                connection,
                &ClientboundSetPlayerTeam {
                    name,
                    method,
                    parameters,
                    players: members,
                },
            );
        }
        ScoreboardEvent::Objective {
            name,
            method,
            objective,
        } => {
            let render_type = i32::from(objective.as_ref().is_some_and(|o| o.criteria == "health"));
            let display_name = objective.map(|o| component(&o.display_name));
            push_reliable(
                out,
                connection,
                &ClientboundSetObjective {
                    name,
                    method,
                    display_name,
                    render_type,
                },
            );
        }
        ScoreboardEvent::Score {
            owner,
            objective,
            score,
        } => {
            push_reliable(
                out,
                connection,
                &ClientboundSetScore {
                    owner,
                    objective,
                    score,
                },
            );
        }
        ScoreboardEvent::Reset { owner, objective } => {
            push_reliable(out, connection, &ClientboundResetScore { owner, objective });
        }
        ScoreboardEvent::Display { slot, objective } => {
            push_reliable(
                out,
                connection,
                &ClientboundSetDisplayObjective { slot, objective },
            );
        }
    }
}
