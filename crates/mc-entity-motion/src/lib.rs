//! Native bounded navigation and look/move/jump controls for blueprint bodies.
//! No session state or per-tick allocation: collision uses the shared physics
//! kernel; swimming probes require known water across the whole swept body.

use mc_blueprint::MovementClass;
use mc_blueprint::species::AquaticControl;
use mc_physics::mth::{self, floor_i32};
use mc_physics::{Aabb, BlockMaterial, BlockSampler, EntityBody, PhysicsConfig, Vec3};

const EPSILON: f64 = 1.0e-7;
const WANDER_EPISODE: u64 = 120;
const WANDER_WALK: u64 = 40;
/// Shortest step (blocks per tick) a battle body without a look target turns
/// to face; see [`battle_holds_facing`].
const BATTLE_HOLD_STEP: f64 = 0.005;
/// A step-length threshold, not vanilla's wanted-distance test: the horizontal
/// distance the AI asks to travel this tick, in blocks per tick (vanilla
/// `MoveControl.MIN_SPEED`). Below it a body keeps its yaw; vanilla compares the
/// distance to the *wanted point* (`MIN_SPEED_SQR` 2.5e-7 on the square), which
/// this executor does not carry — it carries a drive velocity.
const MIN_WANTED_STEP: f64 = 5.0e-4;
/// Vanilla `LookControl`'s head turn rate toward the body, degrees per tick.
const HEAD_TURN: f32 = 10.0;
/// Vanilla `Mob.getMaxHeadYRot`: a head never looks further off the body.
const MAX_HEAD_YAW: f32 = 75.0;
/// Vanilla `BodyRotationControl.isMoving` (and the native client's copy): an
/// xz displacement squared above this is a moving body, whose drawn body is
/// the sent yaw.
pub const MOVING: f64 = 2.500_000_277_905_201e-7;

pub struct MotionInput {
    pub body: EntityBody,
    pub movement: MovementClass,
    /// Standing locomotion decision, separate from combat momentum.
    pub drive: [f64; 3],
    /// Integrate a relative walk input (movement attribute × 10).
    /// A zero input coasts; a goal that brakes uses standing velocity.
    pub relative_walk: bool,
    pub impulse: [f64; 2],
    pub rotation: [f32; 3],
    pub look_target: Option<[f64; 3]>,
    /// A pre-travel facing projection (independent look control or battle).
    /// It overrides the velocity-based facing rules below.
    pub facing: Option<Facing>,
    /// A battle body that is *eligible* for the hold: without a look target its
    /// facing follows [`battle_holds_facing`]. Standing rows never had the hold.
    pub battle_facing: bool,
    /// A battle row: its facing takes the legacy look at the resolved velocity,
    /// hold or not. This covers the rows the hold selector excludes (standing
    /// battle rows such as a NoAI mob), which turned this way before the
    /// motion split and must keep doing so.
    pub legacy_facing: bool,
    /// Vanilla `Mob.isEffectiveAi` is false with NoAI, so `serverAiStep` and
    /// its `LookControl` do not tick: the authored pitch is kept.
    pub no_ai: bool,
    /// Heading chosen by the occupied battle mount's steering, when special.
    pub mount_yaw: Option<MountYaw>,
    /// The mob's own body controller keeps the head on the body
    /// (`mc_blueprint::Capabilities::head_follows_body`); no head lag applies.
    pub head_follows_body: bool,
    /// Vanilla slime/magma-cube locomotion (`Slime$SlimeMoveControl`): hop
    /// every 10..29 ticks (`MagmaCube.getJumpDelay` multiplies that by four)
    /// and no ground traction between.
    pub hops: bool,
    /// `MagmaCube.getJumpDelay` multiplier: 1 for a slime, 4 for a magma cube.
    pub hop_delay_scale: u64,
    /// `MagmaCube.jumpFromGround` bonus: `getSize() * 0.1` blocks per tick.
    pub hop_lift: f64,
    /// The body chases: `Slime$SlimeMoveControl.tick` divides its jump delay by
    /// three (`javap -c` 26.1.2, `wt/D116BattleFacing/.../javap-slime-move-control.txt:136-150`).
    pub hop_aggressive: bool,
    pub climbs_walls: bool,
    /// An active FloatGoal can jump in fluid on every tick.
    pub floats_in_fluid: bool,
    pub aquatic_control: AquaticControl,
    pub air_supply: i32,
    pub levitation: f32,
    pub slow_falling: bool,
    pub no_gravity: bool,
    pub id: i32,
    pub tick: u64,
}

pub enum MountYaw {
    /// With no retained course, a physics clip must not vote a surviving
    /// velocity axis into a new heading.
    DriveOnClip,
    /// The mount's selected steering course. Crowd projections and side slides
    /// change the motion that fits this tick, not the direction it is trying to go.
    Course([f64; 2]),
}

impl MountYaw {
    fn direction(self, wanted: Vec3, clipped: bool) -> Option<Vec3> {
        match self {
            Self::Course([x, z]) => Some(Vec3::new(x, 0.0, z)),
            Self::DriveOnClip => clipped.then_some(wanted),
        }
    }
}

pub struct MotionResult {
    pub body: EntityBody,
    pub impulse: [f64; 2],
    pub rotation: [f32; 3],
    pub air_supply: i32,
    pub drowning: bool,
    /// Actual loaded-wall contact, including a climb clipped by a ceiling.
    pub wall_climbing: bool,
}

/// A facing projected before travel. Battle rows share their projection
/// between the rest guard and the step (`battle::facing::project`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Facing {
    /// A projected row: the step writes `rotation`; on a tick the body really
    /// moves (vanilla `BodyRotationControl.isMoving`) the client takes the sent
    /// yaw as the drawn body, so the step writes `body` as the yaw.
    Set { rotation: [f32; 3], body: f32 },
    /// A row leaving the projection whose stored yaw is not its drawn body
    /// (lazy yaw): its own rule starts from this yaw.
    From { yaw: f32 },
    /// A row that keeps the previous whole-body look (riders, head-on-body
    /// mobs, a fighter whose charge bonus lasts): its step runs that look from
    /// where the body ends up, as before D36. `rest` is the stored rotation the
    /// previous rest guard admits this tick (head on the body and a look less
    /// than half a wire quantum away), if it admits one.
    Look { rest: Option<[f32; 3]> },
}

impl Facing {
    /// The rest guard: a `Set` row rests when its skipped step would write
    /// exactly `stored`, a `Look` row when the previous guard admitted `stored`.
    pub fn rests(self, stored: [f32; 3]) -> bool {
        matches!(self, Facing::Set { rotation, .. } | Facing::Look { rest: Some(rotation) }
            if rotation.map(f32::to_bits) == stored.map(f32::to_bits))
    }

    fn written(self, before: &EntityBody, after: &EntityBody) -> Option<[f32; 3]> {
        let Facing::Set { rotation, body } = self else {
            return None;
        };
        let dx = after.position.x - before.position.x;
        let dz = after.position.z - before.position.z;
        Some(if dx * dx + dz * dz > MOVING {
            [body, rotation[1], rotation[2]]
        } else {
            rotation
        })
    }
}

pub fn unit(id: i32, epoch: u64) -> f64 {
    let mut hash = (id as u64)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(epoch.wrapping_mul(0xBF58_476D_1CE4_E5B9));
    hash ^= hash >> 29;
    hash = hash.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    hash ^= hash >> 32;
    hash as f64 / u64::MAX as f64
}

pub fn wander(movement: MovementClass, id: i32, tick: u64, speed: f32) -> [f64; 3] {
    wander_at_speed(movement, id, tick, f64::from(speed) * 0.25)
}

/// Same walk/dwell schedule with the stroll goal's own speed modifier applied.
pub fn wander_at_speed(movement: MovementClass, id: i32, tick: u64, speed: f64) -> [f64; 3] {
    let phase = tick.wrapping_add((id as u64).wrapping_mul(0x9E37_79B9));
    if phase % WANDER_EPISODE >= WANDER_WALK {
        return [0.0; 3];
    }
    heading(movement, id, phase / WANDER_EPISODE, speed)
}

/// [`wander`] without the walker walk/dwell phase: a hopping body has no ground
/// traction between hops (`SlimeMoveControl`), so the heading its hops carry is
/// its only translation and must not be gated by the walker clock. Vanilla
/// keeps a wanted direction for the whole stroll, so every hop of a strolling
/// slime moves it.
pub fn wander_heading(movement: MovementClass, id: i32, tick: u64, speed: f32) -> [f64; 3] {
    let phase = tick.wrapping_add((id as u64).wrapping_mul(0x9E37_79B9));
    heading(
        movement,
        id,
        phase / WANDER_EPISODE,
        f64::from(speed) * 0.25,
    )
}

fn heading(movement: MovementClass, id: i32, epoch: u64, speed: f64) -> [f64; 3] {
    if matches!(
        movement,
        MovementClass::Stationary
            | MovementClass::Item
            | MovementClass::Player
            | MovementClass::Projectile
    ) {
        return [0.0; 3];
    }
    let angle = unit(id, epoch) * std::f64::consts::TAU;
    [
        f64::from(mth::cos(angle)) * speed,
        if matches!(
            movement,
            MovementClass::Flyer | MovementClass::Swimmer | MovementClass::Amphibious
        ) {
            (unit(id, epoch.wrapping_add(0x41)) * 2.0 - 1.0) * speed * 0.5
        } else {
            0.0
        },
        f64::from(mth::sin(angle)) * speed,
    ]
}

pub fn steer(
    movement: MovementClass,
    position: [f64; 3],
    target: [f64; 3],
    speed: f64,
) -> [f64; 3] {
    if movement == MovementClass::Stationary {
        return [0.0; 3];
    }
    let dy = if matches!(
        movement,
        MovementClass::Flyer | MovementClass::Swimmer | MovementClass::Amphibious
    ) {
        target[1] - position[1]
    } else {
        0.0
    };
    let delta = [target[0] - position[0], dy, target[2] - position[2]];
    let length = (delta[0] * delta[0] + dy * dy + delta[2] * delta[2]).sqrt();
    let scale =
        (speed * mc_physics::TICK_SECONDS / length.max(0.001)).min(1.0) / mc_physics::TICK_SECONDS;
    delta.map(|value| value * scale)
}

/// Panic has no idle part of a wander episode. A known attacker supplies the
/// escape direction; otherwise use the entity's deterministic episode heading.
pub fn panic(
    movement: MovementClass,
    id: i32,
    tick: u64,
    speed: f64,
    position: [f64; 3],
    source: Option<[f64; 3]>,
) -> [f64; 3] {
    if movement == MovementClass::Stationary {
        return [0.0; 3];
    }
    if let Some(source) = source {
        let target = [
            position[0] + (position[0] - source[0]) * 16.0,
            position[1] + (position[1] - source[1]) * 16.0,
            position[2] + (position[2] - source[2]) * 16.0,
        ];
        let drive = steer(movement, position, target, speed);
        if drive.iter().any(|value| value.abs() > EPSILON) {
            return drive;
        }
    }
    let epoch = tick / WANDER_EPISODE;
    let angle = unit(id, epoch) * std::f64::consts::TAU;
    [
        f64::from(mth::cos(angle)) * speed,
        if matches!(
            movement,
            MovementClass::Flyer | MovementClass::Swimmer | MovementClass::Amphibious
        ) {
            (unit(id, epoch.wrapping_add(0x41)) * 2.0 - 1.0) * speed * 0.5
        } else {
            0.0
        },
        f64::from(mth::sin(angle)) * speed,
    ]
}

/// AbstractFish's dry-air boundary; amphibious bodies do not suffocate on land.
fn breathe(air: i32, water: bool, movement: MovementClass) -> (i32, bool) {
    if movement != MovementClass::Swimmer || water {
        return (300, false);
    }
    let next = air.saturating_sub(1);
    if next <= -20 {
        (0, true)
    } else {
        (next, false)
    }
}

fn breathe_dolphin(air: i32, eye_in_water: bool) -> (i32, bool) {
    if !eye_in_water {
        return (4800, false);
    }
    let next = air.saturating_sub(1);
    if next <= -20 {
        (0, true)
    } else {
        (next, false)
    }
}

fn water_body<S: BlockSampler>(sampler: &S, position: Vec3, aabb: Aabb) -> bool {
    if !position.x.is_finite()
        || !position.y.is_finite()
        || !position.z.is_finite()
        || !aabb.half_width.is_finite()
        || !aabb.height.is_finite()
        || aabb.half_width <= 0.0
        || aabb.height <= 0.0
    {
        return false;
    }
    let min = [
        floor_i32(position.x - aabb.half_width + EPSILON),
        floor_i32(position.y + EPSILON),
        floor_i32(position.z - aabb.half_width + EPSILON),
    ];
    let max = [
        floor_i32(position.x + aabb.half_width - EPSILON),
        floor_i32(position.y + aabb.height - EPSILON),
        floor_i32(position.z + aabb.half_width - EPSILON),
    ];
    let cells = (i64::from(max[0]) - i64::from(min[0]) + 1)
        .saturating_mul(i64::from(max[1]) - i64::from(min[1]) + 1)
        .saturating_mul(i64::from(max[2]) - i64::from(min[2]) + 1);
    if !(1..=4096).contains(&cells) {
        return false;
    }
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                if sampler.material_at(x, y, z) != BlockMaterial::Water {
                    return false;
                }
            }
        }
    }
    true
}

fn water_path<S: BlockSampler>(sampler: &S, body: EntityBody, velocity: Vec3) -> bool {
    let dt = mc_physics::TICK_SECONDS;
    let span = velocity.x.abs().max(velocity.y.abs()).max(velocity.z.abs()) * dt;
    if !span.is_finite() || span > 2.0 {
        return false;
    }
    let steps = (span / 0.2).ceil().max(1.0) as u32;
    (1..=steps).all(|step| {
        let t = dt * f64::from(step) / f64::from(steps);
        water_body(
            sampler,
            Vec3::new(
                body.position.x + velocity.x * t,
                body.position.y + velocity.y * t,
                body.position.z + velocity.z * t,
            ),
            body.aabb,
        )
    })
}

/// The linear candidate map [`swim_navigation`] chooses from. Every candidate is
/// a fixed linear image of the requested velocity, so the same map applies to the
/// drive when the body picks its facing: a swimmer turns the way it actually
/// swims, not into the wall its request points at.
fn swim_candidate(index: usize, wanted: Vec3) -> Vec3 {
    match index {
        1 => Vec3::new(wanted.x, 0.0, wanted.z),
        2 => Vec3::new(0.0, wanted.y, 0.0),
        3 => Vec3::new(-wanted.z, wanted.y, wanted.x),
        4 => Vec3::new(wanted.z, wanted.y, -wanted.x),
        5 => Vec3::new(-wanted.x, -wanted.y, -wanted.z),
        _ => wanted,
    }
}

/// Deterministic local alternatives, not an unbounded path search or A*.
/// Returns the index of the first candidate that stays in water; `None` when no
/// candidate does (the body then stops).
fn swim_navigation<S: BlockSampler>(sampler: &S, body: EntityBody, wanted: Vec3) -> Option<usize> {
    (0..6).find(|&index| {
        let candidate = swim_candidate(index, wanted);
        candidate != Vec3::ZERO && water_path(sampler, body, candidate)
    })
}

fn rotate(current: f32, wanted: f32, limit: f32) -> f32 {
    let difference = (wanted - current + 180.0).rem_euclid(360.0) - 180.0;
    current + difference.clamp(-limit, limit)
}

/// A direction with no horizontal part supplies no new bearing.
fn yaw_toward(current: f32, direction: Vec3, limit: f32) -> f32 {
    let horizontal = mth::length2(direction.x, direction.z);
    if horizontal <= EPSILON {
        return current;
    }
    rotate(
        current,
        -(mth::atan2(direction.x, direction.z) as f32) * mth::RAD_TO_DEG,
        limit,
    )
}

fn drive_yaw(current: f32, wanted: Vec3) -> Option<f32> {
    (mth::length2(wanted.x, wanted.z) * mc_physics::TICK_SECONDS >= MIN_WANTED_STEP)
        .then(|| yaw_toward(current, wanted, 90.0))
}

/// Pitch toward `direction`, at 40 deg/tick. `look`'s pitch axis, shared with
/// [`Gaze`] so both feed the same presentation.
fn pitch_toward(current: f32, direction: Vec3) -> f32 {
    let horizontal = mth::length2(direction.x, direction.z);
    if horizontal <= EPSILON && direction.y.abs() <= EPSILON {
        return current;
    }
    rotate(
        current,
        -(mth::atan2(direction.y, horizontal) as f32) * mth::RAD_TO_DEG,
        40.0,
    )
    .clamp(-90.0, 90.0)
}

/// Vanilla `LookControl`/`BodyRotationControl`: a head with nothing to look at
/// turns back toward the body at [`HEAD_TURN`] degrees per tick and never leaves
/// a [`MAX_HEAD_YAW`] cone around it.
fn follow_head(head: f32, yaw: f32) -> f32 {
    rotate(yaw, rotate(head, yaw, HEAD_TURN), MAX_HEAD_YAW)
}

/// Independent LookControl input, relative to the observer's eyes before travel.
/// Float, gravity and collision own translation, never a look request.
pub enum Gaze {
    Idle,
    Watch(Vec3),
    Tempt(Vec3),
}

impl Gaze {
    pub fn facing(self, rotation: [f32; 3], drive: [f64; 3]) -> Facing {
        let course = drive_yaw(rotation[0], Vec3::new(drive[0], 0.0, drive[2]));
        let yaw = course.unwrap_or(rotation[0]);
        // LookControl resets pitch *before* applying a request. In particular,
        // a steep request cannot accumulate another 40 degrees on every tick.
        let (pitch, head) = match self {
            Self::Idle => (0.0, rotate(rotation[2], yaw, HEAD_TURN)),
            Self::Watch(dir) => (
                pitch_toward(0.0, dir),
                yaw_toward(rotation[2], dir, HEAD_TURN),
            ),
            Self::Tempt(dir) => (
                pitch_toward(0.0, dir),
                yaw_toward(rotation[2], dir, MAX_HEAD_YAW + 20.0),
            ),
        };
        // In motion the head stays in the navigation cone. At rest Java's
        // BodyRotationControl turns the drawn body after the head, not vice versa.
        let cone = if course.is_some() {
            MAX_HEAD_YAW
        } else {
            180.0
        };
        Facing::Set {
            rotation: [yaw, pitch, rotate(yaw, head, cone)],
            body: yaw,
        }
    }
}

pub fn look(
    rotation: [f32; 3],
    position: Vec3,
    velocity: Vec3,
    target: Option<[f64; 3]>,
) -> [f32; 3] {
    let direction = target.map_or(velocity, |target| {
        Vec3::new(
            target[0] - position.x,
            target[1] - position.y,
            target[2] - position.z,
        )
    });
    let horizontal = mth::length2(direction.x, direction.z);
    if horizontal <= EPSILON && direction.y.abs() <= EPSILON {
        return rotation;
    }
    let yaw = yaw_toward(rotation[0], direction, 90.0);
    [yaw, pitch_toward(rotation[1], direction), yaw]
}

/// The facing of a mob with nothing to look at. Approximation of vanilla's three
/// controls, not parity: the body yaw follows `wanted` — the direction this
/// tick's AI asked to travel, never a knockback — at 90 deg/tick and holds under
/// [`MIN_WANTED_STEP`]; vanilla `LookControl.resetXRotOnTick` (default true)
/// levels the pitch when no look request is active, so a hop, fall, float or
/// knockback cannot tilt the gaze and a stale upward pitch is released; the head
/// follows the body at [`HEAD_TURN`] inside the [`MAX_HEAD_YAW`] cone.
fn move_look(rotation: [f32; 3], wanted: Vec3, head_follows_body: bool) -> [f32; 3] {
    let yaw = drive_yaw(rotation[0], wanted).unwrap_or(rotation[0]);
    let head = if head_follows_body {
        yaw
    } else {
        follow_head(rotation[2], yaw)
    };
    [yaw, 0.0, head]
}

pub fn step<S: BlockSampler>(
    mut input: MotionInput,
    sampler: &S,
    loaded: impl Fn(i32, i32) -> bool,
) -> MotionResult {
    if let Some(Facing::From { yaw }) = input.facing {
        input.rotation[0] = yaw;
    }
    let mut body = input.body;
    let mut impulse = input.impulse;
    if !loaded(floor_i32(body.position.x), floor_i32(body.position.z)) {
        body.velocity = Vec3::ZERO;
        return MotionResult {
            body,
            impulse: [0.0; 2],
            // The body cannot move, so its head settles onto its body: an
            // unloaded column must not strand a lagging head out of the rest.
            rotation: [input.rotation[0], input.rotation[1], input.rotation[0]],
            air_supply: input.air_supply,
            drowning: false,
            wall_climbing: false,
        };
    }
    let water = matches!(
        input.movement,
        MovementClass::Swimmer | MovementClass::Amphibious
    ) && water_body(sampler, body.position, body.aabb);
    let (air_supply, drowning) = if input.aquatic_control == AquaticControl::Dolphin {
        let eye = Vec3::new(
            body.position.x,
            body.position.y + body.aabb.height * 0.9,
            body.position.z,
        );
        breathe_dolphin(
            input.air_supply,
            sampler.material_at(floor_i32(eye.x), floor_i32(eye.y), floor_i32(eye.z))
                == BlockMaterial::Water,
        )
    } else {
        breathe(input.air_supply, water, input.movement)
    };
    if input.movement == MovementClass::Stationary {
        body.velocity = Vec3::ZERO;
        let rotation = if let Some(Facing::Set { rotation, .. }) = input.facing {
            rotation
        } else if input.look_target.is_some() {
            look(input.rotation, body.position, Vec3::ZERO, input.look_target)
        } else {
            // Stationary bodies (armor stands, shulkers, evoker fangs) keep
            // their authored pitch; there is no travel to derive a look from.
            let yaw = input.rotation[0];
            let head = if input.head_follows_body {
                yaw
            } else {
                follow_head(input.rotation[2], yaw)
            };
            [yaw, input.rotation[1], head]
        };
        return MotionResult {
            body,
            impulse: [0.0; 2],
            rotation,
            air_supply,
            drowning,
            wall_climbing: false,
        };
    }
    let mut config = PhysicsConfig::living_entity();
    // AI locomotion is a standing velocity, not decaying combat momentum.
    config.air_drag = 1.0;
    config.ground_friction = 1.0;
    config.vertical_air_drag = 0.98;
    if input.climbs_walls {
        config.jump_speed = 0.0;
    }
    let carried = body.velocity;
    let walking = input.relative_walk;
    if walking {
        // Carried velocity already includes the combat impulse.
        config.walk_input = [input.drive[0] / 10.0, input.drive[2] / 10.0];
    } else {
        body.velocity.x = input.drive[0] + impulse[0];
        body.velocity.z = input.drive[2] + impulse[1];
    }
    if input.hops {
        if body.on_ground {
            if hop_due(
                input.id,
                input.tick,
                input.hop_delay_scale,
                input.hop_aggressive,
            ) {
                // `LivingEntity.jumpFromGround`/`MagmaCube.jumpFromGround`: the
                // tick that jumps keeps the wanted horizontal speed and stores
                // `getJumpPower()` (+ magma's `size * 0.1`), which the vanilla
                // travel moves *before* its gravity and 0.98 drag. This kernel
                // subtracts gravity and drags before the move, so the stored
                // velocity is chosen to make that first integrated tick rise by
                // exactly the vanilla jump speed.
                let gravity = mc_physics::GRAVITY_BLOCKS_PER_SECOND_SQUARED;
                let tick = mc_physics::TICK_SECONDS;
                let target =
                    mc_physics::LIVING_JUMP_SPEED_BLOCKS_PER_SECOND + input.hop_lift / tick;
                body.velocity.y = target / config.vertical_air_drag + gravity * tick;
            } else {
                // `SlimeMoveControl`: between hops there is no ground traction
                // (xxa/zza zero, speed zero), so no walking. A knockback lift
                // is external velocity and stays, exactly like walkers.
                body.velocity.x = impulse[0];
                body.velocity.z = impulse[1];
            }
        } else {
            // The stored velocity already carries the decaying combat impulse;
            // adding it again would catapult a hit slime. Vanilla still steers
            // in the air, so a wall-hit hop can recover toward the drive.
            body.velocity.x = carried.x;
            body.velocity.z = carried.z;
            let speed = (input.drive[0] * input.drive[0] + input.drive[2] * input.drive[2]).sqrt();
            if speed > 1.0e-9 {
                let accel = 0.4;
                body.velocity.x += (input.drive[0] - carried.x).clamp(-accel, accel);
                body.velocity.z += (input.drive[2] - carried.z).clamp(-accel, accel);
            }
        }
    }
    // The direction this tick's AI wants to travel: vanilla `MoveControl` turns
    // toward the wanted position, which a combat impulse never moves. It is the
    // drive alone, so no movement-class branch can leak an impulse into it.
    let mut wanted = Vec3::new(input.drive[0], 0.0, input.drive[2]);
    if input.movement == MovementClass::Flyer
        || water
        || (input.aquatic_control == AquaticControl::Dolphin
            && sampler.material_at(
                floor_i32(body.position.x),
                floor_i32(body.position.y),
                floor_i32(body.position.z),
            ) == BlockMaterial::Water)
    {
        config.gravity = 0.0;
        config.jump_speed = 0.0;
        config.step_height = 0.0;
        config.water_buoyancy = 0.0;
        config.water_drag = 1.0;
        config.vertical_air_drag = 1.0;
        body.velocity.y = input.drive[1];
        if water && input.aquatic_control != AquaticControl::Dolphin {
            let request = body.velocity;
            let picked = swim_navigation(sampler, body, request);
            body.velocity = picked.map_or(Vec3::ZERO, |index| swim_candidate(index, request));
            if let Some(index) = picked {
                // The AI's own navigation picked this detour: the body faces the
                // way it swims, not the wall its raw drive points at.
                let intent = swim_candidate(
                    index,
                    Vec3::new(input.drive[0], input.drive[1], input.drive[2]),
                );
                wanted = Vec3::new(intent.x, 0.0, intent.z);
            }
        }
    } else if input.movement == MovementClass::Swimmer {
        config.jump_speed = 0.0;
        config.step_height = 0.0;
        match input.aquatic_control {
            AquaticControl::Fish if body.on_ground => {
                body.velocity.x = (unit(input.id, input.tick) * 2.0 - 1.0) * 0.05 * 20.0;
                body.velocity.z =
                    (unit(input.id, input.tick.wrapping_add(1)) * 2.0 - 1.0) * 0.05 * 20.0;
                body.velocity.y = 0.400_000_005_960_464_5 * 20.0;
            }
            _ => {
                body.velocity.x = impulse[0];
                body.velocity.z = impulse[1];
            }
        }
    }
    if input.floats_in_fluid
        && unit(input.id, input.tick) < 0.8
        && mc_physics::fluid_reaches_swim_threshold(body, sampler)
    {
        // Apply after flight steering so a parrot's FloatGoal is not discarded.
        body.velocity.y += 0.04 / mc_physics::TICK_SECONDS;
    }
    if input.levitation > 0.0 {
        config.gravity = 0.0;
        body.velocity.y += (f64::from(input.levitation) - body.velocity.y) * 0.2;
    } else if input.slow_falling
        && body.velocity.y <= 0.0
        && input.movement != MovementClass::Flyer
        && !water
    {
        config.gravity = 4.0;
    }
    if input.no_gravity {
        config.gravity = 0.0;
    }
    let requested = body.velocity;
    let mut resolved = mc_physics::step_entity(body, sampler, config);
    // Spiders climb only against a real horizontal obstacle; the same swept
    // collision resolver clips climb at ceilings and missing chunk columns.
    let wall_climbing = input.climbs_walls
        && resolved.horizontal_collision
        && !water
        && loaded(
            floor_i32(
                body.position.x
                    + requested.x * mc_physics::TICK_SECONDS
                    + requested.x.signum() * body.aabb.half_width,
            ),
            floor_i32(
                body.position.z
                    + requested.z * mc_physics::TICK_SECONDS
                    + requested.z.signum() * body.aabb.half_width,
            ),
        );
    if wall_climbing {
        let climb = (body.position.y + 0.2 - resolved.body.position.y).max(0.0);
        if let Some(rise) = mc_physics::resolve_collision_displacement(
            sampler,
            resolved.body.position,
            body.aabb,
            Vec3::new(0.0, climb, 0.0),
            false,
            0.0,
        ) {
            resolved.body.position.y += rise.delta.y;
            resolved.body.velocity.y =
                (resolved.body.position.y - body.position.y) / mc_physics::TICK_SECONDS;
            resolved.body.on_ground = false;
        }
    }
    body = resolved.body;
    // Relative travel retains the post-move velocity. Friction belongs to
    // the medium at takeoff, not the block reached at the end of the step.
    let grounded = if walking {
        input.body.on_ground
    } else {
        body.on_ground
    };
    let drag = if walking && resolved.in_fluid {
        config.water_drag
    } else if water {
        0.9
    } else if grounded {
        0.91 * mc_physics::GROUND_FRICTION
    } else {
        0.91
    };
    for (axis, asked, actual) in [
        (0, requested.x, &mut body.velocity.x),
        (1, requested.z, &mut body.velocity.z),
    ] {
        if actual.abs() < EPSILON && (walking || asked.abs() > EPSILON) {
            impulse[axis] = 0.0;
        } else {
            let next = impulse[axis] * drag;
            let next = if next.abs() < 0.06 { 0.0 } else { next };
            if walking {
                *actual = (*actual - impulse[axis]) * drag + next;
            } else {
                *actual += next - impulse[axis];
            }
            impulse[axis] = next;
        }
    }
    // Projected rows write the chosen facing. Other battle rows retain the
    // displacement hold and the legacy look.
    let rotation = if let Some(rotation) = input
        .facing
        .and_then(|facing| facing.written(&input.body, &body))
    {
        rotation
    } else if input.battle_facing
        && input.look_target.is_none()
        && battle_holds_facing(&input.body, &body)
    {
        recentred(input.rotation, input.rotation)
    } else if let Some(heading) = input
        .mount_yaw
        .and_then(|yaw| yaw.direction(wanted, resolved.horizontal_collision))
    {
        let yaw = yaw_toward(input.rotation[0], heading, 90.0);
        let pitch = if input.no_ai { input.rotation[1] } else { 0.0 };
        recentred(input.rotation, [yaw, pitch, yaw])
    } else if input.legacy_facing {
        let turned = look(
            input.rotation,
            body.position,
            body.velocity,
            input.look_target,
        );
        if input.look_target.is_some() {
            turned
        } else if input.no_ai {
            recentred(input.rotation, turned)
        } else {
            recentred(input.rotation, [turned[0], 0.0, turned[2]])
        }
    } else if input.look_target.is_some() {
        look(input.rotation, body.position, Vec3::ZERO, input.look_target)
    } else {
        let moved = move_look(input.rotation, wanted, input.head_follows_body);
        if input.no_ai {
            [moved[0], input.rotation[1], moved[2]]
        } else {
            moved
        }
    };
    MotionResult {
        body,
        impulse,
        rotation,
        air_supply,
        drowning,
        wall_climbing,
    }
}

/// A battle row whose head the facing projection left off its body, with
/// nothing projected now (no target, battle stopped or paused): the head
/// returns to the body with the vanilla head rule (D36 design 3.4.3). A head
/// on its body keeps the rule it had.
fn recentred(before: [f32; 3], after: [f32; 3]) -> [f32; 3] {
    if before[2].to_bits() == before[0].to_bits() {
        after
    } else {
        [after[0], after[1], follow_head(before[2], after[0])]
    }
}

/// Vanilla `Slime.getJumpDelay`: `random.nextInt(20) + 10`;
/// `MagmaCube.getJumpDelay` multiplies that by four, and
/// `Slime$SlimeMoveControl.tick` divides the result by three while the body is
/// aggressive (javap -c 26.1.2). The divisor therefore applies to the scaled
/// delay, exactly like vanilla. This deterministic phase is an absolute clock,
/// not vanilla's delay counted only while on the ground, so the observed period
/// of a hopping body is the delay plus its flight time.
pub fn hop_due(id: i32, tick: u64, delay_scale: u64, aggressive: bool) -> bool {
    let base = 10 + (unit(id, 0) * 20.0) as u64;
    let mut period = base.saturating_mul(delay_scale.max(1));
    if aggressive {
        period = (period / 3).max(1);
    }
    let phase = (unit(id, 1) * period as f64) as u64;
    tick.wrapping_add(phase).is_multiple_of(period)
}

/// Battle-only facing rule. A battle body without a look target keeps its
/// rotation (yaw, pitch and head) when this tick's resolved step `after -
/// before` is no longer than [`BATTLE_HOLD_STEP`] or runs against the velocity
/// the body left the previous tick with. Collisions and slot dressing step such
/// bodies back and forth around their place, and facing every step swung them
/// up to 90 degrees per tick (receipts/BattleJitterClient). A steady walk turns
/// at any speed above the floor: each step agrees with the previous velocity. A
/// deliberate turn-around holds for one tick, then turns.
fn battle_holds_facing(before: &EntityBody, after: &EntityBody) -> bool {
    let dx = after.position.x - before.position.x;
    let dz = after.position.z - before.position.z;
    dx * dx + dz * dz <= BATTLE_HOLD_STEP * BATTLE_HOLD_STEP
        || dx * before.velocity.x + dz * before.velocity.z < 0.0
}

#[cfg(test)]
mod entity_motion_tests;
