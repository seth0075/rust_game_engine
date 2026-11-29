use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use super::{AnimationClip, AnimationError, AnimationEvent, Animator};
use crate::{Direction, MovementState, Sprite, Texture, TextureRegion};

/// The clips that make up one named state, one per facing direction.
///
/// A state does not need all eight directions. A missing direction uses the
/// mirror image of the opposite side (a Left clip shown flipped serves Right),
/// then the nearest cardinal direction, then any clip it has.
#[derive(Debug, Clone)]
pub struct AnimationState {
    /// Higher-priority states are not interrupted by lower-priority requests.
    pub priority: i32,
    /// Playback speed multiplier for this state.
    pub speed: f32,
    /// State entered automatically when a non-looping clip finishes.
    pub next: Option<String>,
    clips: BTreeMap<Direction, Arc<AnimationClip>>,
}

impl AnimationState {
    /// Creates a state with no clips yet, normal speed, and no automatic transition.
    pub fn new(priority: i32) -> Self {
        Self {
            priority,
            speed: 1.0,
            next: None,
            clips: BTreeMap::new(),
        }
    }

    /// Adds or replaces the clip used when facing `direction`.
    pub fn with_clip(mut self, direction: Direction, clip: AnimationClip) -> Self {
        self.clips.insert(direction, Arc::new(clip));
        self
    }

    /// Sets the state entered after a non-looping clip finishes.
    pub fn with_next(mut self, next: impl Into<String>) -> Self {
        self.next = Some(next.into());
        self
    }

    /// Finds the clip for a direction and whether it must be drawn mirrored.
    pub fn resolve(&self, direction: Direction) -> Option<(&Arc<AnimationClip>, bool)> {
        let mut candidates = vec![(direction, false)];
        if let Some(mirrored) = mirror(direction) {
            candidates.push((mirrored, true));
        }
        // A diagonal can borrow either of its cardinal components.
        if let Some((horizontal, vertical)) = split_diagonal(direction) {
            candidates.push((horizontal, false));
            if let Some(mirrored) = mirror(horizontal) {
                candidates.push((mirrored, true));
            }
            candidates.push((vertical, false));
        }
        candidates
            .into_iter()
            .find_map(|(d, flip)| self.clips.get(&d).map(|clip| (clip, flip)))
            .or_else(|| self.clips.values().next().map(|clip| (clip, false)))
    }
}

fn mirror(direction: Direction) -> Option<Direction> {
    match direction {
        Direction::Left => Some(Direction::Right),
        Direction::Right => Some(Direction::Left),
        Direction::UpLeft => Some(Direction::UpRight),
        Direction::UpRight => Some(Direction::UpLeft),
        Direction::DownLeft => Some(Direction::DownRight),
        Direction::DownRight => Some(Direction::DownLeft),
        Direction::Up | Direction::Down => None,
    }
}

fn split_diagonal(direction: Direction) -> Option<(Direction, Direction)> {
    match direction {
        Direction::UpLeft => Some((Direction::Left, Direction::Up)),
        Direction::UpRight => Some((Direction::Right, Direction::Up)),
        Direction::DownLeft => Some((Direction::Left, Direction::Down)),
        Direction::DownRight => Some((Direction::Right, Direction::Down)),
        _ => None,
    }
}

/// A texture plus named animation states (for example "idle", "walk", "run").
#[derive(Debug, Clone)]
pub struct AnimationSet {
    texture: Texture,
    states: BTreeMap<String, AnimationState>,
}

impl AnimationSet {
    /// Creates an empty set whose frames are regions of `texture`.
    pub fn new(texture: Texture) -> Self {
        Self {
            texture,
            states: BTreeMap::new(),
        }
    }

    /// The texture holding every frame.
    pub fn texture(&self) -> &Texture {
        &self.texture
    }

    /// Looks up a state.
    pub fn state(&self, name: &str) -> Option<&AnimationState> {
        self.states.get(name)
    }

    /// Names of all states, in alphabetical order.
    pub fn state_names(&self) -> impl Iterator<Item = &str> {
        self.states.keys().map(String::as_str)
    }

    /// Registers a state after checking it has clips, a valid speed, and
    /// frame regions that lie inside the texture.
    pub fn add_state(
        &mut self,
        name: impl Into<String>,
        state: AnimationState,
    ) -> Result<(), AnimationError> {
        let name = name.into();
        if self.states.contains_key(&name) {
            return Err(AnimationError::DuplicateState(name));
        }
        if state.clips.is_empty() {
            return Err(AnimationError::EmptyState(name));
        }
        if !state.speed.is_finite() || state.speed < 0.0 {
            return Err(AnimationError::InvalidSpeed);
        }
        for clip in state.clips.values() {
            for frame in clip.frames() {
                frame.region.validate(self.texture.size())?;
            }
        }
        self.states.insert(name, state);
        Ok(())
    }

    /// Checks that every `next` transition names an existing state.
    /// Call this after adding all states.
    pub fn validate(&self) -> Result<(), AnimationError> {
        for (name, state) in &self.states {
            if let Some(next) = &state.next
                && !self.states.contains_key(next)
            {
                return Err(AnimationError::UnknownNext {
                    state: name.clone(),
                    next: next.clone(),
                });
            }
        }
        Ok(())
    }
}

/// Chooses and plays animations from a set according to a requested state and
/// facing direction.
///
/// Requests follow priority rules: while a non-looping (one-shot) clip is
/// still playing, requests for lower-priority states are ignored. Looping
/// clips never hold off other states. A low-priority "walk" cannot cut off a
/// high-priority "attack" until it ends.
#[derive(Debug, Clone)]
pub struct AnimationController {
    set: Arc<AnimationSet>,
    state: String,
    direction: Direction,
    flip_x: bool,
    speed: f32,
    animator: Animator,
}

impl crate::Component for AnimationController {}

impl AnimationController {
    /// Starts in `state` facing `direction`.
    pub fn new(
        set: Arc<AnimationSet>,
        state: &str,
        direction: Direction,
    ) -> Result<Self, AnimationError> {
        set.validate()?;
        let (clip, flip_x, speed) = lookup(&set, state, direction)?;
        let mut animator = Animator::new(clip);
        animator.set_speed(speed)?;
        Ok(Self {
            set,
            state: state.to_owned(),
            direction,
            flip_x,
            speed: 1.0,
            animator,
        })
    }

    /// Name of the current state.
    pub fn state(&self) -> &str {
        &self.state
    }

    /// Current facing direction.
    pub fn direction(&self) -> Direction {
        self.direction
    }

    /// Whether the current clip should be drawn mirrored horizontally.
    pub fn flip_x(&self) -> bool {
        self.flip_x
    }

    /// The animation set in use.
    pub fn set(&self) -> &Arc<AnimationSet> {
        &self.set
    }

    /// The low-level player of the current clip.
    pub fn animator(&self) -> &Animator {
        &self.animator
    }

    /// Texture pixels to draw now.
    pub fn region(&self) -> TextureRegion {
        self.animator.region()
    }

    /// Overall playback speed multiplier, combined with each state's own speed.
    pub fn set_speed(&mut self, speed: f32) -> Result<(), AnimationError> {
        if !speed.is_finite() || speed < 0.0 {
            return Err(AnimationError::InvalidSpeed);
        }
        self.speed = speed;
        self.apply_speed()
    }

    fn apply_speed(&mut self) -> Result<(), AnimationError> {
        let state_speed = self.set.state(&self.state).map_or(1.0, |s| s.speed);
        let speed = self.speed * state_speed;
        if !speed.is_finite() {
            return Err(AnimationError::InvalidSpeed);
        }
        self.animator.set_speed(speed)
    }

    /// Requests a state and facing. Returns whether anything changed.
    ///
    /// Requesting the current state with a new direction switches clips but
    /// keeps the animation's progress. A lower-priority state is ignored while a
    /// higher-priority clip is still playing.
    pub fn play(&mut self, state: &str, direction: Direction) -> Result<bool, AnimationError> {
        let target = self
            .set
            .state(state)
            .ok_or_else(|| AnimationError::UnknownState(state.to_owned()))?;
        if state != self.state {
            let current_priority = self.set.state(&self.state).map_or(i32::MIN, |s| s.priority);
            // Only a one-shot clip that is still playing can hold off other
            // states; a looping state would otherwise block lower priorities forever.
            let holding = !self.animator.clip().looping() && !self.animator.finished();
            if target.priority < current_priority && holding {
                return Ok(false);
            }
        }
        self.switch(state, direction)
    }

    /// Switches immediately, ignoring priorities.
    pub fn force(&mut self, state: &str, direction: Direction) -> Result<bool, AnimationError> {
        self.switch(state, direction)
    }

    /// Restarts the current clip, for example to replay a finished one-shot state.
    pub fn restart(&mut self) {
        self.animator.restart();
    }

    fn switch(&mut self, state: &str, direction: Direction) -> Result<bool, AnimationError> {
        if state == self.state && direction == self.direction {
            return Ok(false);
        }
        let (clip, flip_x, _) = lookup(&self.set, state, direction)?;
        let same_state = state == self.state;
        // Only a direction change within one state continues the cycle.
        self.animator.set_clip(clip, same_state);
        self.flip_x = flip_x;
        self.direction = direction;
        state.clone_into(&mut self.state);
        self.apply_speed()?;
        Ok(true)
    }

    /// Picks idle, walk, or run to match a character's movement and facing.
    ///
    /// Idle keeps the last facing direction because `facing` is retained by the
    /// movement controller. A set without a "run" state walks instead, and one
    /// without "walk" idles.
    pub fn play_movement(
        &mut self,
        movement: MovementState,
        facing: Direction,
    ) -> Result<bool, AnimationError> {
        let wanted: &[&str] = match movement {
            MovementState::Idle => &["idle"],
            MovementState::Walking => &["walk", "idle"],
            MovementState::Running => &["run", "walk", "idle"],
        };
        let state = wanted
            .iter()
            .find(|name| self.set.state(name).is_some())
            .ok_or_else(|| AnimationError::UnknownState(wanted[0].to_owned()))?;
        self.play(state, facing)
    }

    /// Advances playback. When a non-looping clip finishes and its state names
    /// a `next` state, the controller moves on to it.
    pub fn update(&mut self, delta: Duration) -> Result<Vec<AnimationEvent>, AnimationError> {
        let events = self.animator.update(delta);
        if self.animator.finished()
            && let Some(next) = self.set.state(&self.state).and_then(|s| s.next.clone())
        {
            let direction = self.direction;
            self.force_state_only(&next, direction)?;
        }
        Ok(events)
    }

    // A completed state always hands over, even if the next state has lower priority.
    fn force_state_only(
        &mut self,
        state: &str,
        direction: Direction,
    ) -> Result<(), AnimationError> {
        let (clip, flip_x, _) = lookup(&self.set, state, direction)?;
        self.animator.set_clip(clip, false);
        self.flip_x = flip_x;
        state.clone_into(&mut self.state);
        self.apply_speed()
    }

    /// Copies the current frame's texture, region, and mirroring onto a sprite.
    pub fn apply_to_sprite(&self, sprite: &mut Sprite) {
        sprite.texture = self.set.texture().clone();
        sprite.region = self.animator.region();
        sprite.flip_x = self.flip_x;
    }
}

pub(super) fn lookup(
    set: &AnimationSet,
    state: &str,
    direction: Direction,
) -> Result<(Arc<AnimationClip>, bool, f32), AnimationError> {
    let entry = set
        .state(state)
        .ok_or_else(|| AnimationError::UnknownState(state.to_owned()))?;
    let (clip, flip) = entry
        .resolve(direction)
        .ok_or_else(|| AnimationError::EmptyState(state.to_owned()))?;
    Ok((Arc::clone(clip), flip, entry.speed))
}
