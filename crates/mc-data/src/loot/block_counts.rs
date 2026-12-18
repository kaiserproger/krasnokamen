//! A condition on a loot function gates that function, not the whole entry.
use super::{
    BlockLootContext, BlockLootEvaluationError, BlockStateCount, FortuneBonus, LootCount,
    LootError, MAX_BLOCK_OUTPUT_ITEMS, block_state_predicate, context::LootRandom,
    sample_loot_count, supported_count_bound, supported_count_provider, survives_explosion,
};
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Operation {
    Set(LootCount),
    Binomial { trials: u32, probability: f32 },
    Bonus(FortuneBonus),
    Decay,
}

impl Operation {
    pub(super) fn apply(
        self,
        count: u32,
        context: &BlockLootContext<'_>,
        random: &mut LootRandom,
    ) -> Result<u32, BlockLootEvaluationError> {
        match self {
            Self::Set(provider) => sample_loot_count(provider, random),
            Self::Binomial {
                trials,
                probability,
            } => Ok(binomial(trials, probability, random)),
            Self::Bonus(bonus) => bonus.try_apply(count, context.tool().fortune_level(), random),
            Self::Decay => {
                let Some(explosion) = context.explosion() else {
                    return Ok(count);
                };
                if u64::from(count) > MAX_BLOCK_OUTPUT_ITEMS {
                    return Err(BlockLootEvaluationError::ExplosionDecayInputLimitExceeded {
                        actual: u64::from(count),
                        maximum: MAX_BLOCK_OUTPUT_ITEMS,
                    });
                }
                Ok((0..count)
                    .filter(|_| survives_explosion(explosion, random))
                    .count() as u32)
            }
        }
    }

    // The simple explosion API has no tool and cannot sample count providers.
    pub(super) fn without_tool(self, count: LootCount) -> Option<LootCount> {
        match self {
            Self::Set(fixed @ LootCount::Fixed(_)) => Some(fixed),
            Self::Bonus(FortuneBonus::OreDrops | FortuneBonus::UniformBonusCount { .. }) => {
                Some(count)
            }
            Self::Set(_)
            | Self::Binomial { .. }
            | Self::Bonus(FortuneBonus::BinomialWithBonusCount { .. })
            | Self::Decay => None,
        }
    }
}

pub(super) fn binomial(trials: u32, probability: f32, random: &mut LootRandom) -> u32 {
    (0..trials)
        .filter(|_| random.next_float() < probability)
        .count() as u32
}

fn functions(node: &Value) -> Option<&[Value]> {
    match node.get("functions") {
        Some(functions) => Some(functions.as_array()?),
        None => Some(&[]),
    }
}

fn count_function(function: &Value) -> bool {
    matches!(
        function.get("function").and_then(Value::as_str),
        Some("minecraft:set_count" | "minecraft:apply_bonus" | "minecraft:explosion_decay")
    )
}

/// Each item runs its entry functions first, then its pool, then the table.
pub(super) fn take(
    path: &Path,
    entry: &mut Value,
    [pool, table]: [&Value; 2],
) -> Result<Option<(Vec<BlockStateCount>, bool)>, LootError> {
    let [Some(local), Some(pool), Some(table)] = [&*entry, pool, table].map(functions) else {
        return Ok(None);
    };
    let mut counts = Vec::new();
    let mut decay = false;
    let mut ordered = local
        .iter()
        .filter(|f| count_function(f))
        .chain(pool)
        .chain(table)
        .peekable();
    while let Some(function) = ordered.next() {
        if let Some(conditions) = function.get("conditions")
            && conditions.as_array().is_none_or(|conditions| {
                conditions.iter().any(|condition| {
                    condition.get("condition").and_then(Value::as_str)
                        != Some("minecraft:block_state_property")
                })
            })
        {
            return Ok(None);
        }
        let Some(predicate) = block_state_predicate(path, function, false)? else {
            return Ok(None);
        };
        let operation = match function.get("function").and_then(Value::as_str) {
            Some("minecraft:set_count") => set_count(function),
            Some("minecraft:apply_bonus") => fortune(function).map(Operation::Bonus),
            Some("minecraft:explosion_decay")
                if function.as_object().is_some_and(|fields| fields.len() == 1) =>
            {
                // Only terminal decay fits the fixed-count explosion evaluator.
                if ordered.peek().is_none() {
                    decay = true;
                    break;
                }
                Some(Operation::Decay)
            }
            _ => None,
        };
        let Some(operation) = operation else {
            return Ok(None);
        };
        counts.push(BlockStateCount {
            predicate,
            operation,
        });
    }
    if let Some(functions) = entry.get_mut("functions").and_then(Value::as_array_mut) {
        functions.retain(|function| !count_function(function));
    }
    Ok(Some((counts, decay)))
}

pub(super) fn is_binomial(value: &Value) -> bool {
    value.get("type").and_then(Value::as_str) == Some("minecraft:binomial")
}

fn set_count(function: &Value) -> Option<Operation> {
    if function
        .as_object()?
        .keys()
        .any(|key| !matches!(key.as_str(), "function" | "conditions" | "count" | "add"))
        || function.get("add").is_some_and(|add| add != false)
    {
        return None;
    }
    let count = function.get("count")?;
    if !is_binomial(count) {
        return supported_count_provider(count, true).map(Operation::Set);
    }
    if count.as_object()?.len() != 3 {
        return None;
    }
    let trials = supported_count_bound(count.get("n")?)?;
    let probability = count.get("p")?.as_f64()?;
    (trials <= 64 && (0.0..=1.0).contains(&probability)).then_some(Operation::Binomial {
        trials,
        probability: probability as f32,
    })
}

pub(super) fn fortune(function: &Value) -> Option<FortuneBonus> {
    if function.as_object()?.keys().any(|key| {
        !matches!(
            key.as_str(),
            "function" | "conditions" | "enchantment" | "formula" | "parameters"
        )
    }) || function.get("enchantment")?.as_str()? != "minecraft:fortune"
    {
        return None;
    }
    match function.get("formula")?.as_str()? {
        "minecraft:ore_drops" if function.get("parameters").is_none() => {
            Some(FortuneBonus::OreDrops)
        }
        "minecraft:uniform_bonus_count" => {
            let parameters = function.get("parameters")?.as_object()?;
            if parameters.keys().any(|key| key != "bonusMultiplier") {
                return None;
            }
            let bonus_multiplier = supported_count_bound(parameters.get("bonusMultiplier")?)?;
            Some(FortuneBonus::UniformBonusCount { bonus_multiplier })
        }
        "minecraft:binomial_with_bonus_count" => {
            let parameters = function.get("parameters")?.as_object()?;
            if parameters
                .keys()
                .any(|key| !matches!(key.as_str(), "extra" | "probability"))
            {
                return None;
            }
            let extra_rounds = supported_count_bound(parameters.get("extra")?)?;
            let probability = parameters.get("probability")?.as_f64()?;
            if !(0.0..=1.0).contains(&probability) {
                return None;
            }
            Some(FortuneBonus::BinomialWithBonusCount {
                extra_rounds,
                probability: probability as f32,
            })
        }
        _ => None,
    }
}
