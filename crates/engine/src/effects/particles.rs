use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::EffectsError;
use crate::{
    Asset, AssetError, AssetLoader, DrawOptions, LoadContext, Rectangle, RenderScene, Vec2,
};

/// Data-driven emitter settings. Ranges are inclusive minimum and maximum.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmitterDefinition {
    /// Maximum simultaneously alive particles, at most 65,536.
    pub capacity: usize,
    /// Spawn rate in particles per second.
    pub rate: f32,
    /// Lifetime range in seconds.
    pub lifetime: [f32; 2],
    /// Minimum and maximum initial velocity, in world units per second.
    pub velocity_min: [f32; 2],
    /// Maximum initial velocity.
    pub velocity_max: [f32; 2],
    /// Half-size of the box around the emitter used to randomize spawn positions.
    pub spawn_extent: [f32; 2],
    /// Acceleration in world units per second squared.
    pub acceleration: [f32; 2],
    /// Particle size at birth and death.
    pub size: [f32; 2],
    /// RGBA color at birth.
    pub color_start: [f32; 4],
    /// RGBA color at death.
    pub color_end: [f32; 4],
}

impl Asset for EmitterDefinition {}

/// Loads validated TOML emitter definitions through the asset manager.
#[derive(Debug, Default)]
pub struct EmitterLoader;

impl AssetLoader for EmitterLoader {
    type Asset = EmitterDefinition;

    fn load(&self, context: &mut LoadContext) -> Result<Self::Asset, AssetError> {
        let path = context.path();
        let text = context.read_to_string(&path)?;
        let definition: EmitterDefinition =
            toml::from_str(&text).map_err(|error| AssetError::Data {
                path: path.clone(),
                message: error.to_string(),
            })?;
        definition.validate().map_err(|error| AssetError::Data {
            path,
            message: error.to_string(),
        })?;
        Ok(definition)
    }
}

impl EmitterDefinition {
    /// Loads and validates an emitter definition from TOML.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, EffectsError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| EffectsError::Read {
            path: path.into(),
            source,
        })?;
        let definition: Self = toml::from_str(&text).map_err(|source| EffectsError::Parse {
            path: path.into(),
            source: Box::new(source),
        })?;
        definition.validate()?;
        Ok(definition)
    }

    /// Validates all values before allocating or simulating.
    pub fn validate(&self) -> Result<(), EffectsError> {
        let finite = |values: &[f32]| values.iter().all(|value| value.is_finite());
        let color = |values: &[f32]| {
            values
                .iter()
                .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
        };
        if self.capacity == 0
            || self.capacity > 65_536
            || !self.rate.is_finite()
            || self.rate < 0.0
            || !finite(&self.lifetime)
            || self.lifetime[0] <= 0.0
            || self.lifetime[0] > self.lifetime[1]
            || !finite(&self.velocity_min)
            || !finite(&self.velocity_max)
            || self
                .velocity_min
                .iter()
                .zip(self.velocity_max)
                .any(|(min, max)| *min > max)
            || !finite(&self.spawn_extent)
            || self.spawn_extent.iter().any(|value| *value < 0.0)
            || !finite(&self.acceleration)
            || !finite(&self.size)
            || self.size.iter().any(|value| *value <= 0.0)
            || !color(&self.color_start)
            || !color(&self.color_end)
        {
            return Err(EffectsError::Invalid("emitter definition"));
        }
        Ok(())
    }

    /// A downward, wind-influenced rain emitter.
    pub fn rain() -> Self {
        Self {
            capacity: 512,
            rate: 100.0,
            lifetime: [0.8, 1.2],
            velocity_min: [-10.0, -180.0],
            velocity_max: [10.0, -140.0],
            spawn_extent: [120.0, 10.0],
            acceleration: [0.0, 0.0],
            size: [2.0, 1.0],
            color_start: [0.65, 0.75, 1.0, 0.8],
            color_end: [0.65, 0.75, 1.0, 0.0],
        }
    }

    /// A slower, drifting snow emitter.
    pub fn snow() -> Self {
        Self {
            capacity: 512,
            rate: 30.0,
            lifetime: [3.0, 5.0],
            velocity_min: [-8.0, -30.0],
            velocity_max: [8.0, -15.0],
            spawn_extent: [120.0, 10.0],
            acceleration: [0.0, 0.0],
            size: [2.0, 3.0],
            color_start: [1.0, 1.0, 1.0, 0.9],
            color_end: [1.0, 1.0, 1.0, 0.0],
        }
    }
}

/// One living particle.
#[derive(Debug, Clone, PartialEq)]
pub struct Particle {
    /// World-space position.
    pub position: Vec2,
    /// Current velocity.
    pub velocity: Vec2,
    /// Elapsed lifetime in seconds.
    pub age: f32,
    /// Total lifetime in seconds.
    pub lifetime: f32,
}

/// A bounded reusable particle pool with deterministic random sampling.
#[derive(Debug, Clone)]
pub struct ParticleEmitter {
    definition: EmitterDefinition,
    position: Vec2,
    wind: Vec2,
    pool: Vec<Option<Particle>>,
    fraction: f64,
    random: u64,
}

impl crate::Component for ParticleEmitter {}

impl ParticleEmitter {
    /// Creates an empty pool. `seed` makes random properties reproducible.
    pub fn new(
        definition: EmitterDefinition,
        position: Vec2,
        seed: u64,
    ) -> Result<Self, EffectsError> {
        definition.validate()?;
        if !position.is_finite() {
            return Err(EffectsError::Invalid("emitter position"));
        }
        let mut pool = Vec::new();
        pool.try_reserve_exact(definition.capacity)?;
        pool.resize(definition.capacity, None);
        Ok(Self {
            definition,
            position,
            wind: Vec2::ZERO,
            pool,
            fraction: 0.0,
            random: seed,
        })
    }

    /// Moves the emitter; existing particles remain in world space.
    pub fn set_position(&mut self, position: Vec2) -> Result<(), EffectsError> {
        if !position.is_finite() {
            return Err(EffectsError::Invalid("emitter position"));
        }
        self.position = position;
        Ok(())
    }

    /// Sets additional wind acceleration for future simulation steps.
    pub fn set_wind(&mut self, wind: Vec2) -> Result<(), EffectsError> {
        if !wind.is_finite() {
            return Err(EffectsError::Invalid("particle wind"));
        }
        self.wind = wind;
        Ok(())
    }

    /// Iterates over living particles.
    pub fn particles(&self) -> impl Iterator<Item = &Particle> {
        self.pool.iter().flatten()
    }
    /// Number of living particles.
    pub fn len(&self) -> usize {
        self.particles().count()
    }
    /// Whether the pool has no living particles.
    pub fn is_empty(&self) -> bool {
        self.pool.iter().all(Option::is_none)
    }

    /// Spawns up to `count` particles, returning the number that fit.
    pub fn burst(&mut self, count: usize) -> Result<usize, EffectsError> {
        let mut staged = self.clone();
        let count = staged.spawn(count)?;
        *self = staged;
        Ok(count)
    }

    fn spawn(&mut self, count: usize) -> Result<usize, EffectsError> {
        let mut spawned = 0;
        for index in 0..self.pool.len() {
            if spawned == count {
                break;
            }
            if self.pool[index].is_some() {
                continue;
            }
            let x = random_range(
                &mut self.random,
                -self.definition.spawn_extent[0],
                self.definition.spawn_extent[0],
            );
            let y = random_range(
                &mut self.random,
                -self.definition.spawn_extent[1],
                self.definition.spawn_extent[1],
            );
            let velocity = Vec2::new(
                random_range(
                    &mut self.random,
                    self.definition.velocity_min[0],
                    self.definition.velocity_max[0],
                ),
                random_range(
                    &mut self.random,
                    self.definition.velocity_min[1],
                    self.definition.velocity_max[1],
                ),
            );
            let position = self.position + Vec2::new(x, y);
            if !position.is_finite() || !velocity.is_finite() {
                return Err(EffectsError::Invalid("particle arithmetic overflow"));
            }
            self.pool[index] = Some(Particle {
                position,
                velocity,
                age: 0.0,
                lifetime: random_range(
                    &mut self.random,
                    self.definition.lifetime[0],
                    self.definition.lifetime[1],
                ),
            });
            spawned += 1;
        }
        Ok(spawned)
    }

    /// Advances living particles, then spawns this step's new particles.
    /// Excess spawns are dropped when the pool is full.
    pub fn update(&mut self, delta: Duration) -> Result<(), EffectsError> {
        let mut staged = self.clone();
        let dt = delta.as_secs_f32();
        let acceleration = Vec2::from_array(staged.definition.acceleration) + staged.wind;
        if !acceleration.is_finite() {
            return Err(EffectsError::Invalid("particle acceleration overflow"));
        }
        for slot in &mut staged.pool {
            let Some(particle) = slot else {
                continue;
            };
            let age = particle.age + dt;
            if !age.is_finite() || age >= particle.lifetime {
                *slot = None;
                continue;
            }
            // Analytic integration keeps acceleration consistent across update steps.
            particle.position += particle.velocity * dt + acceleration * (0.5 * dt * dt);
            particle.velocity += acceleration * dt;
            particle.age = age;
            if !particle.position.is_finite() || !particle.velocity.is_finite() {
                return Err(EffectsError::Invalid("particle arithmetic overflow"));
            }
        }
        let requested = staged.fraction + f64::from(staged.definition.rate) * delta.as_secs_f64();
        staged.fraction = requested.fract();
        let count = requested.floor().min(staged.pool.len() as f64) as usize;
        staged.spawn(count)?;
        *self = staged;
        Ok(())
    }

    /// Submits each particle as a colored square at the requested layer.
    pub fn draw(&self, scene: &mut RenderScene, options: DrawOptions) -> Result<(), EffectsError> {
        for particle in self.particles() {
            let t = (particle.age / particle.lifetime).clamp(0.0, 1.0);
            let size =
                self.definition.size[0] + (self.definition.size[1] - self.definition.size[0]) * t;
            let color = std::array::from_fn(|i| {
                self.definition.color_start[i]
                    + (self.definition.color_end[i] - self.definition.color_start[i]) * t
            });
            scene.draw_filled_rectangle(
                Rectangle {
                    position: particle.position.to_array(),
                    size: [size; 2],
                    rotation: 0.0,
                },
                color,
                options,
            )?;
        }
        Ok(())
    }
}

fn random_range(state: &mut u64, min: f32, max: f32) -> f32 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^= value >> 31;
    let t = (value >> 40) as f64 / (1_u64 << 24) as f64;
    (f64::from(min) + (f64::from(max) - f64::from(min)) * t) as f32
}
