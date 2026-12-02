//! Worlds: independent containers of entities, components, and resources.

use std::collections::BTreeMap;

use super::SceneError;
use crate::{Component, Entity, World};

/// Identifies a world inside a [`Worlds`] container.
///
/// Ids are never reused, so an id of a destroyed world stays invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WorldId(u64);

/// An entity together with the world it belongs to.
///
/// A bare [`Entity`] only means something inside one `World`. Carrying the
/// world's id lets code hold entities from several worlds without mixing them up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldEntity {
    /// The world that owns the entity.
    pub world: WorldId,
    /// The entity inside that world.
    pub entity: Entity,
}

/// Marks an entity that survives scene changes.
///
/// Scene cleanup ([`World::despawn_temporary`]) removes everything without
/// this marker. Use it for the player, the camera, and similar entities.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Persistent;

impl Component for Persistent {}

struct Slot {
    name: String,
    world: World,
}

/// Owns several worlds, each with its own entities and resources.
///
/// There is always a default world (named `"main"`) that cannot be destroyed.
pub struct Worlds {
    slots: BTreeMap<WorldId, Slot>,
    next_id: u64,
    default: WorldId,
}

impl std::fmt::Debug for Worlds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map()
            .entries(self.slots.iter().map(|(id, slot)| (id, &slot.name)))
            .finish()
    }
}

impl Default for Worlds {
    fn default() -> Self {
        Self::new()
    }
}

impl Worlds {
    /// Creates a container holding only the default world.
    pub fn new() -> Self {
        let default = WorldId(0);
        let mut slots = BTreeMap::new();
        slots.insert(
            default,
            Slot {
                name: "main".to_owned(),
                world: World::new(),
            },
        );
        Self {
            slots,
            next_id: 1,
            default,
        }
    }

    /// The id of the default world.
    pub fn default_world(&self) -> WorldId {
        self.default
    }

    /// Creates an empty world. Names must be unique.
    pub fn create(&mut self, name: impl Into<String>) -> Result<WorldId, SceneError> {
        let name = name.into();
        if self.id_of(&name).is_some() {
            return Err(SceneError::DuplicateWorld(name));
        }
        let id = WorldId(self.next_id);
        self.next_id += 1;
        self.slots.insert(
            id,
            Slot {
                name,
                world: World::new(),
            },
        );
        Ok(id)
    }

    /// Destroys a world and everything in it, returning it so the caller can
    /// salvage data. The default world cannot be destroyed.
    pub fn destroy(&mut self, id: WorldId) -> Result<World, SceneError> {
        if id == self.default {
            return Err(SceneError::DefaultWorld);
        }
        self.slots
            .remove(&id)
            .map(|slot| slot.world)
            .ok_or(SceneError::UnknownWorld(id))
    }

    /// Finds a world by name.
    pub fn id_of(&self, name: &str) -> Option<WorldId> {
        self.slots
            .iter()
            .find_map(|(id, slot)| (slot.name == name).then_some(*id))
    }

    /// The name a world was created with.
    pub fn name(&self, id: WorldId) -> Option<&str> {
        self.slots.get(&id).map(|slot| slot.name.as_str())
    }

    /// Ids of every live world, oldest first.
    pub fn ids(&self) -> Vec<WorldId> {
        self.slots.keys().copied().collect()
    }

    /// Number of live worlds.
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    /// Never true: the default world always exists.
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Borrows a world.
    pub fn get(&self, id: WorldId) -> Result<&World, SceneError> {
        self.slots
            .get(&id)
            .map(|slot| &slot.world)
            .ok_or(SceneError::UnknownWorld(id))
    }

    /// Mutably borrows a world.
    pub fn get_mut(&mut self, id: WorldId) -> Result<&mut World, SceneError> {
        self.slots
            .get_mut(&id)
            .map(|slot| &mut slot.world)
            .ok_or(SceneError::UnknownWorld(id))
    }

    /// Spawns an empty entity in a world.
    pub fn spawn(&mut self, id: WorldId) -> Result<WorldEntity, SceneError> {
        let entity = self.get_mut(id)?.spawn()?;
        Ok(WorldEntity { world: id, entity })
    }

    /// Whether the world exists and the entity is alive in it.
    pub fn is_alive(&self, target: WorldEntity) -> bool {
        self.slots
            .get(&target.world)
            .is_some_and(|slot| slot.world.is_alive(target.entity))
    }

    /// Despawns an entity from its own world only.
    pub fn despawn(&mut self, target: WorldEntity) -> Result<(), SceneError> {
        self.get_mut(target.world)?.despawn(target.entity)?;
        Ok(())
    }
}

impl World {
    /// Marks an entity as [`Persistent`], so scene cleanup keeps it.
    pub fn mark_persistent(&mut self, entity: Entity) -> Result<(), SceneError> {
        self.insert(entity, Persistent)?;
        Ok(())
    }

    /// Destroys every entity that is not [`Persistent`] and returns how many
    /// entities were removed (children included).
    ///
    /// A persistent entity parented to a temporary one is first detached, so
    /// it does not disappear together with its parent.
    pub fn despawn_temporary(&mut self) -> Result<usize, SceneError> {
        let all: Vec<Entity> = self.entities().collect();
        for &entity in &all {
            if !self.has::<Persistent>(entity) {
                continue;
            }
            if let Some(parent) = self.parent(entity)
                && !self.has::<Persistent>(parent)
            {
                self.set_parent(entity, None)?;
            }
        }
        let before = self.entity_count();
        for entity in all {
            // Destroying a parent also removes its children, so some entries
            // are already gone by the time we reach them.
            if self.is_alive(entity) && !self.has::<Persistent>(entity) {
                self.destroy(entity)?;
            }
        }
        Ok(before - self.entity_count())
    }
}
