//! The item registry: every known item definition, looked up by id.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;

use super::{
    ItemCategory, ItemDefinition, ItemError, ItemId, ItemStack, SpriteRef, UniqueId,
    definition::ItemAction,
};

// The shape of an item data file: a list of `[[items]]` tables.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemFile {
    #[serde(default)]
    items: Vec<ItemDefinition>,
}

/// All item definitions, plus the counter that hands out unique-instance ids.
#[derive(Debug, Default)]
pub struct ItemRegistry {
    items: BTreeMap<ItemId, ItemDefinition>,
    // An atomic lets `create_stack` take `&self` and still count upward.
    next_unique: AtomicU64,
}

// `AtomicU64` is not `Clone`, so copy its current value by hand.
impl Clone for ItemRegistry {
    fn clone(&self) -> Self {
        Self {
            items: self.items.clone(),
            next_unique: AtomicU64::new(self.next_unique.load(Ordering::Relaxed)),
        }
    }
}

impl ItemRegistry {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates and adds a definition.
    pub fn register(&mut self, definition: ItemDefinition) -> Result<(), ItemError> {
        definition.validate()?;
        if self.items.contains_key(&definition.id) {
            return Err(ItemError::Duplicate(definition.id));
        }
        self.items.insert(definition.id.clone(), definition);
        Ok(())
    }

    /// Validates and replaces an existing definition.
    pub fn replace(&mut self, definition: ItemDefinition) -> Result<(), ItemError> {
        definition.validate()?;
        if !self.items.contains_key(&definition.id) {
            return Err(ItemError::UnknownItem(definition.id.as_str().to_owned()));
        }
        self.items.insert(definition.id.clone(), definition);
        Ok(())
    }

    /// Looks up a definition.
    pub fn get(&self, id: &str) -> Option<&ItemDefinition> {
        self.items.get(id)
    }

    /// Whether the id is registered.
    pub fn contains(&self, id: &str) -> bool {
        self.items.contains_key(id)
    }

    /// Number of definitions.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether no definitions are registered.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Iterates over definitions in id order.
    pub fn iter(&self) -> impl Iterator<Item = &ItemDefinition> {
        self.items.values()
    }

    /// Definitions in a category.
    pub fn in_category(&self, category: ItemCategory) -> impl Iterator<Item = &ItemDefinition> {
        self.iter().filter(move |item| item.category == category)
    }

    /// Definitions with a tag.
    pub fn with_tag<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a ItemDefinition> {
        self.iter().filter(move |item| item.has_tag(tag))
    }

    /// Parses item definitions from TOML text and adds them.
    ///
    /// Loading is all-or-nothing: if any definition is invalid or duplicated,
    /// none are added. `source` names the text in error messages. Returns how
    /// many definitions were added.
    pub fn load_toml_str(&mut self, text: &str, source: &str) -> Result<usize, ItemError> {
        let file: ItemFile = toml::from_str(text).map_err(|error| ItemError::Parse {
            path: source.to_owned(),
            source: Box::new(error),
        })?;
        let mut seen = BTreeSet::new();
        for item in &file.items {
            item.validate()?;
            if self.items.contains_key(&item.id) || !seen.insert(item.id.clone()) {
                return Err(ItemError::Duplicate(item.id.clone()));
            }
        }
        let count = file.items.len();
        for item in file.items {
            self.items.insert(item.id.clone(), item);
        }
        Ok(count)
    }

    /// Reads a TOML item file and adds its definitions.
    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<usize, ItemError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| ItemError::Read {
            path: path.display().to_string(),
            source,
        })?;
        self.load_toml_str(&text, &path.display().to_string())
    }

    /// Checks that every item's sprite exists. `exists` answers whether an
    /// atlas file has the region, so this works with whatever loads atlases.
    pub fn validate_sprites(&self, exists: impl Fn(&SpriteRef) -> bool) -> Result<(), ItemError> {
        for item in self.iter() {
            if let Some(sprite) = &item.sprite
                && !exists(sprite)
            {
                return Err(ItemError::UnknownSprite {
                    id: item.id.clone(),
                    sprite: sprite.clone(),
                });
            }
        }
        Ok(())
    }

    /// Checks that every placeable item's prefab exists.
    pub fn validate_prefabs(&self, exists: impl Fn(&str) -> bool) -> Result<(), ItemError> {
        for item in self.iter() {
            if let Some(ItemAction::Place { prefab }) = &item.action
                && !exists(prefab)
            {
                return Err(ItemError::UnknownPrefab {
                    id: item.id.clone(),
                    prefab: prefab.clone(),
                });
            }
        }
        Ok(())
    }

    /// Creates a new stack of `quantity` items.
    ///
    /// Unique items get a fresh [`UniqueId`], so two instances are never equal.
    pub fn create_stack(&self, id: &str, quantity: u32) -> Result<ItemStack, ItemError> {
        let definition = self
            .get(id)
            .ok_or_else(|| ItemError::UnknownItem(id.to_owned()))?;
        if quantity == 0 || quantity > definition.max_stack {
            return Err(ItemError::InvalidQuantity {
                item: definition.id.clone(),
                quantity,
                max: definition.max_stack,
            });
        }
        let unique_id = if definition.unique {
            // Atomically reserve the next ID without wrapping back to an existing one.
            let mut previous = self.next_unique.load(Ordering::Relaxed);
            loop {
                let next = previous
                    .checked_add(1)
                    .ok_or(ItemError::UniqueIdExhausted)?;
                match self.next_unique.compare_exchange_weak(
                    previous,
                    next,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(actual) => previous = actual,
                }
            }
            Some(UniqueId(previous + 1))
        } else {
            None
        };
        Ok(ItemStack {
            item: definition.id.clone(),
            quantity,
            metadata: BTreeMap::new(),
            unique_id,
        })
    }

    /// Reserves identifiers through `highest` after restoring saved unique items.
    pub fn reserve_unique_ids_through(&self, highest: u64) {
        self.next_unique.fetch_max(highest, Ordering::Relaxed);
    }
}
