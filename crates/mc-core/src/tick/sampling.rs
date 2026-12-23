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

    fn supports_sweep(
        &self,
        min: [i32; 3],
        max: [i32; 3],
        feet: f64,
        max_blocking_y: f64,
        boxes_per_cell: usize,
    ) -> bool {
        if min[0] >> 4 != max[0] >> 4
            || min[2] >> 4 != max[2] >> 4
            || self.registry.max_collision_boxes_per_cell > boxes_per_cell
        {
            return false;
        }
        let Some(chunk) = self.reader.cached_clean_column(min[0], min[2]) else {
            return false;
        };
        let geometry = chunk.geometry();
        let (Some((first, _)), Some((last, _))) = (
            geometry.world_y_to_section(min[1]),
            geometry.world_y_to_section(max[1]),
        ) else {
            return false;
        };
        let support = mc_physics::mth::ceil_i32(feet) - 1;
        if !(min[1]..=max[1]).contains(&support) {
            return false;
        }
        // Roots lower than this cannot reach the feet even for walls and
        // fences. Keep the top step extension: local minima may be negative.
        let reach = f64::from(self.registry.max_collision_box_y) / 16.0;
        let bottom = min[1].max(mc_physics::mth::ceil_i32(feet - reach));
        for index in first..=last {
            let base = geometry.min_y() + index as i32 * 16;
            let lo = bottom.max(base);
            let hi = max[1].min(base + 15);
            if lo > hi {
                continue;
            }
            let section = &chunk.sections[index];
            if let Some(id) = section.uniform_state()
                && self
                    .registry
                    .collision_boxes
                    .get(id.0 as usize)
                    .is_some_and(|b| b.is_empty())
            {
                if (lo..=hi).contains(&support) {
                    return false;
                }
                continue;
            }
            for y in lo..=hi {
                for z in (min[2] & 15)..=(max[2] & 15) {
                    for x in (min[0] & 15)..=(max[0] & 15) {
                        let id = section.get(x as u8, (y - base) as u8, z as u8);
                        let Some(boxes) = self.registry.collision_boxes.get(id.0 as usize) else {
                            return false;
                        };
                        let mut supported = y != support;
                        for shape in boxes {
                            let [x0, y0, z0, x1, y1, z1] = shape.coordinates();
                            let top = f64::from(y) + f64::from(y1) / 4096.0;
                            if top > feet && f64::from(y) + f64::from(y0) / 4096.0 <= max_blocking_y
                            {
                                return false;
                            }
                            supported |=
                                top == feet && x0 == 0 && z0 == 0 && x1 == 4096 && z1 == 4096;
                        }
                        if !supported {
                            return false;
                        }
                    }
                }
            }
        }
        true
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
