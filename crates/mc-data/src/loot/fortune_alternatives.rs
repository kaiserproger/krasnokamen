use std::path::Path;

use serde_json::Value;

use super::{
    BlockLootDrop, LootCount, LootDrop, LootError, has_silk_touch_condition, parse_id,
    parse_pool_rolls, supported_count_from_functions,
};

/// Vanilla gravel and gilded blackstone share a complete single-pool shape:
/// Silk Touch first, otherwise survive the explosion and try a Fortune chance
/// before the unconditional fallback. Never import a fragment of a larger table.
pub(super) fn compile(
    path: &Path,
    table: &Value,
    pools: &[Value],
) -> Result<Option<(BlockLootDrop, BlockLootDrop)>, LootError> {
    let Some(([silk, bonus, fallback], chances)) = branches(table, pools) else {
        return Ok(None);
    };
    let (Some(silk), Some(bonus), Some(fallback)) =
        (item(path, silk)?, item(path, bonus)?, item(path, fallback)?)
    else {
        return Ok(None);
    };
    let mut regular = BlockLootDrop::plain(bonus);
    regular.survives_explosion = true;
    regular.fortune_chances = chances;
    regular.fortune_fallback = Some(Box::new(fallback));
    Ok(Some((BlockLootDrop::plain(silk), regular)))
}

fn branches<'a>(table: &Value, pools: &'a [Value]) -> Option<([&'a Value; 3], Vec<f32>)> {
    let [pool] = pools else { return None };
    if !fields(table, &["type", "pools", "random_sequence"])
        || table.get("type")?.as_str()? != "minecraft:block"
        || !fields(pool, &["rolls", "bonus_rolls", "entries"])
        || parse_pool_rolls(pool)? != (LootCount::Fixed(1), LootCount::Fixed(0))
    {
        return None;
    }
    let [root] = pool.get("entries")?.as_array()?.as_slice() else {
        return None;
    };
    let [silk, regular] = alternatives(root, &["type", "children"])? else {
        return None;
    };
    let [survival] = regular.get("conditions")?.as_array()?.as_slice() else {
        return None;
    };
    if !has_silk_touch_condition(silk)
        || !fields(survival, &["condition"])
        || survival.get("condition")?.as_str()? != "minecraft:survives_explosion"
    {
        return None;
    }
    let [bonus, fallback] = alternatives(regular, &["type", "conditions", "children"])? else {
        return None;
    };
    if fallback.get("conditions").is_some() {
        return None;
    }
    let [condition] = bonus.get("conditions")?.as_array()?.as_slice() else {
        return None;
    };
    if !fields(condition, &["condition", "enchantment", "chances"])
        || condition.get("condition")?.as_str()? != "minecraft:table_bonus"
        || condition.get("enchantment")?.as_str()? != "minecraft:fortune"
    {
        return None;
    }
    let probabilities = condition.get("chances")?.as_array()?;
    if probabilities.is_empty() {
        return None;
    }
    let chances = probabilities
        .iter()
        .map(|chance| {
            chance
                .as_f64()
                .filter(|chance| (0.0..=1.0).contains(chance))
                .map(|chance| chance as f32)
        })
        .collect::<Option<Vec<_>>>()?;
    Some(([silk, bonus, fallback], chances))
}

fn alternatives<'a>(entry: &'a Value, keys: &[&str]) -> Option<&'a [Value]> {
    if !fields(entry, keys) || entry.get("type")?.as_str()? != "minecraft:alternatives" {
        return None;
    }
    Some(entry.get("children")?.as_array()?)
}

fn item(path: &Path, entry: &Value) -> Result<Option<LootDrop>, LootError> {
    if !fields(entry, &["type", "name", "conditions", "functions"])
        || entry.get("type").and_then(Value::as_str) != Some("minecraft:item")
    {
        return Ok(None);
    }
    if let Some(functions) = entry.get("functions")
        && !matches!(functions.as_array().map(Vec::as_slice), Some([function])
            if function.get("function").and_then(Value::as_str) == Some("minecraft:set_count"))
    {
        return Ok(None);
    }
    let (Some(name), Some(count)) = (
        entry.get("name").and_then(Value::as_str),
        supported_count_from_functions(entry, true),
    ) else {
        return Ok(None);
    };
    Ok(Some(LootDrop {
        item: parse_id(path, name.to_owned())?,
        count: count.unwrap_or(LootCount::Fixed(1)),
        components: None,
    }))
}

fn fields(node: &Value, allowed: &[&str]) -> bool {
    node.as_object()
        .is_some_and(|fields| fields.keys().all(|key| allowed.contains(&key.as_str())))
}
