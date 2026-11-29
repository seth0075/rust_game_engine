//! An entity component system: generational entity IDs, typed component
//! storage, and queries over combinations of components.
//!
//! An [`Entity`] is only an identity. Data lives in components (any type that
//! implements [`Component`]) stored in a [`World`], and behavior lives in
//! ordinary functions that query the world.

use std::collections::HashMap;

mod query;
mod storage;

pub use query::{Access, Binder, Driver, Query, ReadOnlyQuery, With, Without};
pub use storage::{ComponentRegistry, ErasedStorage, SparseSet};

use query::{Slot, checked_accesses, drive};

/// Marker for types that can be attached to entities.
///
/// Implement it with an empty block: `impl Component for Health {}`.
/// `'static` means the type does not borrow temporary data, which lets the
/// world store it with its type erased.
pub trait Component: 'static {}

/// A handle to an entity: an index plus a generation.
///
/// When an entity is destroyed its index can be reused, but the generation
/// counter for that index goes up. A handle kept from before the destruction
/// has the old generation, so it is recognised as stale instead of silently
/// pointing at the new entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Entity {
    index: u32,
    generation: u32,
}

impl Entity {
    /// Position of the entity's slot. Reused after destruction.
    pub fn index(self) -> u32 {
        self.index
    }

    /// How many times the slot was reused before this entity.
    pub fn generation(self) -> u32 {
        self.generation
    }
}

/// Errors from entity and component operations.
#[derive(Debug, thiserror::Error)]
pub enum EcsError {
    /// The entity was destroyed or never existed in this world.
    #[error("entity {0:?} does not exist (it was destroyed or belongs to another world)")]
    InvalidEntity(Entity),
    /// A query names a component twice and at least one use is mutable.
    #[error("query accesses component {0} more than once with mutable access")]
    QueryConflict(&'static str),
    /// Every entity index is in use.
    #[error("entity space is exhausted")]
    EntitySpaceExhausted,
}

#[derive(Debug, Clone, Copy)]
struct EntitySlot {
    generation: u32,
    alive: bool,
}

/// Allocates entity handles and recycles their slots.
#[derive(Debug, Default)]
pub struct Entities {
    slots: Vec<EntitySlot>,
    free: Vec<u32>,
    alive: usize,
}

impl Entities {
    /// Creates an empty allocator.
    pub fn new() -> Self {
        Self::default()
    }

    /// Hands out a new entity, reusing a freed slot when one is available.
    pub fn allocate(&mut self) -> Result<Entity, EcsError> {
        let index = if let Some(index) = self.free.pop() {
            index
        } else {
            // u32::MAX is kept unused so it can mark empty slots elsewhere.
            let index = u32::try_from(self.slots.len())
                .ok()
                .filter(|index| *index != u32::MAX)
                .ok_or(EcsError::EntitySpaceExhausted)?;
            self.slots.push(EntitySlot {
                generation: 0,
                alive: false,
            });
            index
        };
        let slot = &mut self.slots[index as usize];
        slot.alive = true;
        self.alive += 1;
        Ok(Entity {
            index,
            generation: slot.generation,
        })
    }

    /// Frees an entity so every handle to it becomes invalid.
    /// Returns false if it was already invalid.
    pub fn free(&mut self, entity: Entity) -> bool {
        if !self.is_alive(entity) {
            return false;
        }
        let slot = &mut self.slots[entity.index as usize];
        slot.alive = false;
        self.alive -= 1;
        // A slot whose generation cannot grow any further is retired rather
        // than reused, so old handles can never become valid again.
        if let Some(next) = slot.generation.checked_add(1) {
            slot.generation = next;
            self.free.push(entity.index);
        }
        true
    }

    /// Whether the handle refers to a living entity.
    pub fn is_alive(&self, entity: Entity) -> bool {
        self.slots
            .get(entity.index as usize)
            .is_some_and(|slot| slot.alive && slot.generation == entity.generation)
    }

    /// Number of living entities.
    pub fn len(&self) -> usize {
        self.alive
    }

    /// Whether no entity is alive.
    pub fn is_empty(&self) -> bool {
        self.alive == 0
    }

    /// Iterates over living entities in index order.
    pub fn iter(&self) -> impl Iterator<Item = Entity> + '_ {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            slot.alive.then_some(Entity {
                index: index as u32,
                generation: slot.generation,
            })
        })
    }
}

/// Entities plus all of their components.
#[derive(Debug, Default)]
pub struct World {
    entities: Entities,
    components: ComponentRegistry,
}

impl World {
    /// Creates an empty world.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an entity with no components.
    pub fn spawn(&mut self) -> Result<Entity, EcsError> {
        self.entities.allocate()
    }

    /// Destroys an entity and removes all of its components.
    ///
    /// This does not know about game hierarchies; use
    /// [`destroy`](World::destroy) to also remove an object's descendants.
    pub fn despawn(&mut self, entity: Entity) -> Result<(), EcsError> {
        if !self.entities.free(entity) {
            return Err(EcsError::InvalidEntity(entity));
        }
        self.components.remove_entity(entity);
        Ok(())
    }

    /// Whether the entity exists.
    pub fn is_alive(&self, entity: Entity) -> bool {
        self.entities.is_alive(entity)
    }

    /// Number of living entities.
    pub fn entity_count(&self) -> usize {
        self.entities.len()
    }

    /// Iterates over living entities.
    pub fn entities(&self) -> impl Iterator<Item = Entity> + '_ {
        self.entities.iter()
    }

    /// The component registry.
    pub fn registry(&self) -> &ComponentRegistry {
        &self.components
    }

    /// Registers a component type ahead of its first use.
    pub fn register<T: Component>(&mut self) {
        self.components.register::<T>();
    }

    /// Adds or replaces a component, returning the replaced value.
    pub fn insert<T: Component>(
        &mut self,
        entity: Entity,
        component: T,
    ) -> Result<Option<T>, EcsError> {
        self.require_alive(entity)?;
        Ok(self
            .components
            .storage_mut_or_register::<T>()
            .insert(entity, component))
    }

    /// Removes a component and returns it.
    pub fn remove<T: Component>(&mut self, entity: Entity) -> Result<Option<T>, EcsError> {
        self.require_alive(entity)?;
        Ok(self
            .components
            .storage_mut::<T>()
            .and_then(|storage| storage.remove(entity)))
    }

    /// Whether the entity has the component. False for destroyed entities.
    pub fn has<T: Component>(&self, entity: Entity) -> bool {
        self.get::<T>(entity).is_some()
    }

    /// Reads a component. `None` if it is missing or the entity is invalid.
    pub fn get<T: Component>(&self, entity: Entity) -> Option<&T> {
        self.components.storage::<T>()?.get(entity)
    }

    /// Edits a component. `None` if it is missing or the entity is invalid.
    pub fn get_mut<T: Component>(&mut self, entity: Entity) -> Option<&mut T> {
        self.components.storage_mut::<T>()?.get_mut(entity)
    }

    /// Number of entities that have the component.
    pub fn count<T: Component>(&self) -> usize {
        self.components.storage::<T>().map_or(0, SparseSet::len)
    }

    pub(crate) fn require_alive(&self, entity: Entity) -> Result<(), EcsError> {
        if self.entities.is_alive(entity) {
            Ok(())
        } else {
            Err(EcsError::InvalidEntity(entity))
        }
    }

    /// Calls `f` for every entity matching a read-only query.
    ///
    /// ```ignore
    /// world.query::<(&Transform2d, Option<&Sprite>, Without<Hidden>)>(|entity, (transform, sprite, _)| { ... })?;
    /// ```
    pub fn query<Q: ReadOnlyQuery>(
        &self,
        f: impl FnMut(Entity, Q::Item<'_>),
    ) -> Result<(), EcsError> {
        self.query_shared::<Q>(None, f)
    }

    fn query_shared<Q: Query>(
        &self,
        only: Option<Entity>,
        f: impl FnMut(Entity, Q::Item<'_>),
    ) -> Result<(), EcsError> {
        let accesses = checked_accesses::<Q>()?;
        let mut slots = HashMap::new();
        for access in &accesses {
            if let Some(registered) = self.components.map.get(&access.type_id) {
                slots.insert(access.type_id, Slot::Shared(registered.storage.as_ref()));
            }
        }
        drive::<Q>(slots, only, || self.entities.iter().collect(), f);
        Ok(())
    }

    /// Calls `f` for every entity matching a query, which may write components.
    ///
    /// A component may not appear twice in one query if either use is
    /// mutable; that returns [`EcsError::QueryConflict`]. Components cannot be
    /// added or removed from inside `f`, because the world is borrowed.
    pub fn query_mut<Q: Query>(
        &mut self,
        f: impl FnMut(Entity, Q::Item<'_>),
    ) -> Result<(), EcsError> {
        self.run_mut::<Q>(None, f)
    }

    /// Runs a read-only query on one entity. Returns `None` if it does not match.
    pub fn query_one<Q: ReadOnlyQuery, R>(
        &self,
        entity: Entity,
        f: impl FnOnce(Q::Item<'_>) -> R,
    ) -> Result<Option<R>, EcsError> {
        self.require_alive(entity)?;
        let mut f = Some(f);
        let mut result = None;
        self.query_shared::<Q>(Some(entity), |_, item| {
            if let Some(f) = f.take() {
                result = Some(f(item));
            }
        })?;
        Ok(result)
    }

    /// Runs a query on one entity. Returns `None` if it does not match.
    pub fn query_one_mut<Q: Query, R>(
        &mut self,
        entity: Entity,
        f: impl FnOnce(Q::Item<'_>) -> R,
    ) -> Result<Option<R>, EcsError> {
        self.require_alive(entity)?;
        let mut f = Some(f);
        let mut result = None;
        self.run_mut::<Q>(Some(entity), |_, item| {
            if let Some(f) = f.take() {
                result = Some(f(item));
            }
        })?;
        Ok(result)
    }

    fn run_mut<Q: Query>(
        &mut self,
        only: Option<Entity>,
        f: impl FnMut(Entity, Q::Item<'_>),
    ) -> Result<(), EcsError> {
        let accesses = checked_accesses::<Q>()?;
        for access in &accesses {
            (access.register)(&mut self.components);
        }
        // iter_mut yields each storage at most once, so the exclusive
        // borrows handed to the query cannot overlap.
        let mut slots = HashMap::new();
        for (type_id, registered) in self.components.map.iter_mut() {
            let mut used = false;
            let mut written = false;
            for access in accesses.iter().filter(|a| a.type_id == *type_id) {
                used = true;
                written |= access.mutable;
            }
            if !used {
                continue;
            }
            let storage = registered.storage.as_mut();
            slots.insert(
                *type_id,
                if written {
                    Slot::Exclusive(storage)
                } else {
                    Slot::Shared(&*storage)
                },
            );
        }
        let entities = &self.entities;
        drive::<Q>(slots, only, || entities.iter().collect(), f);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
