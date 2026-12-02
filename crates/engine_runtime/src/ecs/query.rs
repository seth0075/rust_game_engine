use std::any::TypeId;
use std::collections::HashMap;
use std::marker::PhantomData;

use super::storage::{ComponentRegistry, ErasedStorage, SparseSet};
use super::{Component, Entity};

/// One component type a query touches, and whether it needs write access.
pub struct Access {
    pub(super) type_id: TypeId,
    pub(super) name: &'static str,
    pub(super) mutable: bool,
    // Creates the storage if the type was never registered.
    pub(super) register: fn(&mut ComponentRegistry),
}

impl Access {
    fn of<T: Component>(mutable: bool) -> Self {
        Self {
            type_id: TypeId::of::<T>(),
            name: std::any::type_name::<T>(),
            mutable,
            // A closure that captures nothing can be used as a plain function pointer.
            register: |registry| registry.register::<T>(),
        }
    }
}

/// Where a query looks for entities to test.
pub enum Driver {
    /// No component narrows the search, so every living entity is tested.
    Any,
    /// A required component's storage is missing, so nothing can match.
    Empty,
    /// Only these entities can match.
    Entities(Vec<Entity>),
}

impl Driver {
    // Prefers the smallest candidate list, since every candidate is fully tested.
    fn combine(self, other: Driver) -> Driver {
        match (self, other) {
            (Driver::Empty, _) | (_, Driver::Empty) => Driver::Empty,
            (Driver::Any, other) | (other, Driver::Any) => other,
            (Driver::Entities(a), Driver::Entities(b)) => {
                Driver::Entities(if a.len() <= b.len() { a } else { b })
            }
        }
    }
}

// How the world lends one storage to a query.
pub(super) enum Slot<'w> {
    Shared(&'w dyn ErasedStorage),
    Exclusive(&'w mut dyn ErasedStorage),
}

/// Hands the borrowed storages a query needs to its parts.
pub struct Binder<'w> {
    slots: HashMap<TypeId, Slot<'w>>,
}

impl<'w> Binder<'w> {
    fn shared<T: Component>(&mut self) -> Option<&'w SparseSet<T>> {
        // Shared references are Copy, so the same storage can be bound twice.
        // A type that is also written is rejected before the query runs.
        match self.slots.get(&TypeId::of::<T>())? {
            Slot::Shared(storage) => storage.as_any().downcast_ref(),
            Slot::Exclusive(_) => None,
        }
    }

    fn exclusive<T: Component>(&mut self) -> Option<&'w mut SparseSet<T>> {
        match self.slots.remove(&TypeId::of::<T>())? {
            Slot::Exclusive(storage) => storage.as_any_mut().downcast_mut(),
            Slot::Shared(_) => None,
        }
    }
}

/// Describes which components a query reads, writes, requires, or excludes.
///
/// Implemented for `&T` (required, read), `&mut T` (required, write),
/// `Option<&T>` and `Option<&mut T>` (optional), [`With`], [`Without`], and
/// tuples of these. Running a query happens in three steps: `bind` borrows the
/// storages once, `driver` picks which entities to test, and `fetch` is called
/// for each one.
///
/// `State` and `Item` are generic associated types: each carries a lifetime
/// so the borrowed storages and the references handed out can have different
/// lifetimes.
pub trait Query {
    /// The borrowed storages used while the query runs.
    type State<'w>;
    /// What the query yields for each matching entity.
    type Item<'s>;

    /// Lists the component types touched, used to reject conflicting queries.
    fn accesses(out: &mut Vec<Access>);
    /// Borrows the storages this query needs.
    fn bind<'w>(binder: &mut Binder<'w>) -> Self::State<'w>;
    /// Suggests which entities to test.
    fn driver(state: &Self::State<'_>) -> Driver;
    /// Gets the item for one entity, or `None` if it does not match.
    fn fetch<'s>(state: &'s mut Self::State<'_>, entity: Entity) -> Option<Self::Item<'s>>;
}

/// A query that never writes, so it can run on a shared `&World`.
pub trait ReadOnlyQuery: Query {}

impl<T: Component> Query for &T {
    type State<'w> = Option<&'w SparseSet<T>>;
    type Item<'s> = &'s T;

    fn accesses(out: &mut Vec<Access>) {
        out.push(Access::of::<T>(false));
    }

    fn bind<'w>(binder: &mut Binder<'w>) -> Self::State<'w> {
        binder.shared::<T>()
    }

    fn driver(state: &Self::State<'_>) -> Driver {
        match state {
            Some(storage) => Driver::Entities(storage.entities().to_vec()),
            None => Driver::Empty,
        }
    }

    fn fetch<'s>(state: &'s mut Self::State<'_>, entity: Entity) -> Option<&'s T> {
        (*state)?.get(entity)
    }
}
impl<T: Component> ReadOnlyQuery for &T {}

impl<T: Component> Query for &mut T {
    type State<'w> = Option<&'w mut SparseSet<T>>;
    type Item<'s> = &'s mut T;

    fn accesses(out: &mut Vec<Access>) {
        out.push(Access::of::<T>(true));
    }

    fn bind<'w>(binder: &mut Binder<'w>) -> Self::State<'w> {
        binder.exclusive::<T>()
    }

    fn driver(state: &Self::State<'_>) -> Driver {
        match state {
            Some(storage) => Driver::Entities(storage.entities().to_vec()),
            None => Driver::Empty,
        }
    }

    fn fetch<'s>(state: &'s mut Self::State<'_>, entity: Entity) -> Option<&'s mut T> {
        state.as_mut()?.get_mut(entity)
    }
}

impl<T: Component> Query for Option<&T> {
    type State<'w> = Option<&'w SparseSet<T>>;
    type Item<'s> = Option<&'s T>;

    fn accesses(out: &mut Vec<Access>) {
        out.push(Access::of::<T>(false));
    }

    fn bind<'w>(binder: &mut Binder<'w>) -> Self::State<'w> {
        binder.shared::<T>()
    }

    fn driver(_: &Self::State<'_>) -> Driver {
        Driver::Any
    }

    fn fetch<'s>(state: &'s mut Self::State<'_>, entity: Entity) -> Option<Option<&'s T>> {
        Some((*state).and_then(|storage| storage.get(entity)))
    }
}
impl<T: Component> ReadOnlyQuery for Option<&T> {}

impl<T: Component> Query for Option<&mut T> {
    type State<'w> = Option<&'w mut SparseSet<T>>;
    type Item<'s> = Option<&'s mut T>;

    fn accesses(out: &mut Vec<Access>) {
        out.push(Access::of::<T>(true));
    }

    fn bind<'w>(binder: &mut Binder<'w>) -> Self::State<'w> {
        binder.exclusive::<T>()
    }

    fn driver(_: &Self::State<'_>) -> Driver {
        Driver::Any
    }

    fn fetch<'s>(state: &'s mut Self::State<'_>, entity: Entity) -> Option<Option<&'s mut T>> {
        Some(state.as_mut().and_then(|storage| storage.get_mut(entity)))
    }
}

/// Filter: the entity must have a `T`, but the query does not read it.
pub struct With<T>(PhantomData<fn() -> T>);

/// Filter: the entity must not have a `T`.
pub struct Without<T>(PhantomData<fn() -> T>);

impl<T: Component> Query for With<T> {
    type State<'w> = Option<&'w SparseSet<T>>;
    type Item<'s> = ();

    fn accesses(out: &mut Vec<Access>) {
        out.push(Access::of::<T>(false));
    }

    fn bind<'w>(binder: &mut Binder<'w>) -> Self::State<'w> {
        binder.shared::<T>()
    }

    fn driver(state: &Self::State<'_>) -> Driver {
        match state {
            Some(storage) => Driver::Entities(storage.entities().to_vec()),
            None => Driver::Empty,
        }
    }

    fn fetch(state: &mut Self::State<'_>, entity: Entity) -> Option<()> {
        (*state)?.contains(entity).then_some(())
    }
}
impl<T: Component> ReadOnlyQuery for With<T> {}

impl<T: Component> Query for Without<T> {
    type State<'w> = Option<&'w SparseSet<T>>;
    type Item<'s> = ();

    fn accesses(out: &mut Vec<Access>) {
        out.push(Access::of::<T>(false));
    }

    fn bind<'w>(binder: &mut Binder<'w>) -> Self::State<'w> {
        binder.shared::<T>()
    }

    fn driver(_: &Self::State<'_>) -> Driver {
        Driver::Any
    }

    fn fetch(state: &mut Self::State<'_>, entity: Entity) -> Option<()> {
        match *state {
            Some(storage) if storage.contains(entity) => None,
            _ => Some(()),
        }
    }
}
impl<T: Component> ReadOnlyQuery for Without<T> {}

// Implements Query for tuples so several parts can be combined, such as
// `(&Transform2d, &mut Sprite, Option<&Collider>)`.
macro_rules! tuple_query {
    ($($name:ident),+) => {
        impl<$($name: Query),+> Query for ($($name,)+) {
            type State<'w> = ($($name::State<'w>,)+);
            type Item<'s> = ($($name::Item<'s>,)+);

            fn accesses(out: &mut Vec<Access>) {
                $($name::accesses(out);)+
            }

            fn bind<'w>(binder: &mut Binder<'w>) -> Self::State<'w> {
                ($($name::bind(binder),)+)
            }

            #[allow(non_snake_case)]
            fn driver(state: &Self::State<'_>) -> Driver {
                let ($($name,)+) = state;
                let mut driver = Driver::Any;
                $(driver = driver.combine($name::driver($name));)+
                driver
            }

            #[allow(non_snake_case)]
            fn fetch<'s>(state: &'s mut Self::State<'_>, entity: Entity) -> Option<Self::Item<'s>> {
                let ($($name,)+) = state;
                Some(($($name::fetch($name, entity)?,)+))
            }
        }

        impl<$($name: ReadOnlyQuery),+> ReadOnlyQuery for ($($name,)+) {}
    };
}

tuple_query!(A);
tuple_query!(A, B);
tuple_query!(A, B, C);
tuple_query!(A, B, C, D);
tuple_query!(A, B, C, D, E);
tuple_query!(A, B, C, D, E, F);

// Runs a query over prepared storages. `only` restricts it to one entity.
pub(super) fn drive<Q: Query>(
    slots: HashMap<TypeId, Slot<'_>>,
    only: Option<Entity>,
    all: impl FnOnce() -> Vec<Entity>,
    mut f: impl FnMut(Entity, Q::Item<'_>),
) {
    let mut binder = Binder { slots };
    let mut state = Q::bind(&mut binder);
    let candidates = match (only, Q::driver(&state)) {
        (_, Driver::Empty) => return,
        (Some(entity), _) => vec![entity],
        (None, Driver::Any) => all(),
        (None, Driver::Entities(entities)) => entities,
    };
    for entity in candidates {
        if let Some(item) = Q::fetch(&mut state, entity) {
            f(entity, item);
        }
    }
}

// Lists the accesses of a query, rejecting a component that is written and
// also used elsewhere in the same query.
pub(super) fn checked_accesses<Q: Query>() -> Result<Vec<Access>, super::EcsError> {
    let mut accesses = Vec::new();
    Q::accesses(&mut accesses);
    for (i, a) in accesses.iter().enumerate() {
        for b in &accesses[i + 1..] {
            if a.type_id == b.type_id && (a.mutable || b.mutable) {
                return Err(super::EcsError::QueryConflict(a.name));
            }
        }
    }
    Ok(accesses)
}
