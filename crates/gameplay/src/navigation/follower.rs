use std::time::Duration;

use rust_game_engine::{
    Character, Component, Entity, GridCoord, MovementInput, Tilemap, Vec2, World,
};

use super::{NavAlgorithm, NavError, NavGrid, NavPath};

/// Whether a follower has arrived, is moving, or cannot currently find a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathStatus {
    /// There is a current waypoint.
    Moving,
    /// The destination has been reached.
    Arrived,
    /// The destination is currently unreachable.
    Blocked,
}

/// A component that turns a route into character movement input.
///
/// The host must call `update` each fixed step and feed the result into the
/// engine's character controller. Dynamic obstacles are occupied grid cells;
/// they are not a substitute for collision physics.
#[derive(Debug, Clone)]
pub struct PathFollower {
    goal: GridCoord,
    algorithm: NavAlgorithm,
    diagonal: bool,
    path: Option<NavPath>,
    next: usize,
    status: PathStatus,
}

impl Component for PathFollower {}

impl PathFollower {
    /// Creates a follower which plans on its first update.
    pub fn new(goal: GridCoord, algorithm: NavAlgorithm, diagonal: bool) -> Self {
        Self {
            goal,
            algorithm,
            diagonal,
            path: None,
            next: 0,
            status: PathStatus::Blocked,
        }
    }

    /// Destination tile.
    pub fn goal(&self) -> GridCoord {
        self.goal
    }

    /// Change destination and discard the old route.
    pub fn set_goal(&mut self, goal: GridCoord) {
        self.goal = goal;
        self.path = None;
        self.next = 0;
        self.status = PathStatus::Blocked;
    }

    /// Current movement state.
    pub fn status(&self) -> PathStatus {
        self.status
    }

    /// Current route, if one is available.
    pub fn path(&self) -> Option<&NavPath> {
        self.path.as_ref()
    }

    /// Plans again when a remaining tile or diagonal corner is obstructed.
    /// `arrival_radius` is in world units; choose it together with the
    /// character speed and fixed timestep to avoid overshooting waypoints.
    pub fn update(
        &mut self,
        nav: &NavGrid,
        position: Vec2,
        arrival_radius: f32,
        dynamic_obstacles: &[GridCoord],
    ) -> Result<MovementInput, NavError> {
        if !position.is_finite()
            || !arrival_radius.is_finite()
            || arrival_radius < 0.0
            || arrival_radius >= nav.grid().tile_size().min_element() * 0.5
        {
            return Err(NavError::InvalidMovement);
        }
        let current = nav.grid().world_to_grid(position)?;
        let mut available = nav.clone();
        for &tile in dynamic_obstacles {
            // A traveler should not block itself.
            if tile != current && available.grid().contains(tile) {
                available.set_walkable(tile, false)?;
            }
        }
        // Check the remaining route, including the two adjacent cardinal tiles
        // on a diagonal so newly blocked corners cannot be cut.
        let mut blocked = self.path.as_ref().is_none_or(|path| {
            let mut from = current;
            for &to in path.tiles.iter().skip(self.next) {
                if !available.is_walkable(to) {
                    return true;
                }
                if from.x.abs_diff(to.x) > 1 || from.y.abs_diff(to.y) > 1 {
                    return true;
                }
                if from.x.abs_diff(to.x) == 1
                    && from.y.abs_diff(to.y) == 1
                    && (!available.is_walkable(GridCoord::new(from.x, to.y))
                        || !available.is_walkable(GridCoord::new(to.x, from.y)))
                {
                    return true;
                }
                from = to;
            }
            false
        });
        if !blocked
            && self
                .path
                .as_ref()
                .is_some_and(|path| self.next >= path.tiles.len())
        {
            let center = nav.grid().grid_to_world(self.goal)? + nav.grid().tile_size() * 0.5;
            if !center.is_finite() {
                return Err(NavError::InvalidMovement);
            }
            blocked = position.distance(center) > arrival_radius;
        }
        if blocked {
            self.path = available.find_path(current, self.goal, self.algorithm, self.diagonal)?;
            self.next = 0;
        }
        let Some(path) = &self.path else {
            self.status = PathStatus::Blocked;
            return Ok(MovementInput::new(Vec2::ZERO, Vec2::ZERO, false)?);
        };
        while let Some(&tile) = path.tiles.get(self.next) {
            let target = nav.grid().grid_to_world(tile)? + nav.grid().tile_size() * 0.5;
            let difference = target - position;
            if !target.is_finite()
                || !difference.is_finite()
                || nav.grid().world_to_grid(target)? != tile
            {
                return Err(NavError::InvalidMovement);
            }
            if difference.length() <= arrival_radius {
                self.next += 1;
            } else {
                self.status = PathStatus::Moving;
                return Ok(MovementInput::new(
                    difference.normalize(),
                    Vec2::ZERO,
                    false,
                )?);
            }
        }
        self.status = PathStatus::Arrived;
        Ok(MovementInput::new(Vec2::ZERO, Vec2::ZERO, false)?)
    }
}

/// Advances an entity's follower and character by one fixed timestep.
///
/// If supplied, `tiles` enables the character controller's tile collision;
/// it must use the same grid as `nav`. The caller supplies dynamic obstacle
/// cells and remains responsible for collision with moving entities.
pub fn follow_path(
    world: &mut World,
    entity: Entity,
    nav: &NavGrid,
    tiles: Option<&Tilemap>,
    arrival_radius: f32,
    dynamic_obstacles: &[GridCoord],
    delta: Duration,
) -> Result<PathStatus, NavError> {
    if tiles.is_some_and(|map| map.grid() != nav.grid()) {
        return Err(NavError::GridMismatch);
    }
    let position = world
        .get::<Character>(entity)
        .ok_or(NavError::MissingComponent {
            entity,
            component: "Character",
        })?
        .position();
    // Work on a copy so a failed movement step does not advance the route.
    let mut follower = world
        .get::<PathFollower>(entity)
        .ok_or(NavError::MissingComponent {
            entity,
            component: "PathFollower",
        })?
        .clone();
    let input = follower.update(nav, position, arrival_radius, dynamic_obstacles)?;
    if let Some(tiles) = tiles {
        world.fixed_update_character_with_tiles(entity, input, delta, tiles)?;
    } else {
        world.fixed_update_character(entity, input, delta)?;
    }
    let status = follower.status();
    *world
        .get_mut::<PathFollower>(entity)
        .expect("component remains present during movement") = follower;
    Ok(status)
}
