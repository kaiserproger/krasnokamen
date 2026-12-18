use krasnokamen_plugin_sdk::{InventoryResourceDelta, StorageMutation, events::CommandInvoked, storage::StorageCasMutation};

use crate::mine::{Field, Mine, Pos, Rig};
use crate::network::Circuit;

pub const HELP: &str = concat!(
    "/industry survey: find the underground lens in this district. Stand on a drill above it. ",
    "Connect 1–20 cables to a dynamo in the same district, then /industry start (deposits 1 iron ingot). ",
    "Flowing water beside the dynamo or /industry fuel 1..64 powers the drill. ",
    "/industry collect: hand-sort 2 gravel per raw ore. /industry enrich: 1 gravel + 1 EU per raw ore, ",
    "with a blast furnace touching the drill. /industry stop anywhere in the district to dismantle or reroute. ",
    "/industry recipes lists crafting patterns."
);

pub const RECIPES: &str = concat!(
    "Drill IPI/CRC/.D.  Dynamo ICI/CFC/IRI  8 cables SSS/CRC/SSS. ",
    "I iron ingot, P piston, C copper ingot, R redstone, D diamond, F furnace, S string, . empty. ",
    "Cables connect across faces, including up and down."
);

pub const INDEX: &str = "active-shafts";
pub const MAX_ACTIVE: usize = 64;
const IRON: &str = "minecraft:iron_ingot";
const COAL: &str = "minecraft:coal";

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Survey,
    Start,
    Stop,
    Fuel(u8),
    Collect,
    Enrich,
    Cycle,
}

pub struct Order {
    pub field: Field,
    pub action: Action,
    pub at: Pos,
    pub owner: String,
    pub session: u64,
    // Rate accounting uses the timer tick, not variable callback latency.
    pub beat: u64,
}

impl Order {
    pub fn parse(command: &CommandInvoked) -> Result<Self, &'static str> {
        let action = match command.arguments.as_slice() {
            [s] if s == "survey" => Action::Survey,
            [s] if s == "start" => Action::Start,
            [s] if s == "stop" => Action::Stop,
            [s] if s == "collect" => Action::Collect,
            [s] if s == "enrich" => Action::Enrich,
            [s] if s == "recipes" => return Err(RECIPES),
            [s, n] if s == "fuel" => Action::Fuel(n.parse::<u8>().ok().filter(|v| (1..=64).contains(v))
                .ok_or("Use /industry fuel 1..64.")?),
            _ => return Err(HELP),
        };
        let p = &command.position;
        if command.dimension != "minecraft:overworld" || p.x.abs() > 29_999_960.0 || p.z.abs() > 29_999_960.0 {
            return Err("Search for deposits inside the Overworld border.");
        }
        let at = [p.x.floor() as i32, p.y.floor() as i32 - 1, p.z.floor() as i32];
        Ok(Self { field: Field::at(at), action, at, owner: command.player.clone(), session: command.session, beat: 0 })
    }

    pub fn cycle(field: Field, beat: u64) -> Self {
        Self { field, action: Action::Cycle, at: field.vein().center, owner: String::new(), session: 0, beat }
    }

    pub fn authorize(&self, mine: &Mine) -> Result<(), &'static str> {
        match self.action {
            Action::Cycle | Action::Survey => Ok(()),
            Action::Start if mine.rig.is_some() => Err("This vein already has a rig. Its owner can /industry stop first."),
            Action::Start if mine.remaining == 0 => Err("This deposit is exhausted."),
            Action::Start if !self.field.vein().reachable(self.at) => Err("Place the drill above the lens, within radius 3 and 4–192 blocks above its center. See /industry survey."),
            Action::Start => Ok(()),
            _ => {
                let rig = mine.rig.as_ref().ok_or("No registered drill here. Use /industry start.")?;
                if rig.owner != self.owner {
                    return Err("Only the rig owner can operate this drill.");
                }
                if self.action != Action::Stop && rig.path[0] != self.at {
                    return Err("Stand on the registered drill.");
                }
                Ok(())
            }
        }
    }
}

pub struct Shaft {
    pub order: Order,
    pub mine: Mine,
    pub version: Option<u64>,
}

pub struct Payment {
    pub items: Vec<InventoryResourceDelta>,
    pub reply: String,
}

fn delta(resource: &str, delta: i16) -> InventoryResourceDelta {
    InventoryResourceDelta { resource: resource.into(), delta }
}

pub fn swap(key: String, expected_version: Option<u64>, value: String) -> StorageMutation {
    StorageMutation::Cas(StorageCasMutation { key, expected_version, value })
}

impl Shaft {
    pub fn path(&self) -> Option<&[Pos]> {
        self.mine.rig.as_ref().map(|r| r.path.as_slice())
    }

    pub fn connect(&mut self, path: Vec<Pos>) {
        self.mine.rig = Some(Rig { owner: std::mem::take(&mut self.order.owner), path });
    }

    pub fn report(&self, circuit: &Circuit) -> String {
        let vein = self.order.field.vein();
        let [x, y, z] = vein.center;
        let mine = &self.mine;
        let status = match &mine.rig {
            None => "no rig",
            Some(_) if !circuit.drill => "drill missing or unloaded",
            Some(_) if !circuit.connected => "circuit open",
            Some(_) if circuit.flow => "water flowing",
            Some(_) if mine.charge + mine.coal == 0 => "no power",
            Some(_) => "on stored power",
        };
        let ground = if circuit.rock { "host rock confirmed" } else { "no loaded host rock" };
        format!("{} lens at {x} {y} {z}, radius 3, {ground}. Remaining {}/{}; gravel {}; coal {}; EU {}; {status}.",
            vein.resource, mine.remaining, vein.capacity, mine.gravel, mine.coal, mine.charge)
    }

    /// Plans on a disposable after-image. No speculative inventory or mine
    /// state is cached: every operation starts with a fresh native storage read.
    pub fn trade(&mut self, circuit: &Circuit) -> Result<Payment, &'static str> {
        let ore = self.order.field.vein().resource;
        let mine = &mut self.mine;
        match self.order.action {
            Action::Start if !circuit.rock => Err("No loaded host rock in this lens. Try another district."),
            Action::Start if !circuit.connected => Err("Drill or cable route changed. Check the line."),
            Action::Start => Ok(Payment {
                items: vec![delta(IRON, -1)],
                reply: "Drill installed. One iron ingot held until stop. Check /industry survey for power and ore.".into(),
            }),
            Action::Stop => {
                // Only a registered rig ever owns a bit. Return its unused
                // coal and sorted stock, leaving any odd grain in the seam.
                let mut items = vec![delta(IRON, 1)];
                if mine.coal > 0 {
                    items.push(delta(COAL, i16::from(mine.coal)));
                }
                let raw = mine.separate(false);
                if raw > 0 {
                    items.push(delta(ore, i16::from(raw)));
                }
                mine.coal = 0;
                mine.charge = 0;
                mine.rig = None;
                Ok(Payment { items, reply: format!("Drill stopped. Bit and unburnt coal returned, {raw} raw ore sorted. Charge dissipated; {} gravel left in the seam.", mine.gravel) })
            }
            _ if !circuit.drill => Err("The drill is no longer here."),
            Action::Collect => {
                let raw = mine.separate(false);
                if raw == 0 {
                    return Err("Hand sorting needs two gravel. Enrichment needs one.");
                }
                Ok(Payment { items: vec![delta(ore, i16::from(raw))], reply: format!("Sorted {raw} {ore}.") })
            }
            _ if !circuit.connected => Err("Open circuit. Restore the registered cable and dynamo or stop and reconnect."),
            Action::Fuel(n) => {
                if mine.coal + n > 64 {
                    return Err("The dynamo holds at most 64 coal.");
                }
                mine.coal += n;
                Ok(Payment { items: vec![delta(COAL, -i16::from(n))], reply: format!("Loaded {n} coal. Each burns for 8 EU on demand.") })
            }
            Action::Enrich => {
                if !circuit.separator {
                    return Err("Enrichment needs a blast furnace touching the drill.");
                }
                let raw = mine.separate(true);
                if raw == 0 {
                    return Err("Enrichment needs gravel and power.");
                }
                Ok(Payment { items: vec![delta(ore, i16::from(raw))], reply: format!("Enriched {raw} {ore} using {raw} EU.") })
            }
            Action::Cycle | Action::Survey => unreachable!("no inventory operation"),
        }
    }
}
