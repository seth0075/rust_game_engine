//! Sprite animation: clips, playback, direction-aware state machines,
//! synchronized overlay layers, and animation files.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::{ObjectError, SpriteError, TextureRegion};

mod composite;
mod file;
mod state;

pub use composite::{AnimationLayers, CompositeAnimator, LayerFrame, SpriteLayer};
pub use state::{AnimationController, AnimationSet, AnimationState};

/// Errors building, loading, or applying animations.
#[derive(Debug, thiserror::Error)]
pub enum AnimationError {
    /// A clip needs at least one frame.
    #[error("an animation clip needs at least one frame")]
    EmptyClip,
    /// A state needs at least one directional clip.
    #[error("animation state {0:?} has no clips")]
    EmptyState(String),
    /// Frame durations must be positive and finite.
    #[error("frame durations must be positive and finite")]
    InvalidDuration,
    /// Playback speeds must be finite and not negative.
    #[error("playback speed must be finite and not negative")]
    InvalidSpeed,
    /// No state has this name.
    #[error("animation state {0:?} does not exist")]
    UnknownState(String),
    /// A state is registered twice.
    #[error("animation state {0:?} is already registered")]
    DuplicateState(String),
    /// A state's `next` transition names a state that does not exist.
    #[error("animation state {state:?} transitions to unknown state {next:?}")]
    UnknownNext { state: String, next: String },
    /// No layer has this name.
    #[error("animation layer {0:?} does not exist")]
    UnknownLayer(String),
    /// A layer is registered twice.
    #[error("animation layer {0:?} is already registered")]
    DuplicateLayer(String),
    /// The object list does not match the animator's layers.
    #[error("expected {expected} layer objects but received {actual}")]
    LayerObjectMismatch { expected: usize, actual: usize },
    /// The entity has no composite animator.
    #[error("entity {0:?} has no CompositeAnimator component")]
    MissingAnimator(crate::Entity),
    /// An animation file's contents are inconsistent.
    #[error("invalid animation file {path:?}: {reason}")]
    InvalidFile { path: PathBuf, reason: String },
    /// An animation file could not be read.
    #[error("failed to read animation file {path:?}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// An animation file is not valid TOML for this format.
    #[error("failed to parse animation file {path:?}: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: Box<toml::de::Error>,
    },
    /// A frame region or image is invalid.
    #[error("animation sprite error: {0}")]
    Sprite(#[from] SpriteError),
    /// An object could not be edited.
    #[error("animation object error: {0}")]
    Object(#[from] ObjectError),
}

/// One image in a clip, how long it is shown, and named events it raises.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationFrame {
    /// Pixels of the texture shown by this frame.
    pub region: TextureRegion,
    /// How long the frame is shown at normal speed. Must be positive.
    pub duration: Duration,
    /// Names reported (for example "footstep") each time the frame begins.
    pub events: Vec<String>,
}

impl AnimationFrame {
    /// Creates a frame without events.
    pub fn new(region: TextureRegion, duration: Duration) -> Self {
        Self {
            region,
            duration,
            events: Vec::new(),
        }
    }
}

/// An ordered list of frames that either loops or plays once.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationClip {
    frames: Vec<AnimationFrame>,
    looping: bool,
    total: f64,
}

impl AnimationClip {
    /// Creates a clip. It needs at least one frame, and every duration must be positive.
    pub fn new(frames: Vec<AnimationFrame>, looping: bool) -> Result<Self, AnimationError> {
        if frames.is_empty() {
            return Err(AnimationError::EmptyClip);
        }
        if frames.iter().any(|frame| frame.duration.is_zero()) {
            return Err(AnimationError::InvalidDuration);
        }
        let total = frames.iter().map(|f| f.duration.as_secs_f64()).sum();
        Ok(Self {
            frames,
            looping,
            total,
        })
    }

    /// The frames in playback order.
    pub fn frames(&self) -> &[AnimationFrame] {
        &self.frames
    }

    /// Whether playback wraps around after the last frame.
    pub fn looping(&self) -> bool {
        self.looping
    }

    /// Length of one playthrough at normal speed.
    pub fn duration(&self) -> Duration {
        Duration::from_secs_f64(self.total)
    }

    /// Returns the frame shown at a fraction of the clip's length, where 0 is
    /// the start and 1 the end. Values are clamped to the clip.
    pub fn frame_at_normalized(&self, fraction: f64) -> usize {
        let mut time = fraction.clamp(0.0, 1.0) * self.total;
        for (index, frame) in self.frames.iter().enumerate() {
            time -= frame.duration.as_secs_f64();
            if time < 0.0 {
                return index;
            }
        }
        self.frames.len() - 1
    }

    fn time_before(&self, frame: usize) -> f64 {
        self.frames[..frame]
            .iter()
            .map(|f| f.duration.as_secs_f64())
            .sum()
    }
}

/// Something that happened while playback advanced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnimationEvent {
    /// A frame carrying a named event began.
    Frame {
        /// Index of the frame within its clip.
        frame: usize,
        /// The event's name.
        name: String,
    },
    /// A looping clip wrapped from its last frame to its first.
    Looped,
    /// A non-looping clip finished its last frame.
    Finished,
}

/// Plays one [`AnimationClip`] over time.
#[derive(Debug, Clone)]
pub struct Animator {
    clip: Arc<AnimationClip>,
    frame: usize,
    // Seconds spent in the current frame, already scaled by the speed.
    in_frame: f64,
    speed: f32,
    finished: bool,
    // The first update announces the starting frame's events.
    announced: bool,
}

impl Animator {
    /// Starts a clip at its first frame at normal speed.
    pub fn new(clip: Arc<AnimationClip>) -> Self {
        Self {
            clip,
            frame: 0,
            in_frame: 0.0,
            speed: 1.0,
            finished: false,
            announced: false,
        }
    }

    /// The clip being played.
    pub fn clip(&self) -> &Arc<AnimationClip> {
        &self.clip
    }

    /// Index of the current frame.
    pub fn frame_index(&self) -> usize {
        self.frame
    }

    /// The current frame.
    pub fn frame(&self) -> &AnimationFrame {
        &self.clip.frames[self.frame]
    }

    /// Texture pixels of the current frame.
    pub fn region(&self) -> TextureRegion {
        self.frame().region
    }

    /// Whether a non-looping clip has played to its end. Looping clips never finish.
    pub fn finished(&self) -> bool {
        self.finished
    }

    /// Playback speed multiplier; 1 is normal, 0 pauses.
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// Sets the playback speed multiplier.
    pub fn set_speed(&mut self, speed: f32) -> Result<(), AnimationError> {
        if !speed.is_finite() || speed < 0.0 {
            return Err(AnimationError::InvalidSpeed);
        }
        self.speed = speed;
        Ok(())
    }

    /// Time into the clip, measured in the clip's own (unscaled) seconds.
    pub fn clip_time(&self) -> f64 {
        self.clip.time_before(self.frame) + self.in_frame
    }

    /// Fraction of the clip played, from 0 up to 1 (1 once finished).
    pub fn normalized_time(&self) -> f64 {
        (self.clip_time() / self.clip.total).clamp(0.0, 1.0)
    }

    /// Restarts the clip from its first frame.
    pub fn restart(&mut self) {
        self.frame = 0;
        self.in_frame = 0.0;
        self.finished = false;
        self.announced = false;
    }

    /// Switches clips. With `keep_progress`, the new clip starts at the same
    /// fraction of its length, which keeps a walk cycle smooth when the
    /// direction changes. Otherwise it restarts.
    pub fn set_clip(&mut self, clip: Arc<AnimationClip>, keep_progress: bool) {
        let fraction = self.normalized_time();
        self.clip = clip;
        self.restart();
        if keep_progress {
            self.frame = self.clip.frame_at_normalized(fraction.min(0.999_999));
            self.in_frame =
                (fraction * self.clip.total - self.clip.time_before(self.frame)).max(0.0);
            // Frame events were already announced by the previous clip.
            self.announced = true;
        }
    }

    /// Advances playback and returns the events that occurred, in order.
    pub fn update(&mut self, delta: Duration) -> Vec<AnimationEvent> {
        let mut events = Vec::new();
        if !self.announced {
            self.announced = true;
            self.push_frame_events(&mut events);
        }
        if self.finished {
            return events;
        }
        let mut advance = delta.as_secs_f64() * f64::from(self.speed);
        if self.clip.looping && advance >= self.clip.total {
            // Skip whole loops at once so huge deltas cannot spin; one Looped event is reported.
            advance %= self.clip.total;
            events.push(AnimationEvent::Looped);
        }
        self.in_frame += advance;
        loop {
            let duration = self.clip.frames[self.frame].duration.as_secs_f64();
            if self.in_frame < duration {
                break;
            }
            self.in_frame -= duration;
            if self.frame + 1 < self.clip.frames.len() {
                self.frame += 1;
            } else if self.clip.looping {
                self.frame = 0;
                events.push(AnimationEvent::Looped);
            } else {
                self.in_frame = duration;
                self.finished = true;
                events.push(AnimationEvent::Finished);
                break;
            }
            self.push_frame_events(&mut events);
        }
        events
    }

    fn push_frame_events(&self, events: &mut Vec<AnimationEvent>) {
        for name in &self.frame().events {
            events.push(AnimationEvent::Frame {
                frame: self.frame,
                name: name.clone(),
            });
        }
    }
}

#[cfg(test)]
mod tests;
