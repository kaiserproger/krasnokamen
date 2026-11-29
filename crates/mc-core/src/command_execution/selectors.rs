//! Target selector matching and resolution for command execution.
//! Moved verbatim from `command_execution.rs`.

use super::*;
fn rotation_matches(value: f32, range: (Option<f32>, Option<f32>)) -> bool {
    let wrap = |value: f32| (value + 180.0).rem_euclid(360.0) - 180.0;
    let value = wrap(value);
    let min = range.0.map_or(-180.0, wrap);
    let max = range.1.map_or(180.0, wrap);
    if min > max {
        value >= min || value <= max
    } else {
        value >= min && value <= max
    }
}

/// Java target-selector option families beyond type/name/position: scores,
/// tag, team, level, gamemode, pitch/yaw, nbt and advancements.
pub(super) fn options_match(
    state: &TickState,
    slot: crate::entities::EntitySlot,
    selector: &Selector,
) -> bool {
    let body = state.entities.body(slot);
    let mut uuid_buffer = uuid::Uuid::encode_buffer();
    let holder: Option<&str> = if !selector.scores.is_empty() || selector.team.is_some() {
        Some(if let Some(name) = state.connections.name_of(body.id) {
            name
        } else {
            state
                .entities
                .row(slot)
                .uuid
                .hyphenated()
                .encode_lower(&mut uuid_buffer)
        })
    } else {
        None
    };
    for (objective, (min, max)) in &selector.scores {
        let value = state
            .scoreboard
            .scores
            .get(holder.expect("score holder"))
            .and_then(|scores| scores.get(objective))
            .map(|score| score.value);
        let inside = match value {
            Some(value) => min.is_none_or(|min| value >= min) && max.is_none_or(|max| value <= max),
            None => min.is_none() && max.is_none(),
        };
        if !inside {
            return false;
        }
    }
    let entity_data = if !selector.tags.is_empty() || !selector.nbt.is_empty() {
        match crate::command_data::entity(state, body.id) {
            Ok(tag) => Some(tag),
            Err(_) => return false,
        }
    } else {
        None
    };
    if let Some(Tag::Compound(fields)) = &entity_data {
        let tags = fields
            .iter()
            .find_map(|(name, value)| match (name.as_str(), value) {
                ("Tags", Tag::List(list)) => Some(&list.elements),
                _ => None,
            });
        for (tag, inverted) in &selector.tags {
            let matched = if tag.is_empty() {
                tags.is_none_or(Vec::is_empty)
            } else {
                tags.is_some_and(|tags| {
                    tags.iter()
                        .any(|value| matches!(value, Tag::String(value) if value == tag))
                })
            };
            if matched == *inverted {
                return false;
            }
        }
    }
    if let Some((team, inverted)) = &selector.team {
        let holder = holder.expect("team holder");
        let member = match team.as_str() {
            "" => state
                .scoreboard
                .teams
                .values()
                .all(|entry| !entry.members.contains(holder)),
            name => state
                .scoreboard
                .teams
                .get(name)
                .is_some_and(|entry| entry.members.contains(holder)),
        };
        if member == *inverted {
            return false;
        }
    }
    if let Some((min, max)) = selector.level {
        let level = state
            .players
            .get(&body.id)
            .map(|player| player.vitals.experience.level);
        match level {
            Some(level) => {
                if min.is_some_and(|min| level < min) || max.is_some_and(|max| level > max) {
                    return false;
                }
            }
            None => return false,
        }
    }
    if let Some((mode, inverted)) = &selector.gamemode {
        let Some(player) = state.players.get(&body.id) else {
            return false;
        };
        if (&player.game_mode == mode) == *inverted {
            return false;
        }
    }
    if selector.pitch.is_some() || selector.yaw.is_some() {
        let [yaw, pitch, _] = state.entities.rot(slot);
        if selector
            .pitch
            .is_some_and(|range| !rotation_matches(pitch, range))
            || selector
                .yaw
                .is_some_and(|range| !rotation_matches(yaw, range))
        {
            return false;
        }
    }
    if let Some(actual) = &entity_data {
        for (expected, inverted) in &selector.nbt {
            if crate::command_nbt_path::matches(expected, actual) == *inverted {
                return false;
            }
        }
    }
    for (id, granted) in &selector.advancements {
        let done = state
            .players
            .get(&body.id)
            .and_then(|player| player.advancement_progress.as_object())
            .and_then(|progress| progress.get(id))
            .and_then(|entry| entry.get("done"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        if done != *granted {
            return false;
        }
    }
    true
}

/// The loot-context facts a `predicate=` option evaluates against: the candidate
/// as `this`, with its own scores and location, the day time, weather and a fresh
/// random draw. Vanilla binds `distance` to the candidate itself, so it is zero.
fn predicate_event(state: &TickState, entity: EntityId) -> serde_json::Value {
    predicate_event_at(
        state,
        entity,
        crate::advancements::location_snapshot(state, entity),
    )
}

/// The same facts with the loot origin supplied by the caller, for
/// `/execute ... if predicate`: vanilla binds `ORIGIN` to the command context,
/// which `positioned`/`in` move away from the executor's body.
pub(crate) fn predicate_event_at(
    state: &TickState,
    entity: EntityId,
    location: serde_json::Value,
) -> serde_json::Value {
    let mut player = crate::advancements::entity_snapshot(state, entity);
    player["distance"] = serde_json::json!({
        "x":0.0, "y":0.0, "z":0.0, "horizontal":0.0, "absolute":0.0
    });
    let holder = state
        .connections
        .name_of(entity)
        .map(str::to_owned)
        .or_else(|| {
            state
                .entities
                .slot_of(entity)
                .map(|slot| state.entities.row(slot).uuid.hyphenated().to_string())
        });
    if let (serde_json::Value::Object(fields), Some(holder)) = (&mut player, holder) {
        let scores = state.scoreboard.scores.get(&holder).map(|scores| {
            scores
                .iter()
                .map(|(objective, score)| (objective.clone(), score.value.into()))
                .collect::<serde_json::Map<String, serde_json::Value>>()
        });
        fields.insert(
            "scores".into(),
            serde_json::Value::Object(scores.unwrap_or_default()),
        );
    }
    let draws = state.command_context.random_draws.get();
    state
        .command_context
        .random_draws
        .set(draws.wrapping_add(1));
    let mut stream = draws
        .wrapping_add(state.tick)
        .wrapping_add((entity.0 as u32 as u64) << 32)
        .wrapping_add(0x9e3779b97f4a7c15);
    stream = (stream ^ (stream >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    stream = (stream ^ (stream >> 27)).wrapping_mul(0x94d049bb133111eb);
    let draw = ((stream ^ (stream >> 31)) >> 11) as f64 / (1u64 << 53) as f64;
    serde_json::json!({
        "player": player,
        "location": location,
        "time": state.day_time,
        "weather": {
            "raining": state.weather.0 != crate::commands::Weather::Clear,
            "thundering": state.thundering,
        },
        "random": draw,
    })
}

pub(crate) fn selector(
    state: &TickState,
    executor: EntityId,
    selector: &Selector,
    packs: &crate::datapacks::PackSet,
) -> Result<Vec<EntityId>, String> {
    // Vanilla resolves the id only at evaluation time and treats a missing one
    // as "this candidate does not match", before the `!` inversion is applied
    // (`EntitySelectorOptions.lambda$bootStrap$56`: registry lookup, then
    // `Optional.isEmpty -> false`; `ixor` with the invert flag only after it).
    // So `predicate=<missing>` and `predicate=!<missing>` both select nothing,
    // while `/execute if predicate <missing>` stays a parse error
    // (`ResourceOrIdArgument.ErrorReferenceResult`, `resource_or_id.no_such_element`).
    let predicates = selector
        .predicates
        .iter()
        .map(|(id, inverted)| {
            packs
                .predicates
                .get(id.as_str())
                .map(|predicate| (predicate, *inverted))
        })
        .collect::<Vec<_>>();
    let origin = crate::command_console::pose(state, executor)
        .map(|(position, _)| position)
        .unwrap_or_else(|| state.world.world_spawn_position());
    let origin: [f64; 3] =
        std::array::from_fn(|axis| selector.position[axis].unwrap_or(origin[axis]));
    let players_only = matches!(
        selector.kind,
        SelectorKind::Nearest | SelectorKind::AllPlayers | SelectorKind::Random
    );
    let mut candidates: Vec<_> = state
        .entities
        .slots()
        .filter_map(|slot| {
            let body = state.entities.body(slot);
            let row = state.entities.row(slot);
            // Player selectors include retained dead players; entity
            // selectors @e and @n admit only living entities.
            let dead_player = !body.alive && matches!(body.kind, EntityKind::Player { .. });
            let admitted = body.alive
                || (dead_player
                    && !matches!(
                        selector.kind,
                        SelectorKind::Entities | SelectorKind::NearestEntity
                    ));
            if !admitted
                || (players_only && !matches!(body.kind, EntityKind::Player { .. }))
                || (selector.kind == SelectorKind::Executor && body.id != executor)
            {
                return None;
            }
            for (kind, is_tag, inverted) in &selector.entity_types {
                let matched = if *is_tag {
                    entity_type_tags(state, body.id)
                        .iter()
                        .any(|tag| *tag == kind.as_str())
                } else {
                    entity_type_name(state, body.id) == Some(kind.as_str())
                };
                if matched == *inverted {
                    return None;
                }
            }
            if !selector.names.is_empty() {
                let actual = state
                    .connections
                    .name_of(body.id)
                    .map(std::borrow::Cow::Borrowed)
                    .or_else(|| {
                        row.appearance
                            .custom_name
                            .as_ref()
                            .map(|name| name.localized_text(state.registry.text_language()))
                    })
                    .unwrap_or_else(|| std::borrow::Cow::Owned(plain_entity_name(state, body.id)));
                for (name, inverted) in &selector.names {
                    if (actual == name.as_str()) == *inverted {
                        return None;
                    }
                }
            }
            if !options_match(state, slot, selector) {
                return None;
            }
            let pos = state.entities.pos(slot);
            if selector.extent.iter().any(Option::is_some)
                && (0..3).any(|axis| {
                    let extent = selector.extent[axis].unwrap_or(0.0);
                    let min = pos[axis] - if axis == 1 { 0.0 } else { body.half_width };
                    let max = pos[axis]
                        + if axis == 1 {
                            body.height
                        } else {
                            body.half_width
                        };
                    max <= origin[axis] + extent.min(0.0)
                        || min >= origin[axis] + extent.max(0.0) + 1.0
                })
            {
                return None;
            }
            let distance = (pos[0] - origin[0]).powi(2)
                + (pos[1] - origin[1]).powi(2)
                + (pos[2] - origin[2]).powi(2);
            if let Some((min, max)) = selector.distance
                && (min.is_some_and(|min| distance < min * min)
                    || max.is_some_and(|max| distance > max * max))
            {
                return None;
            }
            Some((body.id, distance))
        })
        .collect();
    if !predicates.is_empty() {
        // A missing predicate fails for every candidate and is not rescued by
        // `!`, so the whole selection is empty without touching the world.
        let Some(predicates) = predicates.iter().copied().collect::<Option<Vec<_>>>() else {
            return Ok(Vec::new());
        };
        for index in (0..candidates.len()).rev() {
            // `evaluate_predicate` reads the loot-context facts, so the candidate
            // must be bound as `this` inside the event, not passed as the event.
            let event = predicate_event(state, candidates[index].0);
            let mut matched = true;
            for (predicate, inverted) in &predicates {
                let evaluation = mc_data::advancements::evaluate_predicate(predicate, &event);
                if !evaluation.unsupported.is_empty() {
                    return Err(format!(
                        "Unsupported predicate: {:?}",
                        evaluation.unsupported
                    ));
                }
                matched &= evaluation.matches != *inverted;
            }
            if !matched {
                candidates.swap_remove(index);
            }
        }
    }
    Ok(order_and_limit(state, executor, selector, candidates))
}

/// The single owner of selector `sort=`/`limit=` semantics, shared by
/// per-world and cross-dimension resolution. `candidates` carry the squared
/// distance from the selector origin.
pub(crate) fn order_and_limit(
    state: &TickState,
    executor: EntityId,
    selector: &crate::commands::Selector,
    mut candidates: Vec<(EntityId, f64)>,
) -> Vec<EntityId> {
    let sort = selector.sort.unwrap_or(match selector.kind {
        SelectorKind::Nearest | SelectorKind::NearestEntity => SelectorSort::Nearest,
        SelectorKind::Random => SelectorSort::Random,
        _ => SelectorSort::Arbitrary,
    });
    match sort {
        SelectorSort::Nearest => candidates.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0))),
        SelectorSort::Furthest => {
            candidates.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)))
        }
        // Java shuffles on every evaluation (`ORDER_RANDOM` calls
        // `Collections.shuffle` per selection), so repeated same-tick
        // evaluations draw again instead of reusing one deterministic
        // permutation. A per-call SplitMix64 stream keyed by a shared
        // counter gives fresh bounded randomness without vanilla bit-exact
        // RNG claims.
        SelectorSort::Random => {
            let count = state.command_context.random_draws.get();
            state
                .command_context
                .random_draws
                .set(count.wrapping_add(candidates.len() as u64));
            let mut stream = count
                .wrapping_add(state.tick)
                .wrapping_add((executor.0 as u32 as u64) << 32);
            let mut keys = Vec::with_capacity(candidates.len());
            for _ in 0..candidates.len() {
                stream = stream.wrapping_add(0x9e3779b97f4a7c15);
                let mut value = stream;
                value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
                keys.push(value ^ (value >> 31));
            }
            let mut keyed: Vec<_> = candidates.into_iter().zip(keys).collect();
            keyed.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.0.cmp(&b.0.0)));
            candidates = keyed.into_iter().map(|(entry, _)| entry).collect();
        }
        SelectorSort::Arbitrary => candidates.sort_by_key(|(id, _)| *id),
    }
    let default_limit = if matches!(
        selector.kind,
        SelectorKind::Nearest
            | SelectorKind::NearestEntity
            | SelectorKind::Random
            | SelectorKind::Executor
    ) {
        1
    } else {
        usize::MAX
    };
    candidates
        .into_iter()
        .take(selector.limit.unwrap_or(default_limit))
        .map(|(id, _)| id)
        .collect()
}

pub(crate) fn resolve_target(
    state: &TickState,
    executor: EntityId,
    target: &Target,
) -> Result<Vec<EntityId>, String> {
    Ok(match target {
        Target::Entity(entity) => state
            .entities
            .slot_of(*entity)
            .map(|_| vec![*entity])
            .unwrap_or_default(),
        Target::Executor => state
            .entities
            .slot_of_any(executor)
            .map(|_| vec![executor])
            .unwrap_or_default(),
        Target::Nearest | Target::AllPlayers => selector(
            state,
            executor,
            &Selector {
                kind: if matches!(target, Target::Nearest) {
                    SelectorKind::Nearest
                } else {
                    SelectorKind::AllPlayers
                },
                entity_types: Vec::new(),
                names: Vec::new(),
                scores: Vec::new(),
                tags: Vec::new(),
                team: None,
                level: None,
                gamemode: None,
                pitch: None,
                yaw: None,
                nbt: Vec::new(),
                predicates: Vec::new(),
                advancements: Vec::new(),
                distance: None,
                position: [None; 3],
                extent: [None; 3],
                limit: None,
                sort: None,
            },
            state.datapacks.packs(),
        )?,
        Target::Selector(value) => {
            return selector(state, executor, value, state.datapacks.packs());
        }
        Target::Player(name) => {
            let uuid = uuid::Uuid::parse_str(name).ok();
            state
                .entities
                .slots()
                .filter_map(|slot| {
                    let body = state.entities.body(slot);
                    let row = state.entities.row(slot);
                    let is_player = matches!(body.kind, EntityKind::Player { .. });
                    let actual = state
                        .connections
                        .name_of(body.id)
                        .or(row.appearance.custom_name.as_deref())
                        .unwrap_or_else(|| entity_type_name(state, body.id).unwrap_or(""));
                    ((body.alive || is_player) && (actual == name || uuid == Some(row.uuid)))
                        .then_some(body.id)
                })
                .collect()
        }
    })
}

/// Whether a selector's declared shape admits at most one entity: an
/// explicit limit, or a single-type variable without options that widen it.
/// Used before resolution so `/tp @s @a` rejects on declared maximum rather
/// than on the resolved count.
pub(super) fn single_target(target: &Target) -> bool {
    match target {
        Target::Entity(_) | Target::Executor | Target::Nearest => true,
        Target::Selector(selector) => {
            if selector.limit.is_some_and(|limit| limit <= 1) {
                return true;
            }
            matches!(
                selector.kind,
                SelectorKind::Nearest
                    | SelectorKind::NearestEntity
                    | SelectorKind::Executor
                    | SelectorKind::Random
            ) && selector.limit.is_none()
        }
        _ => false,
    }
}

/// Players addressed by a player-only command. Java rejects a non-player
/// selector shape (`@e`, entity tags) at admission — before state mutation —
/// instead of filtering to the player subset afterwards. `/give @e stone`
/// errors rather than granting to online players.
pub(crate) fn player_targets(
    state: &TickState,
    executor: EntityId,
    target: &Target,
) -> Result<Vec<EntityId>, String> {
    if let Target::Selector(selector) = target
        && !matches!(
            selector.kind,
            SelectorKind::Nearest
                | SelectorKind::AllPlayers
                | SelectorKind::Random
                | SelectorKind::Executor
        )
    {
        return Ok(Vec::new());
    }
    let mut targets = resolve_target(state, executor, target)?;
    targets.retain(|id| state.players.contains_key(id));
    Ok(targets)
}
