//! Opt-in 2D light descriptions and day-night ambient interpolation.

use std::time::Duration;

use crate::{Component, ObjectError, Vec2, World};

#[cfg(test)]
mod tests;

/// Maximum point lights in one lightmap.
pub const MAX_POINT_LIGHTS: usize = 16;
/// Maximum axis-aligned shadow blockers in one lightmap.
pub const MAX_LIGHT_OCCLUDERS: usize = 32;

/// Invalid lighting data or an entity that cannot be resolved.
#[derive(Debug, thiserror::Error)]
pub enum LightingError {
    /// A lighting parameter is not finite or is outside its supported range.
    #[error("invalid lighting setting: {0}")]
    Invalid(&'static str),
    /// The frame contains more lights or occluders than the renderer supports.
    #[error("too many {0}")]
    Limit(&'static str),
    /// A light entity's world transform could not be calculated.
    #[error(transparent)]
    Object(#[from] ObjectError),
    /// Querying entity components failed.
    #[error(transparent)]
    Ecs(#[from] crate::EcsError),
}

fn valid_color(color: [f32; 3]) -> bool {
    color
        .iter()
        .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
}

/// Smooth deterministic brightness modulation for a light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightFlicker {
    /// Brightness variation from zero to one.
    pub amount: f32,
    /// Oscillations per second.
    pub frequency: f32,
    /// Phase offset in cycles.
    pub phase: f32,
}

/// A point light component; its entity transform gives its world position.
#[derive(Debug, Clone, PartialEq)]
pub struct PointLight {
    /// Light radius in world units.
    pub radius: f32,
    /// Center brightness, from zero to 16.
    pub intensity: f32,
    /// Linear RGB light color, from zero to one.
    pub color: [f32; 3],
    /// Whether this light is blocked by submitted occluders.
    pub shadows: bool,
    /// Optional time-varying brightness.
    pub flicker: Option<LightFlicker>,
}

impl Component for PointLight {}

impl PointLight {
    fn validate(&self) -> Result<(), LightingError> {
        if !self.radius.is_finite()
            || self.radius <= 0.0
            || !self.intensity.is_finite()
            || !(0.0..=16.0).contains(&self.intensity)
            || !valid_color(self.color)
        {
            return Err(LightingError::Invalid("point light"));
        }
        if let Some(flicker) = self.flicker
            && (!flicker.amount.is_finite()
                || !(0.0..=1.0).contains(&flicker.amount)
                || !flicker.frequency.is_finite()
                || flicker.frequency < 0.0
                || !flicker.phase.is_finite())
        {
            return Err(LightingError::Invalid("light flicker"));
        }
        Ok(())
    }

    fn brightness(&self, time: Duration) -> f32 {
        self.flicker.map_or(self.intensity, |flicker| {
            let cycles = (time.as_secs_f64() * f64::from(flicker.frequency)
                + f64::from(flicker.phase))
            .rem_euclid(1.0);
            let wave = (cycles * std::f64::consts::TAU).sin() as f32;
            self.intensity * (1.0 - flicker.amount * (0.5 + 0.5 * wave))
        })
    }
}

/// One submitted light with a world-space position and sampled brightness.
#[derive(Debug, Clone, PartialEq)]
pub struct LightSource {
    /// World-space center.
    pub position: Vec2,
    /// Light configuration.
    pub light: PointLight,
    /// Time used to evaluate flickering.
    pub time: Duration,
}

/// Axis-aligned world-space shadow blocker.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LightOccluder {
    /// Lower-left corner.
    pub min: Vec2,
    /// Upper-right corner.
    pub max: Vec2,
}

/// Lighting submitted for a single render frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Lighting {
    ambient: [f32; 3],
    lights: Vec<LightSource>,
    occluders: Vec<LightOccluder>,
}

impl Lighting {
    /// Creates a lightmap with the given linear RGB ambient brightness.
    pub fn new(ambient: [f32; 3]) -> Result<Self, LightingError> {
        if !valid_color(ambient) {
            return Err(LightingError::Invalid("ambient color"));
        }
        Ok(Self {
            ambient,
            lights: Vec::new(),
            occluders: Vec::new(),
        })
    }

    /// Ambient RGB brightness.
    pub fn ambient(&self) -> [f32; 3] {
        self.ambient
    }
    /// Submitted lights in order.
    pub fn lights(&self) -> &[LightSource] {
        &self.lights
    }
    /// Submitted shadow blockers.
    pub fn occluders(&self) -> &[LightOccluder] {
        &self.occluders
    }

    /// Adds one validated point light.
    pub fn add_light(&mut self, source: LightSource) -> Result<(), LightingError> {
        source.light.validate()?;
        if !source.position.is_finite() {
            return Err(LightingError::Invalid("light position"));
        }
        if self.lights.len() == MAX_POINT_LIGHTS {
            return Err(LightingError::Limit("point lights"));
        }
        self.lights.push(source);
        Ok(())
    }

    /// Adds one axis-aligned blocker used by shadow-casting lights.
    pub fn add_occluder(&mut self, occluder: LightOccluder) -> Result<(), LightingError> {
        if !occluder.min.is_finite()
            || !occluder.max.is_finite()
            || !occluder.min.cmplt(occluder.max).all()
            || !(occluder.max - occluder.min).is_finite()
        {
            return Err(LightingError::Invalid("shadow occluder"));
        }
        if self.occluders.len() == MAX_LIGHT_OCCLUDERS {
            return Err(LightingError::Limit("light occluders"));
        }
        self.occluders.push(occluder);
        Ok(())
    }

    /// Collects point light components at their entities' world positions.
    /// Collection is atomic if an invalid light or transform is encountered.
    pub fn add_world_lights(&mut self, world: &World, time: Duration) -> Result<(), LightingError> {
        let mut sources = Vec::new();
        world.query::<&PointLight>(|entity, light| sources.push((entity, light.clone())))?;
        let mut staged = self.clone();
        for (entity, light) in sources {
            let position = world.world_transform(entity)?.w_axis.truncate().truncate();
            staged.add_light(LightSource {
                position,
                light,
                time,
            })?;
        }
        *self = staged;
        Ok(())
    }

    pub(crate) fn sampled_lights(
        &self,
    ) -> impl Iterator<Item = (Vec2, f32, f32, [f32; 3], bool)> + '_ {
        self.lights.iter().map(|source| {
            (
                source.position,
                source.light.radius,
                source.light.brightness(source.time),
                source.light.color,
                source.light.shadows,
            )
        })
    }
}

/// A time-of-day ambient color key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmbientKey {
    /// Minute of day in the range 0 through 1439.
    pub minute: u16,
    /// Linear RGB ambient brightness.
    pub color: [f32; 3],
}

/// Wraparound interpolation between day-night ambient keys.
#[derive(Debug, Clone)]
pub struct DayNightLighting {
    keys: Vec<AmbientKey>,
}

impl DayNightLighting {
    /// Keys must be nonempty and have unique minutes.
    pub fn new(mut keys: Vec<AmbientKey>) -> Result<Self, LightingError> {
        if keys.is_empty()
            || keys
                .iter()
                .any(|key| key.minute >= 1440 || !valid_color(key.color))
        {
            return Err(LightingError::Invalid("day-night keys"));
        }
        keys.sort_by_key(|key| key.minute);
        if keys.windows(2).any(|pair| pair[0].minute == pair[1].minute) {
            return Err(LightingError::Invalid("duplicate day-night key"));
        }
        Ok(Self { keys })
    }

    /// Samples ambient brightness at a fractional minute of day.
    pub fn sample(&self, minute: f32) -> Result<[f32; 3], LightingError> {
        if !minute.is_finite() || !(0.0..1440.0).contains(&minute) {
            return Err(LightingError::Invalid("minute of day"));
        }
        let next = self
            .keys
            .partition_point(|key| f32::from(key.minute) <= minute);
        let before = self.keys[(next + self.keys.len() - 1) % self.keys.len()];
        let after = self.keys[next % self.keys.len()];
        let start = f32::from(before.minute);
        let end = f32::from(after.minute)
            + if next == self.keys.len() || before.minute >= after.minute {
                1440.0
            } else {
                0.0
            };
        let at = minute + if minute < start { 1440.0 } else { 0.0 };
        let t = (at - start) / (end - start);
        Ok(std::array::from_fn(|i| {
            before.color[i] + (after.color[i] - before.color[i]) * t
        }))
    }
}
