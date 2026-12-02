use std::time::{Duration, Instant};

/// A timing operation received a value it cannot represent.
#[derive(Debug, thiserror::Error, PartialEq)]
pub enum TimeError {
    /// Single stepping is only available while simulation is paused.
    #[error("single stepping requires a paused simulation")]
    NotPaused,
    /// Time scales must be finite and nonnegative.
    #[error("time scale must be finite and nonnegative")]
    InvalidScale,
    /// A timer needs a nonzero duration.
    #[error("timer duration must be greater than zero")]
    ZeroDuration,
    /// A time value exceeded the range supported by `Duration`.
    #[error("time value exceeds the supported duration")]
    DurationOverflow,
}

/// Maximum active real time admitted to the simulation in one frame.
pub const MAX_FRAME_DELTA: Duration = Duration::from_millis(250);
/// Duration of one fixed simulation step (approximately 60 Hz).
pub const FIXED_DELTA: Duration = Duration::from_nanos(1_000_000_000 / 60);
/// Maximum fixed simulation steps executed in one frame.
pub const MAX_FIXED_UPDATES: usize = 5;

/// Frame timing and simulation-time controls.
///
/// The engine supplies this resource to application callbacks. Changes to
/// pause or scale take effect at the start of the next frame.
#[derive(Debug, Clone)]
pub struct Time {
    start: Instant,
    last_frame: Instant,
    real_elapsed: Duration,
    real_delta: Duration,
    delta: Duration,
    elapsed: Duration,
    fixed_elapsed: Duration,
    dropped_fixed: Duration,
    paused: bool,
    step_requested: bool,
    stepped: bool,
    scale: f64,
}

impl Time {
    /// Creates a clock that started at `start`. The engine does this itself;
    /// headless simulations and tests can create their own.
    pub fn new(start: Instant) -> Self {
        Self {
            start,
            last_frame: start,
            real_elapsed: Duration::ZERO,
            real_delta: Duration::ZERO,
            delta: Duration::ZERO,
            elapsed: Duration::ZERO,
            fixed_elapsed: Duration::ZERO,
            dropped_fixed: Duration::ZERO,
            paused: false,
            step_requested: false,
            stepped: false,
            scale: 1.0,
        }
    }

    /// Wall-clock time since the engine started, including minimized time.
    pub fn real_elapsed(&self) -> Duration {
        self.real_elapsed
    }

    /// Wall-clock time since the previous frame, including minimized time.
    pub fn real_delta(&self) -> Duration {
        self.real_delta
    }

    /// Clamped, scaled simulation time admitted during this frame.
    pub fn delta(&self) -> Duration {
        self.delta
    }

    /// Total admitted simulation time, including fixed steps later dropped.
    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    /// Time actually advanced by completed fixed simulation steps.
    pub fn fixed_elapsed(&self) -> Duration {
        self.fixed_elapsed
    }

    /// Total simulation time dropped to enforce the catch-up limit.
    pub fn dropped_fixed_time(&self) -> Duration {
        self.dropped_fixed
    }

    /// Fixed simulation step duration.
    pub fn fixed_delta(&self) -> Duration {
        FIXED_DELTA
    }

    /// Instantaneous frame rate based on real frame time; zero before a frame.
    pub fn frames_per_second(&self) -> f64 {
        if self.real_delta.is_zero() {
            0.0
        } else {
            1.0 / self.real_delta.as_secs_f64()
        }
    }

    /// Whether simulation is requested to be paused.
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Pauses or resumes simulation beginning with the next frame.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if !paused {
            self.step_requested = false;
        }
    }

    /// Requests one fixed simulation step at the next frame while paused.
    /// Repeated requests before that frame coalesce into one step.
    pub fn request_step(&mut self) -> Result<(), TimeError> {
        if !self.paused {
            return Err(TimeError::NotPaused);
        }
        self.step_requested = true;
        Ok(())
    }

    /// Engine frame driver access; not intended for application code.
    #[doc(hidden)]
    pub fn stepped(&self) -> bool {
        self.stepped
    }

    /// The requested simulation-time multiplier.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// Sets the nonnegative, finite multiplier used starting next frame.
    pub fn set_scale(&mut self, scale: f64) -> Result<(), TimeError> {
        if !scale.is_finite() || scale < 0.0 {
            return Err(TimeError::InvalidScale);
        }
        self.scale = scale;
        Ok(())
    }

    /// Starts a frame at wall-clock time `now`, admitting `active_delta` of
    /// simulation time (clamped, then scaled, or zero while paused).
    ///
    /// The engine calls this once per frame; call it yourself only when
    /// driving a clock manually.
    pub fn begin_frame(&mut self, now: Instant, active_delta: Duration) -> Result<(), TimeError> {
        let real_elapsed = now.duration_since(self.start);
        let real_delta = now.duration_since(self.last_frame);
        let stepped = self.paused && self.step_requested;
        let delta = if stepped {
            FIXED_DELTA
        } else if self.paused {
            Duration::ZERO
        } else {
            Duration::try_from_secs_f64(
                active_delta.min(MAX_FRAME_DELTA).as_secs_f64() * self.scale,
            )
            .map_err(|_| TimeError::DurationOverflow)?
        };
        let elapsed = self
            .elapsed
            .checked_add(delta)
            .ok_or(TimeError::DurationOverflow)?;
        self.real_elapsed = real_elapsed;
        self.real_delta = real_delta;
        self.last_frame = now;
        self.delta = delta;
        self.elapsed = elapsed;
        self.stepped = stepped;
        self.step_requested = false;
        Ok(())
    }

    /// Engine frame driver access; called after a fixed update succeeds.
    #[doc(hidden)]
    pub fn advance_fixed(&mut self) -> Result<(), TimeError> {
        self.fixed_elapsed = self
            .fixed_elapsed
            .checked_add(FIXED_DELTA)
            .ok_or(TimeError::DurationOverflow)?;
        Ok(())
    }

    /// Engine frame driver access; records discarded fixed-step time.
    #[doc(hidden)]
    pub fn record_dropped(&mut self, dropped: Duration) -> Result<(), TimeError> {
        self.dropped_fixed = self
            .dropped_fixed
            .checked_add(dropped)
            .ok_or(TimeError::DurationOverflow)?;
        Ok(())
    }
}

/// Linearly interpolates between two numeric simulation states.
///
/// The engine's render interpolation factor is between zero (previous) and
/// one (current). More complex state should be interpolated field by field.
pub fn interpolate(previous: f64, current: f64, alpha: f64) -> f64 {
    previous + (current - previous) * alpha
}

/// A one-shot or repeating timer, advanced explicitly by the caller.
#[derive(Debug, Clone)]
pub struct Timer {
    duration: Duration,
    elapsed: Duration,
    repeating: bool,
}

impl Timer {
    /// Creates a timer which completes once.
    pub fn once(duration: Duration) -> Result<Self, TimeError> {
        Self::new(duration, false)
    }

    /// Creates a timer which completes repeatedly.
    pub fn repeating(duration: Duration) -> Result<Self, TimeError> {
        Self::new(duration, true)
    }

    fn new(duration: Duration, repeating: bool) -> Result<Self, TimeError> {
        if duration.is_zero() {
            return Err(TimeError::ZeroDuration);
        }
        Ok(Self {
            duration,
            elapsed: Duration::ZERO,
            repeating,
        })
    }

    /// Advances the timer and returns how many completions occurred this tick.
    ///
    /// Pass `Time::delta()` for simulation time or `Time::real_delta()` for
    /// wall-clock time. Repeating timers keep any fractional remainder.
    pub fn tick(&mut self, delta: Duration) -> u128 {
        if !self.repeating {
            if self.elapsed == self.duration {
                return 0;
            }
            if delta >= self.duration - self.elapsed {
                self.elapsed = self.duration;
                return 1;
            }
            self.elapsed += delta;
            return 0;
        }

        // Integer nanoseconds avoid looping once for every missed interval.
        let period = self.duration.as_nanos();
        let total = self.elapsed.as_nanos() + delta.as_nanos();
        let completions = total / period;
        let remainder = total % period;
        self.elapsed = Duration::new(
            (remainder / 1_000_000_000) as u64,
            (remainder % 1_000_000_000) as u32,
        );
        completions
    }

    /// Time remaining until the next completion.
    pub fn remaining(&self) -> Duration {
        self.duration - self.elapsed
    }

    /// Whether a one-shot timer has completed; repeating timers never finish.
    pub fn is_finished(&self) -> bool {
        !self.repeating && self.elapsed == self.duration
    }

    /// Starts the timer again from zero.
    pub fn reset(&mut self) {
        self.elapsed = Duration::ZERO;
    }
}

/// A reusable gate that must recharge between successful activations.
#[derive(Debug, Clone)]
pub struct Cooldown {
    duration: Duration,
    remaining: Duration,
}

impl Cooldown {
    /// Creates a cooldown which is initially ready.
    pub fn new(duration: Duration) -> Result<Self, TimeError> {
        if duration.is_zero() {
            return Err(TimeError::ZeroDuration);
        }
        Ok(Self {
            duration,
            remaining: Duration::ZERO,
        })
    }

    /// Starts the cooldown if ready, returning whether activation succeeded.
    pub fn trigger(&mut self) -> bool {
        if !self.is_ready() {
            return false;
        }
        self.remaining = self.duration;
        true
    }

    /// Advances the cooldown using the chosen real or simulation delta.
    pub fn tick(&mut self, delta: Duration) {
        self.remaining = self.remaining.saturating_sub(delta);
    }

    /// Whether the cooldown can be triggered.
    pub fn is_ready(&self) -> bool {
        self.remaining.is_zero()
    }

    /// Time left before the cooldown is ready.
    pub fn remaining(&self) -> Duration {
        self.remaining
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_separates_real_scaled_clamped_and_paused_time() {
        let start = Instant::now();
        let mut time = Time::new(start);
        assert_eq!(time.frames_per_second(), 0.0);
        time.set_scale(0.5).unwrap();
        time.begin_frame(start + Duration::from_secs(2), Duration::from_secs(2))
            .unwrap();
        assert_eq!(time.real_elapsed(), Duration::from_secs(2));
        assert_eq!(time.real_delta(), Duration::from_secs(2));
        assert_eq!(time.delta(), Duration::from_millis(125));
        assert_eq!(time.elapsed(), Duration::from_millis(125));
        assert_eq!(time.frames_per_second(), 0.5);

        time.set_paused(true);
        time.begin_frame(start + Duration::from_secs(3), Duration::from_secs(1))
            .unwrap();
        assert_eq!(time.delta(), Duration::ZERO);
        assert_eq!(time.elapsed(), Duration::from_millis(125));
        assert_eq!(time.real_elapsed(), Duration::from_secs(3));
        assert_eq!(time.real_delta(), Duration::from_secs(1));

        time.set_paused(false);
        time.begin_frame(start + Duration::from_secs(4), Duration::from_millis(20))
            .unwrap();
        assert_eq!(time.real_delta(), Duration::from_secs(1));
        assert_eq!(time.delta(), Duration::from_millis(10));
        assert_eq!(time.elapsed(), Duration::from_millis(135));

        time.set_scale(0.0).unwrap();
        time.begin_frame(start + Duration::from_secs(5), Duration::from_millis(20))
            .unwrap();
        assert_eq!(time.delta(), Duration::ZERO);
        assert_eq!(time.elapsed(), Duration::from_millis(135));
    }

    #[test]
    fn rejects_invalid_scales_and_reports_overflow() {
        let start = Instant::now();
        let mut time = Time::new(start);
        for value in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(time.set_scale(value), Err(TimeError::InvalidScale));
            assert_eq!(time.scale(), 1.0);
        }
        time.set_scale(f64::MAX).unwrap();
        assert_eq!(
            time.begin_frame(start + Duration::from_secs(1), Duration::from_secs(1)),
            Err(TimeError::DurationOverflow)
        );
        assert_eq!(time.elapsed(), Duration::ZERO);
    }

    #[test]
    fn timers_count_completions_keep_remainder_and_reset() {
        assert!(matches!(
            Timer::once(Duration::ZERO),
            Err(TimeError::ZeroDuration)
        ));
        let mut once = Timer::once(Duration::from_secs(1)).unwrap();
        assert_eq!(once.tick(Duration::from_millis(400)), 0);
        assert_eq!(once.remaining(), Duration::from_millis(600));
        assert_eq!(once.tick(Duration::from_secs(2)), 1);
        assert!(once.is_finished());
        assert_eq!(once.tick(Duration::from_secs(2)), 0);
        once.reset();
        assert!(!once.is_finished());
        assert_eq!(once.remaining(), Duration::from_secs(1));

        let mut repeat = Timer::repeating(Duration::from_secs(1)).unwrap();
        assert_eq!(repeat.tick(Duration::from_millis(3250)), 3);
        assert_eq!(repeat.remaining(), Duration::from_millis(750));
        assert_eq!(repeat.tick(Duration::from_millis(750)), 1);
        assert_eq!(repeat.remaining(), Duration::from_secs(1));
        assert!(!repeat.is_finished());
        let mut fast = Timer::repeating(Duration::from_nanos(1)).unwrap();
        assert_eq!(fast.tick(Duration::MAX), Duration::MAX.as_nanos());
        assert_eq!(fast.remaining(), Duration::from_nanos(1));
    }

    #[test]
    fn cooldown_blocks_until_recharged() {
        assert!(matches!(
            Cooldown::new(Duration::ZERO),
            Err(TimeError::ZeroDuration)
        ));
        let mut cooldown = Cooldown::new(Duration::from_secs(1)).unwrap();
        assert!(cooldown.trigger());
        assert!(!cooldown.trigger());
        cooldown.tick(Duration::from_millis(500));
        assert_eq!(cooldown.remaining(), Duration::from_millis(500));
        assert!(!cooldown.is_ready());
        cooldown.tick(Duration::from_secs(2));
        assert!(cooldown.is_ready());
        assert!(cooldown.trigger());
    }
}
