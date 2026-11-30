//! Reusable gameplay systems built on top of the engine.
//!
//! The engine crate knows about rendering, input, the ECS and UI. Systems
//! that only some games need (items, inventories, crafting, ...) live here
//! instead, so a game that does not need them does not depend on them.
//!
//! Every module is private; only the items re-exported below are public, and
//! the `unreachable_pub` lint turns an accidentally public item into an error.
#![deny(unreachable_pub)]

mod interaction;
mod inventory;
mod items;
mod world_objects;
pub use interaction::{
    Availability, Denied, Interactable, InteractionAnimation, InteractionCancel, InteractionConfig,
    InteractionCursor, InteractionError, InteractionEvent, InteractionEventKind,
    InteractionFeedback, InteractionOption, InteractionPlugin, InteractionRequest,
    InteractionSound, InteractionTarget, Interactor, InterruptReason, Requirement, SightBlockers,
    TargetMode, cancel_interaction, check_interaction, facing_direction, facing_tile, find_target,
    interaction_progress, request_interaction,
};
pub use inventory::{
    Container, EquipmentInventory, Hotbar, Inventory, InventoryChanged, InventoryError,
    InventoryKind, InventoryPlugin, InventoryRef, InventoryUi, InventoryUiStyle, ItemSprites,
    ItemVisuals, MoveOutcome, PanelId, PanelSpec, Slot, SlotRestriction, inventory, move_between,
    spawn_container, transaction_pair, transfer, use_active_item, with_inventory, with_registry,
};
pub use items::{
    Equipment, ItemAction, ItemBehaviors, ItemCategory, ItemDefinition, ItemEffect,
    ItemEffectApplied, ItemEquipped, ItemError, ItemHandler, ItemId, ItemPlaced, ItemRegistry,
    ItemStack, ItemUseError, ItemUsed, ItemsPlugin, PlacementRules, Properties, PropertyValue,
    SpriteRef, UniqueId, UseRequest, UseResult, can_use_item, use_item,
};
pub use world_objects::{
    Collector, DamageOutcome, Footprint, ItemPickedUp, ObjectCollision, ObjectDamaged,
    ObjectDefinition, ObjectDestroyed, ObjectDrop, ObjectGrid, ObjectHealth, ObjectId, ObjectMoved,
    ObjectPlaced, ObjectRegistry, ObjectRemoved, ObjectRng, ObjectSave, ObjectStateChanged, Pickup,
    PickupBlocked, PlacementConfig, PlacementFailed, PlacementPreview, Placer, StateTransition,
    WorldObject, WorldObjectError, WorldObjectsPlugin, check_placement, damage_object,
    footprint_cells, object_at, place_from_hotbar, place_object, preview_cells, relocate_object,
    remove_object, restore_objects, save_objects, selected_placeable, spawn_pickup, trigger_object,
};
