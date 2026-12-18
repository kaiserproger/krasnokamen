//! A grant belongs to exactly one settlement. Names are selectors/display only;
//! the authenticated connection UUID is the only player authority.
use super::ui_text::{self, Key, Lang};
use super::{SettlementId, SettlementRecord};
use crate::boundary::PlayerChange;
use crate::tick::TickState;
use mc_domain::ConnectionId;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const MAX_GRANTS: usize = 64;

/// Before roles, every persisted grant (including pending invitations) was
/// exactly a manager grant. Missing roles retain those rights, never more.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    #[default]
    Manager,
    CoOwner,
    Member,
}

impl Role {
    pub(super) fn label(self) -> Key {
        match self {
            Self::Manager => Key::Manager,
            Self::CoOwner => Key::CoOwner,
            Self::Member => Key::Member,
        }
    }

    pub(super) fn manages(self) -> bool {
        matches!(self, Self::Manager | Self::CoOwner)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Invite(String, Role),
    Accept,
    Decline,
    Leave,
    Revoke(String),
    Demote(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Grant {
    pub player: Uuid,
    pub name: String,
    #[serde(default)]
    pub role: Role,
    pub accepted: bool,
    /// Settlement revision at the last change to this particular grant. A
    /// withdrawn and reissued invitation is not the one in an old dialog.
    pub version: u64,
}

pub(super) fn owner(record: &SettlementRecord) -> Option<Uuid> {
    record.owner.as_deref()?.parse().ok()
}

pub(super) fn grant(record: &SettlementRecord, actor: Uuid) -> Option<&Grant> {
    record.managers.iter().find(|grant| grant.player == actor)
}

pub(super) fn active_role(record: &SettlementRecord, actor: Uuid) -> Option<Role> {
    grant(record, actor).filter(|g| g.accepted).map(|g| g.role)
}

/// Even operators cannot issue rights in the founder's name.
pub(super) fn can_grant(record: &SettlementRecord, actor: Uuid, role: Role) -> bool {
    owner(record) == Some(actor)
        || (role != Role::CoOwner && active_role(record, actor) == Some(Role::CoOwner))
}

pub(super) fn interactive(state: &TickState, connection: ConnectionId) -> bool {
    state
        .connections
        .entity_of(connection)
        .and_then(|entity| state.players.get(&entity))
        .is_some_and(|player| !player.spectator())
}

pub(super) fn validate(record: &SettlementRecord) -> Result<(), &'static str> {
    if record.managers.is_empty() {
        return Ok(());
    }
    let owner = owner(record).ok_or("management grant without a player owner")?;
    if record.managers.len() > MAX_GRANTS {
        return Err("too many settlement management grants");
    }
    for (index, grant) in record.managers.iter().enumerate() {
        if grant.player == owner
            || !super::valid_name(&grant.name)
            || grant.version == 0
            || grant.version > record.revision
            || record.managers[..index]
                .iter()
                .any(|other| other.player == grant.player || other.version == grant.version)
        {
            return Err("invalid or duplicate settlement management grant");
        }
    }
    Ok(())
}

/// Refuse ambiguous names rather than relying on connection iteration order.
fn online<'a>(state: &'a TickState, target: &str) -> Result<Option<(Uuid, &'a str)>, Key> {
    let uuid = target.parse::<Uuid>().ok();
    let mut players = state
        .connections
        .all_connections()
        .filter_map(|connection| {
            let player = state.connections.uuid_of(connection)?;
            let name = state
                .connections
                .name_of(state.connections.entity_of(connection)?)?;
            (uuid == Some(player) || name == target).then_some((player, name))
        });
    let found = players.next();
    if players.next().is_some() {
        return Err(Key::AmbiguousPlayer);
    }
    Ok(found)
}

fn revoke_index(state: &TickState, grants: &[Grant], target: &str) -> Result<usize, Key> {
    let uuid = target.parse::<Uuid>().ok();
    let current = if uuid.is_none() {
        online(state, target)?.map(|(player, _)| player)
    } else {
        uuid
    };
    let mut found = None;
    for (index, grant) in grants.iter().enumerate() {
        if current == Some(grant.player) || (uuid.is_none() && grant.name == target) {
            if found.is_some() || current.is_some_and(|player| grant.player != player) {
                return Err(Key::AmbiguousPlayer);
            }
            found = Some(index);
        }
    }
    found.ok_or(Key::GrantGone)
}

enum Change {
    Invite(Grant),
    Accept(usize),
    Depart(usize),
    Revoke(usize),
    Demote(usize),
}

fn prepare(
    state: &TickState,
    record: &SettlementRecord,
    connection: ConnectionId,
    action: &Action,
    expected: Option<u64>,
    version: u64,
) -> Result<Change, Key> {
    let actor = state
        .connections
        .uuid_of(connection)
        .ok_or(Key::AdmissionUnavailable)?;
    if !interactive(state, connection) {
        return Err(Key::Denied);
    }
    let grants = &record.managers;
    let current = |grant: &Grant| expected.is_none_or(|version| version == grant.version);
    match action {
        Action::Invite(target, role) => {
            if !can_grant(record, actor, *role) {
                return Err(Key::GrantDenied);
            }
            let (player, name) = online(state, target)?.ok_or(Key::PlayerNotHere)?;
            if owner(record) == Some(player) || grant(record, player).is_some() {
                return Err(Key::AlreadyInvited);
            }
            if !super::valid_name(name) {
                return Err(Key::PlayerNotHere);
            }
            if grants.len() == MAX_GRANTS {
                return Err(Key::ManagersFull);
            }
            Ok(Change::Invite(Grant {
                player,
                name: name.to_owned(),
                role: *role,
                accepted: false,
                version,
            }))
        }
        Action::Revoke(target) | Action::Demote(target) => {
            if !can_grant(record, actor, Role::Member) {
                return Err(Key::GrantDenied);
            }
            let index = revoke_index(state, grants, target)?;
            let grant = &grants[index];
            if !current(grant) {
                return Err(Key::GrantGone);
            }
            if matches!(action, Action::Demote(_)) {
                if owner(record) != Some(actor) {
                    return Err(Key::GrantDenied);
                }
                if !grant.accepted || !grant.role.manages() {
                    return Err(Key::GrantGone);
                }
                return Ok(Change::Demote(index));
            }
            if !can_grant(record, actor, grant.role) {
                return Err(Key::GrantDenied);
            }
            Ok(Change::Revoke(index))
        }
        Action::Accept | Action::Decline | Action::Leave => {
            let index = grants
                .iter()
                .position(|grant| {
                    grant.player == actor
                        && grant.accepted == matches!(action, Action::Leave)
                        && current(grant)
                })
                .ok_or(Key::GrantGone)?;
            if matches!(action, Action::Accept) {
                Ok(Change::Accept(index))
            } else {
                Ok(Change::Depart(index))
            }
        }
    }
}

/// Commands address the current grant by name/UUID. Buttons additionally bind
/// the displayed grant version, never the whole (independently changing) town.
pub(crate) fn apply(
    state: &mut TickState,
    connection: ConnectionId,
    id: SettlementId,
    action: &Action,
    expected: Option<u64>,
) -> String {
    let lang = Lang::of(state.connections.locale_of(connection));
    let record = state.settlements.get(id).expect("resolved settlement");
    let Some(version) = record.revision.checked_add(1) else {
        return ui_text::text(lang, Key::AdmissionUnavailable).to_owned();
    };
    let change = match prepare(state, record, connection, action, expected, version) {
        Ok(change) => change,
        Err(reason) => return ui_text::text(lang, reason).to_owned(),
    };
    let record = state.settlements.get_mut(id).expect("validated settlement");
    record.revision = version;
    let message = |lang, key, role: Role| {
        ui_text::fill(
            ui_text::text(lang, key),
            &[
                ("name", &record.name),
                ("role", ui_text::text(lang, role.label())),
            ],
        )
    };
    let (player, role, reply, notification) = match change {
        Change::Invite(grant) => {
            let (player, role) = (grant.player, grant.role);
            record.managers.push(grant);
            (player, role, Key::InviteSent, Key::InviteReceived)
        }
        Change::Accept(index) => {
            let grant = &mut record.managers[index];
            grant.accepted = true;
            grant.version = version;
            return message(lang, Key::Accepted, grant.role);
        }
        Change::Depart(index) => {
            let grant = record.managers.remove(index);
            let key = if grant.accepted {
                Key::Left
            } else {
                Key::Declined
            };
            return message(lang, key, grant.role);
        }
        Change::Revoke(index) => {
            let grant = record.managers.remove(index);
            (grant.player, grant.role, Key::Revoked, Key::AccessWithdrawn)
        }
        Change::Demote(index) => {
            let grant = &mut record.managers[index];
            grant.role = Role::Member;
            grant.version = version;
            (grant.player, grant.role, Key::Demoted, Key::NowMember)
        }
    };
    let reply = message(lang, reply, role);
    let recipient = state
        .connections
        .all_connections()
        .find(|&other| state.connections.uuid_of(other) == Some(player));
    if let Some(other) = recipient {
        let locale = Lang::of(state.connections.locale_of(other));
        let message = message(locale, notification, role);
        state.push_player(other, PlayerChange::Chat { message });
    }
    reply
}
