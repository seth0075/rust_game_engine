//! Ready-made systems and run conditions for the engine's own subsystems.
//!
//! These connect the earlier chapters to events: they run an existing
//! simulation step and publish its results as events other systems can read.

use crate::{AnimationEvent, AssetManager, CollisionWorld, Entity, SystemResult, Time, World};

/// An animation event together with the entity whose animator produced it.
#[derive(Debug, Clone, PartialEq)]
pub struct EntityAnimationEvent {
    /// The animated entity.
    pub entity: Entity,
    /// What happened: a named frame event, a loop, or completion.
    pub event: AnimationEvent,
}

/// A run condition that is true while the world holds a resource of type `T`.
pub fn resource_exists<T: 'static>() -> impl FnMut(&World) -> bool {
    |world| world.has_resource::<T>()
}

/// Chooses idle, walk, or run animations from each character's movement state.
pub fn movement_animation_system(world: &mut World) -> SystemResult {
    world.play_movement_animations()?;
    Ok(())
}

/// Advances every animator by the [`Time`] resource's frame delta and sends an
/// [`EntityAnimationEvent`] for each event they produce.
///
/// Needs a `Time` resource and a registered `EntityAnimationEvent` queue.
pub fn animation_system(world: &mut World) -> SystemResult {
    let delta = world.resource::<Time>()?.delta();
    for (entity, event) in world.update_animations(delta)? {
        world.send_event(EntityAnimationEvent { entity, event })?;
    }
    Ok(())
}

/// Updates the [`CollisionWorld`] resource from the world's colliders and sends
/// a [`CollisionEvent`](crate::CollisionEvent) for every pair that started or stopped overlapping.
///
/// Needs a `CollisionWorld` resource and a registered `CollisionEvent` queue.
pub fn collision_system(world: &mut World) -> SystemResult {
    // The resource guard is a shared borrow of `world`, so reading the
    // colliders at the same time is allowed.
    let events = world.resource_mut::<CollisionWorld>()?.update(world)?;
    for event in events {
        world.send_event(event)?;
    }
    Ok(())
}

/// Finishes background asset loads, checks for changed files (when hot reload
/// is on), and sends an [`AssetEvent`](crate::AssetEvent) for each change.
///
/// Needs an `AssetManager` resource and a registered `AssetEvent` queue.
pub fn asset_system(world: &mut World) -> SystemResult {
    let events = {
        let mut assets = world.resource_mut::<AssetManager>()?;
        assets.update();
        assets.take_events()
    };
    for event in events {
        world.send_event(event)?;
    }
    Ok(())
}
