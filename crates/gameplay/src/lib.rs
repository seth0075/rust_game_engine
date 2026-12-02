//! Reusable gameplay systems built on top of the engine.
//!
//! The engine crate knows about rendering, input, the ECS and UI. Systems
//! that only some games need (items, inventories, crafting, ...) live here
//! instead, so a game that does not need them does not depend on them.
//!
//! Every module is private; only the items re-exported below are public, and
//! the `unreachable_pub` lint turns an accidentally public item into an error.
#![deny(unreachable_pub)]

mod audio;
mod debug;
#[cfg(test)]
mod debug_tests;
mod dialogue;
mod economy;
mod interaction;
mod inventory;
mod items;
mod modding;
mod navigation;
mod npc;
mod progression;
mod save;
mod world_objects;
mod world_simulation;
pub use audio::{GameplayAudioError, GameplayAudioPlugin, sync_world_soundtrack};
pub use debug::{draw_debug_interactions, draw_debug_path, register_gameplay_debug_commands};
pub use dialogue::{
    Comparison, Cutscene, CutsceneCommand, CutsceneHost, CutsceneProgress, CutsceneStatus,
    DialogueAction, DialogueChoice, DialogueCondition, DialogueContext, DialogueEnvironment,
    DialogueError, DialogueGraph, DialogueInput, DialogueNode, DialogueRegistry, DialogueSession,
    DialogueStep, DialogueTransition, DialogueView, GameState, register_dialogue_screen,
};
pub use economy::{
    EconomyError, EconomyPlugin, GameplayMenu, Ingredient, MenuAction, Merchant, MerchantOffer,
    MerchantRestocked, PricingRules, ProcessingBlocked, ProcessingCompleted, ProcessingJob,
    ProcessingRecipe, ProcessingRegistry, ProcessingStarted, ProcessingStation, QuantitySelection,
    RecipeAvailability, RecipeCrafted, RecipeDefinition, RecipeId, RecipeOutput, RecipeRegistry,
    RecipeUnlocks, TradeCompleted, Wallet, advance_processing, build_crafting_menu,
    build_processing_menu, build_shop_menu, craft, craft_quantity, purchase, queue_processing,
    recipe_availability, restock_merchant, sell,
};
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
pub use modding::{
    CONTENT_SCHEMA_VERSION, ContentId, ContentKind, ContentPack, ModError, ModSettings,
    PackContent, PackFiles, PackManifest, PackSet, SCRIPT_API_VERSION, ScriptAction,
    ScriptItemHandler, ScriptMessage, ScriptRuntime, apply_script_actions,
    dispatch_script_interaction, load_pack_content,
};
pub use navigation::{
    MapConnection, MapGraph, MapRoute, MapTravel, NavAlgorithm, NavError, NavGrid, NavPath,
    PathFollower, PathStatus, TravelLocation, follow_path, manhattan_distance,
};
pub use npc::{
    AiContext, AiParameters, Behavior, BehaviorCondition, BehaviorNode, BehaviorTransition, Npc,
    NpcBrain, NpcDefinition, NpcError, NpcRegistry, NpcSave, NpcSchedule, NpcScheduleEntry,
    NpcTarget, NpcTick, NpcUpdate, TreeOutcome, choose_target, evaluate_tree, restore_npc,
    save_npc, spawn_npc, update_npc,
};
pub use progression::{
    ActionCost, ActionDefinition, ActionEffect, ActionRecipient, ActionTarget, CollectionBook,
    CollectionDefinition, GameplayProgress, LevelUp, Objective, ObjectiveEvent, ProgressError,
    ProgressRequirement, QuestDefinition, QuestJournal, QuestState, Relationship, Reward, Skill,
    SkillBook, Stat, StatChange, StatModifier, Statistics, UnlockDefinition, build_collection_view,
    build_quest_view, execute_action,
};
pub use save::{
    Autosave, EntitySnapshot, MapSnapshot, MissingContent, PersistentId, SaveData, SaveError,
    SaveMenu, SaveMenuAction, SaveMetadata, SaveProgress, SaveSlot, SaveStore, TileChange,
    build_save_menu, capture_entities, persistent_entities,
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
pub use world_simulation::{
    AreaConditions, Calendar, CalendarPeriod, ClockAdvance, DailyReset, DailyResetApplied,
    GameClock, GameClockConfig, GameClockSnapshot, GameDate, GameTimeDelta, GameTimeEvent,
    Lifecycle, LifecycleDefinition, LifecycleRegistry, LifecycleStageChanged,
    LifecycleStageDefinition, MapConditions, PeriodicResourceGenerator, ScheduledWorldEvent,
    SimulationError, Weather, WeatherChanged, WeatherOption, WeatherTable, WorldConditions,
    WorldRng, WorldSchedule, WorldSimulationPlugin, advance_lifecycles, advance_weather,
    advance_world_schedule, current_game_minute, growth_multiplier, has_condition, schedule_event,
    schedule_object_transition, seed_world_rng, skip_game_time, tick_game_clock,
    unloaded_area_elapsed, weather_for,
};
