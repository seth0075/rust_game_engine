use std::time::Duration;

use crate::{
    Collider, CollisionError, Component, EcsError, Entity, Input, InputError, ObjectError, Parent,
    Tilemap, Transform2d, Vec2, World,
};

/// One of the eight possible character-facing directions.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Up.
    Up,
    /// Up and right.
    UpRight,
    /// Right.
    Right,
    /// Down and right.
    DownRight,
    /// Down.
    #[default]
    Down,
    /// Down and left.
    DownLeft,
    /// Left.
    Left,
    /// Up and left.
    UpLeft,
}

impl Direction {
    fn from_vector(vector: Vec2) -> Option<Self> {
        if vector == Vec2::ZERO {
            return None;
        }
        let sign = |value: f32| {
            if value > 0.0 {
                1
            } else if value < 0.0 {
                -1
            } else {
                0
            }
        };
        let (x, y) = (sign(vector.x), sign(vector.y));
        match (x, y) {
            (0, 1) => Some(Self::Up),
            (1, 1) => Some(Self::UpRight),
            (1, 0) => Some(Self::Right),
            (1, -1) => Some(Self::DownRight),
            (0, -1) => Some(Self::Down),
            (-1, -1) => Some(Self::DownLeft),
            (-1, 0) => Some(Self::Left),
            (-1, 1) => Some(Self::UpLeft),
            _ => None,
        }
    }
}

/// Directional input and a run modifier for one fixed update.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementInput {
    direction: Vec2,
    pressed: Vec2,
    running: bool,
}

impl MovementInput {
    /// Creates input from held and newly pressed directions; values must be finite.
    pub fn new(direction: Vec2, pressed: Vec2, running: bool) -> Result<Self, MovementError> {
        if !direction.is_finite()
            || !pressed.is_finite()
            || direction.abs().max_element() > 1.0
            || pressed.abs().max_element() > 1.0
        {
            return Err(MovementError::InvalidInput);
        }

        Ok(Self {
            direction,
            pressed,
            running,
        })
    }

    /// Currently held directional input before diagonal normalization.
    pub fn direction(&self) -> Vec2 {
        self.direction
    }

    /// Direction presses delivered in this fixed update.
    pub fn pressed(&self) -> Vec2 {
        self.pressed
    }

    /// Whether the run action is held.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Reads `up`, `down`, `left`, `right`, and `run` actions from an active context.
    pub fn from_actions(input: &Input, context: &str) -> Result<Self, InputError> {
        let up = input.action(context, "up")?;
        let down = input.action(context, "down")?;
        let left = input.action(context, "left")?;
        let right = input.action(context, "right")?;
        let run = input.action(context, "run")?;
        Ok(Self {
            direction: Vec2::new(
                f32::from(right.held) - f32::from(left.held),
                f32::from(up.held) - f32::from(down.held),
            ),
            pressed: Vec2::new(
                f32::from(right.pressed) - f32::from(left.pressed),
                f32::from(up.pressed) - f32::from(down.pressed),
            ),
            running: run.held,
        })
    }
}

/// Movement speed and acceleration in world units per second.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementConfig {
    /// Walking speed.
    pub walk_speed: f32,
    /// Running speed, at least as large as walking speed.
    pub run_speed: f32,
    /// Velocity change per second while moving.
    pub acceleration: f32,
}

impl Default for MovementConfig {
    fn default() -> Self {
        Self {
            walk_speed: 60.0,
            run_speed: 100.0,
            acceleration: 600.0,
        }
    }
}

impl MovementConfig {
    fn validate(self) -> Result<(), MovementError> {
        validate_speeds(self.walk_speed, self.run_speed)?;
        if !self.acceleration.is_finite() || self.acceleration <= 0.0 {
            return Err(MovementError::InvalidConfig);
        }
        Ok(())
    }
}

fn validate_speeds(walk_speed: f32, run_speed: f32) -> Result<(), MovementError> {
    if !walk_speed.is_finite()
        || walk_speed <= 0.0
        || !run_speed.is_finite()
        || run_speed < walk_speed
    {
        return Err(MovementError::InvalidConfig);
    }
    Ok(())
}

/// Current movement state.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum MovementState {
    /// Velocity has reached zero.
    #[default]
    Idle,
    /// Moving at the walking setting.
    Walking,
    /// Moving at the running setting.
    Running,
}

/// Invalid movement data or an unavailable character.
#[derive(Debug, thiserror::Error)]
pub enum MovementError {
    /// Input must use finite components between -1 and 1.
    #[error("movement input must have finite components between -1 and 1")]
    InvalidInput,
    /// Speeds and acceleration values are invalid.
    #[error(
        "movement speeds and acceleration must be finite and positive, with run speed at least walk speed"
    )]
    InvalidConfig,
    /// Fixed-step arithmetic produced an unrepresentable result.
    #[error("movement exceeds the finite coordinate or velocity range")]
    Overflow,
    /// A movement controller requires a root object.
    #[error("movement requires an unparented object")]
    Parented,
    /// The object is invalid.
    #[error("movement object error: {0}")]
    Object(#[from] ObjectError),
    /// The entity does not exist.
    #[error("movement entity error: {0}")]
    Ecs(#[from] EcsError),
    /// The entity lacks a component that movement needs.
    #[error("movement requires the entity to have a {0} component")]
    MissingComponent(&'static str),
    /// A tile collision query failed.
    #[error("movement collision error: {0}")]
    Collision(#[from] CollisionError),
    /// The object's transform no longer matches the movement controller.
    #[error("character position was changed outside the movement controller")]
    OutOfSync,
}

/// Continuous fixed-step movement state for an unparented entity.
///
/// It is a component: it stores velocity, facing and the like, while the
/// entity's [`Transform2d`] holds the position. Use
/// [`World::add_character`] and [`World::fixed_update_character`] to drive it.
#[derive(Debug, Clone)]
pub struct Character {
    config: MovementConfig,
    velocity: Vec2,
    previous: Vec2,
    position: Vec2,
    facing: Direction,
    state: MovementState,
}

impl Component for Character {}

impl Character {
    /// Creates a controller that starts at `position`.
    pub fn new(config: MovementConfig, position: Vec2) -> Result<Self, MovementError> {
        config.validate()?;
        if !position.is_finite() {
            return Err(MovementError::Overflow);
        }
        Ok(Self {
            config,
            velocity: Vec2::ZERO,
            previous: position,
            position,
            facing: Direction::default(),
            state: MovementState::Idle,
        })
    }
    /// Current velocity in world units per second.
    pub fn velocity(&self) -> Vec2 {
        self.velocity
    }
    /// Current simulation position.
    pub fn position(&self) -> Vec2 {
        self.position
    }
    /// Last nonzero input direction.
    pub fn facing(&self) -> Direction {
        self.facing
    }
    /// Walking, running, or idle.
    pub fn state(&self) -> MovementState {
        self.state
    }
    /// Configuration used by this controller.
    pub fn config(&self) -> MovementConfig {
        self.config
    }
    /// Changes movement speeds and acceleration.
    pub fn set_config(&mut self, config: MovementConfig) -> Result<(), MovementError> {
        config.validate()?;
        self.config = config;
        Ok(())
    }
    /// Interpolates the last two fixed positions for rendering.
    pub fn interpolated_position(&self, alpha: f32) -> Result<Vec2, MovementError> {
        interpolate_position(self.previous, self.position, alpha)
    }
    /// Advances one fixed step, writing the new position into `transform`.
    ///
    /// With `tiles`, the collider is stopped by solid tiles and the map edge.
    /// Velocity along a blocked axis is cancelled, so the character slides
    /// along walls instead of building up speed against them.
    fn step(
        &mut self,
        transform: &mut Transform2d,
        input: MovementInput,
        delta: Duration,
        tiles: Option<(&Collider, &Tilemap)>,
    ) -> Result<(), MovementError> {
        let position = transform.position;
        if position != self.position {
            return Err(MovementError::OutOfSync);
        }
        let direction = input.direction.clamp_length_max(1.0);
        let speed = if input.running {
            self.config.run_speed
        } else {
            self.config.walk_speed
        };
        let target = direction * speed;
        // A released or reversed axis must not carry velocity in its old direction.
        let mut velocity = self.velocity;
        for axis in 0..2 {
            if direction[axis] == 0.0 || direction[axis].signum() != velocity[axis].signum() {
                velocity[axis] = 0.0;
            }
        }
        let max_change = self.config.acceleration * delta.as_secs_f32();
        let difference = target - velocity;
        let length = difference.length();
        if !target.is_finite() || !max_change.is_finite() || !length.is_finite() {
            return Err(MovementError::Overflow);
        }
        let velocity = if length <= max_change {
            target
        } else {
            velocity + difference * (max_change / length)
        };
        let step = velocity * delta.as_secs_f32();
        if !velocity.is_finite() || !step.is_finite() {
            return Err(MovementError::Overflow);
        }
        let (next, velocity) = match tiles {
            None => (position + step, velocity),
            Some((collider, tiles)) => {
                let result = tiles.move_and_collide(&collider.aabb_at(position)?, step)?;
                let mut velocity = velocity;
                if result.blocked_x {
                    velocity.x = 0.0;
                }
                if result.blocked_y {
                    velocity.y = 0.0;
                }
                (position + result.moved, velocity)
            }
        };
        if !next.is_finite() {
            return Err(MovementError::Overflow);
        }
        transform.position = next;
        self.previous = position;
        self.position = next;
        self.velocity = velocity;
        if let Some(facing) = Direction::from_vector(direction) {
            self.facing = facing;
        }
        if velocity == Vec2::ZERO {
            self.state = MovementState::Idle;
        } else {
            self.state = if input.running {
                MovementState::Running
            } else {
                MovementState::Walking
            };
        }
        Ok(())
    }
}

impl World {
    /// Teleports an unparented character, resetting interpolation and velocity.
    /// This does not check collision or map boundaries.
    pub fn teleport_character(
        &mut self,
        entity: Entity,
        position: Vec2,
    ) -> Result<(), MovementError> {
        self.require_alive(entity)?;
        if !position.is_finite() {
            return Err(MovementError::Overflow);
        }
        if self.parent(entity).is_some() {
            return Err(MovementError::Parented);
        }
        self.query_one_mut::<(&mut Character, &mut Transform2d), _>(
            entity,
            |(character, transform)| {
                character.previous = position;
                character.position = position;
                character.velocity = Vec2::ZERO;
                character.state = MovementState::Idle;
                transform.position = position;
            },
        )?
        .ok_or(MovementError::MissingComponent("Character and Transform2d"))?;
        Ok(())
    }

    /// Makes an unparented entity a controllable character at its current position.
    ///
    /// The entity gets an identity [`Transform2d`] if it has none.
    pub fn add_character(
        &mut self,
        entity: Entity,
        config: MovementConfig,
    ) -> Result<(), MovementError> {
        self.require_alive(entity)?;
        if self.parent(entity).is_some() {
            return Err(MovementError::Parented);
        }
        let position = self
            .get::<Transform2d>(entity)
            .map_or(Vec2::ZERO, |transform| transform.position);
        let character = Character::new(config, position)?;
        if !self.has::<Transform2d>(entity) {
            self.insert(entity, Transform2d::default())?;
        }
        self.insert(entity, character)?;
        Ok(())
    }

    /// Advances a character one fixed step and updates its local position.
    pub fn fixed_update_character(
        &mut self,
        entity: Entity,
        input: MovementInput,
        delta: Duration,
    ) -> Result<(), MovementError> {
        self.update_character(entity, input, delta, None)
    }

    /// Like [`fixed_update_character`](World::fixed_update_character), but the
    /// entity's [`Collider`] is stopped by solid tiles and the map edge.
    pub fn fixed_update_character_with_tiles(
        &mut self,
        entity: Entity,
        input: MovementInput,
        delta: Duration,
        tiles: &Tilemap,
    ) -> Result<(), MovementError> {
        self.update_character(entity, input, delta, Some(tiles))
    }

    fn update_character(
        &mut self,
        entity: Entity,
        input: MovementInput,
        delta: Duration,
        tiles: Option<&Tilemap>,
    ) -> Result<(), MovementError> {
        // The closure returns a Result, so query_one_mut yields
        // Result<Option<Result<..>>>: the outer layers are "entity valid" and
        // "entity has all components"; the inner one is the movement outcome.
        self.query_one_mut::<(
            &mut Character,
            &mut Transform2d,
            Option<&Collider>,
            Option<&Parent>,
        ), _>(entity, |(character, transform, collider, parent)| {
            if parent.is_some() {
                return Err(MovementError::Parented);
            }
            let collision = match tiles {
                Some(tiles) => Some((
                    collider.ok_or(MovementError::MissingComponent("Collider"))?,
                    tiles,
                )),
                None => None,
            };
            character.step(transform, input, delta, collision)
        })?
        .ok_or(MovementError::MissingComponent("Character and Transform2d"))?
    }
}

fn interpolate_position(previous: Vec2, current: Vec2, alpha: f32) -> Result<Vec2, MovementError> {
    if !alpha.is_finite() || !(0.0..=1.0).contains(&alpha) {
        return Err(MovementError::InvalidInput);
    }
    let result = previous * (1.0 - alpha) + current * alpha;
    if !result.is_finite() {
        return Err(MovementError::Overflow);
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
