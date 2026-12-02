use std::time::Duration;

use super::EffectsError;
use crate::{
    Camera2d, DrawOptions, Fonts, Rectangle, RenderScene, RenderSpace, Sprite, TextLayoutOptions,
    TextStyle, Vec2,
};

/// Interpolation curves for time-based effects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Easing {
    /// Constant speed.
    Linear,
    /// Starts slowly.
    EaseIn,
    /// Ends slowly.
    EaseOut,
    /// Starts and ends slowly.
    EaseInOut,
}

impl Easing {
    /// Evaluates a curve, clamping finite input to the range zero to one.
    pub fn sample(self, progress: f32) -> Result<f32, EffectsError> {
        if !progress.is_finite() {
            return Err(EffectsError::Invalid("easing progress"));
        }
        let t = progress.clamp(0.0, 1.0);
        Ok(match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),
        })
    }
}

/// A finite scalar animation that stays at its final value when complete.
#[derive(Debug, Clone)]
pub struct Tween {
    from: f32,
    to: f32,
    duration: Duration,
    elapsed: Duration,
    easing: Easing,
}

impl Tween {
    /// Creates a tween with a positive duration and finite endpoints.
    pub fn new(
        from: f32,
        to: f32,
        duration: Duration,
        easing: Easing,
    ) -> Result<Self, EffectsError> {
        if !from.is_finite() || !to.is_finite() || duration.is_zero() {
            return Err(EffectsError::Invalid("tween"));
        }
        Ok(Self {
            from,
            to,
            duration,
            elapsed: Duration::ZERO,
            easing,
        })
    }
    /// Advances the tween and returns its current value.
    pub fn update(&mut self, delta: Duration) -> f32 {
        self.elapsed = self.elapsed.saturating_add(delta).min(self.duration);
        self.value()
    }
    /// Current interpolated value.
    pub fn value(&self) -> f32 {
        let t = (self.elapsed.as_secs_f64() / self.duration.as_secs_f64()) as f32;
        let t = self
            .easing
            .sample(t)
            .expect("elapsed time gives finite progress");
        // f64 intermediate avoids overflow for opposite, finite f32 endpoints.
        (f64::from(self.from) + (f64::from(self.to) - f64::from(self.from)) * f64::from(t)) as f32
    }
    /// Whether the tween has reached its end.
    pub fn finished(&self) -> bool {
        self.elapsed == self.duration
    }
}

/// Deterministic decaying camera shake. Apply it to an unmodified base camera.
#[derive(Debug, Clone)]
pub struct CameraShake {
    strength: f32,
    frequency: f32,
    duration: Duration,
    elapsed: Duration,
    phase: f32,
}

impl CameraShake {
    /// Creates a shake in world units.
    pub fn new(
        strength: f32,
        frequency: f32,
        duration: Duration,
        phase: f32,
    ) -> Result<Self, EffectsError> {
        if !strength.is_finite()
            || strength < 0.0
            || !frequency.is_finite()
            || frequency < 0.0
            || !phase.is_finite()
            || duration.is_zero()
        {
            return Err(EffectsError::Invalid("camera shake"));
        }
        Ok(Self {
            strength,
            frequency,
            duration,
            elapsed: Duration::ZERO,
            phase,
        })
    }
    /// Advances the shake.
    pub fn update(&mut self, delta: Duration) {
        self.elapsed = self.elapsed.saturating_add(delta).min(self.duration);
    }
    /// Whether the shake is complete.
    pub fn finished(&self) -> bool {
        self.elapsed == self.duration
    }
    /// Returns a shaken clone without accumulating offsets into the base camera.
    pub fn apply(&self, camera: &Camera2d) -> Result<Camera2d, EffectsError> {
        let envelope = 1.0 - (self.elapsed.as_secs_f64() / self.duration.as_secs_f64()) as f32;
        let phase = (self.elapsed.as_secs_f64() * f64::from(self.frequency)
            + f64::from(self.phase))
        .rem_euclid(1.0)
            * std::f64::consts::TAU;
        let offset =
            Vec2::new(phase.sin() as f32, (phase * 1.37).cos() as f32) * self.strength * envelope;
        let mut result = camera.clone();
        result.set_position(camera.position() + offset)?;
        Ok(result)
    }
}

/// Temporarily tints a sprite and restores its original tint when finished.
#[derive(Debug, Clone)]
pub struct SpriteFlash {
    color: [f32; 3],
    duration: Duration,
    elapsed: Duration,
}

impl SpriteFlash {
    /// Creates a flash with a finite RGB color in the range zero to one.
    pub fn new(color: [f32; 3], duration: Duration) -> Result<Self, EffectsError> {
        if duration.is_zero()
            || color
                .iter()
                .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
        {
            return Err(EffectsError::Invalid("sprite flash"));
        }
        Ok(Self {
            color,
            duration,
            elapsed: Duration::ZERO,
        })
    }
    /// Advances the flash.
    pub fn update(&mut self, delta: Duration) {
        self.elapsed = self.elapsed.saturating_add(delta).min(self.duration);
    }
    /// Returns a tinted copy; the source sprite is not modified.
    pub fn apply(&self, sprite: &Sprite) -> Sprite {
        let mut result = sprite.clone();
        let strength = 1.0 - (self.elapsed.as_secs_f64() / self.duration.as_secs_f64()) as f32;
        for (index, color) in result.tint.iter_mut().enumerate() {
            *color += (self.color[index] - *color) * strength;
        }
        result
    }
    /// Whether the flash is complete.
    pub fn finished(&self) -> bool {
        self.elapsed == self.duration
    }
}

/// A drifting label that fades out over a fixed lifetime.
#[derive(Debug, Clone)]
pub struct FloatingText {
    content: String,
    position: Vec2,
    velocity: Vec2,
    style: TextStyle,
    duration: Duration,
    elapsed: Duration,
}

impl FloatingText {
    /// Creates floating text at a world-space position.
    pub fn new(
        content: impl Into<String>,
        position: Vec2,
        velocity: Vec2,
        style: TextStyle,
        duration: Duration,
    ) -> Result<Self, EffectsError> {
        if !position.is_finite() || !velocity.is_finite() || duration.is_zero() {
            return Err(EffectsError::Invalid("floating text"));
        }
        Ok(Self {
            content: content.into(),
            position,
            velocity,
            style,
            duration,
            elapsed: Duration::ZERO,
        })
    }
    /// Advances the label.
    pub fn update(&mut self, delta: Duration) {
        self.elapsed = self.elapsed.saturating_add(delta).min(self.duration);
    }
    /// Whether the label expired.
    pub fn finished(&self) -> bool {
        self.elapsed == self.duration
    }
    /// Draws the current label using the existing font system.
    pub fn draw(
        &self,
        fonts: &mut Fonts,
        scene: &mut RenderScene,
        options: DrawOptions,
    ) -> Result<(), EffectsError> {
        if self.finished() {
            return Ok(());
        }
        let position = self.position + self.velocity * self.elapsed.as_secs_f32();
        if !position.is_finite() {
            return Err(EffectsError::Invalid("floating text position overflow"));
        }
        let alpha = 1.0 - (self.elapsed.as_secs_f64() / self.duration.as_secs_f64()) as f32;
        let mut style = self.style.clone();
        style.color[3] *= alpha;
        if let Some(shadow) = &mut style.shadow {
            shadow.color[3] *= alpha;
        }
        if let Some(outline) = &mut style.outline {
            outline.color[3] *= alpha;
        }
        fonts.draw_text(
            scene,
            &self.content,
            &style,
            &TextLayoutOptions::default(),
            position.to_array(),
            options,
        )?;
        Ok(())
    }
}

/// Full-screen colored overlay, suitable for fog, flashes and fades.
#[derive(Debug, Clone)]
pub struct ScreenOverlay {
    color: [f32; 3],
    opacity: Tween,
    layer: i32,
}

impl ScreenOverlay {
    /// Fades between two opacities on a screen-space layer.
    pub fn new(
        color: [f32; 3],
        from: f32,
        to: f32,
        duration: Duration,
        easing: Easing,
        layer: i32,
    ) -> Result<Self, EffectsError> {
        if color
            .iter()
            .any(|value| !value.is_finite() || !(0.0..=1.0).contains(value))
            || !from.is_finite()
            || !(0.0..=1.0).contains(&from)
            || !to.is_finite()
            || !(0.0..=1.0).contains(&to)
        {
            return Err(EffectsError::Invalid("overlay color or opacity"));
        }
        Ok(Self {
            color,
            opacity: Tween::new(from, to, duration, easing)?,
            layer,
        })
    }
    /// Advances the overlay opacity.
    pub fn update(&mut self, delta: Duration) {
        self.opacity.update(delta);
    }
    /// Whether its transition completed.
    pub fn finished(&self) -> bool {
        self.opacity.finished()
    }
    /// Submits the overlay across the camera's virtual screen, or NDC without a camera.
    pub fn draw(&self, scene: &mut RenderScene) -> Result<(), EffectsError> {
        let (position, size) = match scene.camera() {
            Some(camera) => {
                let [w, h] = camera.resolution();
                ([w as f32 * 0.5, h as f32 * 0.5], [w as f32, h as f32])
            }
            None => ([0.0, 0.0], [2.0, 2.0]),
        };
        scene.draw_filled_rectangle(
            Rectangle {
                position,
                size,
                rotation: 0.0,
            },
            [
                self.color[0],
                self.color[1],
                self.color[2],
                self.opacity.value(),
            ],
            DrawOptions {
                layer: self.layer,
                space: RenderSpace::Screen,
                ..DrawOptions::default()
            },
        )?;
        Ok(())
    }
}

/// Oscillating environmental movement, such as wind moving foliage.
#[derive(Debug, Clone, Copy)]
pub struct EnvironmentalMotion {
    /// Maximum displacement in world units.
    pub amplitude: Vec2,
    /// Oscillations per second.
    pub frequency: f32,
    /// Phase in cycles.
    pub phase: f32,
}

impl EnvironmentalMotion {
    /// Computes an offset at `time` without accumulating drift.
    pub fn offset(self, time: Duration) -> Result<Vec2, EffectsError> {
        if !self.amplitude.is_finite()
            || !self.frequency.is_finite()
            || self.frequency < 0.0
            || !self.phase.is_finite()
        {
            return Err(EffectsError::Invalid("environmental motion"));
        }
        let phase = (time.as_secs_f64() * f64::from(self.frequency) + f64::from(self.phase))
            .rem_euclid(1.0)
            * std::f64::consts::TAU;
        Ok(self.amplitude * phase.sin() as f32)
    }
}
