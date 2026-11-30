//! Loading animation sets from TOML files.
//!
//! ```toml
//! image = "player.png"        # relative to this file
//! frame_size = [16, 16]       # pixels per cell
//!
//! [states.walk]
//! priority = 1                # default 0
//! looping = true              # default true
//! frame_duration = 0.1        # seconds, default 0.1
//! speed = 1.0                 # default 1.0
//! next = "idle"               # state entered when a non-looping clip ends
//!
//! [states.walk.directions]
//! # A frame is a [column, row] cell, or a table with its own duration and events.
//! down = [[1, 0], { cell = [2, 0], duration = 0.2, events = ["footstep"] }]
//! left = [[1, 2], [2, 2]]
//! ```

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;

use super::{AnimationClip, AnimationError, AnimationFrame, AnimationSet, AnimationState};
use crate::assets::{DirectSources, SourceFiles};
use crate::{Direction, TextureRegion};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileDefinition {
    image: String,
    frame_size: [u32; 2],
    states: BTreeMap<String, StateDefinition>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateDefinition {
    #[serde(default)]
    priority: i32,
    #[serde(default = "default_looping")]
    looping: bool,
    #[serde(default = "default_frame_duration")]
    frame_duration: f32,
    #[serde(default = "default_speed")]
    speed: f32,
    next: Option<String>,
    directions: BTreeMap<Direction, Vec<FrameDefinition>>,
}

fn default_looping() -> bool {
    true
}

fn default_frame_duration() -> f32 {
    0.1
}

fn default_speed() -> f32 {
    1.0
}

// `untagged` lets Serde try each shape in turn: a bare [col, row] pair first,
// then a table with extra settings.
#[derive(Deserialize)]
#[serde(untagged)]
enum FrameDefinition {
    Cell([u32; 2]),
    Detailed {
        cell: [u32; 2],
        duration: Option<f32>,
        #[serde(default)]
        events: Vec<String>,
    },
}

impl AnimationSet {
    /// Loads an animation set from a TOML file. The image path is resolved
    /// relative to the file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, AnimationError> {
        Self::load_with(path.as_ref(), &mut DirectSources)
    }

    // `sources` decides how the image is loaded, so the asset manager can share textures.
    pub(crate) fn load_with(
        path: &Path,
        sources: &mut dyn SourceFiles,
    ) -> Result<Self, AnimationError> {
        let contents = std::fs::read_to_string(path).map_err(|source| AnimationError::Read {
            path: path.to_owned(),
            source,
        })?;
        let definition: FileDefinition =
            toml::from_str(&contents).map_err(|source| AnimationError::Parse {
                path: path.to_owned(),
                source: Box::new(source),
            })?;
        let invalid = |reason: String| AnimationError::InvalidFile {
            path: path.to_owned(),
            reason,
        };
        let [width, height] = definition.frame_size;
        if width == 0 || height == 0 {
            return Err(invalid("frame_size must be positive".to_owned()));
        }

        let image = path
            .parent()
            .unwrap_or(Path::new(""))
            .join(&definition.image);
        let mut set = AnimationSet::new(sources.texture(&image)?);
        for (name, state) in definition.states {
            let seconds = |value: f32| {
                Duration::try_from_secs_f32(value)
                    .map_err(|_| invalid(format!("state {name:?} has an invalid duration")))
            };
            let mut animation_state = AnimationState::new(state.priority);
            animation_state.speed = state.speed;
            animation_state.next = state.next;
            for (direction, frames) in state.directions {
                let mut built = Vec::with_capacity(frames.len());
                for frame in frames {
                    let (cell, duration, events) = match frame {
                        FrameDefinition::Cell(cell) => (cell, state.frame_duration, Vec::new()),
                        FrameDefinition::Detailed {
                            cell,
                            duration,
                            events,
                        } => (cell, duration.unwrap_or(state.frame_duration), events),
                    };
                    let x = cell[0].checked_mul(width);
                    let y = cell[1].checked_mul(height);
                    let (Some(x), Some(y)) = (x, y) else {
                        return Err(invalid(format!("state {name:?} has a cell out of range")));
                    };
                    let mut frame = AnimationFrame::new(
                        TextureRegion {
                            x,
                            y,
                            width,
                            height,
                        },
                        seconds(duration)?,
                    );
                    frame.events = events;
                    built.push(frame);
                }
                let clip = AnimationClip::new(built, state.looping)
                    .map_err(|error| invalid(format!("state {name:?} {direction:?}: {error}")))?;
                animation_state = animation_state.with_clip(direction, clip);
            }
            set.add_state(name, animation_state)?;
        }
        set.validate()?;
        log::debug!("Loaded animation set from {}", path.display());
        Ok(set)
    }

    /// Loads a set and wraps it in an [`Arc`] so controllers and layers can share it.
    pub fn load_shared(path: impl AsRef<Path>) -> Result<Arc<Self>, AnimationError> {
        Self::load(path).map(Arc::new)
    }
}
