use std::collections::BTreeMap;

use super::{Audio, AudioChannel, AudioError, AudioOptions, AudioPosition, Sound};
use crate::{
    AnimationEvent, AssetManager, Component, Entity, EntityAnimationEvent, EventCursor, Handle,
    SystemResult, Tilemap, TilemapError, Vec2, World,
};

/// A named sound with one or more randomly selected variants.
#[derive(Debug, Clone)]
pub struct SoundCue {
    /// Loaded sound handles; at least one is required.
    pub variants: Vec<Handle<Sound>>,
    /// Channel used by this cue.
    pub channel: AudioChannel,
    /// Per-instance gain in the range 0 to 1.
    pub volume: f32,
    /// Range used when an event supplies a position.
    pub max_distance: f32,
}

/// Sound definitions and a deterministic variant selector.
#[derive(Debug, Clone)]
pub struct SoundCues {
    cues: BTreeMap<String, SoundCue>,
    rng: u64,
}

impl Default for SoundCues {
    fn default() -> Self {
        Self::new(1)
    }
}

impl SoundCues {
    /// Creates a registry with a reproducible random seed.
    pub fn new(seed: u64) -> Self {
        Self {
            cues: BTreeMap::new(),
            rng: seed,
        }
    }

    /// Registers a cue. Existing names are not replaced.
    pub fn register(&mut self, name: &str, cue: SoundCue) -> Result<(), AudioError> {
        if name.trim().is_empty()
            || cue.variants.is_empty()
            || !cue.volume.is_finite()
            || !(0.0..=1.0).contains(&cue.volume)
            || !cue.max_distance.is_finite()
            || cue.max_distance <= 0.0
        {
            return Err(AudioError::Invalid("sound cue"));
        }
        if self.cues.contains_key(name) {
            return Err(AudioError::DuplicateCue(name.into()));
        }
        self.cues.insert(name.into(), cue);
        Ok(())
    }

    /// Whether a cue is registered.
    pub fn contains(&self, name: &str) -> bool {
        self.cues.contains_key(name)
    }

    fn select(&mut self, name: &str) -> Result<(Handle<Sound>, AudioOptions), AudioError> {
        let cue = self
            .cues
            .get(name)
            .ok_or_else(|| AudioError::UnknownCue(name.into()))?;
        // SplitMix64 has a valid sequence even when the seed is zero.
        self.rng = self.rng.wrapping_add(0x9e3779b97f4a7c15);
        let mut value = self.rng;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
        value ^= value >> 31;
        let index = ((u128::from(value) * cue.variants.len() as u128) >> 64) as usize;
        Ok((
            cue.variants[index].clone(),
            AudioOptions {
                channel: cue.channel,
                volume: cue.volume,
                ..AudioOptions::default()
            },
        ))
    }

    /// Plays a named cue, optionally at a world position.
    pub fn play(
        &mut self,
        audio: &mut Audio,
        assets: &AssetManager,
        name: &str,
        position: Option<Vec2>,
    ) -> Result<super::PlaybackId, AudioError> {
        let (handle, mut options) = self.select(name)?;
        if let Some(emitter) = position {
            options.position = Some(AudioPosition {
                emitter,
                max_distance: self.cues[name].max_distance,
            });
        }
        audio.play(assets, &handle, options)
    }
}

/// Requests a cue from gameplay, UI, or another engine system.
#[derive(Debug, Clone)]
pub struct SoundEvent {
    /// Registered cue name.
    pub cue: String,
    /// Optional world-space emitter location.
    pub position: Option<Vec2>,
}

/// Surface tag used when an animation raises a `footstep` frame event.
/// The corresponding cue is named `footstep.<surface>`.
#[derive(Debug, Clone)]
pub struct FootstepSurface(pub String);
impl Component for FootstepSurface {}

/// Reads a tile's string `footstep` metadata at a world position.
pub fn terrain_footstep(
    map: &Tilemap,
    layer: usize,
    position: Vec2,
) -> Result<Option<&str>, AudioError> {
    let coord = map
        .grid()
        .world_to_grid(position)
        .map_err(TilemapError::from)?;
    let Some(tile) = map.tile(layer, coord)? else {
        return Ok(None);
    };
    let definition = map
        .tileset()
        .get(tile)
        .ok_or(TilemapError::UnknownTile(tile))?;
    match definition.properties.metadata.get("footstep") {
        None => Ok(None),
        Some(value) => value
            .as_str()
            .filter(|name| !name.trim().is_empty())
            .map(Some)
            .ok_or(AudioError::Invalid(
                "tile footstep metadata must be a nonempty string",
            )),
    }
}

/// Updates an entity's footstep surface from the tile beneath it.
/// An empty tile or missing metadata removes the override.
pub fn update_footstep_surface(
    world: &mut World,
    map: &Tilemap,
    layer: usize,
    entity: Entity,
) -> Result<(), AudioError> {
    let position = world.world_transform(entity)?.w_axis.truncate().truncate();
    match terrain_footstep(map, layer, position)? {
        Some(surface) => {
            world.insert(entity, FootstepSurface(surface.to_owned()))?;
        }
        None => {
            world.remove::<FootstepSurface>(entity)?;
        }
    }
    Ok(())
}

pub(super) fn dispatch(
    world: &World,
    events: &mut EventCursor<SoundEvent>,
    animations: &mut EventCursor<EntityAnimationEvent>,
) -> SystemResult {
    let requests: Vec<_> = world
        .events::<SoundEvent>()?
        .read(events)
        .cloned()
        .collect();
    let animation_events: Vec<_> = world
        .events::<EntityAnimationEvent>()?
        .read(animations)
        .cloned()
        .collect();
    let mut cues = world.resource_mut::<SoundCues>()?;
    let assets = world.resource::<AssetManager>()?;
    let mut audio = world.resource_mut::<Audio>()?;
    for request in requests {
        cues.play(&mut audio, &assets, &request.cue, request.position)?;
    }
    for event in animation_events {
        if let AnimationEvent::Frame { name, .. } = event.event {
            let cue = if name == "footstep" {
                world
                    .get::<FootstepSurface>(event.entity)
                    .map(|surface| format!("footstep.{}", surface.0))
                    .unwrap_or(name)
            } else {
                name
            };
            // Animation events may serve non-audio purposes; only configured names play.
            if cues.contains(&cue) {
                let position = world
                    .world_transform(event.entity)?
                    .w_axis
                    .truncate()
                    .truncate();
                cues.play(&mut audio, &assets, &cue, Some(position))?;
            }
        }
    }
    Ok(())
}
