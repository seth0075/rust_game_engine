//! Typed global values stored in a [`World`](super::World).
//!
//! A resource is data that exists once per world rather than once per entity:
//! the clock, the input state, an asset cache. Each resource lives in a
//! `RefCell`, so several different resources can be borrowed at the same time
//! through a shared `&World`, while Rust still forbids conflicting borrows of
//! the *same* resource. Conflicts are reported as errors instead of panics.

use std::any::{Any, TypeId, type_name};
use std::cell::{Ref, RefCell, RefMut};
use std::collections::HashMap;
use std::fmt;

/// Errors from resource access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ResourceError {
    /// No resource of this type was inserted.
    #[error("resource {0} has not been inserted into the world")]
    Missing(&'static str),
    /// The resource is already borrowed in a way that conflicts with this access.
    #[error("resource {0} is already borrowed in a conflicting way")]
    Borrowed(&'static str),
}

struct ResourceCell {
    name: &'static str,
    // `dyn Any` is a type-erased value; downcasting recovers the real type.
    value: RefCell<Box<dyn Any>>,
}

/// A map from type to the single value of that type.
#[derive(Default)]
pub struct Resources {
    map: HashMap<TypeId, ResourceCell>,
}

impl fmt::Debug for Resources {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The values are type-erased, so only the type names can be shown.
        f.debug_list()
            .entries(self.map.values().map(|cell| cell.name))
            .finish()
    }
}

impl Resources {
    /// Stores a value, returning the previous value of that type if any.
    pub fn insert<T: 'static>(&mut self, value: T) -> Option<T> {
        if let Some(cell) = self.map.get_mut(&TypeId::of::<T>()) {
            // get_mut needs `&mut self`, so no runtime borrow check is needed.
            return Some(std::mem::replace(Self::value_mut(cell), value));
        }
        self.map.insert(
            TypeId::of::<T>(),
            ResourceCell {
                name: type_name::<T>(),
                value: RefCell::new(Box::new(value)),
            },
        );
        None
    }

    /// Removes and returns a resource.
    pub fn remove<T: 'static>(&mut self) -> Option<T> {
        let cell = self.map.remove(&TypeId::of::<T>())?;
        cell.value.into_inner().downcast::<T>().ok().map(|b| *b)
    }

    /// Whether a resource of this type exists.
    pub fn contains<T: 'static>(&self) -> bool {
        self.map.contains_key(&TypeId::of::<T>())
    }

    /// Number of stored resources.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Names of the stored resource types, sorted alphabetically.
    pub fn names(&self) -> Vec<&'static str> {
        let mut names: Vec<_> = self.map.values().map(|cell| cell.name).collect();
        names.sort_unstable();
        names
    }

    /// Whether no resources are stored.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Borrows a resource for reading. Fails if it is missing or being written.
    pub fn get<T: 'static>(&self) -> Result<Ref<'_, T>, ResourceError> {
        let cell = self.cell::<T>()?;
        let guard = cell
            .value
            .try_borrow()
            .map_err(|_| ResourceError::Borrowed(cell.name))?;
        // Ref::map narrows a guard on the box to a guard on the inner value.
        Ok(Ref::map(guard, |boxed| {
            boxed
                .downcast_ref::<T>()
                .expect("a resource's value matches the type it is stored under")
        }))
    }

    /// Borrows a resource for writing. Fails if it is missing or already borrowed.
    pub fn get_mut<T: 'static>(&self) -> Result<RefMut<'_, T>, ResourceError> {
        let cell = self.cell::<T>()?;
        let guard = cell
            .value
            .try_borrow_mut()
            .map_err(|_| ResourceError::Borrowed(cell.name))?;
        Ok(RefMut::map(guard, |boxed| {
            boxed
                .downcast_mut::<T>()
                .expect("a resource's value matches the type it is stored under")
        }))
    }

    /// Swaps a stored value with `other`. The resource must exist.
    pub(crate) fn exchange<T: 'static>(&mut self, other: &mut T) {
        if let Some(cell) = self.map.get_mut(&TypeId::of::<T>()) {
            std::mem::swap(Self::value_mut(cell), other);
        }
    }

    fn cell<T: 'static>(&self) -> Result<&ResourceCell, ResourceError> {
        self.map
            .get(&TypeId::of::<T>())
            .ok_or(ResourceError::Missing(type_name::<T>()))
    }

    fn value_mut<T: 'static>(cell: &mut ResourceCell) -> &mut T {
        cell.value
            .get_mut()
            .downcast_mut::<T>()
            .expect("a resource's value matches the type it is stored under")
    }
}
