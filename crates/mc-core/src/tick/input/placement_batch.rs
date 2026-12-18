//! A native placement is a barrier for its player's subsequent inputs. Gather
//! contenders before resolving the barrier in the same actor order as merge.
//! Only the unprocessed suffix is held, by reference, for this input pass.

use std::collections::BTreeMap;

use super::{BlockPos, EntityId, Intent, IntentKind, PlayerChange, PlayerInput, TickState};
use crate::build_precommit::{BuildResync, resync};

struct Pending<'a> {
    source: &'a PlayerInput,
    plan: Intent,
    later: Vec<&'a PlayerInput>,
}

#[derive(Default)]
pub(in crate::tick) struct PlacementBatch<'a> {
    pending: BTreeMap<EntityId, Pending<'a>>,
    later: Option<(EntityId, std::vec::IntoIter<&'a PlayerInput>)>,
    supports: Vec<BlockPos>,
    denied: Vec<(EntityId, BlockPos)>,
    cauldron: Vec<(EntityId, mc_domain::Hand, i32)>,
}

impl<'a> PlacementBatch<'a> {
    pub(in crate::tick) fn next(
        &mut self,
        state: &mut TickState,
        inputs: &mut impl Iterator<Item = &'a PlayerInput>,
        intents: &mut Vec<Intent>,
    ) -> Option<&'a PlayerInput> {
        for input in inputs {
            if !self.pending.is_empty()
                && let Some(actor) = state.connections.entity_of(input.connection())
                && let Some(pending) = self.pending.get_mut(&actor)
            {
                pending.later.push(input);
            } else {
                return Some(input);
            }
        }
        loop {
            if let Some((owner, later)) = &mut self.later
                && let Some(input) = later.next()
            {
                // A leave/join can reuse the connection, not the old claims.
                if let Some(actor) = state.connections.entity_of(input.connection())
                    && actor != *owner
                {
                    self.supports.clear();
                    *owner = actor;
                }
                return Some(input);
            }
            let (owner, pending) = self.pending.pop_first()?;
            self.supports.clear();
            self.later = Some((owner, pending.later.into_iter()));
            self.commit(state, pending.source, pending.plan, intents);
        }
    }

    pub(super) fn stage(
        &mut self,
        state: &mut TickState,
        source: &'a PlayerInput,
        plan: Intent,
        intents: &mut Vec<Intent>,
    ) {
        if self.later.is_some() {
            // Earlier actors are settled. This actor's next click must see
            // the actual post-debit stack and block, never a predicted one.
            self.commit(state, source, plan, intents);
        } else {
            self.pending.insert(
                plan.actor,
                Pending {
                    source,
                    plan,
                    later: Vec::new(),
                },
            );
        }
    }

    /// A use of our own just-placed block is a continuation too. The normal
    /// end-of-tick merge deliberately rejects reads of already claimed cells.
    pub(in crate::tick) fn finish_use(
        &mut self,
        state: &mut TickState,
        input: &'a PlayerInput,
        intents: &mut Vec<Intent>,
        first: usize,
    ) {
        // The next click must raycast the committed fluid with the exchanged
        // hand. A failed exchange needs authoritative repair before its ACK.
        if intents
            .get(first)
            .is_some_and(|plan| matches!(plan.kind, IntentKind::Bucket { .. }))
        {
            let plan = intents.remove(first);
            self.stage(state, input, plan, intents);
        } else if !self.supports.is_empty()
            && let Some(plan) = intents.get(first)
            && self
                .later
                .as_ref()
                .is_some_and(|(owner, _)| *owner == plan.actor)
            && plan
                .footprint
                .block_expect
                .iter()
                .any(|(pos, _)| self.placed(*pos))
        {
            let plan = intents.remove(first);
            self.commit(state, input, plan, intents);
        } else {
            Self::ack(state, input);
        }
    }

    fn ack(state: &mut TickState, input: &PlayerInput) {
        let sequence = match *input {
            PlayerInput::UseItemOn { sequence, .. } | PlayerInput::UseItem { sequence, .. } => {
                sequence
            }
            _ => unreachable!(),
        };
        state.push_player(
            input.connection(),
            PlayerChange::BlockActionsAcked { sequence },
        );
    }

    /// A cauldron owns the block-use packet. A paired item packet must
    /// not use the just-returned bucket (or drink the returned potion).
    pub(super) fn cauldron_use(&mut self, actor: EntityId, hand: mc_domain::Hand, sequence: i32) {
        self.cauldron.push((actor, hand, sequence.wrapping_add(1)));
    }

    pub(in crate::tick) fn paired_cauldron(
        &mut self,
        actor: EntityId,
        hand: mc_domain::Hand,
        sequence: i32,
    ) -> bool {
        if let Some(index) = self
            .cauldron
            .iter()
            .position(|entry| *entry == (actor, hand, sequence))
        {
            self.cauldron.swap_remove(index);
            return true;
        }
        false
    }

    pub(super) fn placed(&self, position: BlockPos) -> bool {
        self.supports.contains(&position)
    }

    pub(super) fn missing_support(&self, actor: EntityId, position: BlockPos) -> bool {
        self.denied.contains(&(actor, position))
    }

    pub(super) fn refuse(
        &mut self,
        state: &mut TickState,
        actor: EntityId,
        input: &PlayerInput,
        writes: &[(BlockPos, u32)],
    ) {
        let repair = BuildResync::for_plan(input, writes);
        // Without the predecessor, an air click would be reinterpreted as
        // in-place replacement, charging a child for the wrong cell.
        if let Some(target) = writes
            .first()
            .map(|(pos, _)| *pos)
            .or_else(|| repair.adjacent())
            && !self.placed(target)
        {
            self.denied.push((actor, target));
        }
        resync(state, &repair);
    }

    fn commit(
        &mut self,
        state: &mut TickState,
        input: &PlayerInput,
        mut plan: Intent,
        intents: &mut Vec<Intent>,
    ) {
        let connection = input.connection();
        if (matches!(plan.kind, IntentKind::Bucket { .. })
            && !crate::build_precommit::allowed(state, &plan))
            || !state.merge_input_build(intents, &mut plan, &self.supports)
        {
            let writes = &plan.footprint.block_write;
            if matches!(plan.kind, IntentKind::PlaceBlock { .. }) {
                self.refuse(state, plan.actor, input, writes);
            } else {
                resync(state, &BuildResync::for_plan(input, writes));
            }
            return;
        }
        let writes = &plan.footprint.block_write;
        if writes.is_empty()
            && let IntentKind::Bucket { pos, action, .. } = plan.kind
        {
            // A consumed submerged click can differ from the client's predicted
            // fill. An unchanged successful pour needs a correction, not a write.
            if action.consumed_only() {
                resync(state, &BuildResync::for_plan(input, writes));
                return;
            }
            if let Some(block) = state.world.block_at(pos.x, pos.y, pos.z) {
                state.push_player(
                    connection,
                    PlayerChange::BlockResynced {
                        position: pos,
                        block,
                    },
                );
            }
        }
        for &(position, block) in writes {
            if !self.placed(position) {
                self.supports.push(position);
                self.denied.retain(|entry| *entry != (plan.actor, position));
            }
            // The reliable prediction stream must not depend on when the
            // separate chunk/block delta stream reaches this viewer.
            state.push_player(connection, PlayerChange::BlockResynced { position, block });
        }
        Self::ack(state, input);
    }
}
