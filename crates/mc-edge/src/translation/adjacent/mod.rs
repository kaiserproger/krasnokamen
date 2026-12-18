//! Adjacent release codecs. Each instance pairs exactly two report snapshots;
//! session state (including wire phase) belongs to that step, not the chain.

mod chunk;
mod displays;
pub(super) mod items;
mod play;
pub(super) mod tables;
mod upgrade;

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use bytes::Bytes;
#[cfg(test)]
use bytes::BytesMut;
use mc_domain::Hand;
#[cfg(test)]
use mc_protocol::Compression;
use mc_protocol::RawFrame;
use parking_lot::Mutex;

use super::Serverbound;
pub use tables::Metadata;
use tables::{PacketNames, Tables};

/// Immutable tables of one adjacent step. Endpoint registry/tag/known-pack
/// snapshots are owned by the version profile in the parent module.
pub struct Profile {
    tables: Tables,
    upgrade: Option<Arc<Profile>>,
}

impl Profile {
    pub fn load(root: &Path, upper: i32, lower: i32) -> Result<Self> {
        anyhow::ensure!(
            matches!((upper, lower), (777, 776) | (776, 775)),
            "no measured adjacent codec for {upper}-{lower}"
        );
        let (upper_reports, upper_data) = super::snapshots::load_side(&root.join("upper"), upper)?;
        let (lower_reports, lower_data) = super::snapshots::load_side(&root.join("lower"), lower)?;
        let mut tables = Tables::new(
            &upper_reports,
            &lower_reports,
            &upper_data,
            &lower_data,
            upper,
        )?;
        tables.formats = tables::Formats { upper, lower };
        tables.configure_metadata(&upper_reports)?;
        let upgrade = if (upper, lower) == (777, 776) {
            // Build the opposite mapping from source snapshots, never by
            // inverting a nearest/polyfilled forward entry.
            let mut tables = Tables::new(
                &lower_reports,
                &upper_reports,
                &lower_data,
                &upper_data,
                lower,
            )?;
            tables.formats = tables::Formats {
                upper: lower,
                lower: upper,
            };
            tables.configure_metadata(&lower_reports)?;
            Some(Arc::new(Self {
                tables,
                upgrade: None,
            }))
        } else {
            None
        };
        Ok(Self { tables, upgrade })
    }
}

/// Protocol phase of a legacy session (Status never needs translation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Login,
    Configuration,
    Play,
}

/// The last absolute teleport sent and the client's last reported pose: a
/// 26.1.2 accept-teleport carries only the id, 26.3's echoes the pose.
#[derive(Debug, Default)]
struct Teleports {
    sent: HashMap<i32, Teleport>,
    pose: Option<([f64; 3], [f32; 2])>,
}

#[derive(Debug, Clone, Copy)]
struct Teleport {
    position: [f64; 3],
    rotation: [f32; 2],
    relative: i32,
}

/// One connection direction's translator. Pre-play one instance does both
/// directions; Play splits it into reader and writer halves.
pub struct Session {
    profile: Arc<Profile>,
    phase: Phase,
    /// A terminal Disconnect follows the transition already sent on the
    /// wire. All other traffic still requires the client's real ACK.
    pending_disconnect_phase: Option<Phase>,
    teleports: Arc<Mutex<Teleports>>,
    /// Lossy inventory projections and the old client's creative cursor provenance.
    inventory_polyfills: Arc<Mutex<items::creative::Images>>,
    /// Entities whose metadata layout differs (canonical type policy).
    entities: HashMap<i32, Metadata>,
}

impl Session {
    #[must_use]
    pub fn new(profile: Arc<Profile>) -> Self {
        Self {
            profile,
            phase: Phase::Login,
            pending_disconnect_phase: None,
            teleports: Arc::default(),
            inventory_polyfills: Arc::default(),
            entities: HashMap::new(),
        }
    }

    fn orient(&mut self, direction: super::Direction) -> Result<()> {
        if direction == super::Direction::Up
            && self.profile.tables.formats.upper > self.profile.tables.formats.lower
        {
            self.profile = Arc::clone(
                self.profile
                    .upgrade
                    .as_ref()
                    .context("no measured upgrade codec for this adjacent pair")?,
            );
        }
        anyhow::ensure!(
            (direction == super::Direction::Down)
                == (self.profile.tables.formats.upper > self.profile.tables.formats.lower),
            "a protocol step cannot change traversal direction during a session"
        );
        Ok(())
    }

    pub fn split_box(&self) -> Box<dyn super::StepSession> {
        Box::new(self.split())
    }
    /// A second translator for the other Play half, sharing teleport state.
    #[must_use]
    pub fn split(&self) -> Self {
        Self {
            profile: Arc::clone(&self.profile),
            phase: self.phase,
            pending_disconnect_phase: self.pending_disconnect_phase,
            teleports: Arc::clone(&self.teleports),
            inventory_polyfills: Arc::clone(&self.inventory_polyfills),
            entities: HashMap::new(),
        }
    }

    fn names(profile: &Profile, phase: Phase, clientbound: bool) -> &PacketNames {
        let packets = &profile.tables.packets;
        match (phase, clientbound) {
            (Phase::Login, true) => &packets.login_cb,
            (Phase::Login, false) => &packets.login_sb,
            (Phase::Configuration, true) => &packets.config_cb,
            (Phase::Configuration, false) => &packets.config_sb,
            (Phase::Play, true) => &packets.play_cb,
            (Phase::Play, false) => &packets.play_sb,
        }
    }

    /// Upper-endpoint clientbound frame -> lower-endpoint frame. Unchanged
    /// bodies retain their Bytes storage while ids move across the chain.
    fn clientbound_frame(&mut self, mut frame: RawFrame) -> Result<Option<RawFrame>> {
        let profile = Arc::clone(&self.profile);
        let id = frame.id;
        let phase = self
            .pending_disconnect_phase
            .filter(|phase| {
                Self::names(&profile, *phase, true).canonical_name(id)
                    == Some("minecraft:disconnect")
            })
            .unwrap_or(self.phase);
        let names = Self::names(&profile, phase, true);
        let name = names
            .canonical_name(id)
            .with_context(|| format!("no canonical clientbound packet {id:#04x} in {phase:?}"))?;
        let target_name = if profile.tables.formats.upgrades() {
            upgrade::clientbound_name(name, &frame.body)?
        } else {
            play::legacy_name(name)
        };
        let Some(legacy_id) = names.legacy_id(target_name) else {
            anyhow::ensure!(
                matches!(
                    name,
                    "minecraft:add_transient_block" | "minecraft:post_effects"
                ),
                "missing target packet {} -> {} {phase:?} {name} id {id:#04x}",
                profile.tables.formats.upper,
                profile.tables.formats.lower
            );
            return Ok(None);
        };
        match phase {
            Phase::Login
                if name == "minecraft:login_finished" && profile.tables.formats.lower < 776 =>
            {
                let len = frame
                    .body
                    .len()
                    .checked_sub(16)
                    .context("short login_finished")?;
                frame.body.truncate(len);
            }
            Phase::Login | Phase::Configuration => {}
            Phase::Play => match play::clientbound_body(self, name, &frame.body)
                .with_context(|| format!("translating upper-endpoint {name}"))?
            {
                None => return Ok(None),
                Some(Cow::Borrowed(_)) => {}
                Some(Cow::Owned(body)) => frame.body = Bytes::from(body),
            },
        }
        match (phase, name) {
            (Phase::Login, "minecraft:login_finished") => {
                self.pending_disconnect_phase = Some(Phase::Configuration);
            }
            (Phase::Configuration, "minecraft:finish_configuration") => {
                self.pending_disconnect_phase = Some(Phase::Play);
            }
            (Phase::Play, "minecraft:start_configuration") => self.phase = Phase::Configuration,
            _ => {}
        }
        frame.id = legacy_id;
        Ok(Some(frame))
    }

    #[cfg(test)]
    pub fn clientbound(&mut self, id: i32, body: &[u8]) -> Result<Option<(i32, Vec<u8>)>> {
        self.clientbound_frame(RawFrame {
            id,
            body: Bytes::copy_from_slice(body),
        })
        .map(|frame| frame.map(|frame| (frame.id, frame.body.to_vec())))
    }

    /// Translate to the other frame space, or terminate in a typed Play operation.
    pub fn serverbound(&mut self, mut frame: RawFrame) -> Result<Option<Serverbound>> {
        let profile = Arc::clone(&self.profile);
        let names = Self::names(&profile, self.phase, false);
        let name = names.legacy_name(frame.id).with_context(|| {
            format!(
                "unknown serverbound packet {:#04x} for protocol {} in {:?}",
                frame.id, profile.tables.formats.lower, self.phase
            )
        })?;
        if self.phase == Phase::Play
            && name == "minecraft:swing"
            && profile.tables.formats.upper >= 777
        {
            use mc_protocol::codec::ReadMc;
            let mut body = frame.body.as_ref();
            let hand = match body.read_varint()? {
                0 => Hand::Main,
                1 => Hand::Off,
                _ => anyhow::bail!("invalid legacy swing body"),
            };
            anyhow::ensure!(body.is_empty(), "invalid legacy swing body");
            return Ok(Some(Serverbound::LegacySwing(hand)));
        }
        let canonical_name = match name {
            "minecraft:punch" if profile.tables.formats.upgrades() => "minecraft:swing",
            "minecraft:spectate_entity" => "minecraft:spectator_action",
            other => other,
        };
        let canonical = names.canonical_id(canonical_name);
        let next = match (self.phase, name) {
            (Phase::Login, "minecraft:login_acknowledged") => Some(Phase::Configuration),
            (Phase::Configuration, "minecraft:finish_configuration") => Some(Phase::Play),
            (Phase::Play, "minecraft:configuration_acknowledged") => Some(Phase::Configuration),
            _ => None,
        };
        let canonical = canonical.with_context(|| {
            format!(
                "missing target packet {} -> {} {:?} {name} id {:#04x}",
                profile.tables.formats.lower, profile.tables.formats.upper, self.phase, frame.id
            )
        })?;
        if self.phase == Phase::Play {
            match play::serverbound_body(self, name, &frame.body).with_context(|| {
                format!(
                    "translating protocol {} {name}",
                    profile.tables.formats.lower
                )
            })? {
                None => return Ok(None),
                Some(Cow::Borrowed(_)) => {}
                Some(Cow::Owned(body)) => frame.body = Bytes::from(body),
            }
        }
        if let Some(next) = next {
            self.phase = next;
            self.pending_disconnect_phase = None;
        }
        frame.id = canonical;
        Ok(Some(Serverbound::Frame(frame)))
    }

    /// Translate whole pre-framed Play frames (`compression` as on the wire).
    #[cfg(test)]
    pub fn clientbound_frames(
        &mut self,
        framed: &[u8],
        compression: Compression,
    ) -> Result<BytesMut> {
        let mut input = BytesMut::from(framed);
        let mut out = BytesMut::with_capacity(framed.len());
        while let Some(frame) = mc_protocol::frame::try_decode_frame(&mut input, compression)? {
            if let Some((id, body)) = self.clientbound(frame.id, &frame.body)? {
                mc_protocol::frame::append_frame(&mut out, id, &body, compression)?;
            }
        }
        anyhow::ensure!(input.is_empty(), "partial frame in a pre-framed batch");
        Ok(out)
    }
}

impl super::StepSession for Session {
    fn clientbound(
        &mut self,
        direction: super::Direction,
        frame: RawFrame,
    ) -> Result<Option<RawFrame>> {
        self.orient(direction)?;
        self.clientbound_frame(frame)
    }

    fn serverbound(
        &mut self,
        direction: super::Direction,
        frame: RawFrame,
    ) -> Result<Option<Serverbound>> {
        self.orient(direction)?;
        self.serverbound(frame)
    }

    fn split(&self) -> Box<dyn super::StepSession> {
        self.split_box()
    }
}

#[cfg(test)]
pub(super) fn test_profile(tables: Tables) -> Arc<Profile> {
    Arc::new(Profile {
        tables,
        upgrade: None,
    })
}

#[cfg(test)]
fn test_session(tables: Tables) -> Session {
    Session::new(Arc::new(Profile {
        tables,
        upgrade: None,
    }))
}

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
