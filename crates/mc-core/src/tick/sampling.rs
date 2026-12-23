//! World-backed sampling shared by tick and worker motion.
use super::{CoreRegistry, TickSampler, WorkerSampler};

impl mc_physics::BlockSampler for TickSampler<'_> {
    fn material_at(&self, x: i32, y: i32, z: i32) -> mc_physics::BlockMaterial {
        match self.world.physics_block_at(x, y, z) {
            Some(state) => self.registry.materials.classify(state),
            // Missing chunk blocks movement. It classifies as a full solid block, so it stops a
            // body and also holds one up: the move resolver's `grounded` is true on it.
            None => mc_physics::BlockMaterial::Solid,
        }
    }

    fn fluid_height_at(&self, x: i32, y: i32, z: i32) -> f64 {
        crate::fluids::motion_fluid_height(
            self.registry,
            |x, y, z| self.world.physics_block_at(x, y, z),
            x,
            y,
            z,
        )
    }

    fn max_collision_box_y(&self) -> u8 {
        self.registry.max_collision_box_y
    }

    fn stationary_downward_clip(
        &self,
        body: mc_physics::EntityBody,
        displacement_y: f64,
        max_scan_cells: usize,
        max_candidates: usize,
    ) -> Option<f64> {
        mc_physics::stationary_support_clip(
            self,
            body,
            displacement_y,
            max_scan_cells,
            max_candidates,
            self.registry.max_collision_boxes_per_cell,
        )
    }

    fn collision_boxes_at(
        &self,
        x: i32,
        y: i32,
        z: i32,
        emit: &mut dyn FnMut(mc_physics::BlockCollisionBox),
    ) {
        emit_collision_boxes(self.registry, self.world.physics_block_at(x, y, z), emit);
    }
}

impl mc_physics::BlockSampler for WorkerSampler<'_, '_> {
    fn material_at(&self, x: i32, y: i32, z: i32) -> mc_physics::BlockMaterial {
        match self.reader.block_at(x, y, z) {
            Some(state) => self.registry.materials.classify(state),
            None => mc_physics::BlockMaterial::Solid,
        }
    }

    fn fluid_height_at(&self, x: i32, y: i32, z: i32) -> f64 {
        crate::fluids::motion_fluid_height(
            self.registry,
            |x, y, z| self.reader.block_at(x, y, z),
            x,
            y,
            z,
        )
    }

    fn remaining_fluid_cells_dry(&self, min: [i32; 3], max: [i32; 3]) -> bool {
        // The first height read warmed the section. Pending edits, missing
        // columns and nonuniform storage cannot supply this witness.
        let Some((id, cx, cz, base)) = self.reader.cached_uniform_section(min[0], min[1], min[2])
        else {
            return false;
        };
        max[0] >> 4 == cx
            && max[2] >> 4 == cz
            && max[1] < base + 16
            && !self.registry.materials.classify(id).is_fluid()
    }

    fn max_collision_box_y(&self) -> u8 {
        self.registry.max_collision_box_y
    }

    fn stationary_downward_clip(
        &self,
        body: mc_physics::EntityBody,
        displacement_y: f64,
        max_scan_cells: usize,
        max_candidates: usize,
    ) -> Option<f64> {
        mc_physics::stationary_support_clip(
            self,
            body,
            displacement_y,
            max_scan_cells,
            max_candidates,
            self.registry.max_collision_boxes_per_cell,
        )
    }

    fn collision_boxes_at(
        &self,
        x: i32,
        y: i32,
        z: i32,
        emit: &mut dyn FnMut(mc_physics::BlockCollisionBox),
    ) {
        emit_collision_boxes(self.registry, self.reader.block_at(x, y, z), emit);
    }
}

pub(super) fn emit_collision_boxes(
    registry: &CoreRegistry,
    state: Option<u32>,
    emit: &mut dyn FnMut(mc_physics::BlockCollisionBox),
) {
    if let Some(boxes) = state.and_then(|state| registry.collision_boxes.get(state as usize)) {
        for &collision_box in boxes {
            emit(collision_box);
        }
    } else {
        // Unknown states and missing chunks remain conservative obstacles.
        emit(mc_physics::BlockCollisionBox::FULL_BLOCK);
    }
}
