use std::any::{Any, TypeId};
use std::collections::HashMap;

use super::{Component, Entity};

// Marks an unused slot in the sparse array.
const EMPTY: u32 = u32::MAX;

/// Stores one component type for many entities using a sparse set.
///
/// Two arrays hold the data:
/// - `dense` and `data` are packed side by side with no gaps, so iterating
///   every component is a straight walk through memory.
/// - `sparse` is indexed by entity index and says where that entity's
///   component sits in the dense arrays, so lookups, insertion and removal are
///   all constant time.
///
/// Removing swaps the last element into the hole, so dense order is not
/// insertion order. A sparse set suits this engine because gameplay code adds
/// and removes components often and iterates them every frame; the cost is a
/// `sparse` array that grows to the largest entity index seen.
#[derive(Debug)]
pub struct SparseSet<T> {
    sparse: Vec<u32>,
    dense: Vec<Entity>,
    data: Vec<T>,
}

impl<T> Default for SparseSet<T> {
    fn default() -> Self {
        Self {
            sparse: Vec::new(),
            dense: Vec::new(),
            data: Vec::new(),
        }
    }
}

impl<T> SparseSet<T> {
    /// Creates an empty set.
    pub fn new() -> Self {
        Self::default()
    }

    // Finds the dense position of an entity. The generation check rejects a
    // stale handle whose index has since been reused.
    fn slot(&self, entity: Entity) -> Option<usize> {
        let position = *self.sparse.get(entity.index() as usize)?;
        if position == EMPTY {
            return None;
        }
        let position = position as usize;
        (self.dense[position] == entity).then_some(position)
    }

    // Removes the element at a dense position by moving the last one into it.
    fn remove_at(&mut self, position: usize) -> T {
        let entity = self.dense.swap_remove(position);
        let value = self.data.swap_remove(position);
        self.sparse[entity.index() as usize] = EMPTY;
        if let Some(moved) = self.dense.get(position) {
            self.sparse[moved.index() as usize] = position as u32;
        }
        value
    }

    /// Stores a value for an entity and returns the value it replaced.
    pub fn insert(&mut self, entity: Entity, value: T) -> Option<T> {
        if let Some(position) = self.slot(entity) {
            return Some(std::mem::replace(&mut self.data[position], value));
        }
        let index = entity.index() as usize;
        if self.sparse.len() <= index {
            self.sparse.resize(index + 1, EMPTY);
        }
        // An older generation of this index may still be stored; drop it so
        // one index never owns two entries.
        if self.sparse[index] != EMPTY {
            self.remove_at(self.sparse[index] as usize);
        }
        // Entity indices are below u32::MAX, so the dense length fits in u32.
        self.sparse[index] = u32::try_from(self.dense.len()).expect("dense index fits in u32");
        self.dense.push(entity);
        self.data.push(value);
        None
    }

    /// Removes and returns an entity's value.
    pub fn remove(&mut self, entity: Entity) -> Option<T> {
        let position = self.slot(entity)?;
        Some(self.remove_at(position))
    }

    /// Returns an entity's value.
    pub fn get(&self, entity: Entity) -> Option<&T> {
        self.slot(entity).map(|position| &self.data[position])
    }

    /// Returns an entity's value for editing.
    pub fn get_mut(&mut self, entity: Entity) -> Option<&mut T> {
        let position = self.slot(entity)?;
        Some(&mut self.data[position])
    }

    /// Whether the entity has a value.
    pub fn contains(&self, entity: Entity) -> bool {
        self.slot(entity).is_some()
    }

    /// Number of stored values.
    pub fn len(&self) -> usize {
        self.dense.len()
    }

    /// Whether nothing is stored.
    pub fn is_empty(&self) -> bool {
        self.dense.is_empty()
    }

    /// The entities that have a value, in dense order.
    pub fn entities(&self) -> &[Entity] {
        &self.dense
    }

    /// Iterates over entities and their values in dense order.
    pub fn iter(&self) -> impl Iterator<Item = (Entity, &T)> {
        self.dense.iter().copied().zip(self.data.iter())
    }

    /// Iterates over entities and mutable values in dense order.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (Entity, &mut T)> {
        self.dense.iter().copied().zip(self.data.iter_mut())
    }
}

/// A component storage whose component type has been forgotten.
///
/// The world keeps storages of many types in one map. This trait provides the
/// operations that do not need the type (such as removing a destroyed
/// entity's component) and lets the type be recovered with [`Any`] downcasting
/// when it is known.
pub trait ErasedStorage: Any {
    /// Removes the entity's component, returning whether there was one.
    fn remove_entity(&mut self, entity: Entity) -> bool;
    /// Whether the entity has a component here.
    fn contains(&self, entity: Entity) -> bool;
    /// Number of stored components.
    fn len(&self) -> usize;
    /// Whether no components are stored.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Views the storage as [`Any`] so it can be downcast to `SparseSet<T>`.
    fn as_any(&self) -> &dyn Any;
    /// Mutable version of [`as_any`](Self::as_any).
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: Component> ErasedStorage for SparseSet<T> {
    fn remove_entity(&mut self, entity: Entity) -> bool {
        self.remove(entity).is_some()
    }

    fn contains(&self, entity: Entity) -> bool {
        SparseSet::contains(self, entity)
    }

    fn len(&self) -> usize {
        SparseSet::len(self)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}

pub(super) struct Registered {
    pub(super) name: &'static str,
    pub(super) storage: Box<dyn ErasedStorage>,
}

/// Knows every component type that has been registered and owns its storage.
///
/// Types are identified by [`TypeId`], a value the compiler assigns to each
/// distinct Rust type. A type is registered the first time it is inserted or
/// queried, or explicitly with [`World::register`](super::World::register).
#[derive(Default)]
pub struct ComponentRegistry {
    pub(super) map: HashMap<TypeId, Registered>,
}

impl std::fmt::Debug for ComponentRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.names()).finish()
    }
}

impl ComponentRegistry {
    /// Registers a component type. Does nothing if it is already registered.
    pub fn register<T: Component>(&mut self) {
        self.map
            .entry(TypeId::of::<T>())
            .or_insert_with(|| Registered {
                name: std::any::type_name::<T>(),
                storage: Box::new(SparseSet::<T>::new()),
            });
    }

    /// Whether the type is registered.
    pub fn is_registered<T: Component>(&self) -> bool {
        self.map.contains_key(&TypeId::of::<T>())
    }

    /// Names of the registered component types, sorted alphabetically.
    pub fn names(&self) -> Vec<&'static str> {
        let mut names: Vec<_> = self.map.values().map(|r| r.name).collect();
        names.sort_unstable();
        names
    }

    /// Registered component names and their current instance counts.
    pub fn counts(&self) -> Vec<(&'static str, usize)> {
        let mut counts: Vec<_> = self
            .map
            .values()
            .map(|r| (r.name, r.storage.len()))
            .collect();
        counts.sort_unstable_by_key(|entry| entry.0);
        counts
    }

    /// Names of component types attached to an entity.
    pub fn names_for(&self, entity: Entity) -> Vec<&'static str> {
        let mut names: Vec<_> = self
            .map
            .values()
            .filter(|entry| entry.storage.contains(entity))
            .map(|entry| entry.name)
            .collect();
        names.sort_unstable();
        names
    }

    /// The typed storage for `T`, if registered.
    pub fn storage<T: Component>(&self) -> Option<&SparseSet<T>> {
        self.map
            .get(&TypeId::of::<T>())?
            .storage
            .as_any()
            .downcast_ref()
    }

    /// The typed storage for `T` for editing, if registered.
    pub fn storage_mut<T: Component>(&mut self) -> Option<&mut SparseSet<T>> {
        self.map
            .get_mut(&TypeId::of::<T>())?
            .storage
            .as_any_mut()
            .downcast_mut()
    }

    /// Like [`storage_mut`](Self::storage_mut), registering `T` first if needed.
    pub fn storage_mut_or_register<T: Component>(&mut self) -> &mut SparseSet<T> {
        self.register::<T>();
        self.storage_mut::<T>()
            .expect("storage was registered with its own type")
    }

    /// Removes every component belonging to an entity.
    pub fn remove_entity(&mut self, entity: Entity) {
        for registered in self.map.values_mut() {
            registered.storage.remove_entity(entity);
        }
    }
}
