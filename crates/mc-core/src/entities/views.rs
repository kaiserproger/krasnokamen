//! Wire projection of one entity row.
use std::sync::Arc;

use crate::boundary::EntityView;

use super::{EntityKind, EntitySlot, EntityStore};

impl EntityStore {
    /// Project one row unless it reproduces `current`. The comparison keeps
    /// the same field equality and appearance pointer fast path as
    /// `EntityViews::publish`, so a dirty row whose wire image is unchanged
    /// costs no appearance `Arc` clone/retain.
    pub(super) fn wire_view_if_changed(
        &self,
        slot: EntitySlot,
        current: Option<&EntityView>,
    ) -> Option<EntityView> {
        let slot = slot.0 as usize;
        let body = &self.bodies[slot];
        let row = &self.cold[slot];
        let rot = self.rot[slot];
        let type_id = match body.kind {
            EntityKind::Player { .. } => super::player_type_id(),
            EntityKind::Mob { type_id } => mc_blueprint::wire_type_id(type_id),
            EntityKind::Item { type_id } | EntityKind::ExperienceOrb { type_id } => type_id,
        };
        let appearance = if row.villager.is_some() {
            &self
                .nameplates
                .get(&body.id)
                .expect("projected villager nameplate")
                .appearance
        } else {
            &row.appearance
        };
        if let Some(current) = current {
            let same = current.id == body.id
                && current.uuid == row.uuid
                && current.type_id == type_id
                && current.position == self.pos[slot]
                && current.velocity == self.vel[slot]
                && current.yaw == rot[0]
                && current.pitch == rot[1]
                && current.head_yaw == rot[2]
                && current.on_ground == self.ground[slot]
                && current.faction == body.faction
                && (Arc::ptr_eq(&current.appearance, appearance)
                    || *current.appearance == **appearance);
            if same {
                return None;
            }
        }
        #[cfg(test)]
        self.projected_appearance_clones
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Some(EntityView {
            id: body.id,
            uuid: row.uuid,
            // Clients only know vanilla types: data-defined blueprints
            // present as theirs (ADR 0016).
            type_id,
            position: self.pos[slot],
            velocity: self.vel[slot],
            yaw: rot[0],
            pitch: rot[1],
            head_yaw: rot[2],
            on_ground: self.ground[slot],
            faction: body.faction,
            appearance: Arc::clone(appearance),
        })
    }
}
