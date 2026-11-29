use std::time::Duration;

use crate::{Input, InputError, ObjectError, ObjectId, ObjectWorld, Vec2};

/// One of the eight possible character-facing directions.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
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
    tapped: Vec2,
}

impl MovementInput {
    /// Creates input from held and newly pressed directions; values must be finite.
    ///
    /// A press on an axis with no held direction is treated as a one-step tap
    /// by continuous movement. Cancel opposing held directions in both vectors.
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
            tapped: Vec2::new(
                if direction.x == 0.0 { pressed.x } else { 0.0 },
                if direction.y == 0.0 { pressed.y } else { 0.0 },
            ),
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
        // A press and release can both arrive before the next fixed update.
        let tapped = |action: crate::ActionState| {
            f32::from(action.pressed && action.released && !action.held)
        };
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
            tapped: Vec2::new(tapped(right) - tapped(left), tapped(up) - tapped(down)),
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
    /// Velocity change per second after releasing movement.
    pub deceleration: f32,
}

impl Default for MovementConfig {
    fn default() -> Self {
        Self {
            walk_speed: 60.0,
            run_speed: 100.0,
            acceleration: 600.0,
            deceleration: 800.0,
        }
    }
}

impl MovementConfig {
    fn validate(self) -> Result<(), MovementError> {
        validate_speeds(self.walk_speed, self.run_speed)?;
        if !self.acceleration.is_finite()
            || self.acceleration <= 0.0
            || !self.deceleration.is_finite()
            || self.deceleration <= 0.0
        {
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

/// Current movement state, including deceleration after input is released.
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
    /// The object does not exist or is otherwise invalid.
    #[error("movement object error: {0}")]
    Object(#[from] ObjectError),
    /// The object's transform no longer matches the movement controller.
    #[error("character position was changed outside the movement controller")]
    OutOfSync,
}

fn root_object(world: &ObjectWorld, id: ObjectId) -> Result<&crate::GameObject, MovementError> {
    let object = world.get(id).ok_or(ObjectError::UnknownObject(id))?;
    if object.parent().is_some() {
        return Err(MovementError::Parented);
    }
    Ok(object)
}

fn set_position(
    world: &mut ObjectWorld,
    id: ObjectId,
    position: Vec2,
) -> Result<(), MovementError> {
    let object = world.get_mut(id).ok_or(ObjectError::UnknownObject(id))?;
    let mut transform = object.transform();
    transform.position = position;
    object.set_transform(transform)?;
    Ok(())
}

/// A root game object controlled by continuous fixed-step movement.
#[derive(Debug, Clone)]
pub struct Character {
    object: ObjectId,
    config: MovementConfig,
    velocity: Vec2,
    previous: Vec2,
    position: Vec2,
    facing: Direction,
    state: MovementState,
}

impl Character {
    /// Creates a controller for an existing unparented object.
    pub fn new(
        world: &ObjectWorld,
        object: ObjectId,
        config: MovementConfig,
    ) -> Result<Self, MovementError> {
        config.validate()?;
        let position = root_object(world, object)?.transform().position;
        Ok(Self {
            object,
            config,
            velocity: Vec2::ZERO,
            previous: position,
            position,
            facing: Direction::default(),
            state: MovementState::Idle,
        })
    }
    /// Controlled object ID.
    pub fn object(&self) -> ObjectId {
        self.object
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
    /// Advances one fixed simulation step and updates the object's local position.
    pub fn fixed_update(
        &mut self,
        world: &mut ObjectWorld,
        input: MovementInput,
        delta: Duration,
    ) -> Result<(), MovementError> {
        let position = root_object(world, self.object)?.transform().position;
        if position != self.position {
            return Err(MovementError::OutOfSync);
        }
        let direction = Vec2::new(
            if input.direction.x == 0.0 {
                input.tapped.x
            } else {
                input.direction.x
            },
            if input.direction.y == 0.0 {
                input.tapped.y
            } else {
                input.direction.y
            },
        )
        .clamp_length_max(1.0);
        let speed = if input.running {
            self.config.run_speed
        } else {
            self.config.walk_speed
        };
        let target = direction * speed;
        let rate = if direction == Vec2::ZERO {
            self.config.deceleration
        } else {
            self.config.acceleration
        };
        let max_change = rate * delta.as_secs_f32();
        let difference = target - self.velocity;
        let length = difference.length();
        if !target.is_finite() || !max_change.is_finite() || !length.is_finite() {
            return Err(MovementError::Overflow);
        }
        let velocity = if length <= max_change {
            target
        } else {
            self.velocity + difference * (max_change / length)
        };
        let next = position + velocity * delta.as_secs_f32();
        if !velocity.is_finite() || !next.is_finite() {
            return Err(MovementError::Overflow);
        }
        set_position(world, self.object, next)?;
        self.previous = position;
        self.position = next;
        self.velocity = velocity;
        if let Some(facing) = Direction::from_vector(direction) {
            self.facing = facing;
        }
        if velocity == Vec2::ZERO {
            self.state = MovementState::Idle;
        } else if direction != Vec2::ZERO {
            self.state = if input.running {
                MovementState::Running
            } else {
                MovementState::Walking
            };
        }
        Ok(())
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
