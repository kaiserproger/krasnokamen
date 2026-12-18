//! Bee pollination, hive custody and harvesting on the native tick owner.
//! Save keys and metadata verified against the 26.1.2 Bee/BeehiveBlockEntity bytecode.
use crate::boundary::{BlockPos, ChangeSet};
use crate::config::CoreError;
use crate::entities::EntitySlot;
use crate::tick::{TickSampler, TickState};
use mc_data::entity_data_value::EntityDataValue;
use mc_data::{Identifier, ItemStack};
use mc_domain::{EntityId, Hand};
use mc_nbt::{ListTag, Tag};
use mc_physics::{Aabb, BlockSampler, EntityBody, PhysicsConfig, Vec3, mth};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

static BEE_TYPE: std::sync::LazyLock<Option<u32>> =
    std::sync::LazyLock::new(|| crate::piglin::type_id_of("minecraft:bee"));

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BeeState {
    #[serde(with = "position_serde")]
    pub hive: Option<BlockPos>,
    #[serde(with = "position_serde")]
    pub flower: Option<BlockPos>,
    pub nectar: bool,
    pub stung: bool,
    pub anger_end: i64,
    pub angry_at: Option<uuid::Uuid>,
    pub pollination: u32,
    pub ticks_since_pollination: u32,
    pub cannot_enter: u32,
    pub crops: u32,
    pub sting_ticks: u32,
    #[serde(skip)]
    pub search_cooldown_until: u64,
}
impl BeeState {
    fn validate(&self) -> Result<(), &'static str> {
        if self.ticks_since_pollination > i32::MAX as u32 || self.cannot_enter > i32::MAX as u32 {
            return Err("Bee: timers expected nonnegative int");
        }
        if self.pollination > 400 {
            return Err("Bee.krasnokamen:BeePollinationTicks: expected 0..=400");
        }
        if self.crops > 10 {
            return Err("Bee.CropsGrownSincePollination: expected 0..=10");
        }
        if self.sting_ticks > 1200 {
            return Err("Bee.sting_ticks: expected 0..=1200");
        }
        Ok(())
    }
}
pub(crate) fn deserialize<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<Box<BeeState>>, D::Error> {
    let value = Option::<BeeState>::deserialize(d)?;
    if let Some(v) = &value {
        v.validate().map_err(serde::de::Error::custom)?;
    }
    Ok(value.map(Box::new))
}

pub(crate) mod position_serde {
    use super::*;
    pub fn serialize<S: serde::Serializer>(p: &Option<BlockPos>, s: S) -> Result<S::Ok, S::Error> {
        p.map(|p| [p.x, p.y, p.z]).serialize(s)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> Result<Option<BlockPos>, D::Error> {
        Ok(Option::<[i32; 3]>::deserialize(d)?.map(|[x, y, z]| BlockPos { x, y, z }))
    }
}
pub(crate) fn field<'a>(
    fields: &'a [(String, Tag)],
    key: &str,
) -> Result<Option<&'a Tag>, CoreError> {
    let mut values = fields.iter().filter(|(name, _)| name == key);
    let value = values.next().map(|(_, value)| value);
    if values.next().is_some() {
        return Err(fail(key, "duplicate field"));
    }
    Ok(value)
}
pub(crate) fn fail(key: &str, message: &str) -> CoreError {
    CoreError::Storage(format!("{key}: {message}"))
}
pub(crate) fn position(tag: &Tag, key: &str) -> Result<BlockPos, CoreError> {
    match tag {
        Tag::IntArray(v) if v.len() == 3 => Ok(BlockPos {
            x: v[0],
            y: v[1],
            z: v[2],
        }),
        _ => Err(fail(key, "expected three-int position")),
    }
}
pub(crate) fn pos_tag(p: BlockPos) -> Tag {
    Tag::IntArray(vec![p.x, p.y, p.z])
}
pub(crate) fn uuid(tag: &Tag, key: &str) -> Result<uuid::Uuid, CoreError> {
    let Tag::IntArray(words) = tag else {
        return Err(fail(key, "expected four-int UUID"));
    };
    if words.len() != 4 {
        return Err(fail(key, "expected four-int UUID"));
    }
    let mut bytes = [0; 16];
    for (out, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        out.copy_from_slice(&word.to_be_bytes());
    }
    Ok(uuid::Uuid::from_bytes(bytes))
}
fn integer(fields: &[(String, Tag)], key: &str, default: i32) -> Result<i32, CoreError> {
    match field(fields, key)? {
        None => Ok(default),
        Some(Tag::Int(v)) if *v >= 0 => Ok(*v),
        _ => Err(fail(key, "expected nonnegative int")),
    }
}
fn boolean(fields: &[(String, Tag)], key: &str) -> Result<bool, CoreError> {
    match field(fields, key)? {
        None => Ok(false),
        Some(Tag::Byte(v @ (0 | 1))) => Ok(*v != 0),
        _ => Err(fail(key, "expected boolean byte")),
    }
}
pub(crate) fn from_fields(fields: &[(String, Tag)]) -> Result<BeeState, CoreError> {
    let mut value = BeeState {
        hive: field(fields, "hive_pos")?
            .map(|t| position(t, "Bee.hive_pos"))
            .transpose()?,
        flower: field(fields, "flower_pos")?
            .map(|t| position(t, "Bee.flower_pos"))
            .transpose()?,
        nectar: boolean(fields, "HasNectar")?,
        stung: boolean(fields, "HasStung")?,
        ticks_since_pollination: integer(fields, "TicksSincePollination", 0)? as u32,
        pollination: integer(fields, "krasnokamen:BeePollinationTicks", 0)? as u32,
        cannot_enter: integer(fields, "CannotEnterHiveTicks", 0)? as u32,
        crops: integer(fields, "CropsGrownSincePollination", 0)? as u32,
        anger_end: match field(fields, "anger_end_time")? {
            None => -1,
            Some(Tag::Long(v)) => *v,
            _ => return Err(fail("Bee.anger_end_time", "expected long")),
        },
        angry_at: field(fields, "angry_at")?
            .map(|t| uuid(t, "Bee.angry_at"))
            .transpose()?,
        ..Default::default()
    };
    if let Some(tag) = field(fields, "krasnokamen:BeeStingTicks")? {
        let Tag::Int(ticks) = tag else {
            return Err(fail("Bee.sting_ticks", "expected int"));
        };
        value.sting_ticks =
            u32::try_from(*ticks).map_err(|_| fail("Bee.sting_ticks", "expected 0..=1200"))?;
    }
    value.validate().map_err(|e| fail("Bee", e))?;
    Ok(value)
}
pub(crate) fn from_record(
    record: &mc_data::entity_nbt::VanillaEntity,
) -> Result<Option<BeeState>, CoreError> {
    if record.id == "minecraft:bee" {
        from_fields(&record.extra_fields).map(Some)
    } else {
        Ok(None)
    }
}
pub(crate) fn to_fields(value: &BeeState) -> Vec<(String, Tag)> {
    let mut fields = vec![
        ("HasNectar".into(), Tag::Byte(i8::from(value.nectar))),
        ("HasStung".into(), Tag::Byte(i8::from(value.stung))),
        (
            "TicksSincePollination".into(),
            Tag::Int(value.ticks_since_pollination as i32),
        ),
        (
            "CannotEnterHiveTicks".into(),
            Tag::Int(value.cannot_enter as i32),
        ),
        (
            "CropsGrownSincePollination".into(),
            Tag::Int(value.crops as i32),
        ),
        ("anger_end_time".into(), Tag::Long(value.anger_end)),
        (
            "krasnokamen:BeeStingTicks".into(),
            Tag::Int(value.sting_ticks as i32),
        ),
        (
            "krasnokamen:BeePollinationTicks".into(),
            Tag::Int(value.pollination as i32),
        ),
    ];
    if let Some(p) = value.hive {
        fields.push(("hive_pos".into(), pos_tag(p)));
    }
    if let Some(p) = value.flower {
        fields.push(("flower_pos".into(), pos_tag(p)));
    }
    if let Some(id) = value.angry_at {
        fields.push((
            "angry_at".into(),
            crate::special_mobs::persistence::uuid_tag(id),
        ));
    }
    fields
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Occupant {
    data: Vec<(String, Tag)>,
    ticks: i32,
    minimum: i32,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Hive {
    bees: Vec<Occupant>,
    flower: Option<BlockPos>,
    // Accepted item placement is persisted after its block write reaches the world.
    pending_placement: bool,
}
pub(crate) type Hives = BTreeMap<(i32, i32, i32), Hive>;
fn key(p: BlockPos) -> (i32, i32, i32) {
    (p.x, p.y, p.z)
}
impl Hive {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, CoreError> {
        let mut input = bytes;
        let tag = mc_nbt::read_network(&mut input).map_err(|e| fail("Beehive", &e.to_string()))?;
        if !input.is_empty() {
            return Err(fail("Beehive", "trailing NBT bytes"));
        }
        let Tag::Compound(fields) = tag else {
            return Err(fail("Beehive", "expected compound"));
        };
        let mut hive = Hive {
            flower: field(&fields, "flower_pos")?
                .map(|t| position(t, "Beehive.flower_pos"))
                .transpose()?,
            ..Default::default()
        };
        field(&fields, "bees")?;
        if let Some((_, tag)) = fields.into_iter().find(|(name, _)| name == "bees") {
            hive.bees = occupants_from_tag(tag)?;
        }
        Ok(hive)
    }
    fn encode(&self, pos: BlockPos) -> Vec<u8> {
        let mut fields = vec![
            (
                "id".into(),
                Tag::String(
                    mc_data::block_entity_kinds::BlockEntityKind::Beehive
                        .vanilla_id()
                        .into(),
                ),
            ),
            ("x".into(), Tag::Int(pos.x)),
            ("y".into(), Tag::Int(pos.y)),
            ("z".into(), Tag::Int(pos.z)),
            ("bees".into(), occupants_tag(&self.bees)),
        ];
        if let Some(p) = self.flower {
            fields.push(("flower_pos".into(), pos_tag(p)));
        }
        let mut bytes = Vec::new();
        mc_nbt::write_network(&mut bytes, &Tag::Compound(fields)).expect("hive NBT");
        bytes
    }
}
fn occupants_from_tag(tag: Tag) -> Result<Vec<Occupant>, CoreError> {
    let Tag::List(list) = tag else {
        return Err(fail("Beehive.bees", "expected compound list"));
    };
    if list.elements.len() > 3 {
        return Err(fail("Beehive.bees", "expected at most three occupants"));
    }
    let mut bees = Vec::with_capacity(list.elements.len());
    for tag in list.elements {
        let Tag::Compound(fields) = tag else {
            return Err(fail("Beehive.bees", "expected compound occupant"));
        };
        let Some(Tag::Compound(data)) = field(&fields, "entity_data")? else {
            return Err(fail("Beehive.bees.entity_data", "expected compound"));
        };
        if field(data, "id")? != Some(&Tag::String("minecraft:bee".into())) {
            return Err(fail(
                "Beehive.bees.entity_data.id",
                "expected minecraft:bee",
            ));
        }
        from_fields(data)?;
        hive_image(data)?;
        crate::golden_dandelion::from_fields(data)?;
        if let Some(tag) = field(data, "Health")?
            && !matches!(tag, Tag::Float(value) if value.is_finite() && *value > 0.0)
        {
            return Err(fail(
                "Beehive.bees.entity_data.Health",
                "expected positive finite float",
            ));
        }
        let ticks = integer(&fields, "ticks_in_hive", -1)?;
        let minimum = integer(&fields, "min_ticks_in_hive", -1)?;
        if ticks < 0 || minimum < 0 {
            return Err(fail("Beehive.bees", "missing occupation timers"));
        }
        let (_, Tag::Compound(data)) = fields
            .into_iter()
            .find(|(name, _)| name == "entity_data")
            .expect("validated entity_data")
        else {
            unreachable!("validated compound")
        };
        bees.push(Occupant {
            data,
            ticks,
            minimum,
        });
    }
    Ok(bees)
}

fn item_component(stack: &ItemStack, name: &str) -> Result<Option<Tag>, CoreError> {
    let mut values = stack
        .extended()
        .preserved_components
        .iter()
        .filter(|component| component.name == name);
    let Some(component) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(fail(name, "duplicate component"));
    }
    let mut input = component.value.as_slice();
    let tag =
        mc_nbt::read_network_value(&mut input).map_err(|error| fail(name, &error.to_string()))?;
    if !input.is_empty() {
        return Err(fail(name, "trailing NBT bytes"));
    }
    Ok(Some(tag))
}

/// Native block-entity image of this position as stored with its chunk.
fn stored_image(state: &TickState, pos: BlockPos) -> Option<&Vec<u8>> {
    state
        .world
        .chunk(crate::boundary::ChunkPos {
            x: pos.x.div_euclid(16),
            z: pos.z.div_euclid(16),
        })?
        .block_entities
        .get(&pos)
}

/// Loot must use the owner image, not a chunk image whose occupation clock is older.
pub(crate) fn loot_image(state: &TickState, pos: BlockPos) -> Option<Vec<u8>> {
    honey(state, pos)?;
    state
        .hives
        .get(&key(pos))
        .map(|hive| hive.encode(pos))
        .or_else(|| stored_image(state, pos).cloned())
}

/// Read the same owner image that break custody consumes, before its removal.
pub(crate) fn inhabited_bees(state: &TickState, pos: BlockPos) -> Result<Option<usize>, CoreError> {
    if honey(state, pos).is_none() {
        return Ok(None);
    }
    if let Some(hive) = state.hives.get(&key(pos)) {
        return Ok(Some(hive.bees.len()));
    }
    stored_image(state, pos)
        .map(|bytes| Hive::decode(bytes).map(|hive| hive.bees.len()))
        .transpose()
        .map(|count| Some(count.unwrap_or(0)))
}

/// A broken owner transfers to the first carrying item, or releases its bees.
/// Normalize loot cardinality instead of trusting generated component payloads.
pub(crate) fn break_custody(
    state: &mut TickState,
    pos: BlockPos,
    drops: &mut Vec<ItemStack>,
) -> Result<(), CoreError> {
    if honey(state, pos).is_none() {
        return Ok(());
    }
    let fallback = if state.hives.contains_key(&key(pos)) {
        None
    } else {
        stored_image(state, pos)
            .map(|bytes| Hive::decode(bytes))
            .transpose()?
    };
    let empty = Hive::default();
    let hive = state
        .hives
        .get(&key(pos))
        .or(fallback.as_ref())
        .unwrap_or(&empty);
    // Validate retained images before any item/owner/entity mutation.
    for occupant in &hive.bees {
        from_fields(&occupant.data)?;
        if let Some(image) = hive_image(&occupant.data)? {
            crate::dimensions::recovery::validate_entity(state, 0, &image)?;
        }
    }
    let first = drops.iter().position(|stack| {
        stack.count > 0
            && stack
                .extended()
                .preserved_components
                .iter()
                .any(|component| component.name == "minecraft:bees")
    });
    let mut value = Vec::new();
    if first.is_some() {
        mc_nbt::write_network_value(&mut value, &occupants_tag(&hive.bees))
            .map_err(|error| fail("Beehive.bees", &error.to_string()))?;
    }
    let mut remainder = None;
    for (index, stack) in drops.iter_mut().enumerate() {
        if stack
            .extended()
            .preserved_components
            .iter()
            .any(|component| component.name == "minecraft:bees")
        {
            stack
                .extended_mut()
                .preserved_components
                .retain(|component| component.name != "minecraft:bees");
        }
        if Some(index) == first {
            if stack.count > 1 {
                let mut extra = stack.clone();
                extra.count -= 1;
                remainder = Some(extra);
                stack.count = 1;
            }
            stack.extended_mut().preserved_components.push(
                mc_data::item_stack::PreservedItemComponent {
                    name: "minecraft:bees".into(),
                    value: std::mem::take(&mut value),
                    baseline: None,
                },
            );
        }
    }
    if let Some(stack) = remainder {
        drops.push(stack);
    }
    let hive = state
        .hives
        .remove(&key(pos))
        .or(fallback)
        .unwrap_or_default();
    state.world.set_opaque_block_entity(pos, None);
    state.opaque_changes.push((pos, None));
    if first.is_none() {
        let mut changes = ChangeSet {
            entities_spawned: std::mem::take(&mut state.hostile.spawned),
            ..Default::default()
        };
        for occupant in &hive.bees {
            release(state, pos, occupant, Release::Broken, &mut changes);
        }
        state.hostile.spawned = changes.entities_spawned;
    }
    Ok(())
}

fn occupants_tag(bees: &[Occupant]) -> Tag {
    Tag::List(ListTag {
        element_type: 10,
        elements: bees
            .iter()
            .map(|bee| {
                Tag::Compound(vec![
                    ("entity_data".into(), Tag::Compound(bee.data.clone())),
                    ("ticks_in_hive".into(), Tag::Int(bee.ticks)),
                    ("min_ticks_in_hive".into(), Tag::Int(bee.minimum)),
                ])
            })
            .collect(),
    })
}

/// Restore the exact pre-debit stack accepted by merge. Validate before mutation.
pub(crate) fn place_from_item(
    state: &mut TickState,
    intent: &crate::intent::Intent,
) -> Result<(), CoreError> {
    let crate::intent::IntentKind::PlaceBlock {
        pos,
        state: block_id,
    } = intent.kind
    else {
        return Ok(());
    };
    let Some(block) = state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(block_id))
    else {
        return Ok(());
    };
    if !matches!(block.block.id.path(), "beehive" | "bee_nest") {
        return Ok(());
    }
    let Some(claim) = intent
        .footprint
        .inv
        .iter()
        .find(|claim| claim.owner == intent.actor)
    else {
        return Ok(());
    };
    let stack = state
        .players
        .get(&claim.owner)
        .and_then(|player| player.inventory.slots.get(usize::from(claim.slot)))
        .ok_or_else(|| fail("Beehive", "missing accepted placement stack"))?;
    let bees = item_component(stack, "minecraft:bees")?
        .map(occupants_from_tag)
        .transpose()?
        .unwrap_or_default();
    let mut placed_id = block_id;
    if let Some(tag) = item_component(stack, "minecraft:block_state")? {
        let Tag::Compound(fields) = tag else {
            return Err(fail("minecraft:block_state", "expected compound"));
        };
        if let Some(tag) = field(&fields, "honey_level")? {
            let Tag::String(level) = tag else {
                return Err(fail(
                    "minecraft:block_state.honey_level",
                    "expected string 0..=5",
                ));
            };
            if !matches!(level.as_str(), "0" | "1" | "2" | "3" | "4" | "5") {
                return Err(fail(
                    "minecraft:block_state.honey_level",
                    "expected string 0..=5",
                ));
            }
            let mut props = block.properties.clone();
            let property = props
                .iter_mut()
                .find(|(name, _)| name == "honey_level")
                .expect("hive honey property");
            property.1 = level.clone();
            placed_id = state
                .registry
                .blocks
                .by_name_and_props(&block.block.id, &props)
                .expect("hive honey state")
                .0;
        }
    }
    let write = state
        .merge_block_writes
        .iter_mut()
        .rev()
        .find(|(p, _)| *p == pos)
        .ok_or_else(|| fail("Beehive", "missing accepted placement write"))?;
    write.1 = placed_id;
    state.hives.insert(
        key(pos),
        Hive {
            bees,
            flower: None,
            pending_placement: true,
        },
    );
    Ok(())
}
pub(crate) fn decode_chunk(
    hives: &Hives,
    registry: &crate::registry::CoreRegistry,
    chunk: &mc_world::Chunk,
) -> Result<crate::tick::CellRecords<Hive>, CoreError> {
    let mut decoded = Vec::new();
    for (p, bytes) in &chunk.block_entities {
        let is_hive = chunk
            .get_block(p.x.rem_euclid(16) as u8, p.y, p.z.rem_euclid(16) as u8)
            .and_then(|id| registry.blocks.by_id(id))
            .is_some_and(|b| matches!(b.block.id.path(), "beehive" | "bee_nest"));
        if is_hive && !hives.contains_key(&key(*p)) {
            decoded.push((key(*p), Hive::decode(bytes)?));
        }
    }
    Ok(decoded)
}
fn persist(state: &mut TickState, pos: BlockPos, hive: &Hive) {
    let bytes = hive.encode(pos);
    state
        .world
        .set_opaque_block_entity(pos, Some(bytes.clone()));
    state.opaque_changes.push((pos, Some(bytes)));
}
pub(crate) fn checkpoint(state: &mut TickState) {
    let hives = std::mem::take(&mut state.hives);
    for (&(x, y, z), hive) in &hives {
        if hive.pending_placement
            && let Some((_, block)) = state
                .merge_block_writes
                .iter()
                .rev()
                .find(|(pos, _)| *pos == BlockPos { x, y, z })
        {
            // Checkpoint can adopt accepted placement before bees::run.
            state.world.set_block(x, y, z, *block);
        }
        state.world.set_opaque_block_entity(
            BlockPos { x, y, z },
            Some(hive.encode(BlockPos { x, y, z })),
        );
    }
    state.hives = hives;
}
pub(crate) fn block(state: &TickState, p: BlockPos) -> Option<&mc_world::BlockState> {
    state
        .registry
        .blocks
        .by_id(mc_world::BlockStateId(state.world.block_at(p.x, p.y, p.z)?))
}
fn honey(state: &TickState, p: BlockPos) -> Option<u8> {
    let b = block(state, p)?;
    if !matches!(b.block.id.path(), "beehive" | "bee_nest") {
        return None;
    }
    b.properties
        .iter()
        .find(|(k, _)| k == "honey_level")?
        .1
        .parse()
        .ok()
}
pub(crate) fn property(state: &TickState, p: BlockPos, name: &str, value: &str) -> Option<u32> {
    let b = block(state, p)?;
    let mut properties = b.properties.clone();
    properties.iter_mut().find(|(k, _)| k == name)?.1 = value.to_owned();
    state
        .registry
        .blocks
        .by_name_and_props(&b.block.id, &properties)
        .map(|id| id.0)
}
pub(crate) fn centre(p: BlockPos) -> [f64; 3] {
    [
        f64::from(p.x) + 0.5,
        f64::from(p.y) + 0.5,
        f64::from(p.z) + 0.5,
    ]
}
pub(crate) fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

struct Flight<'a> {
    sampler: TickSampler<'a>,
    bounds: Aabb,
    goal: Option<BlockPos>,
}

impl BlockSampler for Flight<'_> {
    fn material_at(&self, x: i32, y: i32, z: i32) -> mc_physics::BlockMaterial {
        self.sampler.material_at(x, y, z)
    }

    fn max_collision_box_y(&self) -> u8 {
        self.sampler.max_collision_box_y()
    }

    fn collision_boxes_at(
        &self,
        x: i32,
        y: i32,
        z: i32,
        emit: &mut dyn FnMut(mc_physics::BlockCollisionBox),
    ) {
        if self.goal != Some(BlockPos { x, y, z }) {
            self.sampler.collision_boxes_at(x, y, z, emit);
        }
    }
}

impl<'a> Flight<'a> {
    fn new(state: &'a TickState, slot: EntitySlot) -> Self {
        let body = state.entities.body(slot);
        Self {
            sampler: TickSampler {
                world: &state.world,
                registry: &state.registry,
            },
            bounds: Aabb {
                half_width: body.half_width,
                height: body.height,
            },
            goal: None,
        }
    }

    // One linear segment, not three axis moves: two clear endpoints can still
    // clip a corner. Use the physics kernel's first-impact sweep in blocks/tick.
    fn sweep(&self, from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
        let body = EntityBody {
            position: Vec3::new(from[0], from[1], from[2]),
            velocity: Vec3::new(to[0] - from[0], to[1] - from[1], to[2] - from[2]),
            aabb: self.bounds,
            on_ground: false,
        };
        let config = PhysicsConfig {
            tick_seconds: 1.0,
            gravity: 0.0,
            air_drag: 1.0,
            water_drag: 1.0,
            water_buoyancy: 0.0,
            step_height: 0.0,
            stop_on_solid: true,
            ..PhysicsConfig::default()
        };
        let end = mc_physics::step_entity(body, self, config).body.position;
        [end.x, end.y, end.z]
    }

    // Interaction only: a nest or flowering leaves are themselves solid.
    // Ignore just that block, never either side of a sealed diagonal corner.
    fn reaches(mut self, from: [f64; 3], cell: BlockPos) -> bool {
        self.goal = Some(cell);
        let end = centre(cell);
        distance(self.sweep(from, end), end) <= 1e-14
    }

    // Only after impact, probe the current tangent and nearby parallel lanes.
    // Both legs must fit. Fly just one leg this tick, never the diagonal
    // shortcut through the obstacle. No volume search or retained path.
    fn detour(&self, from: [f64; 3], target: [f64; 3]) -> Option<[f64; 3]> {
        let ahead = toward(from, target, 2.0);
        let min_progress = distance(from, ahead) * 0.25;
        for offset in [0, 1, -1, 2, -2] {
            for axis in [1, 0, 2] {
                let mut across = ahead;
                across[axis] = from[axis];
                if distance(from, across) < min_progress {
                    continue;
                }
                let mut side = from;
                if offset != 0 {
                    let half = if axis == 1 {
                        self.bounds.height * 0.5
                    } else {
                        0.0
                    };
                    let lane = from[axis] + half - 0.5;
                    let base = if offset > 0 {
                        lane.floor()
                    } else {
                        lane.ceil()
                    };
                    side[axis] = base + 0.5 - half + f64::from(offset);
                }
                if offset != 0 && distance(self.sweep(from, side), side) > 1e-14 {
                    continue;
                }
                across[axis] = side[axis];
                if distance(self.sweep(side, across), across) <= 1e-14 {
                    return Some(if offset == 0 { across } else { side });
                }
            }
        }
        None
    }
}

fn toward(from: [f64; 3], to: [f64; 3], limit: f64) -> [f64; 3] {
    let d = distance(from, to);
    if d <= limit * limit {
        return to;
    }
    let scale = limit / d.sqrt();
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * scale)
}

pub(crate) fn fly(state: &mut TickState, slot: EntitySlot, target: [f64; 3]) {
    const STEP: f64 = 0.15;
    let p = state.entities.pos(slot);
    if distance(p, target) > 0.0001 {
        let flight = Flight::new(state, slot);
        let wanted = toward(p, target, STEP);
        let mut next = flight.sweep(p, wanted);
        if distance(next, wanted) > 1e-14
            && (distance(next, target) > 4.0
                || !Flight::new(state, slot).reaches(
                    next,
                    BlockPos {
                        x: target[0].floor() as i32,
                        y: target[1].floor() as i32,
                        z: target[2].floor() as i32,
                    },
                ))
            && let Some(waypoint) = flight.detour(p, target)
        {
            next = toward(p, waypoint, STEP);
        }
        let contact = |to| crate::tick::solid_contact::flight_step(state, slot, to, &flight);
        let clipped = contact(next);
        if clipped != next && distance(p, target) > 2.0 {
            // Fly over a body that blocks the route. Hold the cleared height
            // until the descending step fits; never rise through the ceiling.
            let level = [next[0], p[1], next[2]];
            next = if next[1] != p[1]
                && level != p
                && contact(level) == level
                && distance(flight.sweep(p, level), level) <= 1e-14
            {
                level
            } else {
                contact(flight.sweep(p, [p[0], p[1] + STEP, p[2]]))
            };
        } else {
            next = clipped;
        }
        if next != p {
            state.entities.set_pos(slot, next);
            state.entities.set_ground(slot, false);
            // Goal flight owns motion instead of wandering. Face the actual
            // swept step, keeping the last heading while rising or hovering.
            if next[0] != p[0] || next[2] != p[2] {
                let yaw = mth::atan2(p[0] - next[0], next[2] - p[2]) as f32 * mth::RAD_TO_DEG;
                state.entities.set_rot(slot, yaw, 0.0);
            }
        }
    }
    state.entities.set_vel(slot, [0.0; 3]);
}
fn nearby(
    state: &TickState,
    p: [f64; 3],
    accept: impl Fn(&mc_world::BlockState) -> bool,
) -> Option<BlockPos> {
    let origin = BlockPos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    };
    let mut result = None;
    let mut best = f64::INFINITY;
    for x in origin.x - 8..=origin.x + 8 {
        for y in origin.y - 4..=origin.y + 4 {
            for z in origin.z - 8..=origin.z + 8 {
                let cell = BlockPos { x, y, z };
                let d = distance(p, centre(cell));
                if d < best && block(state, cell).is_some_and(&accept) {
                    best = d;
                    result = Some(cell);
                }
            }
        }
    }
    result
}
/// Vanilla bee attraction: the 26.1.2 bee_attractive tag members, minus
/// waterlogged flowers and minus tall-flower upper halves (attractsBees).
fn flower_state(b: &mc_world::BlockState) -> bool {
    // Waterlogged flowers do not attract bees.
    if b.properties
        .iter()
        .any(|(key, value)| key == "waterlogged" && value == "true")
    {
        return false;
    }
    // Tall flowers attract only at their lower half (upper half excluded).
    if matches!(
        b.block.id.path(),
        "sunflower" | "lilac" | "rose_bush" | "peony" | "pitcher_plant"
    ) && b
        .properties
        .iter()
        .any(|(key, value)| key == "half" && value == "upper")
    {
        return false;
    }
    flower(b)
}

/// Whether the block at `cell` attracts bees (see [`flower_state`]).
fn flower_at(state: &TickState, cell: BlockPos) -> bool {
    block(state, cell).is_some_and(flower_state)
}

fn nearby_flower(state: &TickState, p: [f64; 3]) -> Option<BlockPos> {
    nearby(state, p, flower_state)
}

/// Block-name leg of bee attraction (full 26.1.2 bee_attractive tag).
/// [`flower_state`] applies the waterlogged/tall-half rules then delegates here.
fn flower(b: &mc_world::BlockState) -> bool {
    matches!(
        b.block.id.path(),
        "dandelion"
            | "open_eyeblossom"
            | "poppy"
            | "blue_orchid"
            | "allium"
            | "azure_bluet"
            | "red_tulip"
            | "orange_tulip"
            | "white_tulip"
            | "pink_tulip"
            | "oxeye_daisy"
            | "cornflower"
            | "lily_of_the_valley"
            | "wither_rose"
            | "torchflower"
            | "sunflower"
            | "lilac"
            | "peony"
            | "rose_bush"
            | "pitcher_plant"
            | "flowering_azalea"
            | "flowering_azalea_leaves"
            | "mangrove_propagule"
            | "cherry_leaves"
            | "pink_petals"
            | "wildflowers"
            | "chorus_flower"
            | "spore_blossom"
            | "cactus_flower"
    )
}
pub(crate) fn initialize(state: &mut TickState, slot: EntitySlot, type_id: u32) {
    if state
        .registry
        .blueprint(type_id)
        .is_some_and(|b| b.name == "minecraft:bee")
    {
        debug_assert!(
            matches!(
                state.entities.body(slot).kind,
                crate::entities::EntityKind::Mob { type_id: kind }
                if kind == type_id
            ),
            "bee component implies the bee mob lane"
        );
        state.entities.row_mut(slot).bee.get_or_insert_with(|| {
            Box::new(BeeState {
                anger_end: -1,
                ..Default::default()
            })
        });
        appearance(state, slot);
    }
}
pub(crate) fn appearance(state: &mut TickState, slot: EntitySlot) {
    if let Some(bee) = state.entities.row(slot).bee.as_ref() {
        let flags = (i8::from(bee.stung) * 4)
            | (i8::from(bee.nectar) * 8)
            | (i8::from(bee.anger_end > state.tick as i64) * 2);
        let anger = bee.anger_end;
        crate::special_mobs::metadata(state, slot, 18, EntityDataValue::Byte(flags));
        crate::special_mobs::metadata(state, slot, 19, EntityDataValue::VarLong(anger));
    }
}
#[derive(Clone, Copy)]
enum Release {
    Broken,
    Delivery,
    Harvest(Option<uuid::Uuid>),
}

fn release(
    state: &mut TickState,
    pos: BlockPos,
    occupant: &Occupant,
    reason: Release,
    changes: &mut ChangeSet,
) -> bool {
    let front = exit_cell(state, pos);
    let open = block(state, front)
        .is_some_and(|b| state.registry.collision_boxes[b.id.0 as usize].is_empty());
    if !open && !matches!(reason, Release::Broken) {
        return false;
    }
    let type_id = (*BEE_TYPE).expect("bee type");
    let image = hive_image(&occupant.data).expect("validated hive image");
    let (lock, child, cooldown) = if let Some(image) = &image {
        let life = &image.state.entity_life;
        (life.age_lock, life.child_ticks, image.breed_cooldown)
    } else {
        let age = match field(&occupant.data, "Age") {
            Ok(Some(Tag::Int(age))) => *age,
            _ => 0,
        };
        (
            crate::golden_dandelion::from_fields(&occupant.data).expect("validated hive age lock"),
            age.min(0).unsigned_abs(),
            age.max(0) as u32,
        )
    };
    // BeehiveBlockEntity.Occupant.updateBeeAge runs before release geometry.
    let elapsed = if lock.locked {
        0
    } else {
        occupant.ticks as u32
    };
    let child = child.saturating_sub(elapsed);
    let cooldown = cooldown.saturating_sub(elapsed);
    let baby = child != 0;
    let (width, height) = mc_blueprint::blueprint_dimensions(
        state.registry.blueprint(type_id).expect("bee blueprint"),
        baby,
        false,
    );
    let mut exit = centre(pos);
    exit[1] -= height * 0.5;
    if open {
        // 26.3 releaseOccupant: the inner face clears the hive by 0.05.
        exit[0] += f64::from(front.x - pos.x) * (0.55 + width);
        exit[2] += f64::from(front.z - pos.z) * (0.55 + width);
    }
    // The front cell may be air above a fence. A broken hive vacates
    // its own cell; an intact one retains custody until the exit clears.
    if !open || !crate::spawn_egg::clear_body(state, exit, width, height) {
        if !matches!(reason, Release::Broken) {
            return false;
        }
        exit[0] = f64::from(pos.x) + 0.5;
        exit[2] = f64::from(pos.z) + 0.5;
    }
    let id = if let Some(mut image) = image {
        let id = state.entities.alloc_id();
        // Vanilla strips occupant UUIDs. The old body may already have a durable
        // checkpoint tombstone; retain its state, never resurrect its identity.
        image.uuid = state.entity_uuid(id).to_string();
        image.pos = exit;
        image.vel = [0.0; 3];
        image.state.entity_life.child_ticks = child;
        image.appearance.baby = baby;
        image.breed_cooldown = cooldown;
        image.state.breed_cooldown = cooldown;
        image.state.love = image.state.love.saturating_sub(occupant.ticks as u32);
        crate::core::restore_entity(state, id.0, &image).expect("validated hive entity recovery");
        id
    } else {
        let id = state.spawn_mob(type_id, exit, 10.0);
        if baby {
            crate::entity_life::make_child(state, id);
        }
        id
    };
    let slot = state.entities.slot_of(id).expect("bee spawned");
    let mut bee = from_fields(&occupant.data).expect("validated hive bee");
    bee.hive = Some(pos);
    if matches!(reason, Release::Delivery) {
        bee.nectar = false;
    }
    bee.crops = 0;
    bee.pollination = 0;
    bee.ticks_since_pollination = 0;
    bee.cannot_enter = 200;
    if let Release::Harvest(Some(target)) = reason {
        bee.angry_at = Some(target);
        bee.anger_end = state.tick.saturating_add(600) as i64;
    }
    let (body, row) = state.entities.parts_mut(slot);
    if let Ok(Some(Tag::Float(health))) = field(&occupant.data, "Health") {
        row.health = *health;
    }
    row.entity_life.age_lock = lock;
    row.entity_life.child_ticks = child;
    row.breed_cooldown = cooldown;
    row.bee = Some(Box::new(bee));
    row.persistent = true;
    crate::entity_life::restore_appearance(body, row);
    appearance(state, slot);
    changes.entities_spawned.push(id);
    true
}
fn hive_image(fields: &[(String, Tag)]) -> Result<Option<crate::journal::ReplayEntity>, CoreError> {
    let Some(tag) = field(fields, "krasnokamen:HiveEntity")? else {
        return Ok(None);
    };
    let Tag::String(json) = tag else {
        return Err(fail(
            "Beehive.krasnokamen:HiveEntity",
            "expected entity image string",
        ));
    };
    let image: crate::journal::ReplayEntity = serde_json::from_str(json)
        .map_err(|e| fail("Beehive.krasnokamen:HiveEntity", &e.to_string()))?;
    let bee_type = mc_data::entity_types::entity_type_contract_26_1_2_by_protocol_id(image.type_id)
        .is_some_and(|c| c.name == "minecraft:bee");
    if !bee_type
        || image.state.bee.is_none()
        || !image.alive
        || image.item.is_some()
        || image.projectile.is_some()
        || !image.health.is_finite()
        || image.health <= 0.0
        || uuid::Uuid::parse_str(&image.uuid).is_err()
    {
        return Err(fail(
            "Beehive.krasnokamen:HiveEntity",
            "expected live bee image",
        ));
    }
    let bee = image.state.bee.as_ref().expect("validated variant");
    let vanilla = from_fields(fields)?;
    if bee.nectar != vanilla.nectar || bee.stung != vanilla.stung || bee.flower != vanilla.flower {
        return Err(fail(
            "Beehive.krasnokamen:HiveEntity",
            "native/vanilla bee data mismatch",
        ));
    }
    Ok(Some(image))
}
fn exit_cell(state: &TickState, pos: BlockPos) -> BlockPos {
    let facing = block(state, pos)
        .and_then(|b| b.properties.iter().find(|(k, _)| k == "facing"))
        .map(|(_, v)| v.as_str())
        .unwrap_or("south");
    let (dx, dz) = match facing {
        "north" => (0, -1),
        "west" => (-1, 0),
        "east" => (1, 0),
        _ => (0, 1),
    };
    BlockPos {
        x: pos.x + dx,
        y: pos.y,
        z: pos.z + dz,
    }
}

fn grow(
    state: &mut TickState,
    slot: EntitySlot,
    bee: &mut BeeState,
    writes: &mut Vec<(BlockPos, u32)>,
) {
    if bee.crops >= 10 || !state.tick.is_multiple_of(20) {
        return;
    }
    let p = state.entities.pos(slot);
    for dy in 1..=2 {
        let cell = BlockPos {
            x: p[0].floor() as i32,
            y: p[1].floor() as i32 - dy,
            z: p[2].floor() as i32,
        };
        let Some(b) = block(state, cell) else {
            continue;
        };
        if !matches!(
            b.block.id.path(),
            "wheat" | "carrots" | "potatoes" | "beetroots" | "melon_stem" | "pumpkin_stem"
        ) {
            continue;
        }
        let Some(age) = b
            .properties
            .iter()
            .find(|(k, _)| k == "age")
            .and_then(|(_, v)| v.parse::<u8>().ok())
        else {
            continue;
        };
        let maximum = if b.block.id.path() == "beetroots" {
            3
        } else {
            7
        };
        if age < maximum
            && let Some(next) = property(state, cell, "age", &(age + 1).to_string())
            && crate::farming::irrigation::Growth::plan(state, cell, &[(cell, next)])
                .is_some_and(|growth| growth.pay(state, Some(writes)))
        {
            state.world.set_block(cell.x, cell.y, cell.z, next);
            writes.push((cell, next));
            bee.crops += 1;
        }
    }
}
pub(crate) fn run(
    state: &mut TickState,
    writes: &mut Vec<(BlockPos, u32)>,
    changes: &mut ChangeSet,
) {
    let mut hives = std::mem::take(&mut state.hives);
    hives.retain(|&(x, y, z), hive| {
        let p = BlockPos { x, y, z };
        if !state
            .world
            .is_block_active(x.div_euclid(16), z.div_euclid(16))
        {
            return true;
        }
        let level = honey(state, p);
        if level.is_none() {
            for occupant in &hive.bees {
                release(state, p, occupant, Release::Broken, changes);
            }
            state.world.set_opaque_block_entity(p, None);
            state.opaque_changes.push((p, None));
            return false;
        }
        if hive.pending_placement {
            hive.pending_placement = false;
            persist(state, p, hive);
        }
        let mut exited = false;
        let mut index = 0;
        while index < hive.bees.len() {
            hive.bees[index].ticks = hive.bees[index].ticks.saturating_add(1);
            if hive.bees[index].ticks > hive.bees[index].minimum
                && state.day_time % 24000 < 12000
                && state.weather.0 == crate::commands::Weather::Clear
                && release(state, p, &hive.bees[index], Release::Delivery, changes)
            {
                let occupant = hive.bees.remove(index);
                if boolean(&occupant.data, "HasNectar").expect("validated bee") {
                    let level = honey(state, p).unwrap();
                    if level < 5
                        && let Some(next) =
                            property(state, p, "honey_level", &(level + 1).to_string())
                    {
                        state.world.set_block(x, y, z, next);
                        writes.push((p, next));
                    }
                }
                exited = true;
            } else {
                index += 1;
            }
        }
        if exited {
            persist(state, p, hive);
        }
        true
    });
    // All releases precede this pass; no dense slots move until commit.
    let mut slots = bee_slots(state);
    for &slot in &slots {
        let body = state.entities.body(slot);
        if !body.alive || state.entities.row(slot).bee.is_none() {
            continue;
        }
        let id = body.id;
        let p = state.entities.pos(slot);
        if !state.world.is_active(
            (p[0].floor() as i32).div_euclid(16),
            (p[2].floor() as i32).div_euclid(16),
        ) {
            continue;
        }
        let mut boxed = state.entities.row_mut(slot).bee.take().unwrap();
        let bee = &mut *boxed;
        bee.cannot_enter = bee.cannot_enter.saturating_sub(1);
        if !bee.nectar {
            bee.ticks_since_pollination = bee
                .ticks_since_pollination
                .saturating_add(1)
                .min(i32::MAX as u32);
        }
        if bee.stung {
            bee.sting_ticks = bee.sting_ticks.saturating_add(1);
            if bee.sting_ticks >= 1200 {
                state.entities.row_mut(slot).bee = Some(boxed);
                state.entities.row_mut(slot).health = 0.0;
                state.entities.body_mut(slot).alive = false;
                continue;
            }
        } else if bee.anger_end > state.tick as i64 {
            if let Some(target) = bee
                .angry_at
                .and_then(|uuid| state.entities.slot_of_uuid(uuid))
            {
                let target_pos = state.entities.pos(target);
                fly(state, slot, target_pos);
                let p = state.entities.pos(slot);
                if distance(p, target_pos) < 2.0
                    && distance(Flight::new(state, slot).sweep(p, target_pos), target_pos) <= 1e-14
                {
                    state.merge_damage.push((
                        target,
                        crate::tick::DamagePiece {
                            physical: None,
                            custom_armor: false,
                            amount: 2.0,
                            kind: mc_survival::DamageKind::Melee,
                            source: Some(crate::intent::DamageSource::Melee {
                                attacker: id,
                                position: p,
                                yaw: 0.0,
                                bonus_knockback: 0.0,
                                sweep: false,
                                fire_ticks: 0,
                                bane_ticks: 0,
                            }),
                        },
                    ));
                }
            }
        } else {
            bee.angry_at = None;
            if bee.hive.is_some_and(|p| honey(state, p).is_none()) {
                bee.hive = None;
            }
            if bee.flower.is_some_and(|p| !flower_at(state, p)) {
                bee.flower = None;
                bee.pollination = 0;
            }
            if state.tick.is_multiple_of(20) && state.tick >= bee.search_cooldown_until {
                if bee.hive.is_none() {
                    bee.hive = nearby(state, p, |b| {
                        matches!(b.block.id.path(), "beehive" | "bee_nest")
                    });
                }
                if bee.flower.is_none() {
                    bee.flower = nearby_flower(state, p);
                }
                if bee.hive.is_none() || bee.flower.is_none() {
                    bee.search_cooldown_until = state.tick.saturating_add(200);
                }
            }
            if !bee.nectar {
                if let Some(pos) = bee.flower {
                    // BeePollinateGoal hovers 0.6 above the bottom of the flower.
                    let mut target = centre(pos);
                    target[1] = f64::from(pos.y) + f64::from(0.6_f32);
                    fly(state, slot, target);
                    let p = state.entities.pos(slot);
                    if distance(p, target) <= 1.0 && Flight::new(state, slot).reaches(p, pos) {
                        if bee.pollination == 0 {
                            bee.ticks_since_pollination = 0;
                        }
                        bee.pollination = bee.pollination.saturating_add(1);
                        if bee.pollination >= 400 {
                            bee.nectar = true;
                            bee.ticks_since_pollination = 0;
                            bee.pollination = 0;
                            bee.crops = 0;
                        }
                    }
                }
            } else if let Some(home) = bee.hive {
                // The hive was validated or found above. Bee.isTooFarAway
                // compares the two block positions, not their exact poses.
                let target = centre(home);
                if distance(p.map(|v| v.floor() + 0.5), target) < 48.0 * 48.0 {
                    grow(state, slot, bee, writes);
                }
                fly(state, slot, target);
            }
        }
        state.entities.row_mut(slot).bee = Some(boxed);
        appearance(state, slot);
    }
    slots.clear();
    state.serial_entity_slots = slots;
    state.hives = hives;
}

fn bee_slots(state: &mut TickState) -> Vec<EntitySlot> {
    let mut slots = std::mem::take(&mut state.serial_entity_slots);
    slots.clear();
    if let Some(type_id) = *BEE_TYPE {
        slots.extend(state.entities.mob_slots(type_id));
    }
    slots
}

/// Transfer only after damage/pickup merge has consumed every dense-slot reference.
pub(crate) fn commit(state: &mut TickState, changes: &mut ChangeSet) {
    let mut slots = bee_slots(state);
    let first_removal = changes.entities_removed.len();
    let mut hives = std::mem::take(&mut state.hives);
    for &slot in &slots {
        let body = state.entities.body(slot);
        let id = body.id;
        let row = state.entities.row(slot);
        let Some(bee) = row.bee.as_ref() else {
            continue;
        };
        if bee.stung && bee.sting_ticks >= 1200 {
            changes.entities_removed.push(id);
            continue;
        }
        if !body.alive
            || !bee.nectar
            || bee.stung
            || bee.anger_end > state.tick as i64
            || bee.cannot_enter > 0
        {
            continue;
        }
        let Some(pos) = bee.hive.filter(|p| honey(state, *p).is_some()) else {
            continue;
        };
        // BeeEnterHiveGoal accepts any side within two blocks. The transfer
        // removes a live body; it never moves that body into the solid hive.
        let feet = state.entities.pos(slot);
        if distance(feet, centre(pos)) >= 4.0 || !Flight::new(state, slot).reaches(feet, pos) {
            continue;
        }
        let hive = hives.entry(key(pos)).or_default();
        if hive.bees.len() >= 3 {
            continue;
        }
        hive.flower = bee.flower;
        let image = crate::journal::ReplayEntity {
            uuid: row.uuid.to_string(),
            type_id: crate::mounts::type_id(body).expect("bee mob"),
            pos: state.entities.pos(slot),
            vel: state.entities.vel(slot),
            yaw: state.entities.rot(slot)[0],
            pitch: state.entities.rot(slot)[1],
            ground: state.entities.ground(slot),
            health: row.health,
            alive: true,
            age: row.age,
            breed_cooldown: row.breed_cooldown,
            pickup_delay: body.pickup_delay,
            item: None,
            appearance: crate::journal::EntityAppearanceImage::from(row.appearance.as_ref()),
            active_effects: row.active_effects.clone(),
            villager: None,
            state: crate::journal::EntityStateImage::from_row(body, row),
            projectile: None,
            tick: state.tick,
        };
        let mut data = image.state.to_fields(&state.registry.blocks);
        data.push(("id".into(), Tag::String("minecraft:bee".into())));
        data.push(("Health".into(), Tag::Float(row.health)));
        data.push((
            "Age".into(),
            Tag::Int(if row.entity_life.child_ticks > 0 {
                -(row.entity_life.child_ticks as i32)
            } else {
                row.breed_cooldown as i32
            }),
        ));
        // BeehiveBlockEntity.Occupant.of strips these vanilla transient fields.
        data.retain(|(key, _)| {
            !matches!(
                key.as_str(),
                "Air"
                    | "drop_chances"
                    | "equipment"
                    | "Brain"
                    | "CanPickUpLoot"
                    | "DeathTime"
                    | "fall_distance"
                    | "FallFlying"
                    | "Fire"
                    | "HurtByTimestamp"
                    | "HurtTime"
                    | "LeftHanded"
                    | "Motion"
                    | "NoGravity"
                    | "OnGround"
                    | "PortalCooldown"
                    | "Pos"
                    | "Rotation"
                    | "sleeping_pos"
                    | "CannotEnterHiveTicks"
                    | "TicksSincePollination"
                    | "CropsGrownSincePollination"
                    | "hive_pos"
                    | "Passengers"
                    | "leash"
                    | "UUID"
            )
        });
        data.push((
            "krasnokamen:HiveEntity".into(),
            Tag::String(serde_json::to_string(&image).expect("hive entity image")),
        ));
        hive.bees.push(Occupant {
            data,
            ticks: 0,
            minimum: 2400,
        });
        persist(state, pos, hive);
        changes.entities_removed.push(id);
    }
    slots.clear();
    state.serial_entity_slots = slots;
    // Removal compacts the store. Preserve lane order for contested hive
    // capacity and resolve only the accepted IDs after the last slot read.
    for &id in &changes.entities_removed[first_removal..] {
        state.remove_entity(state.entities.slot_of_any(id).expect("bee pending removal"));
    }
    state.hives = hives;
}

pub(crate) fn smoke(state: &TickState, p: BlockPos) -> bool {
    for dy in 1..=5 {
        let cell = BlockPos {
            x: p.x,
            y: p.y - dy,
            z: p.z,
        };
        let Some(b) = block(state, cell) else {
            return false;
        };
        if matches!(b.block.id.path(), "campfire" | "soul_campfire") {
            return b.properties.iter().any(|(k, v)| k == "lit" && v == "true");
        }
        if !state.registry.collision_boxes[b.id.0 as usize].is_empty() {
            return false;
        }
    }
    false
}

/// Dispensing honey releases eligible occupants without targeting a player.
pub(crate) fn release_for_dispenser(
    state: &mut TickState,
    pos: BlockPos,
    spawned: &mut Vec<EntityId>,
) {
    if state.day_time % 24000 >= 12000 || state.weather.0 != crate::commands::Weather::Clear {
        return;
    }
    let Some(mut hive) = state.hives.remove(&key(pos)) else {
        return;
    };
    let mut changes = ChangeSet {
        entities_spawned: std::mem::take(spawned),
        ..Default::default()
    };
    harvest_release(state, pos, &mut hive, None, &mut changes);
    *spawned = changes.entities_spawned;
    state.hives.insert(key(pos), hive);
}
fn harvest_release(
    state: &mut TickState,
    pos: BlockPos,
    hive: &mut Hive,
    angry: Option<uuid::Uuid>,
    changes: &mut ChangeSet,
) {
    let before = hive.bees.len();
    hive.bees
        .retain(|bee| !release(state, pos, bee, Release::Harvest(angry), changes));
    if hive.bees.len() != before {
        persist(state, pos, hive);
    }
}

fn anger(state: &mut TickState, p: [f64; 3], target: uuid::Uuid) {
    let until = state.tick.saturating_add(600) as i64;
    let mut slots = bee_slots(state);
    for &slot in &slots {
        if distance(state.entities.pos(slot), p) <= 16.0 * 16.0
            && let Some(bee) = state.entities.row_mut(slot).bee.as_deref_mut()
            && !bee.stung
        {
            bee.angry_at = Some(target);
            bee.anger_end = until;
        }
    }
    slots.clear();
    state.serial_entity_slots = slots;
}
pub(crate) fn accepted_hit(
    state: &mut TickState,
    victim: EntitySlot,
    source: Option<crate::intent::DamageSource>,
) {
    let attacker = match source {
        Some(
            crate::intent::DamageSource::Melee { attacker, .. }
            | crate::intent::DamageSource::Sweep { attacker, .. }
            | crate::intent::DamageSource::Projectile {
                owner: attacker, ..
            },
        ) => attacker,
        Some(crate::intent::DamageSource::Command {
            cause: Some((attacker, _)),
            ..
        }) => attacker,
        _ => return,
    };
    let Some(slot) = state.entities.slot_of(attacker) else {
        return;
    };
    if state.entities.row(victim).bee.is_some() {
        anger(
            state,
            state.entities.pos(victim),
            state.entities.row(slot).uuid,
        );
    }
    let is_sting = matches!(source, Some(crate::intent::DamageSource::Melee { .. }))
        && state
            .entities
            .row(slot)
            .bee
            .as_ref()
            .is_some_and(|b| !b.stung);
    if is_sting {
        let bee = state.entities.row_mut(slot).bee.as_mut().unwrap();
        bee.stung = true;
        bee.sting_ticks = 0;
        bee.anger_end = -1;
        bee.angry_at = None;
        crate::projectiles::embedded_projectiles::sting(state, victim);
        let duration = match state.difficulty {
            mc_survival::Difficulty::Hard => 360,
            mc_survival::Difficulty::Normal => 200,
            _ => 0,
        };
        if duration > 0 {
            crate::projectiles::payloads::give_effect(
                state,
                state.entities.body(victim).id,
                crate::effects::ActiveEffect::new(crate::effects::EffectId::Poison, duration, 0),
            );
        }
        appearance(state, slot);
    }
}
pub(crate) fn use_on(
    state: &mut TickState,
    actor: EntityId,
    hand: Hand,
    pos: BlockPos,
    held: &ItemStack,
    changes: &mut ChangeSet,
) -> bool {
    let Some(level) = honey(state, pos) else {
        return false;
    };
    let Some(name) = state
        .registry
        .items
        .name_of(held.item_id)
        .filter(|_| !held.is_empty())
    else {
        return false;
    };
    let bottle = name.path() == "glass_bottle";
    let shears = name.path() == "shears";
    if !bottle && !shears {
        return false;
    }
    let Some(player) = state.players.get(&actor) else {
        return true;
    };
    if level < 5 || player.spectator() {
        return true;
    }
    let connection = player.connection;
    let uuid = state
        .entities
        .row(state.entities.slot_of(actor).unwrap())
        .uuid;
    let product = state
        .registry
        .items
        .id_of(
            &Identifier::parse(if bottle {
                "minecraft:honey_bottle"
            } else {
                "minecraft:honeycomb"
            })
            .unwrap(),
        )
        .unwrap();
    let rules = state.registry.item_rules();
    let product = ItemStack::new(product, if bottle { 1 } else { 3 });
    let effects = if crate::plugin_inventories::has_reservations_for_player(state, actor) {
        let plan = state.players[&actor].plan_inventory_transition(&[], |player, _| {
            player.harvest_held(&rules, hand, product, bottle)
        });
        if crate::plugin_inventories::below_player_floors(state, actor, plan.player_slots()) {
            return true;
        }
        state
            .players
            .get_mut(&actor)
            .unwrap()
            .apply_inventory_transition(plan, &mut [])
    } else {
        state
            .players
            .get_mut(&actor)
            .unwrap()
            .harvest_held(&rules, hand, product, bottle)
    };
    let next = property(state, pos, "honey_level", "0").unwrap();
    state.write_block(pos, next);
    for change in effects.changes {
        state.push_player(connection, change);
    }
    for stack in effects.dropped {
        changes
            .entities_spawned
            .push(crate::tick::spawn_item_entity(state, centre(pos), stack));
    }
    if !smoke(state, pos) {
        anger(state, centre(pos), uuid);
        let mut hives = std::mem::take(&mut state.hives);
        if let Some(hive) = hives.get_mut(&key(pos)) {
            harvest_release(state, pos, hive, Some(uuid), changes);
        }
        state.hives = hives;
    }
    crate::advancements::accepted_block(
        state,
        actor,
        "minecraft:item_used_on_block",
        pos,
        Some(next),
        Some(held.clone()),
    );
    true
}
#[cfg(test)]
#[path = "bees_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "advancement_block_use_tests.rs"]
mod advancement_block_use_tests;
