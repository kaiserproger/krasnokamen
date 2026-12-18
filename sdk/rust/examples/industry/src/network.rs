use std::collections::{BTreeMap, BTreeSet};

use krasnokamen_plugin_sdk::{
    lifecycle::ItemDefinition,
    world_structures::{BlockPosition, WorldBlockFacts},
};
use serde::Deserialize;

use crate::mine::{Field, Pos, Vein};

#[derive(Deserialize)]
struct Machine {
    name: String,
    carrier: String,
}

#[derive(Deserialize)]
pub struct Catalog {
    drill: Machine,
    cable: Machine,
    dynamo: Machine,
}

impl Default for Catalog {
    fn default() -> Self {
        serde_json::from_str(include_str!("../blocks.json")).expect("embedded carrier catalog")
    }
}

impl Catalog {
    pub fn items(&self) -> Vec<ItemDefinition> {
        [
            ("industry:drill", &self.drill),
            ("industry:cable", &self.cable),
            ("industry:dynamo", &self.dynamo),
        ]
        .into_iter()
        .map(|(id, machine)| ItemDefinition {
            id: id.into(),
            name: machine.name.clone(),
            carrier: machine.carrier.clone(),
            max_stack_size: 64,
            max_damage: None,
            weapon: false,
            attack_damage_modifier: None,
            attack_speed_modifier: None,
            equippable_slot: None,
            crafting_ingredient: None,
            physical_profile: None,
        })
        .collect()
    }
}

pub fn position([x, y, z]: Pos) -> BlockPosition {
    BlockPosition { x, y, z }
}

fn faces([x, y, z]: Pos) -> [Pos; 6] {
    [
        [x + 1, y, z], [x - 1, y, z], [x, y + 1, z],
        [x, y - 1, z], [x, y, z + 1], [x, y, z - 1],
    ]
}

fn coords(fact: &WorldBlockFacts) -> Pos {
    [fact.at.x, fact.at.y, fact.at.z]
}

fn name(blocks: &[WorldBlockFacts], pos: Pos) -> Option<&str> {
    blocks.iter().find(|b| coords(b) == pos)?.block.as_deref()
}

/// Only commissioning searches, one breadth layer per native block query.
/// 20 cable cells have at most 100 unexplored faces, under the 128-cell bound.
/// A dedicated dynamo belongs to this district; two drills cannot spend it.
const MAX_CABLES: usize = 20;

pub struct Search {
    drill: Pos,
    parents: BTreeMap<Pos, Pos>,
    cables: usize,
}

impl Search {
    pub fn new(drill: Pos) -> Self {
        Self { drill, parents: BTreeMap::from([(drill, drill)]), cables: 0 }
    }

    fn expand(&mut self, at: Pos, next: &mut Vec<BlockPosition>) {
        for p in faces(at) {
            if Field::at(p) == Field::at(self.drill)
                && let std::collections::btree_map::Entry::Vacant(entry) = self.parents.entry(p)
            {
                entry.insert(at);
                next.push(position(p));
            }
        }
    }

    pub fn begin(&mut self) -> Vec<BlockPosition> {
        let mut next = vec![position(self.drill)];
        self.expand(self.drill, &mut next);
        next
    }

    pub fn step(&mut self, catalog: &Catalog, blocks: &[WorldBlockFacts]) -> Result<Layer, &'static str> {
        let mut next = Vec::new();
        for b in blocks {
            let mut p = coords(b);
            let id = b.block.as_deref();
            if p == self.drill {
                if id != Some(&catalog.drill.carrier) {
                    return Err("Stand on the rotary drill.");
                }
            } else if id == Some(&catalog.dynamo.carrier) && self.parents[&p] != self.drill {
                let mut path = vec![p];
                while p != self.drill {
                    p = self.parents[&p];
                    path.push(p);
                }
                path.reverse();
                return Ok(Layer::Connected(path));
            } else if id == Some(&catalog.cable.carrier) && self.cables < MAX_CABLES {
                self.cables += 1;
                self.expand(p, &mut next);
            }
        }
        if next.is_empty() {
            return Err("No dynamo found. Connect 1–20 insulated cables inside this 32×32 district.");
        }
        Ok(Layer::Frontier(next))
    }
}

pub enum Layer {
    Frontier(Vec<BlockPosition>),
    Connected(Vec<Pos>),
}

/// The path is a plan, not authority. Sample the complete route, host rock,
/// separator and water in a single live snapshot before any powered decision.
pub fn points(vein: &Vein, path: Option<&[Pos]>) -> Vec<BlockPosition> {
    let mut points = BTreeSet::from(vein.samples());
    if let Some(path) = path {
        points.extend(path.iter().copied());
        points.extend(faces(path[0]));
        points.extend(faces(path[path.len() - 1]));
    }
    points.into_iter().map(position).collect()
}

pub struct Circuit {
    pub rock: bool,
    pub drill: bool,
    pub connected: bool,
    pub flow: bool,
    pub separator: bool,
}

impl Circuit {
    pub fn read(catalog: &Catalog, vein: &Vein, path: Option<&[Pos]>, blocks: &[WorldBlockFacts]) -> Self {
        let rock = vein.samples().iter().any(|p| matches!(name(blocks, *p),
            Some("minecraft:deepslate" | "minecraft:stone" | "minecraft:tuff" | "minecraft:granite"
                | "minecraft:diorite" | "minecraft:andesite" | "minecraft:calcite")));
        let mut result = Self { rock, drill: false, connected: false, flow: false, separator: false };
        if let Some([drill, cable @ .., dynamo]) = path {
            result.drill = name(blocks, *drill) == Some(&catalog.drill.carrier);
            result.connected = result.drill && !cable.is_empty()
                && name(blocks, *dynamo) == Some(&catalog.dynamo.carrier)
                && cable.iter().all(|p| name(blocks, *p) == Some(&catalog.cable.carrier));
            result.separator = faces(*drill).iter().any(|p| name(blocks, *p) == Some("minecraft:blast_furnace"));
            let adjacent = faces(*dynamo);
            result.flow = blocks.iter().any(|b| {
                b.block.as_deref() == Some("minecraft:water") && adjacent.contains(&coords(b))
                    && b.properties.iter().any(|p| p.key == "level" && p.value != "0")
            });
        }
        result
    }
}
