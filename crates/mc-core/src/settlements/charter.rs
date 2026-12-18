//! A resident can sign a personal contract before the player owns land.
//! A paid claim is not a town. It reserves land and a name, but grants no
//! management rights and has no civil id, membership, jobs or construction.
//! The only publisher is physical arrival at a freshly inspected house.
use std::collections::{BTreeMap, BTreeSet};

use mc_command_args::CommandError;
use mc_domain::{ConnectionId, EntityId};
use mc_script::ScriptWorldBounds;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::buildings::{self, BuildingKind};
use super::construction::founding::sphere_overlaps;
use super::inventory::{self, Change, Endpoint};
use super::ui_text::{self, Key, Lang, text};
use super::{Registry, building_discovery, commerce};
use crate::boundary::{BlockPos, ChangeSet};
use crate::plugin_structures::settlement_builds;
use crate::tick::{TickState, navigation};

mod cargo;
pub(crate) mod conversation;
mod party;
pub(super) mod store;
mod supply;
mod travel;
use party::{Duty, Entry};
pub(super) use supply::withdraw;
pub(super) use travel::tick;
#[cfg(test)]
mod tests;

const LAND: u32 = 16;
const LOCAL: u32 = 8;
const OUTSIDE: u32 = 16;
const RADIUS: u32 = 24;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Status,
    Buy(String),
    House,
    Hire(Option<Uuid>),
    Outside,
    Cancel,
}

pub(super) fn parse(args: &[&str]) -> Result<Action, CommandError> {
    let usage = "settlement charter [buy <name>|house|hire [uuid]|outside|cancel]";
    match args {
        [] => Ok(Action::Status),
        ["buy", name] if super::valid_name(name) => Ok(Action::Buy((*name).to_owned())),
        ["house"] => Ok(Action::House),
        ["hire"] => Ok(Action::Hire(None)),
        ["hire", uuid] => Uuid::parse_str(uuid)
            .map(|id| Action::Hire(Some(id)))
            .map_err(|_| CommandError::Usage(usage)),
        ["outside"] => Ok(Action::Outside),
        ["cancel"] => Ok(Action::Cancel),
        _ => Err(CommandError::Usage(usage)),
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct House {
    bounds: ScriptWorldBounds,
    goal: BlockPos,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    resident: Uuid,
    paid: u32,
    /// Absent on legacy hires: their strict reader knows only resident and paid.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    personal: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    owner: Uuid,
    name: String,
    anchor: [i32; 3],
    /// Durable inspection boundary. Only `recognize` may change None to Some.
    /// A personal contract advances Party -> Plot(None) -> Plot(Some(house));
    /// local and outside hires made on a plot require the last phase already.
    house: Option<House>,
    contract: Option<Contract>,
    /// Backoff after a failed inspection, not journey progress. A restart or
    /// an explicit house inspection may retry immediately.
    #[serde(skip)]
    recheck_at: u64,
}

#[derive(Debug, Default)]
pub(super) struct Book {
    entries: BTreeMap<Uuid, Entry>,
    talks: BTreeMap<ConnectionId, conversation::Talk>,
    touched: BTreeSet<Uuid>,
    /// Inverse index for the brain and the WAL. No second body or inventory.
    walkers: BTreeMap<Uuid, Uuid>,
    cursor: Option<Uuid>,
}

pub(super) fn squared(a: [i32; 3], b: [i32; 3]) -> i128 {
    a.into_iter()
        .zip(b)
        .map(|(a, b)| (i128::from(a) - i128::from(b)).pow(2))
        .sum()
}

impl Claim {
    fn overlaps(&self, anchor: [i32; 3], radius: u32) -> bool {
        squared(self.anchor, anchor) <= (i128::from(radius) + i128::from(RADIUS)).pow(2)
    }

    fn encloses(&self, bounds: ScriptWorldBounds) -> bool {
        let far = std::array::from_fn(|i| {
            let (a, b) = (bounds.min[i], bounds.max[i]);
            if a.abs_diff(self.anchor[i]) > b.abs_diff(self.anchor[i]) {
                a
            } else {
                b
            }
        });
        squared(self.anchor, far) <= i128::from(RADIUS).pow(2)
    }

    fn available(&self, state: &TickState) -> bool {
        let book = &state.settlements.charters;
        book.plot(self.owner).is_none()
            && !book.named(&self.name)
            && !book.overlaps(self.anchor, RADIUS)
            && state.settlements.records().all(|town| {
                town.name != self.name
                    && !self.overlaps(town.anchor, town.radius)
                    && town
                        .founding
                        .as_ref()
                        .is_none_or(|site| !site.overlaps_charter(self.anchor, RADIUS))
            })
    }
}

impl Book {
    fn plots(&self) -> impl Iterator<Item = &Claim> {
        self.entries.values().filter_map(Entry::plot)
    }

    fn plot(&self, owner: Uuid) -> Option<&Claim> {
        self.entries.get(&owner)?.plot()
    }

    fn plot_mut(&mut self, owner: Uuid) -> &mut Claim {
        let Some(Entry::Plot(claim)) = self.entries.get_mut(&owner) else {
            unreachable!("admitted charter")
        };
        claim
    }

    pub(super) fn named(&self, name: &str) -> bool {
        self.plots().any(|claim| claim.name == name)
    }

    pub(super) fn overlaps(&self, anchor: [i32; 3], radius: u32) -> bool {
        self.plots().any(|c| c.overlaps(anchor, radius))
    }

    pub(super) fn conflicts(&self, site: &super::construction::FoundingExpedition) -> bool {
        self.plots()
            .any(|c| site.overlaps_charter(c.anchor, RADIUS))
    }

    pub(super) fn walking(&self, resident: Uuid) -> bool {
        self.walkers.contains_key(&resident)
    }

    fn remove(&mut self, owner: Uuid) -> Claim {
        let Some(Entry::Plot(claim)) = self.entries.remove(&owner) else {
            unreachable!("admitted charter")
        };
        if let Some(hire) = claim.contract {
            self.walkers.remove(&hire.resident);
        }
        self.touched.insert(owner);
        claim
    }
}

pub(crate) fn travelling(registry: &Registry, resident: Uuid) -> bool {
    registry.charters.walking(resident)
}

pub(crate) fn travellers(registry: &Registry) -> impl Iterator<Item = Uuid> + '_ {
    registry.charters.walkers.keys().copied()
}

pub(crate) fn reserved(state: &TickState, bounds: ScriptWorldBounds) -> bool {
    state
        .settlements
        .charters
        .plots()
        .any(|c| sphere_overlaps(c.anchor, RADIUS, bounds))
}

/// The fee leaves the player's inventory; wages go to the actual resident.
/// An outside hire receives the returned stack on its new body in this tick.
fn pay(
    state: &mut TickState,
    owner: Uuid,
    amount: u32,
    recipient: Option<Uuid>,
    lang: Lang,
) -> Result<mc_data::ItemStack, String> {
    let refused = |reason| match lang {
        Lang::En => format!("Payment of {amount} emeralds failed: {reason:?}."),
        Lang::Ru => format!("Платёж {amount} изумрудов не прошёл: {reason:?}."),
    };
    let payer = inventory::load(state, &Endpoint::Player { uuid: owner }).map_err(refused)?;
    let (mut emerald, held) = commerce::plain_emeralds(state, &payer.slots).map_err(refused)?;
    if held < amount {
        return Err(match lang {
            Lang::En => format!("You need {amount} plain emeralds and have {held}."),
            Lang::Ru => format!("Нужно {amount} обычных изумрудов, у вас {held}."),
        });
    }
    let mut slots = payer.slots.clone();
    commerce::take_units(&mut slots, &emerald, amount).map_err(refused)?;
    let mut changes = Vec::with_capacity(1 + usize::from(recipient.is_some()));
    changes.push(Change {
        before: payer,
        after: slots,
    });
    if let Some(uuid) = recipient {
        let carry = inventory::load(state, &Endpoint::VillagerCarry { uuid }).map_err(refused)?;
        let mut slots = carry.slots.clone();
        commerce::add_units(state, &mut slots, &emerald, amount).map_err(refused)?;
        changes.push(Change {
            before: carry,
            after: slots,
        });
    }
    inventory::commit(state, changes).map_err(refused)?;
    emerald.count = amount as i32;
    Ok(emerald)
}

fn buy(
    state: &mut TickState,
    owner: Uuid,
    name: &str,
    anchor: [i32; 3],
    lang: Lang,
) -> Result<String, String> {
    let contract = match state.settlements.charters.entries.get(&owner) {
        Some(Entry::Party {
            contract,
            duty: Duty::Colonist,
            ..
        }) => {
            party::live(state, contract.resident).ok_or(text(lang, Key::CharterUnavailable))?;
            Some(*contract)
        }
        Some(Entry::Party { .. }) => return Err(text(lang, Key::CharterBusy).into()),
        _ => None,
    };
    let claim = Claim {
        owner,
        name: name.into(),
        anchor,
        house: None,
        contract,
        recheck_at: 0,
    };
    // Check the ledger's conservative box on admission only. Later work
    // outside the reserved sphere must not invalidate a paid claim on restart.
    let radius = RADIUS as i32;
    let area = ScriptWorldBounds::new(
        anchor.map(|v| v.saturating_sub(radius)),
        anchor.map(|v| v.saturating_add(radius)),
    )
    .map_err(|_| text(lang, Key::CharterLandInvalid))?;
    if !claim.available(state) || settlement_builds::area_held(state, area) {
        return Err(text(lang, Key::CharterTaken).into());
    }
    if state
        .settlement_sequence
        .max(state.settlements.high_water())
        >= u64::from(u32::MAX)
    {
        return Err(text(lang, Key::CharterIdLimit).into());
    }
    pay(state, owner, LAND, None, lang)?;
    let book = &mut state.settlements.charters;
    // Replace the pre-land contract in the same owner row, retaining its walker.
    book.entries.insert(owner, Entry::Plot(claim));
    book.touched.insert(owner);
    if contract.is_some() {
        let build = text(lang, Key::CharterBuild);
        let terms = text(lang, Key::CharterColonistTerms);
        return Ok(match lang {
            Lang::En => format!(
                "{name}: plot {anchor:?}, radius {RADIUS}. Paid {LAND} emeralds. {build} {terms}"
            ),
            Lang::Ru => format!(
                "{name}: участок {anchor:?}, радиус {RADIUS}. Уплачено {LAND} изумрудов. {build} {terms}"
            ),
        });
    }
    Ok(match lang {
        Lang::En => format!(
            "{name}: plot {anchor:?}, radius {RADIUS}. Paid {LAND} emeralds. Stand inside your house: /settlement charter house. To give up the plot without a refund: /settlement charter cancel."
        ),
        Lang::Ru => format!(
            "{name}: участок {anchor:?}, радиус {RADIUS}. Сбор {LAND} изумрудов уплачен. Встаньте в доме: /settlement charter house. Отказ от участка без возврата: /settlement charter cancel."
        ),
    })
}

fn recognize(
    state: &mut TickState,
    owner: Uuid,
    feet: [i32; 3],
    lang: Lang,
) -> Result<String, String> {
    let claim = state.settlements.charters.plot(owner).unwrap();
    let bounds = building_discovery::find(state, feet)
        .map_err(|why| ui_text::discovery_refusal(lang, why))?;
    if !claim.encloses(bounds) {
        return Err(text(lang, Key::CharterOutsidePlot).into());
    }
    let [x, y, z] = feet;
    let house = House {
        bounds,
        goal: BlockPos { x, y, z },
    };
    house.inspect(state, lang)?;
    let hire = claim.contract;
    let book = &mut state.settlements.charters;
    let claim = book.plot_mut(owner);
    claim.house = Some(house);
    claim.recheck_at = 0;
    book.touched.insert(owner);
    Ok(match hire {
        Some(hire) if hire.personal => format!(
            "{} {}",
            text(lang, Key::CharterRepaired),
            text(lang, Key::CharterColonistTerms)
        ),
        Some(_) => text(lang, Key::CharterRepaired).into(),
        None => format!(
            "{} {}",
            text(lang, Key::CharterChecked),
            text(lang, Key::CharterOffer)
        ),
    })
}

impl House {
    fn inspect(self, state: &TickState, lang: Lang) -> Result<(), String> {
        if navigation::standing(&state.world, &state.registry, self.goal, 0.3, 1.95).is_none() {
            return Err(text(lang, Key::CharterNoRoom).into());
        }
        buildings::inspect(state, BuildingKind::House, 1, self.bounds)
            .map_err(|e| format!("{}: {e}", text(lang, Key::CharterNotReady)))?;
        Ok(())
    }
}

pub(crate) fn execute(
    state: &mut TickState,
    connection: ConnectionId,
    executor: EntityId,
    action: &Action,
    changes: &mut ChangeSet,
) -> String {
    let lang = Lang::of(state.connections.locale_of(connection));
    let Some(owner) = state.connections.uuid_of(connection).filter(|_| {
        state.connections.entity_of(connection) == Some(executor)
            && state
                .players
                .get(&executor)
                .is_some_and(|p| !p.spectator() && !p.vitals.is_dead())
    }) else {
        return text(lang, Key::CharterNoPlayer).into();
    };
    if !state.dimension.beds_work() {
        return text(lang, Key::CharterWrongWorld).into();
    }
    let slot = state.entities.slot_of(executor).expect("live player");
    let pos = state.entities.pos(slot);
    let feet = pos.map(|v| v.floor() as i32);
    if let Action::Buy(name) = action {
        return buy(state, owner, name, feet, lang).unwrap_or_else(|message| message);
    }
    let claim = match state.settlements.charters.entries.get(&owner) {
        // The same employment gate as the dialog, regardless of plot or
        // inspection phase. Only a vacant plot can be given up below.
        Some(entry) if matches!(action, Action::Cancel) && entry.contract().is_some() => {
            return party::dismiss(state, owner, lang).unwrap_or_else(|reason| reason);
        }
        Some(Entry::Plot(claim)) => claim,
        Some(Entry::Party { contract, duty, .. }) => {
            return party::status(state, *contract, duty, lang);
        }
        None => return text(lang, Key::CharterStart).into(),
    };
    let result = match action {
        Action::Buy(_) => unreachable!(),
        Action::Status => return travel::status(state, claim, lang),
        Action::Cancel => {
            state.settlements.charters.remove(owner);
            return text(lang, Key::CharterCancelled).into();
        }
        Action::House => recognize(state, owner, feet, lang),
        Action::Hire(id) => {
            travel::recruit(state, changes, owner, pos, travel::Source::Local(*id), lang)
        }
        Action::Outside => {
            travel::recruit(state, changes, owner, pos, travel::Source::Outside, lang)
        }
    };
    result.unwrap_or_else(|message| message)
}
