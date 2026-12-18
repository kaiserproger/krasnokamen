//! A rejected wash can unload even the donor's column. Hold this pool's
//! effects until every payable wash has been admitted, in frontier order.
use super::{BlockPos, Cell, EntityId, Fluid, Outlet, Runoff, TickState, Writes, hydro};

enum Payment {
    Deposit(Cell),
    Wash(BlockPos, Vec<mc_data::ItemStack>),
}

pub(super) struct Payments<'a> {
    flow: &'a mut Runoff,
    state: &'a mut TickState,
    writes: &'a mut Writes,
    kind: Fluid,
    // Only for a washable frontier. At most FRONT spills, cuts and banks
    // can deposit, and only the spills and banks can hold a loot image.
    held: Option<Vec<Payment>>,
}

impl<'a> Payments<'a> {
    pub(super) fn new(
        flow: &'a mut Runoff,
        state: &'a mut TickState,
        writes: &'a mut Writes,
        kind: Fluid,
        washable: bool,
    ) -> Self {
        Self {
            flow,
            state,
            writes,
            kind,
            held: washable.then(Vec::new),
        }
    }

    pub(super) fn admit(&mut self, out: Outlet, donors: &[BlockPos]) -> bool {
        let Some(id) = out.wash else { return true };
        let Some(drops) = self.state.admit_pop_block_loot(out.cell.pos, id) else {
            // Both the pipe and bank observations predate quarantine.
            // A wash is only reachable after the lake survey has failed.
            self.flow.faces.invalidate();
            // No write will wake this pool. The rejected column may have
            // split it, so give each surviving wet head its ordinary delay.
            // Do not let another due row spend that head in this wave.
            let frame = crate::fluids::now(self.state);
            for &pos in donors {
                if !self.state.world.write_refused(pos.x, pos.z) {
                    self.flow.used.insert(pos);
                    crate::fluids::schedule_cell(self.state, pos, frame);
                }
            }
            return false;
        };
        self.held
            .as_mut()
            .expect("washable frontier")
            .push(Payment::Wash(out.cell.pos, drops));
        true
    }

    pub(super) fn deposit(&mut self, pos: BlockPos, q: u16) {
        if let Some(held) = &mut self.held {
            held.push(Payment::Deposit(Cell { pos, q }));
        } else {
            self.flow.used.insert(pos);
            hydro::write(self.state, pos, self.kind, q, self.writes);
        }
    }

    pub(super) fn finish(mut self, spawned: &mut Vec<EntityId>) {
        if let Some(held) = self.held.take() {
            for payment in held {
                match payment {
                    Payment::Deposit(cell) => self.deposit(cell.pos, cell.q),
                    Payment::Wash(pos, drops) => {
                        self.state.finish_pop_block_loot(pos, drops, spawned)
                    }
                }
            }
        }
    }
}
