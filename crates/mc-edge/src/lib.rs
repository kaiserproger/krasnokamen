//! Network edge for core model v2 (ADR 0013).
//!
//! I/O threads own sockets and connection state; they decode packets off-tick
//! into [`mc_core::boundary::PlayerInput`] and submit them to the core, then
//! fan out each [`mc_core::boundary::TickOutput`] per viewer in parallel.
//! The edge never reads or writes core state except through the boundary.
//!
//! Entity interest uses the sorted chunk index. Publish shares dimension-local
//! change buckets; viewers retain their window and planning buffers. Movement
//! follows the vanilla type's id-phased update interval and horizontal tracking
//! square, capped by view distance and gated on the client holding the chunk
//! ([`recorder`] connections track every type to their full view distance).
//! A due phase crossed by coalesced snapshots is reconciled on the next observed
//! tick, so a viewer cannot permanently miss an entity's update phase.
//! Tracked baselines advance only when the whole packet group fits world credit;
//! deferred moves, appearance changes and removals are reconciled later, the
//! most overdue and nearest first.
//!
//! Slow-consumer policy (see [`fanout`]): per-connection bounded outbound
//! queues; fanout uses `try_send` and never blocks the tick. World packets
//! (chunk data, entity moves) are planned within the world queue's free
//! frame slots and bytes, so none is dropped; what does not fit is planned
//! again from a newer snapshot. Reliable packets (disconnect, block ack,
//! inventory, health) are retained up to the bound, then the connection is
//! dropped rather than stalling the tick.

pub use mc_core::boundary;

mod admin;
pub mod advancements;
pub mod anti_xray;
pub mod backup;
mod boss_bars;
pub mod chunks;
mod command_tree;
pub mod computer;
pub mod config;
pub mod configuration;
pub mod connection;
mod console;
pub mod content_cache;
pub mod content_import;
pub mod crypto;
pub mod dashboard;
pub mod decode;
mod dh;
mod dimensions;
pub(crate) mod faction_teams;
pub mod fanout;
pub mod handshake;
mod horizon_lod;
mod host_telemetry;
mod light;
mod lod;
pub mod login;
pub mod msmp;
pub mod operator_cli;
pub mod plan;
pub mod play;
mod plugin_loader;
pub(crate) mod profile_store;
pub mod proxy;
pub mod recipes;
pub mod recorder;
pub mod server;
pub(crate) mod settlement_labels;
pub mod startup_data;
pub mod startup_warnings;
pub mod status;
pub mod translation;

mod conn_limit;
mod edge_runtime;
pub use edge_runtime::run_on_edge_runtime;
mod remote_admin;
mod resource_pack;
mod screen;
mod screen_service;
mod server_properties;
mod svc;
mod svc_service;
mod vanilla_items;
mod voice;
mod voice_service;

#[cfg(test)]
mod plugin_tests;

#[cfg(test)]
mod plugin_command_tree_tests;

#[cfg(test)]
mod settlement_command_tree_tests;

#[cfg(test)]
mod plugin_wire_tests;
