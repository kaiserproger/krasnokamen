//! All role changes share command admission. A button targets a UUID and the
//! version of the displayed grant, never its position in the roster.
use super::{Button, ClickPayload, Ctx, Input, Key, button, frame, main_screen, present};
use crate::settlements::SettlementRecord;
use crate::settlements::management::{self, Action, Role};
use crate::tick::TickState;
use mc_domain::ConnectionId;
use mc_nbt::Tag;

const PAGE: usize = 4;

pub(super) fn hub(
    state: &TickState,
    connection: ConnectionId,
    ctx: &Ctx,
    record: &SettlementRecord,
    buttons: &mut Vec<Button>,
    body: &mut String,
) {
    let Some(actor) = state.connections.uuid_of(connection) else {
        return;
    };
    if ctx.manage && management::can_grant(record, actor, Role::Member) {
        buttons.push(button(ctx.t(Key::Managers), "managers", ctx.id));
    }
    let deposit = ctx.can_deposit(state, connection);
    if !deposit && record.owner.is_some() {
        body.push('\n');
        body.push_str(ctx.t(Key::ViewOnly));
    }
    let Some(grant) = management::grant(record, actor) else {
        return;
    };
    let role = ctx.t(grant.role.label());
    let control = |key, action| {
        button(ctx.t(key), action, ctx.id).with("grant", Tag::String(grant.version.to_string()))
    };
    body.push('\n');
    if grant.accepted {
        body.push_str(&ctx.f(Key::YourRole, &[("role", role)]));
        if grant.role == Role::Member && deposit {
            body.push('\n');
            body.push_str(ctx.t(Key::Contribution));
            buttons.push(button(ctx.t(Key::KindStorage), "storage", ctx.id));
        }
        buttons.push(control(Key::Leave, "leave"));
    } else {
        body.push_str(&ctx.f(
            Key::InviteReceived,
            &[("name", &record.name), ("role", role)],
        ));
        buttons.push(control(Key::AcceptInvite, "accept"));
        buttons.push(control(Key::Decline, "decline"));
    }
}

pub(super) fn dispatch(
    state: &mut TickState,
    connection: ConnectionId,
    ctx: &Ctx,
    action: &str,
    payload: ClickPayload<'_>,
) {
    let Some(actor) = state.connections.uuid_of(connection) else {
        return;
    };
    let page = payload
        .string("page")
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    if action == "mine" {
        return mine(state, connection, ctx, actor, page);
    }
    let version = payload.string("grant").and_then(|value| value.parse().ok());
    if matches!(action, "accept" | "decline" | "leave") {
        let request = match action {
            "accept" => Action::Accept,
            "decline" => Action::Decline,
            _ => Action::Leave,
        };
        let note = match version {
            Some(_) => management::apply(state, connection, ctx.id, &request, version),
            None => ctx.t(Key::GrantGone).to_owned(),
        };
        if let Some(updated) = super::ctx(state, connection, ctx.id) {
            main_screen(state, connection, &updated, &note);
        }
        return;
    }
    let record = state.settlements.get(ctx.id).expect("resolved settlement");
    if !ctx.manage || !management::can_grant(record, actor, Role::Member) {
        return main_screen(state, connection, ctx, ctx.t(Key::GrantDenied));
    }
    let founder = management::owner(record) == Some(actor);
    let note = match action {
        "managers" => String::new(),
        "invite" | "invite_member" | "invite_co_owner" => {
            let role = match action {
                "invite_member" => Role::Member,
                "invite_co_owner" => Role::CoOwner,
                _ => Role::Manager,
            };
            let player = payload.string("player").unwrap_or_default().trim();
            management::apply(
                state,
                connection,
                ctx.id,
                &Action::Invite(player.to_owned(), role),
                None,
            )
        }
        "revoke" | "demote" => match (payload.string("target"), version) {
            (Some(player), Some(_)) => {
                let request = if action == "demote" {
                    Action::Demote(player.to_owned())
                } else {
                    Action::Revoke(player.to_owned())
                };
                management::apply(state, connection, ctx.id, &request, version)
            }
            _ => ctx.t(Key::GrantGone).to_owned(),
        },
        _ => unreachable!(),
    };
    roster(state, connection, ctx, founder, page, &note);
}

fn navigation(ctx: &Ctx, buttons: &mut Vec<Button>, action: &str, page: usize, last: usize) {
    for (label, next) in [
        ("←", page.checked_sub(1)),
        ("→", (page < last).then_some(page + 1)),
    ] {
        if let Some(next) = next {
            buttons.push(button(label, action, ctx.id).with("page", Tag::String(next.to_string())));
        }
    }
    buttons.push(button(ctx.t(Key::Back), "back", ctx.id));
}

fn roster(
    state: &mut TickState,
    connection: ConnectionId,
    ctx: &Ctx,
    founder: bool,
    page: usize,
    note: &str,
) {
    let record = state.settlements.get(ctx.id).expect("resolved settlement");
    let grants = record
        .managers
        .iter()
        .filter(|grant| founder || grant.role != Role::CoOwner);
    let last = grants.clone().count().saturating_sub(1) / PAGE;
    let page = page.min(last);
    let mut buttons = Vec::new();
    for (role, action) in [
        (Role::Manager, "invite"),
        (Role::Member, "invite_member"),
        (Role::CoOwner, "invite_co_owner"),
    ] {
        if founder || role != Role::CoOwner {
            let label = ctx.f(Key::Invite, &[("role", ctx.t(role.label()))]);
            buttons.push(button(label, action, ctx.id));
        }
    }
    for grant in grants.skip(page * PAGE).take(PAGE) {
        let status = if grant.accepted {
            Key::ActiveGrant
        } else {
            Key::PendingGrant
        };
        let label = ctx.f(
            status,
            &[("player", &grant.name), ("role", ctx.t(grant.role.label()))],
        );
        let control = |label: String, action| {
            let uuid = grant.player.to_string();
            let tooltip = format!("{label}\n{uuid}");
            button(label, action, ctx.id)
                .tooltip(tooltip)
                .with("target", Tag::String(uuid))
                .with("grant", Tag::String(grant.version.to_string()))
                .with("page", Tag::String(page.to_string()))
        };
        buttons.push(control(label, "revoke"));
        if founder && grant.accepted && grant.role.manages() {
            buttons.push(control(
                ctx.f(Key::Demote, &[("player", &grant.name)]),
                "demote",
            ));
        }
    }
    navigation(ctx, &mut buttons, "managers", page, last);
    let title = format!("{} · {}", ctx.t(Key::Managers), record.name);
    let dialog = frame(
        ctx,
        title,
        note,
        ctx.t(Key::ManagementPolicy).to_owned(),
        buttons,
    )
    .input(Input::text("player", ctx.t(Key::InviteTarget)).max_length(36));
    present(state, connection, ctx, "managers", dialog);
}

/// Local context still wins for `/settlement`. A player can also select any
/// village they belong to or were invited to, even inside a different one.
fn mine(
    state: &mut TickState,
    connection: ConnectionId,
    ctx: &Ctx,
    actor: uuid::Uuid,
    page: usize,
) {
    let villages = state.settlements.records().filter_map(|record| {
        let role = if management::owner(record) == Some(actor) {
            Key::Founder
        } else {
            let grant = management::grant(record, actor)?;
            if grant.accepted {
                grant.role.label()
            } else {
                Key::Invitation
            }
        };
        Some((record, role))
    });
    // A revoked grant can remove the last page while its button is open.
    // Retain only the last reachable page, without formatting skipped rows.
    let mut rows = [const { None }; PAGE];
    let mut count = 0_usize;
    for (index, row) in villages.enumerate() {
        if index / PAGE <= page {
            rows[index % PAGE] = Some(row);
        }
        count += 1;
    }
    let last = count.saturating_sub(1) / PAGE;
    let page = page.min(last);
    let mut buttons = Vec::new();
    for (record, role) in rows.into_iter().take(count - page * PAGE).flatten() {
        let label = format!("{} · {}", record.name, ctx.t(role));
        buttons.push(button(label, "main", record.id));
    }
    navigation(ctx, &mut buttons, "mine", page, last);
    let note = if count == 0 { ctx.t(Key::NoRoles) } else { "" };
    let dialog = frame(
        ctx,
        ctx.t(Key::Mine).to_owned(),
        note,
        String::new(),
        buttons,
    );
    present(state, connection, ctx, "mine", dialog);
}
