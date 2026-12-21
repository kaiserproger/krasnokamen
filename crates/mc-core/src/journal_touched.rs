//! Entity journaling over the touched set: O(touched) per batch, not O(entities).
//!
//! Owner custody is `EntityStore::{row_mut, body_mut, parts_mut}` (and
//! spawn/transfer-in): retained mutable access lists the entity for the next
//! batch. The journal compares and emits only listed rows against
//! their last journaled image; equality stays the final arbiter, so a
//! conservative mark costs one comparison, never correctness. No hashing and
//! no per-field setters.
//!
//! Invariants this relies on:
//! - Every live row is in `journaled_villagers`/`journaled_entity_state` (as
//!   far as it needs one) or in the touched set: rows enter the store through
//!   spawn/transfer-in, which list them.
//! - Deterministic clock projections ([`advance_clocks`]) are lazy: an image
//!   is projected from its own anchor tick to the batch tick only when its row
//!   is compared. An untouched villager row equals that projection because its
//!   clock owner advances the live row exactly as the projection does (brain,
//!   or the non-marking clock projection of skipped brains). Generic live
//!   lifecycle clocks also advance without marks; resets/growth mark the row.
//!   Dead clock-sensitive rows still need rechecks because their clocks stop.
//! - Chunk clock admission is not a row mutation. Each affected chunk rebases
//!   its entity anchors before its boundary image is drained; unrelated chunk
//!   residency and activity cannot force a population-wide comparison.
//! - Compact records ([`compact_entry`]) are deltas of the last full image of
//!   the same WAL tail and exist only while its base does: a body's first
//!   record after recovery or a checkpoint capture is always a full image, and
//!   removals drop the base with the id.

use std::sync::Arc;

use crate::boundary::{EntityEvent, TickOutput};
use crate::entities::{EntityKind, EntitySlot};
use crate::journal::{JournalEntry, entity_id_int};
use crate::tick::TickState;
use mc_domain::EntityId;

/// Ordinary item time projects from active ticks. A catch-up step changes
/// the clocks independently of the pose, but still has a stack to reuse.
#[derive(Debug, Default)]
enum MotionBaseline {
    #[default]
    New,
    Recorded(MotionPose),
    ItemClocksChanged,
}

/// Persisted pose at the last image; batch time is not a change key.
#[derive(Debug, PartialEq)]
struct MotionPose {
    position: [f64; 3],
    velocity: [f64; 3],
    rotation: [f32; 2],
    ground: bool,
}

impl MotionPose {
    fn read(entities: &crate::entities::EntityStore, slot: EntitySlot) -> Self {
        let [yaw, pitch, _] = entities.rot(slot);
        Self {
            position: entities.pos(slot),
            velocity: entities.vel(slot),
            rotation: [yaw, pitch],
            ground: entities.ground(slot),
        }
    }

    fn entity_entry(&self, id: EntityId) -> JournalEntry {
        JournalEntry::EntityMotion {
            id: id.0,
            pos: self.position,
            vel: self.velocity,
            yaw: self.rotation[0],
            pitch: self.rotation[1],
            ground: self.ground,
        }
    }

    fn item_entry(&self, id: EntityId, tick: u64, age: u32, pickup_delay: u32) -> JournalEntry {
        JournalEntry::ItemMotion {
            id: entity_id_int(id),
            pos: self.position,
            vel: self.velocity,
            yaw: self.rotation[0],
            pitch: self.rotation[1],
            ground: self.ground,
            age,
            pickup_delay,
            tick,
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum MotionSpan {
    Existing,
    Travel,
}

// Each scan visits one HashMap entry per wire id and emits at most one pose.
// The spans are independent: the same id can legitimately occur in both.
fn order_motion_span(rows: &mut [JournalEntry], span: MotionSpan) {
    let key = |row: &JournalEntry| match row {
        JournalEntry::ItemMotion { id, .. } if matches!(span, MotionSpan::Existing) => {
            Some((*id, 0u8))
        }
        JournalEntry::EntityMotion { id, .. } => Some((*id, 1)),
        _ => None,
    };
    let invalid = rows.iter().position(|row| key(row).is_none());
    debug_assert!(
        invalid.is_none(),
        "unexpected record in {span:?} motion span at {invalid:?}"
    );
    if let Some(index) = invalid {
        tracing::error!(
            ?span,
            index,
            "unexpected WAL record; preserving motion span emission order"
        );
        return;
    }
    rows.sort_unstable_by_key(key);
    let duplicate = rows.windows(2).find_map(|pair| {
        let (id, _) = key(&pair[0])?;
        (key(&pair[1])?.0 == id).then_some(id)
    });
    debug_assert!(
        duplicate.is_none(),
        "duplicate wire id in {span:?} motion span: {duplicate:?}"
    );
    if let Some(id) = duplicate {
        tracing::error!(
            ?span,
            id,
            "duplicate WAL motion id; retaining all poses in id and variant order"
        );
    }
}

/// Last full `Entity` image fields of one body: the base its compact
/// `EntityAppearance`/`ProjectileFlight` records are a delta of. The appearance
/// is an `Arc` clone of the row's own allocation, so a baseline costs no pixel
/// copy; the projectile copy exists only for projectile bodies.
#[derive(Debug)]
struct FieldBaseline {
    appearance: Arc<crate::boundary::EntityAppearance>,
    uuid: uuid::Uuid,
    type_id: u32,
    /// The image carried a villager post-image (a converted or cured body
    /// changes that presence, which only a full image can express).
    villager: bool,
    /// The image carried this pickup delay; `EntityAppearance` does not carry it.
    pickup_delay: u32,
    /// Tick and retained payload of the last full image or flight in this
    /// tail. Keep the clock anchor off the hot path for non-projectile rows.
    projectile: Option<Box<(u64, crate::projectiles::ProjectileState)>>,
}

fn flight_baseline(
    tick: u64,
    projectile: Option<&crate::projectiles::ProjectileState>,
) -> Option<Box<(u64, crate::projectiles::ProjectileState)>> {
    let mut payload = projectile?.clone();
    // Runtime-only, never serialized: replay cannot hold it.
    payload.attached_to = None;
    Some(Box::new((tick, payload)))
}

/// Whether a body can take a compact record instead of the whole image at all:
/// a live non-player body whose pose is either not journaled (ordinary mobs) or
/// journaled by `EntityMotion` (battle bodies). Items, falling bodies, TNT,
/// vehicles, dragons and endermen have their pose in the image only, and a corpse
/// image is a removal on replay.
fn compactable(state: &TickState, slot: EntitySlot) -> bool {
    let body = *state.entities.body(slot);
    let row = state.entities.row(slot);
    body.alive
        && !matches!(body.kind, EntityKind::Player { .. })
        && row.item.is_none()
        && row.falling.is_none()
        && row.tnt.is_none()
        && row.entity_life.vehicle.is_none()
        && !crate::end_fight::is_dragon(state, slot)
        && !crate::enderman::is_enderman(&body)
}

/// The image's own type id projection.
fn body_type_id(body: &crate::entities::Body) -> Option<u32> {
    match body.kind {
        EntityKind::Mob { type_id }
        | EntityKind::Item { type_id }
        | EntityKind::ExperienceOrb { type_id } => Some(type_id),
        EntityKind::Player { .. } => None,
    }
}

/// Whether `live` matches `base` in every projectile field a compact record can
/// leave out. `age` always rides the record; `landing` also skips the landing
/// transition. Destructured without `..` on both sides, so a new
/// `ProjectileState` field stops compiling here instead of silently diverging.
fn projectile_rest_matches(
    base: &crate::projectiles::ProjectileState,
    live: &crate::projectiles::ProjectileState,
    landing: bool,
) -> bool {
    use crate::projectiles::ProjectileState;
    let ProjectileState {
        owner,
        kind,
        age: _,
        stuck,
        grounded_at_age,
        ground_lifetime,
        pickup,
        stack,
        damage,
        punch,
        flame,
        piercing,
        hit,
        data,
        critical,
        mob_damage,
        returning,
        shot_at_angle,
        fired_from_weapon,
        crossbow_kills,
        // Runtime-only and never serialized: the stored base keeps it cleared.
        attached_to: _,
        acceleration_power,
    } = base;
    let ProjectileState {
        owner: live_owner,
        kind: live_kind,
        age: _,
        stuck: live_stuck,
        grounded_at_age: live_grounded_at_age,
        ground_lifetime: live_ground_lifetime,
        pickup: live_pickup,
        stack: live_stack,
        damage: live_damage,
        punch: live_punch,
        flame: live_flame,
        piercing: live_piercing,
        hit: live_hit,
        data: live_data,
        critical: live_critical,
        mob_damage: live_mob_damage,
        returning: live_returning,
        shot_at_angle: live_shot_at_angle,
        fired_from_weapon: live_fired_from_weapon,
        crossbow_kills: live_crossbow_kills,
        attached_to: _,
        acceleration_power: live_acceleration_power,
    } = live;
    owner == live_owner
        && kind == live_kind
        && ground_lifetime == live_ground_lifetime
        && pickup == live_pickup
        && stack == live_stack
        && damage == live_damage
        && punch == live_punch
        && flame == live_flame
        && piercing == live_piercing
        && hit == live_hit
        && data == live_data
        && critical == live_critical
        && mob_damage == live_mob_damage
        && returning == live_returning
        && shot_at_angle == live_shot_at_angle
        && fired_from_weapon == live_fired_from_weapon
        && crossbow_kills == live_crossbow_kills
        && acceleration_power == live_acceleration_power
        && (!landing || (stuck == live_stuck && grounded_at_age == live_grounded_at_age))
}

/// Journal-side baselines and caches.
#[derive(Debug, Default)]
pub(crate) struct JournalScan {
    pub(crate) atmosphere: crate::fluids::hydro::Atmosphere,
    /// Motion-capable bodies and their last emitted pose. Retained state uses
    /// the ordinary projected-image comparison below, even for a touched body.
    motion: std::collections::HashMap<EntityId, MotionBaseline>,
    /// Cart custody and paid founding journeys keep one last pose on release,
    /// then return to checkpoint-only motion.
    travel: std::collections::HashMap<EntityId, (Option<MotionPose>, bool)>,
    /// Bodies whose last emitted record was a full `Entity` image in this WAL
    /// tail, with the fields a compact record diffs against.
    fields: std::collections::HashMap<EntityId, FieldBaseline>,
    /// Dead ids whose stopped live clocks differ from the replay projection
    /// and must be compared again next batch even if untouched.
    clock_recheck: Vec<EntityId>,
    /// The first batch seeds all baselines; later boundaries use chunk indexes.
    initialized: bool,
    /// Test-only: keep the full-image path so one test can journal the same
    /// scenario both ways and compare the replayed state.
    #[cfg(test)]
    force_full: bool,
    /// Stage wall times of the latest batch build (phase-log attribution).
    pub(crate) times: BuildTimes,
}

impl JournalScan {
    pub(crate) fn item_clocks_changed(&mut self, id: EntityId) {
        if let Some(baseline @ MotionBaseline::Recorded(_)) = self.motion.get_mut(&id) {
            *baseline = MotionBaseline::ItemClocksChanged;
        }
    }

    pub(crate) fn track_carriage_animal(&mut self, id: EntityId) {
        self.travel.entry(id).or_default().1 = true;
    }

    pub(crate) fn release_carriage_animal(&mut self, id: EntityId) {
        // Also covers an unload on the very first input after a restart.
        self.travel.entry(id).or_default().1 = false;
    }
}

/// Wall time of one `journal_entries_for_tick` call, in order; the five
/// stages partition it.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BuildTimes {
    /// Owner domains, blocks, block entities and players before entities.
    pub(crate) before_entities: std::time::Duration,
    /// Touched-set intake: removals, chunk-clock rows, villagers, motion set.
    pub(crate) touched: std::time::Duration,
    /// Motion-pose diffs, vitals and full `Entity` images.
    pub(crate) images: std::time::Duration,
    /// Touched rows compared with their baselines (`EntityState` images).
    pub(crate) compare: std::time::Duration,
    /// Entity removals, tickets, debt and every child dimension's batch.
    pub(crate) after_entities: std::time::Duration,
}

/// Touched rows of the latest batch (bench receipts).
#[cfg(test)]
pub(crate) static LAST_TOUCHED: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub(crate) fn entity_images(
    state: &mut TickState,
    output: &TickOutput,
    entries: &mut Vec<JournalEntry>,
) {
    let start = std::time::Instant::now();
    let mut touched = state.entities.take_touched();
    #[cfg(test)]
    LAST_TOUCHED.store(touched.len(), std::sync::atomic::Ordering::Relaxed);
    for id in state.entities.take_removed() {
        // A same-id row that is live again keeps its (re)seeded baseline.
        if state.entities.slot_of_any(id).is_some() {
            continue;
        }
        state.journaled_villagers.remove(&id);
        state.journaled_entity_state.remove(&id);
        state.journal_scan.motion.remove(&id);
        state.journal_scan.travel.remove(&id);
        state.journal_scan.fields.remove(&id);
    }
    if state.journaled_entity_state.is_empty() {
        state.journaled_entity_state.reserve(state.entities.len());
    }

    // Entity post-images: only entities that changed this tick. A spawn or a
    // non-flight crossing carries the whole image; an appearance mark on a body
    // whose image is already in this tail carries a compact delta (below);
    // hurt-only updates carry health. Replay stays idempotent (absolute
    // post-images); unchanged entities are covered by the checkpoint and
    // earlier batches. Full snapshots every tick do not scale (50k entities ~=
    // tens of MB per batch and stall the tick thread).
    let mut full: Vec<EntityId> = output.changes.entities_spawned.clone();
    if !std::mem::replace(&mut state.journal_scan.initialized, true) {
        touched.clear();
        touched.extend(state.entities.slots().filter_map(|slot| {
            let body = state.entities.body(slot);
            (!matches!(body.kind, EntityKind::Player { .. })).then_some(body.id)
        }));
    }
    // A full image used to carry the live state image and villager image of
    // every appearance-marked body. Keep those exact comparisons for those ids so
    // the compact record may rely on them (committee F3).
    let mut marked: Vec<EntityId> = output.changes.entities_appearance_changed.clone();
    marked.sort_unstable();
    marked.dedup();
    let owner_count = touched.len();
    let mut needs_sort = false;
    if !marked.is_empty() {
        touched.extend(marked.iter().copied());
        needs_sort = true;
    }
    for chunk in state.world.simulation_clock_changes() {
        touched.extend(
            state
                .entities
                .villager_chunks()
                .get(&chunk)
                .into_iter()
                .flatten()
                .copied(),
        );
        touched.extend(
            state
                .entities
                .brain_sensor_chunks()
                .get(&chunk)
                .into_iter()
                .flatten()
                .copied(),
        );
    }
    needs_sort |= touched.len() != owner_count;
    if needs_sort {
        #[cfg(test)]
        let sort_start = crate::horde_bench::merge_cost_tests::start();
        touched.sort_unstable();
        touched.dedup();
        #[cfg(test)]
        crate::horde_bench::merge_cost_tests::record(sort_start, |probe, ns| {
            probe.journal_sort_ns += ns;
        });
    }
    for id in &touched {
        let Some(slot) = state.entities.slot_of_any(*id) else {
            continue;
        };
        let row = state.entities.row(slot);
        if row.villager.is_none() {
            state.journaled_villagers.remove(id);
        } else {
            villager_image(state, slot, output.tick, &mut full);
        }
        // Dropped items, falling bodies, TNT and vehicles couple retained
        // custody/fuses to motion. Every update travels with its authoritative
        // position and velocity, even when item clocks are infinite.
        let row = state.entities.row(slot);
        // A crossing marks the row touched (`EntityStore::set_pos`). Only a
        // marked projectile can carry both the new pose and clock anchor in a
        // compact record; compact_entry still has to prove its tail base.
        let chunk = chunk_position(state, slot);
        let crossed = state
            .journaled_entity_state
            .get(id)
            .is_some_and(|(_, old_chunk, _)| *old_chunk != chunk);
        if crossed && (row.projectile.is_none() || marked.binary_search(id).is_err()) {
            full.push(*id);
        }
        // The native death image already tombstones this identity. Its short
        // presentation corpse can still move, but has no retained native pose.
        let tracks_motion = row.item.is_some()
            || row.falling.is_some()
            || row.tnt.is_some()
            || row.entity_life.vehicle.is_some()
            || crate::end_fight::is_dragon(state, slot)
            || (crate::battle::battle_row(state.entities.body(slot).faction)
                && state.entities.body(slot).alive);
        if tracks_motion {
            state.journal_scan.motion.entry(*id).or_default();
        } else {
            state.journal_scan.motion.remove(id);
        }
    }
    let images_start = std::time::Instant::now();
    let motion_start = entries.len();
    for (&id, previous) in &mut state.journal_scan.motion {
        let Some(slot) = state.entities.slot_of_any(id) else {
            continue;
        };
        let pose = MotionPose::read(&state.entities, slot);
        if matches!(previous, MotionBaseline::Recorded(last) if *last == pose) {
            continue;
        }
        let row = state.entities.row(slot);
        if matches!(previous, MotionBaseline::New) {
            // A new item needs its stack/identity before its compact pose.
            full.push(id);
        } else if row.item.is_some() {
            entries.push(pose.item_entry(
                id,
                output.tick,
                row.age,
                state.entities.body(slot).pickup_delay,
            ));
            *previous = MotionBaseline::Recorded(pose);
        } else if crate::battle::battle_row(state.entities.body(slot).faction) {
            entries.push(pose.entity_entry(id));
            *previous = MotionBaseline::Recorded(pose);
        } else {
            full.push(id);
        }
    }
    order_motion_span(&mut entries[motion_start..], MotionSpan::Existing);
    for uuid in crate::settlements::charter::travellers(&state.settlements) {
        if let Some(slot) = state.entities.slot_of_uuid(uuid) {
            let id = state.entities.body(slot).id;
            state.journal_scan.travel.entry(id).or_default().1 = true;
        }
    }
    // A new participant may not have an identity in this tail yet.
    for (&id, (previous, _)) in &state.journal_scan.travel {
        if previous.is_none() {
            full.push(id);
        }
    }
    #[cfg(test)]
    let sort_start = crate::horde_bench::merge_cost_tests::start();
    full.sort_unstable();
    full.dedup();
    // Appearance-only marks on a body whose full image is already in this WAL
    // tail carry the parts that changed instead of the whole entity image
    // (`FieldBaseline`). Everything else keeps the full image: spawns, deaths,
    // non-flight crossings, items, villager images, first appearance in the tail.
    // Only the original sorted prefix can contain the next unique mark.
    // A fallback appended below may precede an id already in that prefix.
    let prefix_len = full.len();
    let mut compact = marked;
    compact.retain(|&id| {
        if full[..prefix_len].binary_search(&id).is_ok() {
            return false;
        }
        let Some(entry) = compact_entry(state, id, output.tick) else {
            full.push(id);
            return false;
        };
        entries.push(entry);
        true
    });
    // The two runs are sorted and disjoint; only their boundary can be out of order.
    if prefix_len > 0 && full.len() > prefix_len && full[prefix_len - 1] > full[prefix_len] {
        full.sort_unstable();
    }
    #[cfg(test)]
    crate::horde_bench::merge_cost_tests::record(sort_start, |probe, ns| {
        probe.journal_sort_ns += ns;
    });
    let mut hurt: Vec<EntityId> = output
        .changes
        .entity_events
        .iter()
        .filter_map(|event| match *event {
            EntityEvent::Hurt { entity }
            | EntityEvent::Damage { entity, .. }
            | EntityEvent::Death { entity } => Some(entity),
            _ => None,
        })
        .filter(|entity| {
            full.binary_search(entity).is_err() && compact.binary_search(entity).is_err()
        })
        .collect();
    #[cfg(test)]
    let sort_start = crate::horde_bench::merge_cost_tests::start();
    hurt.sort_unstable();
    hurt.dedup();
    #[cfg(test)]
    crate::horde_bench::merge_cost_tests::record(sort_start, |probe, ns| {
        probe.journal_sort_ns += ns;
    });
    for id in &hurt {
        let Some(slot) = state.entities.slot_of_any(*id) else {
            continue;
        };
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        if matches!(body.kind, EntityKind::Player { .. }) {
            continue;
        }
        entries.push(JournalEntry::EntityVitals {
            id: entity_id_int(body.id),
            health: row.health,
            alive: body.alive,
            tick: output.tick,
        });
    }
    for id in &full {
        let Some(slot) = state.entities.slot_of_any(*id) else {
            continue;
        };
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        let type_id = match body.kind {
            EntityKind::Mob { type_id }
            | EntityKind::Item { type_id }
            | EntityKind::ExperienceOrb { type_id } => type_id,
            EntityKind::Player { .. } => continue,
        };
        let chunk = chunk_position(state, slot);
        let image = Arc::new(crate::journal::EntityStateImage::from_row(body, row));
        state
            .journaled_entity_state
            .insert(body.id, (output.tick, chunk, Arc::clone(&image)));
        entries.push(JournalEntry::Entity {
            id: entity_id_int(body.id),
            uuid: row.uuid.to_string(),
            type_id,
            pos: state.entities.pos(slot),
            vel: state.entities.vel(slot),
            yaw: state.entities.rot(slot)[0],
            pitch: state.entities.rot(slot)[1],
            health: row.health,
            alive: body.alive,
            age: row.age,
            breed_cooldown: row.breed_cooldown,
            pickup_delay: body.pickup_delay,
            item: row
                .item
                .as_deref()
                .map(crate::entities::StackRow::full_stack),
            appearance: crate::journal::EntityAppearanceImage::from(&*row.appearance),
            active_effects: row.active_effects.clone(),
            villager: row
                .villager
                .as_deref()
                .map(|villager| Box::new(crate::villager::persistence::journal_image(villager))),
            state: image,
            projectile: row.projectile.clone(),
            tick: output.tick,
        });
        if compactable(state, slot) {
            state.journal_scan.fields.insert(
                body.id,
                FieldBaseline {
                    appearance: Arc::clone(&row.appearance),
                    uuid: row.uuid,
                    type_id,
                    villager: row.villager.is_some(),
                    pickup_delay: body.pickup_delay,
                    projectile: flight_baseline(output.tick, row.projectile.as_deref()),
                },
            );
        } else {
            // Bodies the compact path cannot serve carry no base (documents the
            // invariant instead of relying on the guards alone).
            state.journal_scan.fields.remove(&body.id);
        }
        if let Some(previous) = state.journal_scan.motion.get_mut(id) {
            let pose = MotionPose::read(&state.entities, slot);
            if row.item.is_some() && matches!(previous, MotionBaseline::New) {
                entries.push(pose.item_entry(*id, output.tick, row.age, body.pickup_delay));
            }
            *previous = MotionBaseline::Recorded(pose);
        }
    }
    // Catch-up is a discrete position write even when it stays in a chunk;
    // ordinary walking still follows the checkpoint-only motion rule.
    for id in state.companion_travel.snapped.drain(..) {
        if let Some(slot) = state.entities.slot_of_any(id)
            && state.entities.body(slot).alive
        {
            entries.push(MotionPose::read(&state.entities, slot).entity_entry(id));
        }
    }
    // An ordinary mob's full image keeps its checkpoint pose in the same
    // chunk. Follow it with the authoritative pose, including the first
    // observation and an immediate dismount on the first tick after recovery.
    let travel_start = entries.len();
    state.journal_scan.travel.retain(|&id, (previous, active)| {
        let Some(slot) = state.entities.slot_of(id) else {
            return false;
        };
        let pose = MotionPose::read(&state.entities, slot);
        if !*active || previous.as_ref() != Some(&pose) {
            entries.push(pose.entity_entry(id));
            *previous = Some(pose);
        }
        std::mem::take(active)
    });
    order_motion_span(&mut entries[travel_start..], MotionSpan::Travel);
    let compare_start = std::time::Instant::now();
    let mut candidates = touched;
    candidates.append(&mut state.journal_scan.clock_recheck);
    #[cfg(test)]
    let sort_start = crate::horde_bench::merge_cost_tests::start();
    candidates.sort_unstable();
    candidates.dedup();
    #[cfg(test)]
    crate::horde_bench::merge_cost_tests::record(sort_start, |probe, ns| {
        probe.journal_sort_ns += ns;
    });
    let mut recheck = std::mem::take(&mut state.journal_scan.clock_recheck);
    for &id in &candidates {
        let Some(slot) = state.entities.slot_of_any(id) else {
            continue;
        };
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        if matches!(body.kind, EntityKind::Player { .. }) {
            continue;
        }
        let chunk = chunk_position(state, slot);
        let mut baseline = state.journaled_entity_state.entry(body.id);
        if let std::collections::hash_map::Entry::Occupied(previous) = &mut baseline {
            let (tick, old_chunk, old) = previous.get_mut();
            *old_chunk = chunk;
            if let EntityKind::Mob { type_id } = body.kind {
                advance_mob_mirror(
                    &state.world,
                    old,
                    type_id,
                    row.appearance.baby,
                    chunk,
                    *tick,
                    output.tick,
                );
            }
            *tick = output.tick;
            if old.matches(body, row) {
                if clock_sensitive(old, body, row) {
                    recheck.push(id);
                }
                continue;
            }
        }
        let image = Arc::new(crate::journal::EntityStateImage::from_row(body, row));
        if full.binary_search(&body.id).is_err() {
            entries.push(JournalEntry::EntityState {
                id: entity_id_int(body.id),
                state: Arc::clone(&image),
                tick: output.tick,
            });
        }
        if clock_sensitive(&image, body, row) {
            recheck.push(id);
        }
        baseline.insert_entry((output.tick, chunk, image));
    }
    state.journal_scan.clock_recheck = recheck;
    state.entities.recycle_touched(candidates);
    state.journal_scan.times.touched = images_start - start;
    state.journal_scan.times.images = compare_start - images_start;
    state.journal_scan.times.compare = compare_start.elapsed();
}

/// Project a mob image's clocks through the world's activity and game clock.
/// The advance is the number of game ticks actually simulated in the span, so
/// a held interval contributes nothing (the replay projection's rule).
fn advance_mob_mirror(
    world: &crate::world::ChunkWorld,
    image: &mut std::sync::Arc<crate::journal::EntityStateImage>,
    type_id: u32,
    baby: bool,
    chunk: crate::boundary::ChunkPos,
    from: u64,
    to: u64,
) {
    if image.clock_sensitive(type_id, baby)
        && let Some((start, end)) = world.simulation_interval(chunk, from, to)
        && let Some(elapsed) = world.simulated_game_ticks(start, end)
        && elapsed > 0
    {
        std::sync::Arc::make_mut(image).advance_clocks(type_id, baby, elapsed);
    }
}

/// Project a villager image's clocks the way replay does: one uninterrupted
/// running span at a time, each anchored at the previous running boundary.
fn advance_villager_mirror(
    world: &crate::world::ChunkWorld,
    villager: &mut crate::villager::VillagerState,
    chunk: crate::boundary::ChunkPos,
    from: u64,
    to: u64,
) {
    let Some((start, end)) = world.simulation_interval(chunk, from, to) else {
        return;
    };
    world.for_each_running_interval(start, end, |first, last| {
        crate::villager::persistence::advance_running_clocks(
            villager,
            world.last_running_at(first),
            first + 1,
            last,
        );
    });
}

/// Clear the compact-record bases. A checkpoint stores neither the WAL's
/// transient appearance (living flags, metadata extras) nor a replayed
/// projectile state, so every tail after a capture must start with a full
/// image per body, exactly like the battle history's full-image rule.
pub(crate) fn clear_field_baselines(state: &mut TickState) {
    state.journal_scan.fields.clear();
}

/// Test-only: journal this state with full `Entity` images only, so one test
/// can fold both tails and compare the replayed state.
#[cfg(test)]
pub(crate) fn force_full_images(state: &mut TickState) {
    state.journal_scan.force_full = true;
}

/// One compact post-image for an appearance-only mark, or `None` when the body
/// needs the full `Entity` image instead (spawn, death, a chunk crossing without
/// an eligible flight baseline, an item or pose only the image journals, a
/// changed identity, custody or pickup delay, or no image in this tail).
fn compact_entry(state: &mut TickState, id: EntityId, tick: u64) -> Option<JournalEntry> {
    #[cfg(test)]
    if state.journal_scan.force_full {
        return None;
    }
    let slot = state.entities.slot_of_any(id)?;
    if !compactable(state, slot) {
        return None;
    }
    let body = *state.entities.body(slot);
    let type_id = body_type_id(&body)?;
    let row = state.entities.row(slot);
    let chunk = chunk_position(state, slot);
    // The delta is computed against the borrowed base; nothing is copied until a
    // payload actually changed, and the borrow ends before the base is replaced.
    let mut landing = None;
    let appearance = {
        let baseline = state.journal_scan.fields.get(&id)?;
        let (anchor, old_chunk, old) = state.journaled_entity_state.get(&id)?;
        if *old_chunk != chunk {
            // Flight sets the destination before replay projects clocks. Do
            // not move an independent clock across that boundary, or trust a
            // mirror advanced since the last published pose. Age rides flight;
            // idle time and mid-air fall growth are not EntityState dirty keys.
            let (flight_tick, _) = baseline.projectile.as_deref()?;
            if flight_tick != anchor
                || row.villager.is_some()
                || old.clock_sensitive(type_id, row.appearance.baby)
                || old.no_action_time != row.no_action_time
                || old.controls.fall_distance != row.controls.fall_distance
            {
                return None;
            }
        }
        if baseline.uuid != row.uuid
            || baseline.type_id != type_id
            || baseline.villager != row.villager.is_some()
            || baseline.pickup_delay != body.pickup_delay
            || baseline.projectile.is_some() != row.projectile.is_some()
        {
            // A changed identity, villager custody, pickup delay or projectile
            // presence is a whole-image change.
            return None;
        }
        let appearance =
            crate::journal::EntityAppearanceDelta::diff(&baseline.appearance, &row.appearance);
        if let Some(projectile) = &row.projectile {
            // The pose, the age and (on its tick) the landing ride every flight
            // record; anything else keeps the whole retained state.
            let (_, base) = baseline.projectile.as_deref()?;
            let landing_changed = !projectile_rest_matches(base, projectile, true);
            let rest_changed = landing_changed && !projectile_rest_matches(base, projectile, false);
            landing = Some(if rest_changed {
                (
                    None,
                    crate::journal::DeltaValue::Unchanged,
                    Some(projectile.clone()),
                )
            } else if landing_changed {
                let grounded_at_age = match projectile.grounded_at_age {
                    Some(age) => crate::journal::DeltaValue::Set(age),
                    None => crate::journal::DeltaValue::Clear,
                };
                (Some(projectile.stuck), grounded_at_age, None)
            } else {
                (None, crate::journal::DeltaValue::Unchanged, None)
            });
        }
        appearance
    };
    let entry = match landing {
        Some((stuck, grounded_at_age, retained)) => JournalEntry::ProjectileFlight {
            id: entity_id_int(body.id),
            tick,
            age: row.age,
            health: row.health,
            alive: body.alive,
            active_effects: row.active_effects.clone(),
            appearance,
            pos: state.entities.pos(slot),
            vel: state.entities.vel(slot),
            yaw: state.entities.rot(slot)[0],
            pitch: state.entities.rot(slot)[1],
            projectile_age: row
                .projectile
                .as_deref()
                .map_or(0, |projectile| projectile.age),
            stuck,
            grounded_at_age,
            state: retained,
        },
        None => JournalEntry::EntityAppearance {
            id: entity_id_int(body.id),
            tick,
            age: row.age,
            health: row.health,
            alive: body.alive,
            active_effects: row.active_effects.clone(),
            appearance,
        },
    };
    state.journal_scan.fields.insert(
        id,
        FieldBaseline {
            appearance: Arc::clone(&row.appearance),
            uuid: row.uuid,
            type_id,
            villager: row.villager.is_some(),
            pickup_delay: body.pickup_delay,
            projectile: flight_baseline(tick, row.projectile.as_deref()),
        },
    );
    Some(entry)
}

fn clock_sensitive(
    image: &crate::journal::EntityStateImage,
    body: &crate::entities::Body,
    row: &crate::entities::ColdRow,
) -> bool {
    !body.alive
        && matches!(body.kind, EntityKind::Mob { type_id } if image.clock_sensitive(type_id, row.appearance.baby))
}

/// Whether a villager's journaled `brain_clock` admission is on.
fn brain_clock(body: &crate::entities::Body, row: &crate::entities::ColdRow, active: bool) -> bool {
    let Some(villager) = &row.villager else {
        return false;
    };
    body.alive
        && active
        && (villager.wandering || villager.conversion_time.is_some() || !row.controls.no_ai)
}

fn chunk_position(state: &TickState, slot: EntitySlot) -> crate::boundary::ChunkPos {
    let pos = state.entities.pos(slot);
    crate::boundary::ChunkPos {
        x: (pos[0].floor() as i32).div_euclid(16),
        z: (pos[2].floor() as i32).div_euclid(16),
    }
}

/// Refresh the derived `brain_clock` flag, compare the villager with its
/// projected image and queue a full image when they differ.
fn villager_image(state: &mut TickState, slot: EntitySlot, tick: u64, full: &mut Vec<EntityId>) {
    let Some(villager) = &state.entities.row(slot).villager else {
        return;
    };
    let chunk = chunk_position(state, slot);
    let body = *state.entities.body(slot);
    let row = state.entities.row(slot);
    let clock = brain_clock(&body, row, state.world.is_active(chunk.x, chunk.z));
    // Derived flag, not an owner mutation: must not list the row as touched.
    // It is persisted, so only a changed value marks checkpoint custody.
    if villager.brain_clock != clock {
        let row = state.entities.row_mut_projected(slot);
        row.villager.as_mut().unwrap().brain_clock = clock;
    }
    let villager = state.entities.row(slot).villager.as_deref().unwrap();
    let world = &state.world;
    if let Some((from, old)) = state.journaled_villagers.get_mut(&body.id) {
        advance_villager_mirror(world, old, chunk, *from, tick);
        *from = tick;
        if crate::villager::persistence::journal_eq(villager, old) {
            return;
        }
    }
    full.push(body.id);
    state.journaled_villagers.insert(
        body.id,
        (
            tick,
            Box::new(crate::villager::persistence::journal_image(villager)),
        ),
    );
}

/// Differential fence (tests only): after every touched-only batch a full scan
/// must find nothing left to emit, i.e. skipping untouched rows was exact.
#[cfg(test)]
pub(crate) fn assert_baselines_complete(state: &TickState, tick: u64) {
    for slot in state.entities.slots() {
        let body = state.entities.body(slot);
        let row = state.entities.row(slot);
        let chunk = chunk_position(state, slot);
        if let Some(villager) = &row.villager {
            let (from, old) = state
                .journaled_villagers
                .get(&body.id)
                .unwrap_or_else(|| panic!("villager {:?} has no journal baseline", body.id));
            let mut old: Box<crate::villager::VillagerState> = old.clone();
            advance_villager_mirror(&state.world, &mut old, chunk, *from, tick);
            let mut live = villager.clone();
            live.brain_clock = brain_clock(body, row, state.world.is_active(chunk.x, chunk.z));
            assert!(
                crate::villager::persistence::journal_eq(&live, &old),
                "untouched villager {:?} differs from its projected journal image",
                body.id
            );
        }
        if matches!(body.kind, EntityKind::Player { .. }) {
            continue;
        }
        let (from, _, old) = state
            .journaled_entity_state
            .get(&body.id)
            .unwrap_or_else(|| panic!("entity {:?} has no state baseline", body.id));
        let mut old = Arc::new(old.as_ref().clone());
        if let EntityKind::Mob { type_id } = body.kind {
            advance_mob_mirror(
                &state.world,
                &mut old,
                type_id,
                row.appearance.baby,
                chunk,
                *from,
                tick,
            );
        }
        assert!(
            old.matches(body, row),
            "untouched entity {:?} differs from its projected state image\n  baseline {old:?}\n  live     {:?}",
            body.id,
            crate::journal::EntityStateImage::from_row(body, row),
        );
        if let Some(baseline) = state.journal_scan.fields.get(&body.id) {
            assert!(
                baseline.appearance == row.appearance,
                "entity {:?} has an appearance change that no record carries\n  baseline {:?}\n  live     {:?}",
                body.id,
                baseline.appearance,
                row.appearance,
            );
            assert_eq!(
                baseline.pickup_delay, body.pickup_delay,
                "entity {:?} changed its pickup delay without a full image",
                body.id
            );
        }
    }
}

#[cfg(test)]
#[path = "journal_touched_tests.rs"]
mod tests;
