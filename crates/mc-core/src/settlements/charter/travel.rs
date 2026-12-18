//! Recruitment never creates a resident record. The paid adult leaves as
//! itself, follows the existing villager brain, and only binds at the house.
use super::*;
use crate::boundary::{ChunkPos, PlayerChange};
use crate::entities::EntitySlot;
use crate::natural_spawn::Rng;
use crate::settlements::{self, allocator, households, migration};
use migration::{EdgeTravel, Proof};
use std::ops::Bound::{Excluded, Unbounded};

const RETRY: u64 = 1200;

/// Repeating an offer or reconnecting cannot redraw the decision. Each
/// independent adult and the outside pool decide once per game minute.
fn consent(
    state: &TickState,
    owner: Uuid,
    resident: Option<Uuid>,
    lang: Lang,
) -> Result<(), String> {
    let now = state.tick_control.game_ticks(state.tick);
    let (a, b) = owner.as_u64_pair();
    let (c, d) = resident.unwrap_or_default().as_u64_pair();
    let mut draw = Rng(state.world.seed() as u64
        ^ a.rotate_left(11)
        ^ b
        ^ c.rotate_left(29)
        ^ d.rotate_left(37)
        ^ (now / RETRY).rotate_left(17));
    if draw.below(2) == 0 {
        return Ok(());
    }
    let seconds = (RETRY - now % RETRY).div_ceil(20);
    Err(match lang {
        Lang::En => format!(
            "Declined. No charge. You can make another offer in {seconds} seconds of game time."
        ),
        Lang::Ru => format!(
            "Отказ. Платы не было. Повторить предложение можно через {seconds} с игрового времени."
        ),
    })
}

pub(super) fn free(state: &TickState, slot: EntitySlot) -> bool {
    let row = state.entities.row(slot);
    let Some(v) = row.villager.as_ref() else {
        return false;
    };
    let body = state.entities.body(slot);
    allocator::active(state, slot)
        && row.health > 0.0
        && v.age >= 0
        && !v.sleeping
        && v.partner.is_none()
        && v.household.is_none()
        && v.soldier.is_none()
        && v.smelting.is_none()
        && v.job_site.is_none()
        && matches!(
            v.data.profession,
            mc_villager::VillagerProfession::None | mc_villager::VillagerProfession::Nitwit
        )
        && !allocator::traded(v)
        && migration::target(state, row.uuid).is_none()
        && crate::plugin_npcs::custodian(state, row.uuid).is_none()
        && v.settlement
            .is_none_or(|source| migration::independent_resident(state, source, body.id))
}

/// A UUID narrows the same local search; it never authorizes a remote hire.
fn nearby(
    state: &TickState,
    pos: [f64; 3],
    radius: i32,
    wanted: Option<Uuid>,
    exclude: Option<ScriptWorldBounds>,
) -> Option<EntitySlot> {
    let centre = navigation::at(pos);
    let xs = (centre.x - radius).div_euclid(16)..=(centre.x + radius).div_euclid(16);
    let zs = (centre.z - radius).div_euclid(16)..=(centre.z + radius).div_euclid(16);
    let mut best = None;
    for x in xs {
        for z in zs.clone() {
            let Some(ids) = state.entities.villager_chunks().get(&ChunkPos { x, z }) else {
                continue;
            };
            for &id in ids {
                let Some(slot) = state.entities.slot_of(id) else {
                    continue;
                };
                let here = state.entities.pos(slot);
                let distance = navigation::distance(pos, here);
                if distance > f64::from(radius).powi(2)
                    || wanted.is_some_and(|uuid| uuid != state.entities.row(slot).uuid)
                    || exclude.is_some_and(|bounds| {
                        buildings::inside(bounds, here.map(|v| v.floor() as i32))
                    })
                    || !free(state, slot)
                {
                    continue;
                }
                if best.is_none_or(|(d, previous, _)| (distance, id) < (d, previous)) {
                    best = Some((distance, id, slot));
                }
            }
        }
    }
    best.map(|(_, _, slot)| slot)
}

fn hire(
    state: &mut TickState,
    owner: Uuid,
    pos: [f64; 3],
    house: House,
    wanted: Option<Uuid>,
    lang: Lang,
) -> Result<Contract, String> {
    let slot =
        nearby(state, pos, 8, wanted, Some(house.bounds)).ok_or(text(lang, Key::CharterNoAdult))?;
    let actor = state
        .entities
        .slot_of_uuid(owner)
        .ok_or(text(lang, Key::CharterNoPlayer))?;
    if !crate::plugin_player::allows_entity(
        state,
        state.entities.body(actor).id,
        state.entities.body(slot).id,
    ) {
        return Err(text(lang, Key::CharterProtected).into());
    }
    sign(state, owner, slot, Some(house.goal), lang)
}

/// The direct conversation and the post-inspection search share consent,
/// inventory commitment and the one membership transition.
pub(super) fn sign(
    state: &mut TickState,
    owner: Uuid,
    slot: EntitySlot,
    destination: Option<BlockPos>,
    lang: Lang,
) -> Result<Contract, String> {
    let row = state.entities.row(slot);
    let resident = row.uuid;
    let source = row.villager.as_ref().unwrap().settlement;
    let id = state.entities.body(slot).id;
    let book = &state.settlements.charters;
    if book.walking(resident) {
        return Err(text(lang, Key::CharterUnavailable).into());
    }
    if book
        .entries
        .get(&owner)
        .is_some_and(|entry| destination.is_none() || entry.contract().is_some())
    {
        return Err(text(lang, Key::CharterBusy).into());
    }
    consent(state, owner, Some(resident), lang)?;
    if let Some(goal) = destination
        && migration::unit_route(state, &[id], goal) != Proof::Reachable
    {
        return Err(text(lang, Key::CharterBlocked).into());
    }
    pay(state, owner, LOCAL, Some(resident), lang)?;
    migration::return_memory(state).remove(&resident);
    // The same household, job, migration and revision fences were checked by
    // independent_resident. Inventory commit changes none of those columns.
    if let Some(source) = source {
        households::leave(state, source, households::Unit::Resident(id))
            .expect("independent adult preflighted before payment");
    } else {
        allocator::release_members(state, &[id]);
    }
    state.appearance_changed.push(id);
    Ok(Contract {
        resident,
        paid: LOCAL,
        personal: destination.is_none(),
    })
}

fn outside(
    state: &mut TickState,
    changes: &mut ChangeSet,
    owner: Uuid,
    pos: [f64; 3],
    house: House,
    lang: Lang,
) -> Result<Contract, String> {
    let anchor = state.settlements.charters.plot(owner).unwrap().anchor;
    if squared(anchor, pos.map(|v| v.floor() as i32)) > i128::from(RADIUS).pow(2) {
        return Err(text(lang, Key::CharterStandHere).into());
    }
    if nearby(state, anchor.map(f64::from), RADIUS as i32, None, None).is_some() {
        return Err(text(lang, Key::CharterHireLocal).into());
    }
    consent(state, owner, None, lang)?;
    let goal = house.goal;
    let mut entry = None;
    for bearing in [90.0, 180.0, 270.0, 0.0] {
        match migration::proven_edge(
            state,
            [goal.x, goal.y, goal.z],
            bearing,
            EdgeTravel::Entering(goal),
        ) {
            Ok(cell) if !buildings::inside(house.bounds, [cell.x, cell.y, cell.z]) => {
                entry = Some(cell);
                break;
            }
            Err(Proof::Deferred) => break,
            _ => {}
        }
    }
    let entry = entry.ok_or(text(lang, Key::CharterBlocked))?;
    let kind = state
        .registry
        .entity_types
        .id_of(&mc_data::Identifier::parse(mc_data::entity_types::VILLAGER).expect("villager id"))
        .ok_or(text(lang, Key::CharterNoType))?;
    let wage = pay(state, owner, OUTSIDE, None, lang)?;
    let id = state.spawn_mob(kind, navigation::centre(entry), 20.0);
    let slot = state.entities.slot_of(id).unwrap();
    let row = state.entities.row_mut(slot);
    row.villager.as_mut().expect("new native adult").inventory[0] = Some(wage);
    changes.entities_spawned.push(id);
    Ok(Contract {
        resident: row.uuid,
        paid: OUTSIDE,
        personal: false,
    })
}

pub(super) enum Source {
    Local(Option<Uuid>),
    Outside,
}

pub(super) fn recruit(
    state: &mut TickState,
    changes: &mut ChangeSet,
    owner: Uuid,
    pos: [f64; 3],
    source: Source,
    lang: Lang,
) -> Result<String, String> {
    let claim = state.settlements.charters.plot(owner).unwrap();
    if claim.contract.is_some() {
        return Ok(status(state, claim, lang));
    }
    let house = claim.house.ok_or(text(lang, Key::CharterInspect))?;
    house.inspect(state, lang)?;
    let hire = match source {
        Source::Local(wanted) => hire(state, owner, pos, house, wanted, lang)?,
        Source::Outside => outside(state, changes, owner, pos, house, lang)?,
    };
    let book = &mut state.settlements.charters;
    book.plot_mut(owner).contract = Some(hire);
    book.walkers.insert(hire.resident, owner);
    book.touched.insert(owner);
    Ok(match lang {
        Lang::En => format!(
            "Colonist {} accepted and received {} emeralds. Escort them home to found the settlement.",
            hire.resident, hire.paid
        ),
        Lang::Ru => format!(
            "Колонист {} согласился и получил {} изумрудов. Сопроводите его до дома. Деревня появится по прибытии.",
            hire.resident, hire.paid
        ),
    })
}

pub(super) fn status(state: &TickState, claim: &Claim, lang: Lang) -> String {
    let mut step = if let Some(hire) = claim.contract.filter(|_| claim.house.is_none()) {
        let build = text(lang, Key::CharterBuild);
        match lang {
            Lang::En => format!(
                "Colonist {} follows you. Paid {} emeralds. {build}",
                hire.resident, hire.paid
            ),
            Lang::Ru => format!(
                "Колонист {} идёт за вами. Получил {} изумрудов. {build}",
                hire.resident, hire.paid
            ),
        }
    } else if let Some(hire) = claim.contract {
        let at = state.entities.slot_of_uuid(hire.resident).map_or_else(
            || text(lang, Key::CharterUnknown).to_string(),
            |slot| format!("{:?}", state.entities.pos(slot).map(|v| v.floor() as i32)),
        );
        match lang {
            Lang::En => format!(
                "Colonist {} is on the way: {at}. Paid {} emeralds. Escort them and check the path and house: /settlement charter house.",
                hire.resident, hire.paid
            ),
            Lang::Ru => format!(
                "Колонист {} в пути: {at}. Получил {} изумрудов. Сопроводите его, проверьте дорогу и дом: /settlement charter house.",
                hire.resident, hire.paid
            ),
        }
    } else if claim.house.is_some() {
        text(lang, Key::CharterOffer).to_owned()
    } else {
        text(lang, Key::CharterBuild).into()
    };
    if claim.contract.is_some_and(|hire| hire.personal) {
        step.push(' ');
        step.push_str(text(lang, Key::CharterColonistTerms));
    }
    match lang {
        Lang::En => format!("{}: plot {:?} paid for. {step}", claim.name, claim.anchor),
        Lang::Ru => format!("{}: участок {:?} оплачен. {step}", claim.name, claim.anchor),
    }
}

pub(super) fn recipient(state: &TickState, owner: Uuid) -> Option<(ConnectionId, Lang)> {
    let slot = state.entities.slot_of_uuid_any(owner)?;
    let connection = state
        .connections
        .entity_connection(state.entities.body(slot).id)?;
    Some((
        connection,
        Lang::of(state.connections.locale_of(connection)),
    ))
}

/// Only walkers participate. At most one house reinspection per tick, even
/// when many players arrive together; walking itself belongs to the brain.
pub(in crate::settlements) fn tick(state: &mut TickState) {
    let book = &mut state.settlements.charters;
    let Some((&uuid, &owner)) = book
        .cursor
        .and_then(|last| book.walkers.range((Excluded(last), Unbounded)).next())
        .or_else(|| book.walkers.first_key_value())
    else {
        return;
    };
    book.cursor = Some(uuid);
    let Some(slot) = party::live(state, uuid) else {
        // Death or conversion is not a request to spawn a replacement.
        let book = &mut state.settlements.charters;
        let loss = if book.plot(owner).is_some() {
            Key::CharterLost
        } else {
            Key::CharterPartyLost
        };
        book.release(owner, uuid);
        if let Some((connection, lang)) = recipient(state, owner) {
            state.push_player(
                connection,
                PlayerChange::Chat {
                    message: text(lang, loss).into(),
                },
            );
        }
        return;
    };
    let entry = &state.settlements.charters.entries[&owner];
    let Some(claim) = entry.plot() else {
        if let Some(assignment) = entry.assignment() {
            supply::arrive(state, owner, slot, assignment);
        }
        return;
    };
    let Some(house) = claim.house else {
        return;
    };
    let recheck_at = claim.recheck_at;
    if state.tick < recheck_at
        || navigation::at(state.entities.pos(slot)) != house.goal
        || !state
            .world
            .is_active(house.goal.x.div_euclid(16), house.goal.z.div_euclid(16))
        || state
            .settlement_sequence
            .max(state.settlements.high_water())
            >= u64::from(u32::MAX)
    {
        return;
    }
    let player = recipient(state, owner);
    let lang = player.map_or(Lang::En, |(_, lang)| lang);
    if let Err(reason) = house.inspect(state, lang) {
        // Keep custody of the paid walker while the owner repairs the room.
        // Do not rescan an entire damaged building or send chat every tick.
        state.settlements.charters.plot_mut(owner).recheck_at = state.tick.saturating_add(20);
        if recheck_at == 0
            && let Some((connection, _)) = player
        {
            let message = format!("{reason} {}", text(lang, Key::CharterRepair));
            state.push_player(connection, PlayerChange::Chat { message });
        }
        return;
    }
    let entity = state.entities.body(slot).id;
    let claim = state.settlements.charters.remove(owner);
    // Names and the entire sphere are fenced from purchase through this tick.
    // No intervening input can break the inspected room or rebind this body.
    let id = state
        .settlements
        .create(
            &mut state.settlement_sequence,
            claim.name,
            owner.to_string(),
            claim.anchor,
            RADIUS,
        )
        .expect("reserved land and name");
    buildings::certify(state, id, BuildingKind::House, house.bounds)
        .expect("live first house inspected inside reserved sphere");
    allocator::release_members(state, &[entity]);
    settlements::bind(state, id, entity).expect("arrived independent resident");
    state.appearance_changed.push(entity);
    if let Some((connection, _)) = player {
        let name = &state.settlements.get(id).unwrap().name;
        let message = match lang {
            Lang::En => format!("Your colonist has arrived. {name} founded! /settlement menu"),
            Lang::Ru => format!("Колонист прибыл. Деревня {name} основана! /settlement menu"),
        };
        state.push_player(connection, PlayerChange::Chat { message });
    }
}
