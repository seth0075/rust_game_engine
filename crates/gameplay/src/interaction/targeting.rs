//! Choosing what an actor can interact with, and whether it may right now.

use std::time::Duration;

use rust_game_engine::{
    Character, CollisionWorld, Component, Direction, Entity, GridCoord, Vec2, World,
};

use super::InteractionError;
use super::component::{
    Interactable, InteractionConfig, InteractionCursor, Interactor, Requirement, SightBlockers,
    TargetMode,
};
use super::execution::{ActiveInteraction, Cooldown};
use crate::inventory::{Hotbar, Inventory};
use crate::items::ItemRegistry;

/// Why an interaction cannot happen right now.
#[derive(Debug, Clone, PartialEq)]
pub enum Denied {
    /// There is nothing targeted.
    NoTarget,
    /// The target is not a valid interactable.
    Invalid,
    /// The actor is already in the middle of an interaction.
    Busy,
    /// The interactable was used recently; this much time remains.
    Cooldown(Duration),
    /// The actor is too far from the target.
    OutOfRange {
        /// Distance to the target's box.
        distance: f32,
        /// Farthest allowed distance.
        range: f32,
    },
    /// A wall or blocker is between the actor and the target.
    NoLineOfSight,
    /// The actor lacks what the option needs; holds the message to show.
    Requirement(String),
}

impl Denied {
    /// Short text for the player.
    pub fn message(&self) -> String {
        match self {
            Self::NoTarget => "Nothing to interact with".to_owned(),
            Self::Invalid => "Can't interact".to_owned(),
            Self::Busy => "Busy".to_owned(),
            Self::Cooldown(left) => format!("Not ready ({:.1}s)", left.as_secs_f32()),
            Self::OutOfRange { .. } => "Too far away".to_owned(),
            Self::NoLineOfSight => "Something is in the way".to_owned(),
            Self::Requirement(text) => text.clone(),
        }
    }
}

/// Whether the targeted interactable can be used.
#[derive(Debug, Clone, PartialEq)]
pub enum Availability {
    /// Yes, using the option at this index.
    Ready(usize),
    /// No, for this reason.
    Denied(Denied),
}

/// The actor's current target, refreshed every frame for each [`Interactor`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InteractionTarget {
    /// The targeted entity and whether it can be used.
    pub current: Option<(Entity, Availability)>,
}

impl Component for InteractionTarget {}

impl InteractionTarget {
    /// The targeted entity, if any.
    pub fn entity(&self) -> Option<Entity> {
        self.current.as_ref().map(|(entity, _)| *entity)
    }
}

// An axis-aligned box in world space.
#[derive(Clone, Copy)]
struct Rect {
    min: Vec2,
    max: Vec2,
}

impl Rect {
    fn closest_point(&self, point: Vec2) -> Vec2 {
        point.clamp(self.min, self.max)
    }

    // Boxes that only touch along an edge do not overlap.
    fn overlaps(&self, other: &Rect) -> bool {
        self.min.x < other.max.x
            && other.min.x < self.max.x
            && self.min.y < other.max.y
            && other.min.y < self.max.y
    }

    fn contains(&self, point: Vec2) -> bool {
        point.cmpge(self.min).all() && point.cmple(self.max).all()
    }

    fn center(&self) -> Vec2 {
        (self.min + self.max) * 0.5
    }
}

fn config(world: &World) -> InteractionConfig {
    world
        .resource::<InteractionConfig>()
        .map(|config| InteractionConfig::clone(&config))
        .unwrap_or_default()
}

pub(super) fn position(world: &World, entity: Entity) -> Result<Vec2, InteractionError> {
    let matrix = world.world_transform(entity)?;
    // The last column of a transform matrix holds the translation.
    Ok(Vec2::new(matrix.w_axis.x, matrix.w_axis.y))
}

fn target_box(
    world: &World,
    entity: Entity,
    interactable: &Interactable,
) -> Result<Rect, InteractionError> {
    let center = position(world, entity)? + interactable.offset;
    let half = interactable.size * 0.5;
    Ok(Rect {
        min: center - half,
        max: center + half,
    })
}

// The tile offset one step in a direction. World Y points up.
fn step(direction: Direction) -> (i32, i32) {
    match direction {
        Direction::Up => (0, 1),
        Direction::UpRight => (1, 1),
        Direction::Right => (1, 0),
        Direction::DownRight => (1, -1),
        Direction::Down => (0, -1),
        Direction::DownLeft => (-1, -1),
        Direction::Left => (-1, 0),
        Direction::UpLeft => (-1, 1),
    }
}

/// The direction an actor faces: its `Character`'s facing, or the
/// [`Interactor`]'s own fallback.
pub fn facing_direction(world: &World, actor: Entity) -> Direction {
    world
        .get::<Character>(actor)
        .map(|character| character.facing())
        .or_else(|| world.get::<Interactor>(actor).map(|i| i.facing))
        .unwrap_or_default()
}

/// The tile directly in front of an actor, using the configured tile size.
pub fn facing_tile(world: &World, actor: Entity) -> Result<GridCoord, InteractionError> {
    let tile_size = config(world).tile_size;
    let at = position(world, actor)?;
    let (dx, dy) = step(facing_direction(world, actor));
    Ok(GridCoord::new(
        (at.x / tile_size.x).floor() as i32 + dx,
        (at.y / tile_size.y).floor() as i32 + dy,
    ))
}

/// The best candidate for an actor to interact with, ignoring range, line of
/// sight and requirements (those decide availability, not targeting).
///
/// In [`TargetMode::Facing`] candidates overlap the tile in front of the
/// actor; in [`TargetMode::Cursor`] they contain the cursor. Higher priority
/// wins, then the nearer one, then the lower entity id.
pub fn find_target(world: &World, actor: Entity) -> Result<Option<Entity>, InteractionError> {
    let Some(interactor) = world.get::<Interactor>(actor).copied() else {
        return Ok(None);
    };
    let origin = position(world, actor)?;
    let tile_size = config(world).tile_size;
    let aim = match interactor.mode {
        TargetMode::Facing => {
            let tile = facing_tile(world, actor)?;
            let min = Vec2::new(tile.x as f32 * tile_size.x, tile.y as f32 * tile_size.y);
            Aim::Tile(Rect {
                min,
                max: min + tile_size,
            })
        }
        TargetMode::Cursor => match world
            .resource::<InteractionCursor>()
            .ok()
            .and_then(|cursor| cursor.0)
        {
            Some(point) => Aim::Point(point),
            None => return Ok(None),
        },
    };

    let mut interactables = Vec::new();
    world.query::<&Interactable>(|entity, _| interactables.push(entity))?;
    let mut best: Option<(i32, f32, Entity)> = None;
    for entity in interactables {
        if entity == actor {
            continue;
        }
        let Some(interactable) = world.get::<Interactable>(entity) else {
            continue;
        };
        let rect = target_box(world, entity, interactable)?;
        let hit = match &aim {
            Aim::Tile(tile) => rect.overlaps(tile),
            Aim::Point(point) => rect.contains(*point),
        };
        if !hit {
            continue;
        }
        let distance = rect.closest_point(origin).distance(origin);
        // Compare as (priority high, distance low, entity low).
        let better = best.is_none_or(|(priority, nearest, id)| {
            (-interactable.priority, distance, entity) < (-priority, nearest, id)
        });
        if better {
            best = Some((interactable.priority, distance, entity));
        }
    }
    Ok(best.map(|(_, _, entity)| entity))
}

enum Aim {
    Tile(Rect),
    Point(Vec2),
}

fn requirement_met(world: &World, actor: Entity, requirement: &Requirement) -> bool {
    if *requirement == Requirement::None {
        return true;
    }
    let (Some(hotbar), Some(inventory)) =
        (world.get::<Hotbar>(actor), world.get::<Inventory>(actor))
    else {
        return false;
    };
    let Some(stack) = hotbar.active_stack(inventory) else {
        return false;
    };
    let id = stack.item().as_str();
    if let Requirement::HeldItem(wanted) = requirement {
        return id == wanted;
    }
    let Ok(registry) = world.resource::<ItemRegistry>() else {
        return false;
    };
    let Some(definition) = registry.get(id) else {
        return false;
    };
    match requirement {
        Requirement::HeldTag(tag) => definition.has_tag(tag),
        Requirement::HeldCategory(category) => definition.category == *category,
        Requirement::None | Requirement::HeldItem(_) => true,
    }
}

fn line_of_sight_clear(world: &World, actor: Entity, target: Entity, from: Vec2, to: Vec2) -> bool {
    if let Ok(blockers) = world.resource::<SightBlockers>()
        && blockers.blocked(from, to)
    {
        return false;
    }
    let mask = config(world).blocking_layers;
    if mask == 0 || from == to {
        return true;
    }
    let Ok(collisions) = world.resource::<CollisionWorld>() else {
        return true;
    };
    match collisions.raycast(from, to - from, from.distance(to), mask) {
        // The actor and the target do not block themselves.
        Ok(Some(hit)) => hit.object == actor || hit.object == target,
        Ok(None) => true,
        // A malformed ray cannot be proven blocked.
        Err(_) => true,
    }
}

/// Checks whether `actor` may interact with `target` right now and, if so,
/// returns the index of the option that would be used.
pub fn check_interaction(world: &World, actor: Entity, target: Entity) -> Result<usize, Denied> {
    let Some(interactable) = world.get::<Interactable>(target) else {
        return Err(Denied::Invalid);
    };
    if world.get::<ActiveInteraction>(actor).is_some() {
        return Err(Denied::Busy);
    }
    if let Some(cooldown) = world.get::<Cooldown>(target)
        && !cooldown.0.is_zero()
    {
        return Err(Denied::Cooldown(cooldown.0));
    }
    let (Ok(origin), Ok(rect)) = (
        position(world, actor),
        target_box(world, target, interactable),
    ) else {
        return Err(Denied::Invalid);
    };
    let distance = rect.closest_point(origin).distance(origin);
    if distance > interactable.range {
        return Err(Denied::OutOfRange {
            distance,
            range: interactable.range,
        });
    }
    if interactable.line_of_sight
        && !line_of_sight_clear(world, actor, target, origin, rect.center())
    {
        return Err(Denied::NoLineOfSight);
    }
    // The first option whose requirement is met wins.
    if let Some(index) = interactable
        .options
        .iter()
        .position(|option| requirement_met(world, actor, &option.requires))
    {
        return Ok(index);
    }
    match interactable.options.first() {
        Some(option) => Err(Denied::Requirement(option.requires.describe())),
        None => Err(Denied::Invalid),
    }
}

/// Refreshes every [`Interactor`]'s [`InteractionTarget`].
pub(super) fn update_targets(world: &mut World) -> Result<(), InteractionError> {
    let mut actors = Vec::new();
    world.query::<&Interactor>(|entity, _| actors.push(entity))?;
    for actor in actors {
        // `map` turns `Some(target)` into `Some((target, availability))`.
        let current = find_target(world, actor)?.map(|target| {
            let availability = match check_interaction(world, actor, target) {
                Ok(option) => Availability::Ready(option),
                Err(reason) => Availability::Denied(reason),
            };
            (target, availability)
        });
        // Only write when something changed.
        let unchanged = world
            .get::<InteractionTarget>(actor)
            .is_some_and(|existing| existing.current == current);
        if !unchanged {
            world.insert(actor, InteractionTarget { current })?;
        }
    }
    Ok(())
}
