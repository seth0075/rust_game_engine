//! Items lying in the world, and characters that pick them up.

use rust_game_engine::{Component, Entity, Transform2d, Vec2, World};

use super::WorldObjectError;
use super::objects::{position_of, sprite_for};
use crate::inventory::{InventoryRef, with_inventory, with_registry};
use crate::items::{ItemRegistry, ItemStack};

/// A dropped item. Spawn one with [`spawn_pickup`].
#[derive(Debug, Clone, PartialEq)]
pub struct Pickup {
    /// What is lying there. Shrinks if only part of it fit in a backpack.
    pub stack: ItemStack,
    // So a full backpack only reports the problem once.
    blocked_reported: bool,
}

impl Component for Pickup {}

/// Lets an entity with an `Inventory` pick up items that come within `radius`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Collector {
    /// Pickup distance in world units.
    pub radius: f32,
}

impl Collector {
    /// A collector reaching `radius` world units.
    pub fn new(radius: f32) -> Self {
        Self { radius }
    }
}

impl Component for Collector {}

/// Sent when items moved from the ground into a backpack.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemPickedUp {
    /// Who picked it up.
    pub collector: Entity,
    /// The item's identifier.
    pub item: String,
    /// How many were picked up.
    pub quantity: u32,
}

/// Sent once when a pickup cannot (fully) fit, so the game can say
/// "inventory full".
#[derive(Debug, Clone, PartialEq)]
pub struct PickupBlocked {
    /// Who tried.
    pub collector: Entity,
    /// The pickup that stayed on the ground.
    pub pickup: Entity,
    /// The item's identifier.
    pub item: String,
}

/// Drops a stack on the ground at `position`.
pub fn spawn_pickup(
    world: &mut World,
    stack: ItemStack,
    position: Vec2,
) -> Result<Entity, WorldObjectError> {
    let picture = world
        .resource::<ItemRegistry>()
        .ok()
        .and_then(|registry| registry.get(stack.item().as_str())?.sprite.clone());
    let entity = world.spawn_object(Transform2d {
        position,
        ..Transform2d::default()
    })?;
    if let Some(sprite) = picture.and_then(|picture| sprite_for(world, &picture, Vec2::splat(8.0)))
    {
        world.set_sprite(entity, sprite)?;
        world.set_layer(entity, 2)?;
    }
    world.insert(
        entity,
        Pickup {
            stack,
            blocked_reported: false,
        },
    )?;
    Ok(entity)
}

/// Moves pickups within reach of a collector into its backpack.
pub(super) fn pickup_system(world: &mut World) -> Result<(), WorldObjectError> {
    let mut collectors = Vec::new();
    world.query::<&Collector>(|entity, collector| collectors.push((entity, collector.radius)))?;
    if collectors.is_empty() {
        return Ok(());
    }
    collectors.sort_by_key(|(entity, _)| *entity);
    let mut pickups = Vec::new();
    world.query::<&Pickup>(|entity, _| pickups.push(entity))?;
    pickups.sort();

    for pickup in pickups {
        let at = position_of(world, pickup)?;
        let mut nearby = None;
        for (collector, radius) in &collectors {
            if position_of(world, *collector)?.distance(at) <= *radius {
                nearby = Some(*collector);
                break;
            }
        }
        let Some(collector) = nearby else {
            continue;
        };
        collect(world, collector, pickup)?;
    }
    Ok(())
}

// How many were picked up, and what stayed behind; `None` if nothing could happen.
type Collected = Option<(u32, Option<ItemStack>)>;

fn collect(world: &mut World, collector: Entity, pickup: Entity) -> Result<(), WorldObjectError> {
    // Try to add the whole stack; `leftover` is what did not fit.
    let attempt = with_registry(
        world,
        |world, registry| -> Result<Collected, WorldObjectError> {
            let Some(stack) = world.get::<Pickup>(pickup).map(|p| p.stack.clone()) else {
                return Ok(None);
            };
            let before = stack.quantity();
            let result = with_inventory(world, InventoryRef::backpack(collector), |inventory| {
                inventory.add(registry, stack)
            });
            match result {
                Ok(added) => {
                    let leftover = added?;
                    let kept = leftover.as_ref().map_or(0, ItemStack::quantity);
                    Ok(Some((before - kept, leftover)))
                }
                // A collector without an inventory simply cannot collect.
                Err(_) => Ok(None),
            }
        },
    )??;
    let Some((picked, leftover)) = attempt else {
        return Ok(());
    };
    let item = world
        .get::<Pickup>(pickup)
        .map(|p| p.stack.item().to_string())
        .unwrap_or_default();
    if picked > 0 {
        world.send_event(ItemPickedUp {
            collector,
            item: item.clone(),
            quantity: picked,
        })?;
    }
    match leftover {
        None => world.despawn(pickup)?,
        Some(rest) => {
            let report = world.get_mut::<Pickup>(pickup).is_some_and(|p| {
                p.stack = rest;
                // Picking up part of it re-arms the notification.
                if picked > 0 {
                    p.blocked_reported = false;
                }
                !std::mem::replace(&mut p.blocked_reported, true)
            });
            if report {
                world.send_event(PickupBlocked {
                    collector,
                    pickup,
                    item,
                })?;
            }
        }
    }
    Ok(())
}
