//! Items: definitions, stacks and use behavior.
//!
//! - **Definitions** ([`ItemDefinition`], [`ItemRegistry`]) describe each kind
//!   of item and load from TOML files.
//! - **Stacks** ([`ItemStack`]) are the instances players carry.
//! - **Behavior** ([`use_item`], [`ItemHandler`]) decides what using an item
//!   does.
//!
//! [`ItemsPlugin`] installs the registry, handlers and events into an engine.

mod behavior;
mod definition;
mod registry;
mod stack;

#[cfg(test)]
mod tests;

use std::path::PathBuf;

use rust_game_engine::{BuildError, EngineBuilder, Plugin};

#[cfg(test)]
pub(crate) use behavior::install as install_for_tests;
pub use behavior::{
    Equipment, ItemBehaviors, ItemEffectApplied, ItemEquipped, ItemHandler, ItemPlaced,
    ItemUseError, ItemUsed, PlacementRules, UseRequest, UseResult, can_use_item, use_item,
};
pub use definition::{
    ItemAction, ItemCategory, ItemDefinition, ItemEffect, ItemId, Properties, PropertyValue,
    SpriteRef,
};
pub use registry::ItemRegistry;
pub use stack::{ItemStack, UniqueId};

/// Errors from item definitions, files and stacks.
#[derive(Debug, thiserror::Error)]
pub enum ItemError {
    /// The text is not a valid item identifier.
    #[error("invalid item id {0:?} (use lowercase letters, digits, '_' and '.')")]
    InvalidId(String),
    /// A definition failed validation.
    #[error("item {id} is invalid: {reason}")]
    Invalid {
        /// The offending item.
        id: ItemId,
        /// What is wrong.
        reason: String,
    },
    /// Two definitions share an identifier.
    #[error("item {0} is defined more than once")]
    Duplicate(ItemId),
    /// No item has this identifier.
    #[error("unknown item {0:?}")]
    UnknownItem(String),
    /// An item's sprite region does not exist.
    #[error("item {id} uses missing sprite region {}:{}", .sprite.atlas, .sprite.region)]
    UnknownSprite {
        /// The offending item.
        id: ItemId,
        /// The missing sprite.
        sprite: SpriteRef,
    },
    /// A placeable item's prefab does not exist.
    #[error("item {id} places missing prefab {prefab:?}")]
    UnknownPrefab {
        /// The offending item.
        id: ItemId,
        /// The missing prefab path.
        prefab: String,
    },
    /// A quantity is zero or too large.
    #[error("invalid quantity {quantity} for {item} (allowed 1..={max})")]
    InvalidQuantity {
        /// The item.
        item: ItemId,
        /// The requested quantity.
        quantity: u32,
        /// The largest allowed quantity.
        max: u32,
    },
    /// The stacks are different items, carry different metadata, or do not stack.
    #[error("these {0} stacks cannot be merged")]
    CannotStack(ItemId),
    /// Unique items cannot be split.
    #[error("unique item {0} cannot be split")]
    CannotSplit(ItemId),
    /// No more unique item instance identifiers are available.
    #[error("unique item identifiers are exhausted")]
    UniqueIdExhausted,
    /// An item file could not be read.
    #[error("failed to read item file {path}: {source}")]
    Read {
        /// The file.
        path: String,
        /// The cause.
        #[source]
        source: std::io::Error,
    },
    /// An item file is not valid TOML for item definitions.
    #[error("failed to parse item file {path}: {source}")]
    Parse {
        /// The file.
        path: String,
        /// The cause, boxed to keep this error small.
        #[source]
        source: Box<toml::de::Error>,
    },
}

/// Installs item support: the [`ItemRegistry`], [`ItemBehaviors`],
/// [`PlacementRules`] and the item events.
pub struct ItemsPlugin {
    registry: ItemRegistry,
}

impl ItemsPlugin {
    /// A plugin that installs `registry`.
    pub fn new(registry: ItemRegistry) -> Self {
        Self { registry }
    }

    /// Loads definitions from an item file, then makes the plugin.
    pub fn from_file(path: impl Into<PathBuf>) -> Result<Self, ItemError> {
        let mut registry = ItemRegistry::new();
        registry.load_file(path.into())?;
        Ok(Self::new(registry))
    }
}

impl Plugin for ItemsPlugin {
    fn name(&self) -> &str {
        "items"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        // `build` only borrows the plugin, so the registry is cloned in.
        behavior::install(builder.world_mut(), self.registry.clone());
        Ok(())
    }
}
