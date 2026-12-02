//! Item behavior: what happens when an item is used.
//!
//! The item's data names an *action* (`consume`, `place`, `equip`, or a
//! game-defined name). A handler registered under that name validates and
//! performs it. Handlers see the whole [`World`], so they can do anything,
//! while the item system only guarantees the order: validate, apply, then
//! update the stack.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use rust_game_engine::{
    AssetManager, Component, EcsError, Entity, PrefabRegistry, ResourceError, SceneError, Vec2,
    World,
};
use toml::{Table, Value};

use super::definition::ItemAction;
use super::{ItemDefinition, ItemEffect, ItemId, ItemRegistry, ItemStack};
use crate::inventory::EquipmentInventory;

/// Why an item could not be used.
#[derive(Debug, thiserror::Error)]
pub enum ItemUseError {
    /// The stack holds nothing.
    #[error("the item stack is empty")]
    EmptyStack,
    /// The stack's item is not in the registry.
    #[error("unknown item {0}")]
    UnknownItem(ItemId),
    /// The item has no use action.
    #[error("item {0} cannot be used")]
    NotUsable(ItemId),
    /// No handler is registered for the item's action.
    #[error("no handler registered for item action {0:?}")]
    NoHandler(String),
    /// A handler is already registered under this name.
    #[error("an item handler named {0:?} is already registered")]
    DuplicateHandler(String),
    /// The user entity does not exist.
    #[error("the user {0:?} does not exist")]
    UserMissing(Entity),
    /// The action needs a target position and none was given.
    #[error("this item needs a target position")]
    TargetRequired,
    /// A handler or placement rule refused the use.
    #[error("item use rejected: {0}")]
    Rejected(String),
    /// A needed resource (registry, behaviors, events, ...) is missing.
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// Instantiating a prefab failed.
    #[error(transparent)]
    Scene(#[from] SceneError),
    /// An entity operation failed.
    #[error(transparent)]
    Ecs(#[from] EcsError),
}

/// Sent after an item was used successfully.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemUsed {
    /// Who used it.
    pub user: Entity,
    /// Which item.
    pub item: ItemId,
    /// Whether one item was used up.
    pub consumed: bool,
}

/// One configured effect of a used item. The game decides what it means.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemEffectApplied {
    /// Who used the item.
    pub user: Entity,
    /// Which item caused it.
    pub item: ItemId,
    /// The effect from the item's definition.
    pub effect: ItemEffect,
}

/// Sent when a placeable item created an entity.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemPlaced {
    /// Who placed it.
    pub user: Entity,
    /// Which item.
    pub item: ItemId,
    /// The new entity.
    pub entity: Entity,
    /// Where it was placed.
    pub position: Vec2,
}

/// Sent when an item moved into an equipment slot.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemEquipped {
    /// Who equipped it.
    pub user: Entity,
    /// Which item.
    pub item: ItemId,
    /// The slot.
    pub slot: String,
}

/// Items an entity currently wears or holds, by slot name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Equipment {
    slots: BTreeMap<String, ItemStack>,
}

impl Component for Equipment {}

impl Equipment {
    /// The item in a slot.
    pub fn get(&self, slot: &str) -> Option<&ItemStack> {
        self.slots.get(slot)
    }

    /// Removes and returns the item in a slot.
    pub fn unequip(&mut self, slot: &str) -> Option<ItemStack> {
        self.slots.remove(slot)
    }

    /// Iterates over `(slot, item)` pairs in slot order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &ItemStack)> {
        self.slots
            .iter()
            .map(|(slot, stack)| (slot.as_str(), stack))
    }
}

/// Everything a handler needs to know about one use.
pub struct UseRequest<'a> {
    /// The entity using the item.
    pub user: Entity,
    /// The stack being used.
    pub stack: &'a ItemStack,
    /// The item's definition.
    pub definition: &'a ItemDefinition,
    /// The definition's action (what the handler was chosen for).
    pub action: &'a ItemAction,
    /// Where the item is used, for items that need a position.
    pub target: Option<Vec2>,
}

/// What a successful use did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UseResult {
    /// Whether one item of the stack is used up.
    pub consumed: bool,
    /// An item pushed out by this use (such as the previously equipped item)
    /// that the caller should put back in an inventory.
    pub returned: Option<ItemStack>,
}

/// Runs one kind of item action.
///
/// `Send + Sync` lets handlers live in a resource that other threads could
/// one day share.
pub trait ItemHandler: Send + Sync {
    /// Checks whether the use is allowed without changing anything. The
    /// default allows everything.
    fn validate(&self, _request: &UseRequest, _world: &World) -> Result<(), ItemUseError> {
        Ok(())
    }

    /// Performs the use. Only called after `validate` succeeded.
    fn apply(&self, request: &UseRequest, world: &mut World) -> Result<UseResult, ItemUseError>;
}

/// Applies a consumable's effects by sending [`ItemEffectApplied`] events.
struct ConsumeHandler;

impl ItemHandler for ConsumeHandler {
    fn apply(&self, request: &UseRequest, world: &mut World) -> Result<UseResult, ItemUseError> {
        for effect in request.action.effects() {
            world.send_event(ItemEffectApplied {
                user: request.user,
                item: request.definition.id.clone(),
                effect: effect.clone(),
            })?;
        }
        Ok(UseResult {
            consumed: true,
            returned: None,
        })
    }
}

// A named alias keeps the stored closure type readable.
type PlacementRule = Arc<dyn Fn(&World, Vec2) -> bool + Send + Sync>;

/// Extra checks a placeable item must pass, such as "the tile is free".
#[derive(Default, Clone)]
pub struct PlacementRules {
    // `dyn Fn` is a closure stored behind a pointer; `Arc` makes it cheap to clone.
    rules: Vec<PlacementRule>,
}

impl PlacementRules {
    /// Adds a rule; placement is refused if any rule returns false.
    pub fn add(&mut self, rule: impl Fn(&World, Vec2) -> bool + Send + Sync + 'static) {
        self.rules.push(Arc::new(rule));
    }

    /// Whether every rule allows placing at `position`.
    pub fn allows(&self, world: &World, position: Vec2) -> bool {
        self.rules.iter().all(|rule| rule(world, position))
    }
}

/// Spawns the item's prefab at the target position.
struct PlaceHandler;

impl ItemHandler for PlaceHandler {
    fn validate(&self, request: &UseRequest, world: &World) -> Result<(), ItemUseError> {
        let position = request.target.ok_or(ItemUseError::TargetRequired)?;
        if let Ok(rules) = world.resource::<PlacementRules>()
            && !rules.allows(world, position)
        {
            return Err(ItemUseError::Rejected("that spot is blocked".into()));
        }
        Ok(())
    }

    fn apply(&self, request: &UseRequest, world: &mut World) -> Result<UseResult, ItemUseError> {
        let (ItemAction::Place { prefab }, Some(position)) = (request.action, request.target)
        else {
            return Err(ItemUseError::TargetRequired);
        };
        // A prefab file can be given component values that replace its own.
        let mut transform = Table::new();
        transform.insert(
            "position".into(),
            Value::Array(vec![
                Value::Float(f64::from(position.x)),
                Value::Float(f64::from(position.y)),
            ]),
        );
        let mut overrides = Table::new();
        overrides.insert("transform".into(), Value::Table(transform));
        // `resource_scope` temporarily takes a resource out of the world so
        // it can be used together with `&mut World`. Each layer returns a
        // Result, hence the three `?`.
        let entity = world.resource_scope::<PrefabRegistry, _>(|world, registry| {
            world.resource_scope::<AssetManager, _>(|world, assets| {
                registry.instantiate_path(world, assets, prefab, &overrides)
            })
        })???;
        world.send_event(ItemPlaced {
            user: request.user,
            item: request.definition.id.clone(),
            entity,
            position,
        })?;
        Ok(UseResult {
            consumed: true,
            returned: None,
        })
    }
}

/// Moves one item into the user's [`Equipment`] slot.
struct EquipHandler;

impl ItemHandler for EquipHandler {
    fn apply(&self, request: &UseRequest, world: &mut World) -> Result<UseResult, ItemUseError> {
        let ItemAction::Equip { slot } = request.action else {
            return Err(ItemUseError::Rejected("not an equip action".into()));
        };
        let equipped = request.stack.single();
        // An `EquipmentInventory` (slots with restrictions) wins over the
        // simpler `Equipment` map when the user has one.
        let previous = if let Some(worn) = world.get_mut::<EquipmentInventory>(request.user) {
            worn.equip_named(slot, equipped, request.definition)
                .map_err(|error| ItemUseError::Rejected(error.to_string()))?
        } else if let Some(equipment) = world.get_mut::<Equipment>(request.user) {
            equipment.slots.insert(slot.clone(), equipped)
        } else {
            let mut equipment = Equipment::default();
            equipment.slots.insert(slot.clone(), equipped);
            world.insert(request.user, equipment)?;
            None
        };
        world.send_event(ItemEquipped {
            user: request.user,
            item: request.definition.id.clone(),
            slot: slot.clone(),
        })?;
        Ok(UseResult {
            consumed: true,
            returned: previous,
        })
    }
}

/// Handlers by action name. The built-ins are `consume`, `place` and `equip`.
#[derive(Clone)]
pub struct ItemBehaviors {
    handlers: HashMap<String, Arc<dyn ItemHandler>>,
}

impl Default for ItemBehaviors {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl ItemBehaviors {
    /// A table holding only the built-in handlers.
    pub fn with_builtins() -> Self {
        let mut handlers: HashMap<String, Arc<dyn ItemHandler>> = HashMap::new();
        handlers.insert("consume".into(), Arc::new(ConsumeHandler));
        handlers.insert("place".into(), Arc::new(PlaceHandler));
        handlers.insert("equip".into(), Arc::new(EquipHandler));
        Self { handlers }
    }

    /// Registers a handler for a custom action name.
    pub fn register(
        &mut self,
        name: &str,
        handler: impl ItemHandler + 'static,
    ) -> Result<(), ItemUseError> {
        if self.handlers.contains_key(name) {
            return Err(ItemUseError::DuplicateHandler(name.to_owned()));
        }
        self.handlers.insert(name.to_owned(), Arc::new(handler));
        Ok(())
    }

    /// Finds the handler for an action name.
    pub fn get(&self, name: &str) -> Option<Arc<dyn ItemHandler>> {
        self.handlers.get(name).cloned()
    }
}

// Everything a use needs, copied out of the world's resources so the world
// is free to be borrowed mutably afterwards.
fn resolve(
    world: &World,
    user: Entity,
    stack: &ItemStack,
) -> Result<(ItemDefinition, Arc<dyn ItemHandler>), ItemUseError> {
    if stack.is_empty() {
        return Err(ItemUseError::EmptyStack);
    }
    if !world.is_alive(user) {
        return Err(ItemUseError::UserMissing(user));
    }
    let definition = world
        .resource::<ItemRegistry>()?
        .get(stack.item().as_str())
        .cloned()
        .ok_or_else(|| ItemUseError::UnknownItem(stack.item().clone()))?;
    let action = definition
        .action
        .as_ref()
        .ok_or_else(|| ItemUseError::NotUsable(definition.id.clone()))?;
    let key = action.handler_key();
    let handler = world
        .resource::<ItemBehaviors>()?
        .get(key)
        .ok_or_else(|| ItemUseError::NoHandler(key.to_owned()))?;
    Ok((definition, handler))
}

fn request_for<'a>(
    user: Entity,
    stack: &'a ItemStack,
    definition: &'a ItemDefinition,
    target: Option<Vec2>,
) -> Result<UseRequest<'a>, ItemUseError> {
    let action = definition
        .action
        .as_ref()
        .ok_or_else(|| ItemUseError::NotUsable(definition.id.clone()))?;
    Ok(UseRequest {
        user,
        stack,
        definition,
        action,
        target,
    })
}

/// Checks whether `user` could use the item right now, changing nothing.
///
/// Useful for graying out a hotbar slot or showing a "can't place here" cursor.
pub fn can_use_item(
    world: &World,
    user: Entity,
    stack: &ItemStack,
    target: Option<Vec2>,
) -> Result<(), ItemUseError> {
    let (definition, handler) = resolve(world, user, stack)?;
    handler.validate(&request_for(user, stack, &definition, target)?, world)
}

/// Uses one item from `stack`.
///
/// The handler validates first; if it refuses, nothing changes. On success
/// the stack loses one item when the handler consumed it (the caller should
/// discard the stack once [`ItemStack::is_empty`]) and an [`ItemUsed`] event
/// is sent.
pub fn use_item(
    world: &mut World,
    user: Entity,
    stack: &mut ItemStack,
    target: Option<Vec2>,
) -> Result<UseResult, ItemUseError> {
    let (definition, handler) = resolve(world, user, stack)?;
    let result = {
        let request = request_for(user, stack, &definition, target)?;
        handler.validate(&request, world)?;
        handler.apply(&request, world)?
    };
    if result.consumed {
        stack.take_one();
    }
    world.send_event(ItemUsed {
        user,
        item: definition.id,
        consumed: result.consumed,
    })?;
    Ok(result)
}

// Registers the item resources and events; used by the plugin.
pub(crate) fn install(world: &mut World, registry: ItemRegistry) {
    world.insert_resource(registry);
    world.insert_resource(ItemBehaviors::with_builtins());
    world.insert_resource(PlacementRules::default());
    world.register_event::<ItemUsed>();
    world.register_event::<ItemEffectApplied>();
    world.register_event::<ItemPlaced>();
    world.register_event::<ItemEquipped>();
    world.register::<Equipment>();
}
