//! Inventories as components: reaching them through the world, moving items
//! between entities, and reporting changes as events.

use rust_game_engine::{Entity, World};

use super::container::{EquipmentInventory, Inventory, transaction_pair};
use super::slot::MoveOutcome;
use super::{InventoryError, InventoryKind, InventoryRef};
use crate::items::ItemRegistry;

/// Sent when slots of an inventory changed. Produced once per frame by the
/// inventory plugin, listing every slot touched since the last frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryChanged {
    /// Which inventory changed.
    pub inventory: InventoryRef,
    /// The changed slot indices, in order.
    pub slots: Vec<usize>,
}

fn inventory_mut(world: &mut World, which: InventoryRef) -> Option<&mut Inventory> {
    match which.kind {
        InventoryKind::Backpack => world.get_mut::<Inventory>(which.entity),
        // `&mut **equipment` goes through the `DerefMut` impl to the
        // `Inventory` inside.
        InventoryKind::Equipment => world
            .get_mut::<EquipmentInventory>(which.entity)
            .map(|equipment| &mut **equipment),
    }
}

/// Reads an inventory.
pub fn inventory(world: &World, which: InventoryRef) -> Option<&Inventory> {
    match which.kind {
        InventoryKind::Backpack => world.get::<Inventory>(which.entity),
        InventoryKind::Equipment => world
            .get::<EquipmentInventory>(which.entity)
            .map(|equipment| &**equipment),
    }
}

/// Runs `f` on one inventory.
pub fn with_inventory<R>(
    world: &mut World,
    which: InventoryRef,
    f: impl FnOnce(&mut Inventory) -> R,
) -> Result<R, InventoryError> {
    let found = inventory_mut(world, which).ok_or(InventoryError::MissingInventory(which))?;
    Ok(f(found))
}

/// Runs `f` with the item registry and the world. The registry is taken out
/// of the world while `f` runs.
pub fn with_registry<R>(
    world: &mut World,
    f: impl FnOnce(&mut World, &ItemRegistry) -> R,
) -> Result<R, InventoryError> {
    Ok(world.resource_scope::<ItemRegistry, _>(|world, registry| f(world, registry))?)
}

fn take_inventory(world: &mut World, which: InventoryRef) -> Result<Inventory, InventoryError> {
    let taken = match which.kind {
        InventoryKind::Backpack => world.remove::<Inventory>(which.entity)?,
        InventoryKind::Equipment => world
            .remove::<EquipmentInventory>(which.entity)?
            .map(EquipmentInventory::into_inner),
    };
    taken.ok_or(InventoryError::MissingInventory(which))
}

fn put_inventory(world: &mut World, which: InventoryRef, value: Inventory) {
    // The entity was alive when the inventory was taken, and nothing can
    // despawn it in between, so this cannot fail.
    let _ = match which.kind {
        InventoryKind::Backpack => world.insert(which.entity, value).map(|_| ()),
        InventoryKind::Equipment => world
            .insert(which.entity, EquipmentInventory::from_inner(value))
            .map(|_| ()),
    };
}

// Temporarily takes two different inventories out of the world so both can
// be borrowed mutably, then always puts them back.
fn with_pair<R>(
    world: &mut World,
    a: InventoryRef,
    b: InventoryRef,
    f: impl FnOnce(&mut Inventory, &mut Inventory) -> R,
) -> Result<R, InventoryError> {
    if a == b {
        return Err(InventoryError::SameInventory);
    }
    let mut first = take_inventory(world, a)?;
    let mut second = match take_inventory(world, b) {
        Ok(second) => second,
        Err(error) => {
            put_inventory(world, a, first);
            return Err(error);
        }
    };
    let result = f(&mut first, &mut second);
    put_inventory(world, a, first);
    put_inventory(world, b, second);
    Ok(result)
}

/// Moves up to `count` items (all of them for `None`) out of a slot and into
/// another inventory. Returns how many moved; leftovers that do not fit stay
/// in the source. Fails with [`InventoryError::NoSpace`] if nothing fits.
pub fn transfer(
    world: &mut World,
    from: InventoryRef,
    slot: usize,
    to: InventoryRef,
    count: Option<u32>,
) -> Result<u32, InventoryError> {
    let moved = with_registry(world, |world, registry| {
        with_pair(world, from, to, |source, target| {
            transaction_pair(source, target, |source, target| {
                let stack = source.take(slot, count)?;
                let item = stack.item().clone();
                let wanted = stack.quantity();
                let leftover = target.add(registry, stack)?;
                let left = leftover.as_ref().map_or(0, |stack| stack.quantity());
                if left == wanted {
                    return Err(InventoryError::NoSpace { item });
                }
                if let Some(leftover) = leftover {
                    // Return what did not fit to the slot it came from.
                    source.add_to_slot(registry, slot, leftover)?;
                }
                Ok(wanted - left)
            })
        })
    })???;
    Ok(moved)
}

/// Moves a slot's stack onto a slot of another (or the same) inventory:
/// into it if empty, merged if the same item, swapped otherwise.
pub fn move_between(
    world: &mut World,
    from: InventoryRef,
    from_slot: usize,
    to: InventoryRef,
    to_slot: usize,
) -> Result<MoveOutcome, InventoryError> {
    // Each layer returns a `Result`; `and_then(|inner| inner)` flattens two
    // nested results into one.
    with_registry(world, |world, registry| {
        if from == to {
            with_inventory(world, from, |inventory| {
                inventory.move_stack(registry, from_slot, to_slot)
            })
            .and_then(|inner| inner)
        } else {
            with_pair(world, from, to, |source, target| {
                source.move_to(registry, from_slot, target, to_slot)
            })
            .and_then(|inner| inner)
        }
    })
    .and_then(|inner| inner)
}

/// Creates a storage entity: a [`Container`](super::Container) holding an
/// [`Inventory`] with `capacity` slots.
pub fn spawn_container(
    world: &mut World,
    name: &str,
    capacity: usize,
) -> Result<Entity, InventoryError> {
    let entity = world.spawn()?;
    world.insert(
        entity,
        super::Container {
            name: name.to_owned(),
        },
    )?;
    world.insert(entity, Inventory::new(capacity))?;
    Ok(entity)
}

/// Turns the slots each inventory touched into [`InventoryChanged`] events.
pub(super) fn inventory_changes_system(world: &mut World) -> Result<(), InventoryError> {
    let mut changed = Vec::new();
    world.query_mut::<&mut Inventory>(|entity, inventory| {
        if inventory.has_changes() {
            changed.push((InventoryRef::backpack(entity), inventory.drain_changes()));
        }
    })?;
    world.query_mut::<&mut EquipmentInventory>(|entity, inventory| {
        if inventory.has_changes() {
            changed.push((InventoryRef::equipment(entity), inventory.drain_changes()));
        }
    })?;
    for (inventory, slots) in changed {
        world.send_event(InventoryChanged { inventory, slots })?;
    }
    Ok(())
}
