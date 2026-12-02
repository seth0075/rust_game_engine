use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rust_game_engine::{Component, Entity, ResourceError, World};
use serde::{Deserialize, Serialize};

use crate::inventory::{Inventory, InventoryRef, with_inventory, with_registry};
use crate::items::{ItemError, ItemRegistry, ItemStack};

use super::EconomyError;

/// A stable identifier for a crafting recipe.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RecipeId(String);

impl RecipeId {
    /// Creates a recipe identifier from lowercase ASCII letters, digits,
    /// underscores, periods and hyphens.
    pub fn new(value: &str) -> Result<Self, EconomyError> {
        let valid = !value.is_empty()
            && value
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || "._-".contains(ch));
        if valid {
            Ok(Self(value.to_owned()))
        } else {
            Err(EconomyError::InvalidDefinition {
                id: value.to_owned(),
                reason: "recipe ids must use lowercase letters, digits, '.', '_' or '-'".into(),
            })
        }
    }

    /// The identifier as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A required quantity of one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ingredient {
    /// Item definition id.
    pub item: String,
    /// Number required.
    pub quantity: u32,
}

impl Ingredient {
    /// Requires `quantity` of `item`.
    pub fn new(item: &str, quantity: u32) -> Self {
        Self {
            item: item.to_owned(),
            quantity,
        }
    }
}

/// A quantity produced by a recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeOutput {
    /// Item definition id.
    pub item: String,
    /// Number produced.
    pub quantity: u32,
}

impl RecipeOutput {
    /// Produces `quantity` of `item`.
    pub fn new(item: &str, quantity: u32) -> Self {
        Self {
            item: item.to_owned(),
            quantity,
        }
    }
}

/// One recipe and any unlock flags needed to craft it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RecipeDefinition {
    /// Stable identifier.
    pub id: RecipeId,
    /// Items consumed when crafting.
    pub ingredients: Vec<Ingredient>,
    /// Items created when crafting.
    pub outputs: Vec<RecipeOutput>,
    /// All of these game-defined flags must be unlocked.
    #[serde(default)]
    pub requires: Vec<String>,
}

impl RecipeDefinition {
    /// Creates a recipe from its id, ingredients and outputs.
    pub fn new(
        id: &str,
        ingredients: impl IntoIterator<Item = Ingredient>,
        outputs: impl IntoIterator<Item = RecipeOutput>,
    ) -> Self {
        Self {
            id: RecipeId(id.to_owned()),
            ingredients: ingredients.into_iter().collect(),
            outputs: outputs.into_iter().collect(),
            requires: Vec::new(),
        }
    }

    /// Requires each named game-defined unlock flag.
    pub fn requiring(mut self, flags: &[&str]) -> Self {
        self.requires = flags.iter().map(|flag| (*flag).to_owned()).collect();
        self
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipeFile {
    #[serde(default)]
    recipes: Vec<RecipeDefinition>,
}

/// Validated crafting recipes loaded from TOML or registered by game code.
#[derive(Debug, Clone, Default)]
pub struct RecipeRegistry {
    recipes: BTreeMap<RecipeId, RecipeDefinition>,
}

impl RecipeRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates and registers one recipe.
    pub fn register(&mut self, recipe: RecipeDefinition) -> Result<(), EconomyError> {
        validate_recipe(&recipe)?;
        if self.recipes.contains_key(&recipe.id) {
            return Err(EconomyError::DuplicateDefinition(
                recipe.id.as_str().to_owned(),
            ));
        }
        self.recipes.insert(recipe.id.clone(), recipe);
        Ok(())
    }

    /// Validates and replaces an existing recipe.
    pub fn replace(&mut self, recipe: RecipeDefinition) -> Result<(), EconomyError> {
        validate_recipe(&recipe)?;
        if !self.recipes.contains_key(&recipe.id) {
            return Err(EconomyError::InvalidDefinition {
                id: recipe.id.as_str().to_owned(),
                reason: "cannot replace an unknown recipe".into(),
            });
        }
        self.recipes.insert(recipe.id.clone(), recipe);
        Ok(())
    }

    /// Finds a recipe by stable identifier.
    pub fn get(&self, id: &str) -> Option<&RecipeDefinition> {
        self.recipes.get(&RecipeId(id.to_owned()))
    }

    /// Iterates over registered recipes in identifier order.
    pub fn iter(&self) -> impl Iterator<Item = &RecipeDefinition> {
        self.recipes.values()
    }

    /// Parses and registers a TOML file atomically.
    pub fn load_toml_str(&mut self, text: &str, source: &str) -> Result<usize, EconomyError> {
        let file: RecipeFile = toml::from_str(text).map_err(|error| EconomyError::Parse {
            source_name: source.to_owned(),
            source: Box::new(error),
        })?;
        let mut staged = self.clone();
        for recipe in file.recipes {
            staged.register(recipe)?;
        }
        let added = staged.recipes.len() - self.recipes.len();
        *self = staged;
        Ok(added)
    }

    /// Reads and registers a TOML recipe file atomically.
    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<usize, EconomyError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| EconomyError::Read {
            path: path.display().to_string(),
            source,
        })?;
        self.load_toml_str(&text, &path.display().to_string())
    }

    /// Checks that every ingredient and output refers to a known item.
    pub fn validate_items(&self, items: &ItemRegistry) -> Result<(), EconomyError> {
        for recipe in self.recipes.values() {
            for item in recipe
                .ingredients
                .iter()
                .map(|entry| entry.item.as_str())
                .chain(recipe.outputs.iter().map(|entry| entry.item.as_str()))
            {
                if !items.contains(item) {
                    return Err(ItemError::UnknownItem(item.to_owned()).into());
                }
            }
        }
        Ok(())
    }
}

fn validate_recipe(recipe: &RecipeDefinition) -> Result<(), EconomyError> {
    RecipeId::new(recipe.id.as_str())?;
    if recipe.ingredients.is_empty() || recipe.outputs.is_empty() {
        return Err(EconomyError::InvalidDefinition {
            id: recipe.id.as_str().to_owned(),
            reason: "recipes need at least one ingredient and one output".into(),
        });
    }
    if recipe
        .ingredients
        .iter()
        .any(|ingredient| ingredient.item.is_empty() || ingredient.quantity == 0)
        || recipe
            .outputs
            .iter()
            .any(|output| output.item.is_empty() || output.quantity == 0)
        || recipe.requires.iter().any(String::is_empty)
    {
        return Err(EconomyError::InvalidDefinition {
            id: recipe.id.as_str().to_owned(),
            reason: "item ids, unlock flags and quantities must be non-empty and positive".into(),
        });
    }
    Ok(())
}

/// Game-defined flags that determine which recipes a player has learned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecipeUnlocks(BTreeSet<String>);

impl Component for RecipeUnlocks {}

impl RecipeUnlocks {
    /// Marks a flag as learned.
    pub fn unlock(&mut self, flag: impl Into<String>) {
        self.0.insert(flag.into());
    }

    /// Removes a learned flag.
    pub fn lock(&mut self, flag: &str) {
        self.0.remove(flag);
    }

    /// Whether a flag has been learned.
    pub fn contains(&self, flag: &str) -> bool {
        self.0.contains(flag)
    }
}

/// Why a recipe can or cannot currently be crafted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecipeAvailability {
    /// All requirements are satisfied and the result fits.
    Available,
    /// Required unlock flags are missing.
    Locked(Vec<String>),
    /// One or more ingredient quantities are short.
    MissingIngredients(Vec<Ingredient>),
    /// The output would not fit after consuming ingredients.
    OutputCapacity,
}

/// Checks unlocks, ingredients and post-consumption output capacity.
pub fn recipe_availability(
    inventory: &Inventory,
    items: &ItemRegistry,
    unlocks: &RecipeUnlocks,
    recipe: &RecipeDefinition,
) -> Result<RecipeAvailability, EconomyError> {
    let missing_flags: Vec<_> = recipe
        .requires
        .iter()
        .filter(|flag| !unlocks.contains(flag))
        .cloned()
        .collect();
    if !missing_flags.is_empty() {
        return Ok(RecipeAvailability::Locked(missing_flags));
    }

    let mut ingredients = BTreeMap::<String, u32>::new();
    for ingredient in &recipe.ingredients {
        let total = ingredients.entry(ingredient.item.clone()).or_default();
        *total = total
            .checked_add(ingredient.quantity)
            .ok_or(EconomyError::QuantityOverflow)?;
    }
    let missing_items: Vec<_> = ingredients
        .iter()
        .filter(|(item, quantity)| !inventory.contains(item, **quantity))
        .map(|(item, quantity)| Ingredient::new(item, *quantity))
        .collect();
    if !missing_items.is_empty() {
        return Ok(RecipeAvailability::MissingIngredients(missing_items));
    }

    let mut simulated = inventory.clone();
    for (item, quantity) in ingredients {
        simulated.remove_item(&item, quantity)?;
    }
    let simulated_items = items.clone();
    match apply_outputs(&mut simulated, &simulated_items, &recipe.outputs) {
        Ok(_) => Ok(RecipeAvailability::Available),
        Err(EconomyError::Inventory(_)) => Ok(RecipeAvailability::OutputCapacity),
        Err(error) => Err(error),
    }
}

pub(super) fn apply_outputs(
    inventory: &mut Inventory,
    items: &ItemRegistry,
    outputs: &[RecipeOutput],
) -> Result<Vec<ItemStack>, EconomyError> {
    let mut created = Vec::new();
    for output in outputs {
        let definition = items
            .get(&output.item)
            .ok_or_else(|| ItemError::UnknownItem(output.item.clone()))?;
        let mut remaining = output.quantity;
        while remaining > 0 {
            let count = remaining.min(definition.max_stack);
            let stack = items.create_stack(&output.item, count)?;
            inventory.try_add(items, stack.clone())?;
            created.push(stack);
            remaining -= count;
        }
    }
    Ok(created)
}

/// Event sent after a crafting operation commits.
#[derive(Debug, Clone, PartialEq)]
pub struct RecipeCrafted {
    /// Entity whose inventory was used.
    pub crafter: Entity,
    /// Recipe identifier.
    pub recipe: RecipeId,
    /// Output stacks created by the operation.
    pub outputs: Vec<ItemStack>,
}

/// Crafts one recipe atomically in the entity's backpack.
pub fn craft(world: &mut World, crafter: Entity, id: &str) -> Result<(), EconomyError> {
    craft_quantity(world, crafter, id, 1)
}

/// Crafts `quantity` repetitions as one atomic inventory transaction.
pub fn craft_quantity(
    world: &mut World,
    crafter: Entity,
    id: &str,
    quantity: u32,
) -> Result<(), EconomyError> {
    if quantity == 0 {
        return Err(EconomyError::InvalidQuantity);
    }
    let recipe = world
        .resource::<RecipeRegistry>()?
        .get(id)
        .cloned()
        .ok_or_else(|| EconomyError::UnknownDefinition(id.to_owned()))?;
    let unlocks = if let Some(unlocks) = world.get::<RecipeUnlocks>(crafter) {
        unlocks.clone()
    } else {
        match world.resource::<RecipeUnlocks>() {
            Ok(unlocks) => unlocks.clone(),
            Err(ResourceError::Missing(_)) => RecipeUnlocks::default(),
            Err(error) => return Err(error.into()),
        }
    };
    let inventory_ref = InventoryRef::backpack(crafter);
    let outputs = with_registry(world, |world, items| {
        with_inventory(world, inventory_ref, |inventory| {
            let scaled = RecipeDefinition {
                id: recipe.id.clone(),
                ingredients: recipe
                    .ingredients
                    .iter()
                    .map(|ingredient| {
                        ingredient
                            .quantity
                            .checked_mul(quantity)
                            .map(|count| Ingredient::new(&ingredient.item, count))
                            .ok_or(EconomyError::QuantityOverflow)
                    })
                    .collect::<Result<_, _>>()?,
                outputs: recipe
                    .outputs
                    .iter()
                    .map(|output| {
                        output
                            .quantity
                            .checked_mul(quantity)
                            .map(|count| RecipeOutput::new(&output.item, count))
                            .ok_or(EconomyError::QuantityOverflow)
                    })
                    .collect::<Result<_, _>>()?,
                requires: recipe.requires.clone(),
            };
            if recipe_availability(inventory, items, &unlocks, &scaled)?
                != RecipeAvailability::Available
            {
                return Err(EconomyError::UnavailableRecipe(id.to_owned()));
            }
            let mut updated = inventory.clone();
            let mut required = BTreeMap::<String, u32>::new();
            for ingredient in &scaled.ingredients {
                let total = required.entry(ingredient.item.clone()).or_default();
                *total = total
                    .checked_add(ingredient.quantity)
                    .ok_or(EconomyError::QuantityOverflow)?;
            }
            for (item, amount) in required {
                updated.remove_item(&item, amount)?;
            }
            let output_stacks = apply_outputs(&mut updated, items, &scaled.outputs)?;
            *inventory = updated;
            Ok::<_, EconomyError>(output_stacks)
        })?
    })??;
    world.send_event(RecipeCrafted {
        crafter,
        recipe: recipe.id,
        outputs,
    })?;
    Ok(())
}
