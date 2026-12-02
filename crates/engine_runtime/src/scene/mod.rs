//! Worlds, scenes, and prefabs.
//!
//! - [`Worlds`] holds several independent [`World`](crate::World)s.
//! - [`Prefab`]s are entity templates loaded from data files.
//! - [`SceneManager`] swaps whole scenes (made of prefabs and code hooks) inside
//!   a world, keeping [`Persistent`] entities and chosen resources.

mod manager;
mod prefab;
mod worlds;

#[cfg(test)]
mod tests;

pub use manager::{
    Scene, SceneChanged, SceneContext, SceneDef, SceneDescriptor, SceneId, SceneManager,
    Transition, scene_system,
};
pub use prefab::{Prefab, PrefabRegistry};
pub use worlds::{Persistent, WorldEntity, WorldId, Worlds};

use crate::SpriteError;
use crate::{AssetError, CollisionError, EcsError, MovementError, ObjectError, ResourceError};

/// Errors from worlds, scenes, and prefabs.
#[derive(Debug, thiserror::Error)]
pub enum SceneError {
    /// A world with this name already exists.
    #[error("a world named {0:?} already exists")]
    DuplicateWorld(String),
    /// The world id is unknown or the world was destroyed.
    #[error("world {0:?} does not exist")]
    UnknownWorld(WorldId),
    /// The default world cannot be destroyed.
    #[error("the default world cannot be destroyed")]
    DefaultWorld,
    /// A scene id was empty.
    #[error("scene ids must not be empty")]
    EmptySceneId,
    /// A scene id was registered twice.
    #[error("scene {0:?} is already registered")]
    DuplicateScene(String),
    /// No scene is registered under this id.
    #[error("scene {0:?} is not registered")]
    UnknownScene(String),
    /// Scene hooks kept requesting further switches.
    #[error("scene switches kept chaining; stopped after {0}")]
    TooManySwitches(usize),
    /// A prefab names a component nobody registered.
    #[error("unknown prefab component {0:?}")]
    UnknownComponent(String),
    /// A component's data in a prefab is invalid.
    #[error("invalid {name} component: {message}")]
    Component { name: String, message: String },
    /// Prefabs include each other in a loop.
    #[error("prefab {0:?} includes itself")]
    PrefabCycle(String),
    /// A referenced prefab file could not be used.
    #[error("prefab {0:?} is not available")]
    MissingPrefab(String),
    /// Converting a prefab to or from text failed.
    #[error("prefab serialization failed: {0}")]
    Serialize(String),
    /// An ECS operation failed.
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// An object operation failed.
    #[error(transparent)]
    Object(#[from] ObjectError),
    /// A collider was invalid.
    #[error(transparent)]
    Collision(#[from] CollisionError),
    /// A character setup was invalid.
    #[error(transparent)]
    Movement(#[from] MovementError),
    /// A sprite or atlas region was invalid.
    #[error(transparent)]
    Sprite(#[from] SpriteError),
    /// An asset failed to load.
    #[error(transparent)]
    Asset(#[from] AssetError),
    /// A needed resource is missing or borrowed.
    #[error(transparent)]
    Resource(#[from] ResourceError),
}
