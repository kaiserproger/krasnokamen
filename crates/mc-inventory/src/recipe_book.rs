//! Recipe-book placement (vanilla `ServerPlaceRecipe`), vanilla-like.
//!
//! A recipe is addressed by its index in `ItemRules::recipes`; the edge
//! announces recipe-book entries with the same index as display id.

use mc_data::ItemStack;
use mc_data::inventory_semantics_26_1_2::can_stack;
use mc_data::recipes::{
    Ingredient, RecipeKind, assign_ingredients, crafting_recipe_matches, ingredient_accepts_stack,
};

use super::crafting::grid_input;
use super::{ClickOutcome, ItemRules, Menu, PlayerInventory};

/// Inventory slots the recipe book takes ingredients from (hotbar and main).
const SOURCE_SLOTS: std::ops::Range<usize> = 0..36;

impl Menu {
    /// Moves the grid back into the inventory and fills it with ingredients
    /// for `recipe`: one more craft than the grid already held, or as many as
    /// possible with `make_all`. When the grid cannot be emptied into the
    /// inventory nothing changes; when the recipe cannot be afforded the grid
    /// stays empty.
    pub fn place_recipe(
        &mut self,
        rules: &ItemRules<'_>,
        inventory: &mut PlayerInventory,
        recipe: u32,
        make_all: bool,
        container: &mut [ItemStack],
    ) -> ClickOutcome {
        let before = self.contents(inventory, container);
        let carried_before = self.carried.clone();
        let mut container_changed = false;
        let mut furnace_input_removed = 0;
        if let Some(plan) = self.plan(rules, inventory, recipe, make_all, container) {
            *inventory = plan.inventory;
            if matches!(self.kind, super::MenuKind::Furnace(_)) {
                // The plan cleared the complete input into the player inventory
                // before filling it again. A matching post-image is not custody.
                furnace_input_removed = container[0].count.max(0) as u32;
                container_changed = container[0] != plan.grid[0];
                container[0] = plan.grid.into_iter().next().expect("furnace input");
            } else {
                self.grid = plan.grid;
                self.result = super::crafting::grid_result(rules, &self.grid);
            }
        }
        let mut outcome = self.outcome(
            &before,
            &carried_before,
            Vec::new(),
            container_changed,
            inventory,
            container,
        );
        outcome.furnace_input_removed = furnace_input_removed;
        outcome
    }

    fn plan(
        &self,
        rules: &ItemRules<'_>,
        inventory: &PlayerInventory,
        recipe_index: u32,
        make_all: bool,
        container: &[ItemStack],
    ) -> Option<Placement> {
        let recipe = rules.recipes.get(usize::try_from(recipe_index).ok()?)?;
        let cooking = match (&self.kind, &recipe.kind) {
            (
                super::MenuKind::Furnace(mc_data::recipes::CookingKind::Furnace),
                RecipeKind::Smelting(recipe),
            )
            | (
                super::MenuKind::Furnace(mc_data::recipes::CookingKind::Smoker),
                RecipeKind::Smoking(recipe),
            )
            | (
                super::MenuKind::Furnace(mc_data::recipes::CookingKind::BlastFurnace),
                RecipeKind::Blasting(recipe),
            ) if container.len() == 3 => Some(recipe),
            (super::MenuKind::Furnace(_), _) => return None,
            _ => None,
        };
        let grid = if cooking.is_some() {
            &container[..1]
        } else {
            self.grid.as_slice()
        };
        let positions = if let Some(cooking) = cooking {
            vec![(0, &cooking.ingredient)]
        } else {
            let width = match grid.len() {
                4 => 2,
                9 => 3,
                _ => return None,
            };
            ingredient_positions(&recipe.kind, width)?
        };
        let already = if let Some(cooking) = cooking {
            ingredient_accepts_stack(
                rules.items,
                rules.facts,
                rules.tags,
                &grid[0],
                &cooking.ingredient,
            )
        } else {
            grid_input(grid).is_some_and(|input| {
                !self.result.is_empty()
                    && crafting_recipe_matches(rules.items, rules.facts, rules.tags, &input, recipe)
            })
        };
        let held = grid
            .iter()
            .filter(|stack| !stack.is_empty())
            .map(|stack| stack.count)
            .min()
            .unwrap_or(0);

        let mut cleared = inventory.clone();
        for stack in grid {
            let mut stack = stack.clone();
            cleared.add(rules, &mut stack);
            if !stack.is_empty() {
                return None;
            }
        }
        let desired = if make_all {
            64
        } else if already {
            held + 1
        } else {
            1
        };
        let mut grid = vec![ItemStack::EMPTY; grid.len()];
        let mut sources = simple_sources(rules, &cleared);
        if let Some((amount, picks)) = pick_sources(rules, &cleared, &sources, &positions, desired)
        {
            for (&(slot, _), source) in positions.iter().zip(picks) {
                grid[slot] = sources[source].take(&mut cleared, amount);
            }
        }
        Some(Placement {
            inventory: cleared,
            grid,
        })
    }
}

struct Placement {
    inventory: PlayerInventory,
    grid: Vec<ItemStack>,
}

/// Grid slot and ingredient for every non-empty recipe cell.
fn ingredient_positions(kind: &RecipeKind, width: usize) -> Option<Vec<(usize, &Ingredient)>> {
    match kind {
        RecipeKind::Shaped(shaped) => {
            if shaped.pattern.len() > width {
                return None;
            }
            let mut positions = Vec::new();
            for (row, line) in shaped.pattern.iter().enumerate() {
                if line.chars().count() > width {
                    return None;
                }
                for (column, symbol) in line.chars().enumerate() {
                    if symbol != ' ' {
                        positions.push((row * width + column, shaped.key.get(&symbol)?));
                    }
                }
            }
            Some(positions)
        }
        RecipeKind::Shapeless(shapeless) => (shapeless.ingredients.len() <= width * width)
            .then(|| shapeless.ingredients.iter().enumerate().collect()),
        _ => None,
    }
}

/// Plain stacks only: damaged, enchanted or renamed items are never pulled
/// into a recipe (vanilla `findSlotMatchingCraftingIngredient`).
fn is_simple(stack: &ItemStack) -> bool {
    !stack.is_empty()
        && stack.damage.unwrap_or(0) == 0
        && stack.enchantments.is_empty()
        && stack.custom_name.is_none()
}

/// Stackable slots of one kind, in inventory order. Keep the actual slots so
/// a later cell can continue where a previous withdrawal exhausted a stack.
struct Source {
    slots: u64,
    count: i32,
    max: i32,
}

impl Source {
    fn first_slot(&self) -> usize {
        self.slots.trailing_zeros() as usize
    }

    fn take(&mut self, inventory: &mut PlayerInventory, amount: i32) -> ItemStack {
        let mut taken = ItemStack::EMPTY;
        while taken.count < amount {
            let stack = &mut inventory.slots[self.first_slot()];
            let part =
                mc_data::inventory_semantics_26_1_2::take_from_stack(stack, amount - taken.count);
            if stack.is_empty() {
                self.slots &= self.slots - 1;
            }
            if taken.is_empty() {
                taken = part;
            } else {
                taken.count += part.count;
            }
        }
        taken
    }
}

fn simple_sources(rules: &ItemRules<'_>, inventory: &PlayerInventory) -> Vec<Source> {
    let mut sources: Vec<Source> = Vec::new();
    for slot in SOURCE_SLOTS {
        let stack = &inventory.slots[slot];
        if !is_simple(stack) {
            continue;
        }
        if let Some(source) = sources
            .iter_mut()
            .find(|source| can_stack(&inventory.slots[source.first_slot()], stack))
        {
            source.slots |= 1 << slot;
            source.count += stack.count;
        } else {
            sources.push(Source {
                slots: 1 << slot,
                count: stack.count,
                max: rules.max_stack(stack),
            });
        }
    }
    sources
}

fn pick_sources(
    rules: &ItemRules<'_>,
    inventory: &PlayerInventory,
    sources: &[Source],
    positions: &[(usize, &Ingredient)],
    desired: i32,
) -> Option<(i32, [usize; 9])> {
    // A feasible assignment for N crafts also works for every smaller depth.
    let mut best = None;
    let mut low = 1;
    let mut high = desired;
    while low <= high {
        let amount = (low + high) / 2;
        let picks = assign_ingredients(
            positions,
            sources,
            |source| {
                if source.max < amount {
                    0
                } else {
                    (source.count / amount) as usize
                }
            },
            |(_, ingredient), source| {
                ingredient_accepts_stack(
                    rules.items,
                    rules.facts,
                    rules.tags,
                    &inventory.slots[source.first_slot()],
                    ingredient,
                )
            },
        );
        if let Some(picks) = picks {
            best = Some((amount, picks));
            low = amount + 1;
        } else {
            high = amount - 1;
        }
    }
    best
}
