//! Management-authorized tokens for the same typed native actions plugins request.
use mc_script::{
    ScriptOperationFailure as Failure, ScriptSettlementBuildingRef,
    ScriptSettlementEconomyAction as Action, ScriptSettlementInventoryEndpoint as Endpoint,
};

use super::commands::EconomyDomain;
use super::{SettlementId, economy_customization};
use crate::tick::TickState;

fn number<T: std::str::FromStr>(value: &str) -> Result<T, Failure> {
    value.parse().map_err(|_| Failure::InvalidRequest)
}

fn position(value: &str) -> Result<[i32; 3], Failure> {
    let mut parts = value.split(',');
    let mut result = [0; 3];
    for coordinate in &mut result {
        *coordinate = number(parts.next().ok_or(Failure::InvalidRequest)?)?;
    }
    if parts.next().is_some() {
        return Err(Failure::InvalidRequest);
    }
    Ok(result)
}

fn endpoint(token: &str) -> Result<Endpoint, Failure> {
    let (kind, identity) = token.split_once(':').ok_or(Failure::InvalidRequest)?;
    match kind {
        "carry" => Ok(Endpoint::Carry {
            uuid: identity.to_owned(),
        }),
        "equipment" => Ok(Endpoint::Equipment {
            uuid: identity.to_owned(),
        }),
        "player" => Ok(Endpoint::Player {
            uuid: identity.to_owned(),
        }),
        "container" => Ok(Endpoint::Container {
            position: position(identity)?,
        }),
        _ => Err(Failure::InvalidRequest),
    }
}

fn building(
    world: &TickState,
    id: SettlementId,
    token: &str,
) -> Result<ScriptSettlementBuildingRef, Failure> {
    world
        .settlements
        .get(id)
        .and_then(|record| record.district.as_ref())
        .and_then(|plan| {
            plan.buildings
                .iter()
                .find(|reference| reference.id == token)
        })
        .cloned()
        .ok_or(Failure::NotFound)
}

fn production_building(
    world: &TickState,
    id: SettlementId,
    token: &str,
) -> Result<ScriptSettlementBuildingRef, Failure> {
    if let Ok(reference) = building(world, id, token) {
        return Ok(reference);
    }
    let building_id = super::buildings::BuildingId(token.parse().map_err(|_| Failure::NotFound)?);
    let found = world
        .settlements
        .get(id)
        .and_then(|record| record.buildings.get(&building_id))
        .filter(|building| building.kind.profession().is_some())
        .ok_or(Failure::NotFound)?;
    Ok(ScriptSettlementBuildingRef::new(
        "building".to_owned(),
        building_id.0.to_string(),
        format!("krasnokamen:{}", found.kind.name()),
    ))
}

fn route(value: &str) -> Result<Vec<[i32; 3]>, Failure> {
    let mut route = Vec::new();
    for waypoint in value.split(';') {
        if route.len() == 16 {
            return Err(Failure::InvalidRequest);
        }
        route.push(position(waypoint)?);
    }
    Ok(route)
}

pub(crate) fn execute(
    world: &mut TickState,
    id: SettlementId,
    domain: EconomyDomain,
    arguments: &[String],
) -> Result<String, Failure> {
    run(world, id, domain, arguments, true)
}

pub(crate) fn execute_delegated(
    world: &mut TickState,
    id: SettlementId,
    domain: EconomyDomain,
    arguments: &[String],
) -> Result<String, Failure> {
    run(world, id, domain, arguments, false)
}

/// Management covers the village, not the owner's personal inventory. Check
/// references to existing agreements too, before loading any inventory image.
fn uses_private_stock(record: &super::SettlementRecord, action: &Action) -> bool {
    use super::inventory::Endpoint::Player;
    let commerce = &record.economy.commerce;
    let personal = |endpoint: &super::inventory::Endpoint| matches!(endpoint, Player { .. });
    let private_mandate = |id: &str| {
        commerce.mandates.get(id).is_some_and(|mandate| {
            personal(&mandate.payer) || personal(&mandate.escrow) || personal(&mandate.payee)
        })
    };
    match action {
        Action::Employ { treasury, .. } => matches!(treasury, Endpoint::Player { .. }),
        Action::Pay { contract }
        | Action::StopEmployment { contract }
        | Action::DismissEmployment { contract } => commerce
            .employments
            .get(contract)
            .is_some_and(|job| personal(&job.treasury)),
        Action::Quote { seller, buyer, .. } => {
            matches!(seller, Endpoint::Player { .. }) || matches!(buyer, Endpoint::Player { .. })
        }
        Action::AcceptQuote { id } | Action::CancelQuote { id } => commerce
            .quotes
            .get(id)
            .is_some_and(|quote| personal(&quote.seller) || personal(&quote.buyer)),
        Action::EscrowReserve {
            payer,
            payee,
            escrow,
            ..
        } => [payer, payee, escrow]
            .iter()
            .any(|endpoint| matches!(endpoint, Endpoint::Player { .. })),
        Action::EscrowPayout { id } => private_mandate(id),
        Action::CaravanOpen { paid_mandate, .. } => {
            paid_mandate.as_deref().is_some_and(private_mandate)
        }
        Action::CaravanPickup { id }
        | Action::CaravanUnload { id }
        | Action::CaravanCancel { id }
        | Action::CaravanBlock { id, .. } => record
            .economy
            .caravan
            .shipments
            .get(id)
            .and_then(|shipment| shipment.paid_mandate.as_deref())
            .is_some_and(private_mandate),
        Action::ProductionStart { .. }
        | Action::ProductionPause { .. }
        | Action::ProductionResume { .. }
        | Action::ProductionCancel { .. } => false,
        _ => true,
    }
}

fn run(
    world: &mut TickState,
    id: SettlementId,
    domain: EconomyDomain,
    arguments: &[String],
    personal_stock: bool,
) -> Result<String, Failure> {
    let [verb, rest @ ..] = arguments else {
        return Err(Failure::InvalidRequest);
    };
    if verb == "status" && rest.is_empty() {
        let state = &world.settlements.get(id).ok_or(Failure::NotFound)?.economy;
        return Ok(match domain {
            EconomyDomain::Production => format!(
                "Production: jobs={} completed={} cancelled={}",
                state.production.jobs.len(),
                state.production.completed,
                state.production.cancelled,
            ),
            EconomyDomain::Commerce => format!(
                "Commerce: quotes={} mandates={}",
                state.commerce.quotes.len(),
                state.commerce.mandates.len(),
            ),
            EconomyDomain::Payroll => {
                format!("Payroll: employments={}", state.commerce.employments.len())
            }
            EconomyDomain::Caravan => {
                format!("Caravan: shipments={}", state.caravan.shipments.len())
            }
        });
    }
    let action = match domain {
        EconomyDomain::Production => match (verb.as_str(), rest) {
            ("carry", [worker]) => {
                return super::inventory::observe_carry(
                    world,
                    id,
                    worker.parse().map_err(|_| Failure::InvalidRequest)?,
                );
            }
            ("job", [job]) => {
                let job = world
                    .settlements
                    .get(id)
                    .and_then(|record| record.economy.production.jobs.get(job))
                    .ok_or(Failure::NotFound)?;
                return Ok(serde_json::json!({
                    "id": job.id,
                    "worker": job.worker.to_string(),
                    "recipe": job.recipe,
                    "recipe_revision": job.recipe_revision,
                    "count": job.count,
                    "done": job.done,
                    "delivery": job.delivery,
                    "delivery_complete": job.delivery_complete(),
                    "paused": job.paused,
                    "cancelled": job.cancelled,
                    "next_due": job.next_due,
                    "order": job.order,
                    "after": job.after,
                    "receipts": job.receipts,
                })
                .to_string());
            }
            ("start", [job, worker, recipe, count, certificate, station, stand_at]) => {
                Action::ProductionStart {
                    job: job.clone(),
                    worker: worker.clone(),
                    recipe: recipe.clone(),
                    count: number(count)?,
                    building: production_building(world, id, certificate)?,
                    station: position(station)?,
                    stand_at: position(stand_at)?,
                }
            }
            // Autocraft: plan missing ingredients from live stock, then admit
            // the whole chain. A planning refusal is an answer, not an error.
            ("order", [job, worker, recipe, count, certificate, station, stand_at]) => {
                use super::autocraft::{self, Refusal};
                let order = autocraft::Order {
                    job: job.clone(),
                    worker: worker.parse().map_err(|_| Failure::InvalidRequest)?,
                    recipe: recipe.clone(),
                    count: number(count)?,
                    building: production_building(world, id, certificate)?,
                    station: position(station)?,
                    stand_at: position(stand_at)?,
                };
                return match autocraft::order(world, id, order) {
                    Ok(steps) => Ok(format!(
                        "Autocraft order {job} planned: {}",
                        autocraft::describe(&steps)
                    )),
                    Err(Refusal::Admission(failure)) => Err(failure),
                    Err(refusal) => Ok(format!(
                        "Autocraft refused: {}",
                        refusal.text(super::ui_text::Lang::En)
                    )),
                };
            }
            ("pause", [job]) => Action::ProductionPause { job: job.clone() },
            ("resume", [job]) => Action::ProductionResume { job: job.clone() },
            ("cancel", [job]) => Action::ProductionCancel { job: job.clone() },
            _ => return Err(Failure::InvalidRequest),
        },
        EconomyDomain::Payroll => match (verb.as_str(), rest) {
            ("employ", [contract, worker, treasury, wage, period, budget]) => Action::Employ {
                contract: contract.clone(),
                worker: worker.clone(),
                treasury: endpoint(treasury)?,
                wage: number(wage)?,
                period: number(period)?,
                budget: number(budget)?,
            },
            ("stop", [contract]) => Action::StopEmployment {
                contract: contract.clone(),
            },
            ("dismiss", [contract]) => Action::DismissEmployment {
                contract: contract.clone(),
            },
            ("pay", [contract]) => Action::Pay {
                contract: contract.clone(),
            },
            _ => return Err(Failure::InvalidRequest),
        },
        EconomyDomain::Commerce => match (verb.as_str(), rest) {
            ("quote", [quote, seller, buyer, slot, quantity, price]) => Action::Quote {
                id: quote.clone(),
                seller: endpoint(seller)?,
                buyer: endpoint(buyer)?,
                source_slot: number(slot)?,
                quantity: number(quantity)?,
                price: number(price)?,
            },
            ("accept", [quote]) => Action::AcceptQuote { id: quote.clone() },
            ("cancel", [quote]) => Action::CancelQuote { id: quote.clone() },
            ("reserve", [mandate, shipment, payer, escrow, payee, price]) => {
                Action::EscrowReserve {
                    id: mandate.clone(),
                    shipment: shipment.clone(),
                    payer: endpoint(payer)?,
                    escrow: endpoint(escrow)?,
                    payee: endpoint(payee)?,
                    price: number(price)?,
                }
            }
            ("payout", [mandate]) => Action::EscrowPayout {
                id: mandate.clone(),
            },
            _ => return Err(Failure::InvalidRequest),
        },
        EconomyDomain::Caravan => match (verb.as_str(), rest) {
            (
                "open",
                [
                    shipment,
                    carrier,
                    source_building,
                    source_position,
                    destination_building,
                    destination_position,
                    source_slot,
                    quantity,
                    ticks,
                    waypoints,
                    optional @ ..,
                ],
            ) if optional.len() <= 1 => Action::CaravanOpen {
                id: shipment.clone(),
                carrier: carrier.clone(),
                source_building: building(world, id, source_building)?,
                source_position: position(source_position)?,
                destination_building: building(world, id, destination_building)?,
                destination_position: position(destination_position)?,
                source_slot: number(source_slot)?,
                quantity: number(quantity)?,
                waypoints: route(waypoints)?,
                max_ticks: number(ticks)?,
                paid_mandate: optional.first().cloned(),
            },
            ("pickup", [shipment]) => Action::CaravanPickup {
                id: shipment.clone(),
            },
            ("unload", [shipment]) => Action::CaravanUnload {
                id: shipment.clone(),
            },
            ("cancel", [shipment]) => Action::CaravanCancel {
                id: shipment.clone(),
            },
            ("block", [shipment, reason]) => Action::CaravanBlock {
                id: shipment.clone(),
                reason: reason.clone(),
            },
            _ => return Err(Failure::InvalidRequest),
        },
    };
    if !personal_stock
        && uses_private_stock(world.settlements.get(id).ok_or(Failure::NotFound)?, &action)
    {
        return Err(Failure::Forbidden);
    }
    economy_customization::execute(world, id, &action)?;
    Ok(format!(
        "{domain:?} operation processed for settlement {}",
        id.0
    ))
}
