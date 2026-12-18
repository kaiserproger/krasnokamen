//! One active shaft per district. The roster is only a wake-up index: both it
//! and the mine are fenced by the same host transaction at start and stop.
//! Production needs just one CAS and never allocates durable operation receipts.
mod mine;
mod network;
mod operations;

use std::collections::BTreeMap;

use krasnokamen_plugin_sdk::{
    Command, Config, Event, EventContext, Failure, InitContext, InventoryStorageOutcome,
    Plugin, StartupContribution, StorageCasOutcome, StorageGetOutcome, StorageRecord,
    events::{OperationOutcome, OperationPayload},
    export_plugin, inventory_storage_transaction, message_session, query_blocks, schedule_timer,
    storage_cas, storage_get,
    world_structures::{WorldBlockFacts, WorldStructureResult},
};
use mine::{CYCLE, Field, Mine};
use network::{Catalog, Circuit, Layer, Search};
use operations::{Action, INDEX, MAX_ACTIVE, Order, Shaft, swap};

const WORLD: &str = "minecraft:overworld";
const CLOCK: &str = "power";
const BEAT: u64 = CYCLE / 4;
const MAX_PENDING: usize = 64;

#[derive(Default)]
struct Roster {
    fields: Vec<Field>,
    version: Option<u64>,
}

enum Pending {
    Index,
    Load(Order),
    Trace(Shaft, Search),
    Inspect(Shaft),
    Trade { session: u64, reply: String, reindex: bool },
    Production,
}

#[derive(Default)]
struct Industry {
    catalog: Catalog,
    roster: Option<Roster>,
    cursor: usize,
    sequence: u64,
    pending: BTreeMap<String, (u64, Pending)>,
}

impl Plugin for Industry {
    fn configure(&mut self, _: &Config) -> Result<Option<StartupContribution>, Failure> {
        Ok(Some(StartupContribution {
            items: Some(self.catalog.items()),
            crafting_recipes: Some(vec![
                include_str!("../recipes/drill.json").into(),
                include_str!("../recipes/cable.json").into(),
                include_str!("../recipes/dynamo.json").into(),
            ]),
            placement: None,
            trees: None,
            clay: None,
            spawning: None,
            work_recipes: None,
            block_tools: None,
            mob_blueprints: None,
        }))
    }

    fn init(&mut self, _: &Config, _: &InitContext) -> Result<Vec<Command>, Failure> {
        Ok(vec![self.index(0), schedule_timer(CLOCK, BEAT)])
    }

    fn on_events(&mut self, ctx: &EventContext, events: &[Event]) -> Result<Vec<Command>, Failure> {
        let mut out = Vec::new();
        for event in events {
            match event {
                Event::CommandBatchRejected => {
                    // A dropped batch can include an index read. Reconcile from
                    // native storage at the next scheduled simulation beat.
                    self.roster = None;
                    self.pending.clear();
                    return Ok(Vec::new());
                }
                Event::CommandInvoked(c) if c.name == "industry" => {
                    let command = match Order::parse(c) {
                        Err(text) => message_session(c.session, text),
                        Ok(_) if self.pending.len() >= MAX_PENDING - 2 => {
                            message_session(c.session, "Drill controller busy.")
                        }
                        Ok(order) => self.load(ctx.tick, order),
                    };
                    out.push(command);
                }
                Event::TimerFired(timer) if timer.timer_id == CLOCK => {
                    self.beat(ctx.tick, &mut out);
                    out.push(schedule_timer(CLOCK, BEAT));
                }
                Event::StorageGetAnswered(a) => {
                    let Some((_, pending)) = self.pending.remove(&a.request) else { continue };
                    if let Some(command) = self.loaded(ctx.tick, pending, &a.outcome)? {
                        out.push(command);
                    }
                }
                Event::OperationAnswered(a) => {
                    let Some((_, pending)) = self.pending.remove(&a.request) else { continue };
                    let blocks = match &a.outcome {
                        OperationOutcome::Committed(done) => {
                            let OperationPayload::WorldStructure(WorldStructureResult::Blocks(image)) = &done.payload else {
                                return Err(Failure::Unexpected);
                            };
                            &image.blocks
                        }
                        OperationOutcome::Refused(_) => {
                            if let Pending::Trace(shaft, _) | Pending::Inspect(shaft) = pending
                                && shaft.order.action != Action::Cycle
                            {
                                out.push(message_session(shaft.order.session, "Cannot inspect the loaded district."));
                            }
                            continue;
                        }
                    };
                    if let Some(command) = self.measured(ctx.tick, pending, blocks)? {
                        out.push(command);
                    }
                }
                Event::InventoryStorageTransactionAnswered(a) => {
                    let Some((_, Pending::Trade { session, reply, reindex })) = self.pending.remove(&a.request) else { continue };
                    let response = match a.outcome {
                        InventoryStorageOutcome::Committed => reply,
                        InventoryStorageOutcome::Refused => "Transaction refused. Check materials, inventory space and shaft revision; nothing transferred.".into(),
                    };
                    out.push(message_session(session, response));
                    if reindex {
                        self.roster = None;
                        out.push(self.index(ctx.tick));
                    }
                }
                Event::StorageCasAnswered(a) => {
                    if let Some((_, Pending::Production)) = self.pending.remove(&a.request)
                        && let StorageCasOutcome::Failed(reason) = a.outcome
                    {
                        krasnokamen_plugin_sdk::log(krasnokamen_plugin_sdk::LogLevel::Error,
                            &format!("Drill storage unavailable: {reason:?}"));
                    }
                }
                _ => {}
            }
        }
        Ok(out)
    }
}

impl Industry {
    fn request(&mut self, tick: u64, pending: Pending) -> String {
        self.sequence += 1;
        let id = format!("mine-{}", self.sequence);
        self.pending.insert(id.clone(), (tick, pending));
        id
    }

    fn index(&mut self, tick: u64) -> Command {
        storage_get(&self.request(tick, Pending::Index), INDEX)
    }

    fn load(&mut self, tick: u64, order: Order) -> Command {
        let key = order.field.key();
        storage_get(&self.request(tick, Pending::Load(order)), &key)
    }

    /// At most two shafts per beat. Timer delivery is not exactly once, so
    /// the durable mine clock, not this cursor, is the production rate fence.
    fn beat(&mut self, tick: u64, out: &mut Vec<Command>) {
        self.pending.retain(|_, (start, _)| tick.saturating_sub(*start) < 200);
        let Some(roster) = &self.roster else {
            if !self.pending.values().any(|(_, p)| matches!(p, Pending::Index)) {
                out.push(self.index(tick));
            }
            return;
        };
        let span = roster.fields.len().max(8).next_multiple_of(2);
        for _ in 0..2 {
            let slot = self.cursor % span;
            self.cursor = slot + 1;
            if self.pending.len() < MAX_PENDING
                && let Some(&field) = self.roster.as_ref().and_then(|r| r.fields.get(slot))
            {
                out.push(self.load(tick, Order::cycle(field, tick)));
            }
        }
    }

    fn loaded(&mut self, tick: u64, pending: Pending, outcome: &StorageGetOutcome) -> Result<Option<Command>, Failure> {
        let StorageGetOutcome::Read(StorageRecord { version, value }) = outcome else {
            return Ok(match pending {
                Pending::Load(order) if order.action != Action::Cycle => Some(message_session(order.session, "Mine storage unavailable.")),
                _ => None,
            });
        };
        let order = match pending {
            Pending::Index => {
                let fields: Vec<Field> = match value {
                    Some(s) => serde_json::from_str(s).map_err(|_| Failure::Invalid)?,
                    None => Vec::new(),
                };
                self.roster = Some(Roster { fields, version: *version });
                return Ok(None);
            }
            Pending::Load(order) => order,
            _ => return Err(Failure::Unexpected),
        };
        let mine: Mine = match value {
            Some(s) => serde_json::from_str(s).map_err(|_| Failure::Invalid)?,
            None => Mine::new(&order.field.vein()),
        };
        if let Err(reason) = order.authorize(&mine) {
            return Ok(Some(message_session(order.session, reason)));
        }
        if order.action == Action::Cycle && !mine.due(order.beat) {
            return Ok(None);
        }
        let shaft = Shaft { mine, order, version: *version };
        if shaft.order.action == Action::Start {
            let mut search = Search::new(shaft.order.at);
            let positions = search.begin();
            let id = self.request(tick, Pending::Trace(shaft, search));
            return Ok(Some(query_blocks(&id, WORLD, positions)));
        }
        Ok(Some(self.inspect(tick, shaft)))
    }

    fn inspect(&mut self, tick: u64, shaft: Shaft) -> Command {
        let points = network::points(&shaft.order.field.vein(), shaft.path());
        query_blocks(&self.request(tick, Pending::Inspect(shaft)), WORLD, points)
    }

    fn measured(&mut self, tick: u64, pending: Pending, blocks: &[WorldBlockFacts]) -> Result<Option<Command>, Failure> {
        let mut shaft = match pending {
            Pending::Trace(mut shaft, mut search) => {
                let result = match search.step(&self.catalog, blocks) {
                    Err(reason) => message_session(shaft.order.session, reason),
                    Ok(Layer::Frontier(points)) => {
                        let id = self.request(tick, Pending::Trace(shaft, search));
                        query_blocks(&id, WORLD, points)
                    }
                    Ok(Layer::Connected(path)) => {
                        shaft.connect(path);
                        self.inspect(tick, shaft)
                    }
                };
                return Ok(Some(result));
            }
            Pending::Inspect(shaft) => shaft,
            _ => return Err(Failure::Unexpected),
        };
        let circuit = Circuit::read(&self.catalog, &shaft.order.field.vein(), shaft.path(), blocks);
        let session = shaft.order.session;
        if shaft.order.action == Action::Survey {
            return Ok(Some(message_session(session, shaft.report(&circuit))));
        }
        if shaft.order.action == Action::Cycle {
            if !circuit.connected || !circuit.rock || !shaft.mine.cycle(shaft.order.beat, circuit.flow) {
                return Ok(None);
            }
            let value = serde_json::to_string(&shaft.mine).map_err(|_| Failure::Invalid)?;
            return Ok(Some(storage_cas(&self.request(tick, Pending::Production),
                &shaft.order.field.key(), shaft.version, value)));
        }
        let payment = match shaft.trade(&circuit) {
            Ok(payment) => payment,
            Err(reason) => return Ok(Some(message_session(session, reason))),
        };
        let field = shaft.order.field;
        let value = serde_json::to_string(&shaft.mine).map_err(|_| Failure::Invalid)?;
        let mut writes = vec![swap(field.key(), shaft.version, value)];
        let reindex = matches!(shaft.order.action, Action::Start | Action::Stop);
        if reindex {
            let Some(roster) = &self.roster else {
                return Ok(Some(message_session(session, "The shaft registry is loading.")));
            };
            let mut fields = roster.fields.clone();
            if shaft.order.action == Action::Start {
                if fields.len() >= MAX_ACTIVE {
                    return Ok(Some(message_session(session, "All 64 shafts in use. Stop an idle drill first.")));
                }
                fields.push(field);
            } else {
                fields.retain(|other| *other != field);
            }
            writes.push(swap(INDEX.into(), roster.version, serde_json::to_string(&fields).map_err(|_| Failure::Invalid)?));
        }
        let id = self.request(tick, Pending::Trade { session, reply: payment.reply, reindex });
        Ok(Some(inventory_storage_transaction(&id, session, payment.items, writes)))
    }
}

export_plugin!(Industry);
