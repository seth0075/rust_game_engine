//! World objects: placeable and destructible things in the world (chests,
//! fences, trees), the items lying on the ground, and placing from the hotbar.
//!
//! Objects are described by an [`ObjectDefinition`] in the [`ObjectRegistry`].
//! Placing one creates an entity with a [`WorldObject`] component, marks its
//! tiles in the [`ObjectGrid`], and (depending on the definition) gives it a
//! collider, an `Interactable`, and hit points.

mod definition;
mod objects;
mod pickups;
mod placement;
#[cfg(test)]
mod tests;

use rust_game_engine::{
    BuildError, CollisionError, EcsError, EngineBuilder, Entity, EventCursor, GridCoord,
    ObjectError, Phase, Plugin, ResourceError, SceneError, Stage, SystemConfig, SystemResult,
    World,
};

use crate::interaction::{InteractionEvent, InteractionEventKind};
use crate::inventory::InventoryError;
use crate::items::ItemError;

pub use definition::{
    Footprint, ObjectCollision, ObjectDefinition, ObjectDrop, ObjectId, ObjectRegistry,
    StateTransition,
};
pub use objects::{
    DamageOutcome, ObjectDamaged, ObjectDestroyed, ObjectGrid, ObjectHealth, ObjectMoved,
    ObjectPlaced, ObjectRemoved, ObjectRng, ObjectSave, ObjectStateChanged, WorldObject,
    check_placement, damage_object, footprint_cells, object_at, place_object, relocate_object,
    remove_object, restore_objects, save_objects, trigger_object,
};
pub use pickups::{Collector, ItemPickedUp, Pickup, PickupBlocked, spawn_pickup};
pub use placement::{
    PlacementConfig, PlacementFailed, PlacementPreview, Placer, place_from_hotbar, preview_cells,
    selected_placeable,
};

/// Everything that can go wrong with world objects. A failed operation
/// leaves the world as it was.
#[derive(Debug, thiserror::Error)]
pub enum WorldObjectError {
    /// No definition has this identifier.
    #[error("unknown world object {0:?}")]
    UnknownObject(String),
    /// A definition with this identifier already exists.
    #[error("world object {0:?} is already registered")]
    DuplicateObject(String),
    /// A definition broke a rule.
    #[error("invalid world object {id:?}: {reason}")]
    InvalidDefinition {
        /// The definition's identifier.
        id: String,
        /// What is wrong.
        reason: String,
    },
    /// The entity is not a world object.
    #[error("{0:?} is not a world object")]
    NotAnObject(Entity),
    /// The object has no hit points.
    #[error("{0:?} cannot be damaged")]
    NotDestructible(Entity),
    /// The selected hotbar item does not place an object.
    #[error("the selected item cannot be placed")]
    NotPlaceable,
    /// A covered tile is outside the grid.
    #[error("tile ({}, {}) is outside the map", .0.x, .0.y)]
    OutOfBounds(GridCoord),
    /// A covered tile already holds an object.
    #[error("tile ({}, {}) is occupied", .0.x, .0.y)]
    Occupied(GridCoord),
    /// A covered tile has the wrong terrain.
    #[error("tile ({}, {}) has the wrong terrain ({found:?})", .tile.x, .tile.y)]
    WrongTerrain {
        /// The tile.
        tile: GridCoord,
        /// The terrain found there, if known.
        found: Option<String>,
    },
    /// The object cannot be rotated.
    #[error("{0} cannot be rotated")]
    NotRotatable(String),
    /// An entity or component operation failed.
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// A resource is missing or already borrowed.
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// A transform or sprite operation failed.
    #[error(transparent)]
    Object(#[from] ObjectError),
    /// A collider was invalid.
    #[error(transparent)]
    Collision(#[from] CollisionError),
    /// A prefab could not be instantiated.
    #[error(transparent)]
    Scene(#[from] SceneError),
    /// An item rule failed.
    #[error(transparent)]
    Item(#[from] ItemError),
    /// An inventory operation failed. Boxed because the error is large.
    #[error(transparent)]
    Inventory(Box<InventoryError>),
}

impl From<InventoryError> for WorldObjectError {
    fn from(error: InventoryError) -> Self {
        Self::Inventory(Box::new(error))
    }
}

/// Adds world objects, pickups and hotbar placement. Requires
/// `ItemsPlugin`, `InventoryPlugin` and `InteractionPlugin` first.
///
/// Interactions on a [`WorldObject`] are routed by action name: `"hit"`
/// damages it by 1, `"remove"` removes it and returns its item, and any other
/// action fires the state transition with that trigger name.
pub struct WorldObjectsPlugin {
    registry: ObjectRegistry,
}

impl WorldObjectsPlugin {
    /// Uses `registry` as the object definitions.
    pub fn new(registry: ObjectRegistry) -> Self {
        Self { registry }
    }
}

// Applies finished interactions to the objects they targeted.
fn route_interactions(
    world: &mut World,
    events: &[InteractionEvent],
) -> Result<(), WorldObjectError> {
    for event in events {
        let (InteractionEventKind::Performed, Some(target)) = (&event.kind, event.target) else {
            continue;
        };
        // The target may have been removed by an earlier event this frame.
        if world.get::<WorldObject>(target).is_none() {
            continue;
        }
        match event.action.as_str() {
            "hit" => {
                damage_object(world, target, 1)?;
            }
            "remove" => remove_object(world, target, true)?,
            other => {
                trigger_object(world, target, other)?;
            }
        }
    }
    Ok(())
}

impl Plugin for WorldObjectsPlugin {
    fn name(&self) -> &str {
        "world_objects"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        for required in ["items", "inventory", "interaction"] {
            if !builder.has_plugin(required) {
                return Err(ResourceError::Missing(
                    "ItemsPlugin, InventoryPlugin and InteractionPlugin (add them first)",
                )
                .into());
            }
        }
        builder
            .insert_resource(self.registry.clone())
            .insert_resource(ObjectGrid::default())
            .insert_resource(ObjectRng::default())
            .insert_resource(PlacementConfig::default())
            .insert_resource(PlacementPreview::default())
            .register_event::<ObjectPlaced>()
            .register_event::<ObjectRemoved>()
            .register_event::<ObjectMoved>()
            .register_event::<ObjectDamaged>()
            .register_event::<ObjectDestroyed>()
            .register_event::<ObjectStateChanged>()
            .register_event::<ItemPickedUp>()
            .register_event::<PickupBlocked>()
            .register_event::<PlacementFailed>();
        // The cursor lives inside the closure and remembers what it has read.
        let mut interactions = EventCursor::<InteractionEvent>::new();
        builder
            .add_system(
                Phase::Frame,
                SystemConfig::new("world_objects_input", |world: &mut World| -> SystemResult {
                    Ok(placement::input_system(world)?)
                })
                .stage(Stage::PreUpdate),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new(
                    "world_objects_interactions",
                    move |world: &mut World| -> SystemResult {
                        let events: Vec<_> = world
                            .events::<InteractionEvent>()?
                            .read(&mut interactions)
                            .cloned()
                            .collect();
                        Ok(route_interactions(world, &events)?)
                    },
                )
                .stage(Stage::Update)
                .after("interaction_execute"),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new(
                    "world_objects_pickups",
                    |world: &mut World| -> SystemResult { Ok(pickups::pickup_system(world)?) },
                )
                .stage(Stage::Update),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new(
                    "world_objects_preview",
                    |world: &mut World| -> SystemResult { Ok(placement::preview_system(world)?) },
                )
                .stage(Stage::PostUpdate),
            )?;
        Ok(())
    }
}
