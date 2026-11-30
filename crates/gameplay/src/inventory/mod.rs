//! Inventories: slots, operations, transfers between entities, a hotbar,
//! on-screen panels and held/equipped item visuals.

mod container;
mod ecs;
mod hotbar;
mod slot;
#[cfg(test)]
mod tests;
mod ui;
mod visuals;
use rust_game_engine::{
    BuildError, EcsError, EngineBuilder, Entity, Phase, Plugin, ResourceError, Stage, SystemConfig,
    SystemResult, UiError, World,
};

use crate::items::{ItemError, ItemId, ItemUseError};

pub use container::{Container, EquipmentInventory, Inventory, transaction_pair};
pub use ecs::{
    InventoryChanged, inventory, move_between, spawn_container, transfer, with_inventory,
    with_registry,
};
pub use hotbar::{Hotbar, use_active_item};
pub use slot::{MoveOutcome, Slot, SlotRestriction};
pub use ui::{InventoryUi, InventoryUiStyle, PanelId, PanelSpec};
pub use visuals::{ItemSprites, ItemVisuals};

/// Adds inventories, the hotbar and their systems. Requires
/// [`ItemsPlugin`](crate::ItemsPlugin) to be added first.
pub struct InventoryPlugin;

impl Plugin for InventoryPlugin {
    fn name(&self) -> &str {
        "inventory"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        if !builder.has_plugin("items") {
            return Err(
                ResourceError::Missing("ItemsPlugin (add it before InventoryPlugin)").into(),
            );
        }
        builder
            .insert_resource(ItemSprites::new())
            .register_event::<InventoryChanged>()
            .add_system(
                Phase::Frame,
                SystemConfig::new("hotbar_input", hotbar::hotbar_input_system)
                    .stage(Stage::PreUpdate),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new("inventory_changes", |world: &mut World| -> SystemResult {
                    Ok(ecs::inventory_changes_system(world)?)
                })
                .stage(Stage::PostUpdate),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new("inventory_ui", ui::inventory_ui_system)
                    .stage(Stage::PostUpdate)
                    .after("inventory_changes"),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new("item_visuals", visuals::item_visuals_system)
                    .stage(Stage::PostUpdate)
                    .after("inventory_changes"),
            )?;
        Ok(())
    }
}

/// Why an inventory operation failed. A failed operation changes nothing.
#[derive(Debug, thiserror::Error)]
pub enum InventoryError {
    /// The slot index is past the end of the inventory.
    #[error("slot {slot} is out of range (capacity {capacity})")]
    SlotOutOfRange {
        /// The requested slot.
        slot: usize,
        /// How many slots exist.
        capacity: usize,
    },
    /// The slot holds nothing.
    #[error("slot {0} is empty")]
    EmptySlot(usize),
    /// The stack has no items in it.
    #[error("the stack is empty")]
    EmptyStack,
    /// A slot restriction forbids this item.
    #[error("slot does not accept {item}")]
    Restricted {
        /// The refused item.
        item: ItemId,
    },
    /// There is no room.
    #[error("no room for {item}")]
    NoSpace {
        /// The item that did not fit.
        item: ItemId,
    },
    /// Fewer items are held than were asked for.
    #[error("wanted {wanted} of {item} but only {have} available")]
    NotEnough {
        /// The item.
        item: String,
        /// How many were requested.
        wanted: u32,
        /// How many exist.
        have: u32,
    },
    /// No equipment slot with this name accepts the item.
    #[error("no equipment slot {0:?} can take this item")]
    NoEquipSlot(String),
    /// The item is not in the registry.
    #[error("unknown item {0}")]
    UnknownItem(ItemId),
    /// The entity does not have the inventory component.
    #[error("{0:?} has no such inventory")]
    MissingInventory(InventoryRef),
    /// The entity has no hotbar.
    #[error("entity has no hotbar")]
    MissingHotbar,
    /// A transfer needs two different inventories.
    #[error("source and destination are the same inventory")]
    SameInventory,
    /// An item rule failed.
    #[error(transparent)]
    Item(#[from] ItemError),
    /// Using an item failed.
    #[error(transparent)]
    Use(#[from] ItemUseError),
    /// A world resource was unavailable.
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// An entity or component operation failed.
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// Building or changing a UI node failed.
    #[error(transparent)]
    Ui(#[from] UiError),
}

/// Which of an entity's inventories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InventoryKind {
    /// The [`Inventory`] component.
    Backpack,
    /// The [`EquipmentInventory`] component.
    Equipment,
}

/// Names one inventory in the world: an entity plus which of its inventories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct InventoryRef {
    /// The owning entity.
    pub entity: Entity,
    /// Which inventory it owns.
    pub kind: InventoryKind,
}

impl InventoryRef {
    /// The entity's [`Inventory`].
    pub fn backpack(entity: Entity) -> Self {
        Self {
            entity,
            kind: InventoryKind::Backpack,
        }
    }

    /// The entity's [`EquipmentInventory`].
    pub fn equipment(entity: Entity) -> Self {
        Self {
            entity,
            kind: InventoryKind::Equipment,
        }
    }
}
