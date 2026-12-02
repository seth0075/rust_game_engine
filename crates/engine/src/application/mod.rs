use std::error::Error;
use std::time::{Duration, Instant};

use crate::{
    EngineError, EngineResult, FIXED_DELTA, Input, MAX_FIXED_UPDATES, RenderScene, Time, TimeError,
};

/// An error returned by application code.
pub type ApplicationError = Box<dyn Error + Send + Sync + 'static>;

/// Result type for application lifecycle callbacks.
pub type ApplicationResult = Result<(), ApplicationError>;

/// Implement this trait to supply application logic to the engine.
///
/// The engine calls these methods on the event-loop thread. A successful
/// initialization is followed by updates and exactly one shutdown.
pub trait Application {
    /// Called once after the window is created.
    fn initialize(&mut self) -> ApplicationResult {
        Ok(())
    }

    /// Called once per frame with clamped, scaled simulation delta.
    ///
    /// Existing applications can keep implementing this method. Applications
    /// that need timing controls can implement `update_with_time` instead.
    fn update(&mut self, _elapsed: Duration) -> ApplicationResult {
        Ok(())
    }

    /// Called once per frame. Pause and scale changes apply on the next frame.
    fn update_with_time(&mut self, time: &mut Time) -> ApplicationResult {
        self.update(time.delta())
    }

    /// Called for variable updates with the current frame's input snapshot.
    fn update_with_input(&mut self, time: &mut Time, _input: &mut Input) -> ApplicationResult {
        self.update_with_time(time)
    }

    /// Called zero or more times per frame with a constant simulation step.
    fn fixed_update(&mut self, _time: &Time) -> ApplicationResult {
        Ok(())
    }

    /// Called for fixed updates with input transitions delivered once.
    fn fixed_update_with_input(&mut self, time: &Time, _input: &mut Input) -> ApplicationResult {
        self.fixed_update(time)
    }

    /// Called once per frame after simulation, with an interpolation factor.
    ///
    /// The application owns the previous and current simulation states and
    /// can interpolate them using `alpha` before rendering. Rendering continues
    /// while simulation is paused, so this callback can resume it.
    fn render(&mut self, _time: &mut Time, _alpha: f64) -> ApplicationResult {
        Ok(())
    }

    /// Called for rendering with the current frame's input snapshot.
    fn render_with_input(
        &mut self,
        time: &mut Time,
        _input: &mut Input,
        alpha: f64,
    ) -> ApplicationResult {
        self.render(time, alpha)
    }

    /// Builds the geometry for this frame; the default keeps existing callbacks working.
    ///
    /// The scene starts empty each frame. The engine retains the finished scene
    /// for window redraws until the next successful render callback.
    fn render_scene(
        &mut self,
        time: &mut Time,
        input: &mut Input,
        alpha: f64,
        _scene: &mut RenderScene,
    ) -> ApplicationResult {
        self.render_with_input(time, input, alpha)
    }

    /// Called once after successful initialization, including after an error.
    fn shutdown(&mut self) -> ApplicationResult {
        Ok(())
    }
}

// This adapter owns the application and ensures shutdown cannot run twice.
pub(crate) struct Lifecycle<A> {
    application: A,
    initialized: bool,
}

impl<A: Application> Lifecycle<A> {
    pub(crate) fn new(application: A) -> Self {
        Self {
            application,
            initialized: false,
        }
    }

    pub(crate) fn initialize(&mut self) -> EngineResult<()> {
        self.application
            .initialize()
            .map_err(|source| EngineError::Application {
                phase: "initialization",
                source,
            })?;
        self.initialized = true;
        Ok(())
    }

    pub(crate) fn update(&mut self, time: &mut Time, input: &mut Input) -> EngineResult<()> {
        self.application
            .update_with_input(time, input)
            .map_err(|source| EngineError::Application {
                phase: "update",
                source,
            })
    }

    fn fixed_update(&mut self, time: &Time, input: &mut Input) -> EngineResult<()> {
        self.application
            .fixed_update_with_input(time, input)
            .map_err(|source| EngineError::Application {
                phase: "fixed update",
                source,
            })
    }

    fn render(
        &mut self,
        time: &mut Time,
        input: &mut Input,
        alpha: f64,
        scene: &mut RenderScene,
    ) -> EngineResult<()> {
        self.application
            .render_scene(time, input, alpha, scene)
            .map_err(|source| EngineError::Application {
                phase: "render",
                source,
            })
    }

    pub(crate) fn shutdown(&mut self) -> EngineResult<()> {
        if !self.initialized {
            return Ok(());
        }
        self.initialized = false;
        self.application
            .shutdown()
            .map_err(|source| EngineError::Application {
                phase: "shutdown",
                source,
            })
    }

    pub(crate) fn is_initialized(&self) -> bool {
        self.initialized
    }
}

// Platform code supplies the clock; simulation and rendering stay independent
// of the windowing library and are testable with controlled timestamps.
pub(crate) struct FrameRunner {
    time: Time,
    accumulator: Duration,
    pub(crate) input: Input,
    pub(crate) scene: RenderScene,
}

impl FrameRunner {
    pub(crate) fn new(start: Instant, input: Input) -> Self {
        Self {
            time: Time::new(start),
            accumulator: Duration::ZERO,
            input,
            scene: RenderScene::default(),
        }
    }

    pub(crate) fn frame<A: Application>(
        &mut self,
        lifecycle: &mut Lifecycle<A>,
        now: Instant,
        active_delta: Duration,
    ) -> EngineResult<()> {
        self.time.begin_frame(now, active_delta)?;
        self.accumulator = self
            .accumulator
            .checked_add(self.time.delta())
            .ok_or(TimeError::DurationOverflow)?;
        // A pause change made by a callback applies at the next frame boundary.
        let run_simulation = !self.time.is_paused() || self.time.stepped();
        self.input.begin_frame(!run_simulation);
        if run_simulation {
            lifecycle.update(&mut self.time, &mut self.input)?;
        }

        let mut steps = 0;
        while self.accumulator >= FIXED_DELTA && steps < MAX_FIXED_UPDATES {
            self.input.begin_fixed(steps == 0);
            let result = lifecycle.fixed_update(&self.time, &mut self.input);
            self.input.end_fixed();
            result?;
            self.time.advance_fixed()?;
            self.accumulator -= FIXED_DELTA;
            steps += 1;
        }
        if self.accumulator >= FIXED_DELTA {
            // Drop whole overdue steps but keep the fraction for interpolation.
            let remainder =
                Duration::from_nanos((self.accumulator.as_nanos() % FIXED_DELTA.as_nanos()) as u64);
            self.time.record_dropped(self.accumulator - remainder)?;
            self.accumulator = remainder;
        }
        let alpha = self.accumulator.as_secs_f64() / FIXED_DELTA.as_secs_f64();
        let mut scene = RenderScene::default();
        lifecycle.render(&mut self.time, &mut self.input, alpha, &mut scene)?;
        self.scene = scene;
        Ok(())
    }
}

// The timer skips missed ticks rather than running a backlog of updates.
const UPDATE_INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 60);

pub(crate) struct UpdateTimer {
    last_update: Instant,
    next_update: Instant,
}

impl UpdateTimer {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            last_update: now,
            next_update: now + UPDATE_INTERVAL,
        }
    }

    pub(crate) fn next_update(&self) -> Instant {
        self.next_update
    }

    pub(crate) fn take_due(&mut self, now: Instant) -> Option<Duration> {
        if now < self.next_update {
            return None;
        }
        let elapsed = now.duration_since(self.last_update);
        self.last_update = now;
        self.next_update = now + UPDATE_INTERVAL;
        Some(elapsed)
    }
}

// Preserve both failures when cleanup also fails.
pub(crate) fn combine_results(
    first: EngineResult<()>,
    second: EngineResult<()>,
) -> EngineResult<()> {
    match (first, second) {
        (Err(primary), Err(secondary)) => Err(EngineError::Multiple {
            primary: Box::new(primary),
            secondary: Box::new(secondary),
        }),
        (Err(error), _) | (_, Err(error)) => Err(error),
        (Ok(()), Ok(())) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::sync::{Arc, Mutex};

    struct TestApplication {
        calls: Arc<Mutex<Vec<&'static str>>>,
        fail_init: bool,
        fail_update: bool,
        fail_shutdown: bool,
    }

    impl Application for TestApplication {
        fn initialize(&mut self) -> ApplicationResult {
            self.calls.lock().unwrap().push("initialize");
            if self.fail_init {
                return Err(io::Error::other("init failed").into());
            }
            Ok(())
        }

        fn update(&mut self, _elapsed: Duration) -> ApplicationResult {
            self.calls.lock().unwrap().push("update");
            if self.fail_update {
                return Err(io::Error::other("update failed").into());
            }
            Ok(())
        }

        fn shutdown(&mut self) -> ApplicationResult {
            self.calls.lock().unwrap().push("shutdown");
            if self.fail_shutdown {
                return Err(io::Error::other("shutdown failed").into());
            }
            Ok(())
        }
    }

    #[test]
    fn lifecycle_runs_in_order_and_shutdown_only_once() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut lifecycle = Lifecycle::new(TestApplication {
            calls: Arc::clone(&calls),
            fail_init: false,
            fail_update: false,
            fail_shutdown: false,
        });
        lifecycle.initialize().unwrap();
        let mut time = Time::new(Instant::now());
        time.begin_frame(Instant::now(), Duration::from_millis(16))
            .unwrap();
        lifecycle
            .update(&mut time, &mut Input::new(Default::default()).unwrap())
            .unwrap();
        lifecycle.shutdown().unwrap();
        lifecycle.shutdown().unwrap();
        assert_eq!(*calls.lock().unwrap(), ["initialize", "update", "shutdown"]);
    }

    #[test]
    fn failed_initialization_does_not_run_shutdown() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut lifecycle = Lifecycle::new(TestApplication {
            calls: Arc::clone(&calls),
            fail_init: true,
            fail_update: false,
            fail_shutdown: false,
        });
        assert!(lifecycle.initialize().is_err());
        lifecycle.shutdown().unwrap();
        assert_eq!(*calls.lock().unwrap(), ["initialize"]);
    }

    #[test]
    fn preserves_update_and_shutdown_errors() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut lifecycle = Lifecycle::new(TestApplication {
            calls: Arc::clone(&calls),
            fail_init: false,
            fail_update: true,
            fail_shutdown: true,
        });
        lifecycle.initialize().unwrap();
        let mut time = Time::new(Instant::now());
        time.begin_frame(Instant::now(), Duration::from_millis(16))
            .unwrap();
        let update = lifecycle.update(&mut time, &mut Input::new(Default::default()).unwrap());
        let error = combine_results(update, lifecycle.shutdown()).unwrap_err();
        let message = error.to_string();
        assert!(message.contains("update failed"));
        assert!(message.contains("shutdown failed"));
        assert_eq!(*calls.lock().unwrap(), ["initialize", "update", "shutdown"]);
    }

    #[test]
    fn timer_waits_for_interval_and_skips_missed_ticks() {
        let start = Instant::now();
        let mut timer = UpdateTimer::new(start);
        assert_eq!(timer.take_due(start), None);
        let late = start + UPDATE_INTERVAL * 3;
        assert_eq!(timer.take_due(late), Some(UPDATE_INTERVAL * 3));
        assert_eq!(timer.take_due(late), None);
        assert_eq!(timer.next_update(), late + UPDATE_INTERVAL);
        // A fresh timer after a pause excludes the paused duration.
        let resumed = late + Duration::from_secs(10);
        let mut timer = UpdateTimer::new(resumed);
        assert_eq!(timer.take_due(resumed), None);
        assert_eq!(
            timer.take_due(resumed + UPDATE_INTERVAL),
            Some(UPDATE_INTERVAL)
        );
    }

    #[test]
    fn frame_orders_updates_caps_catch_up_and_interpolates() {
        #[derive(Debug, PartialEq)]
        enum Call {
            Variable(Duration),
            Fixed,
            Render(f64),
        }
        struct RecordingApp(Arc<Mutex<Vec<Call>>>);
        impl Application for RecordingApp {
            fn update(&mut self, elapsed: Duration) -> ApplicationResult {
                self.0.lock().unwrap().push(Call::Variable(elapsed));
                Ok(())
            }
            fn fixed_update(&mut self, _time: &Time) -> ApplicationResult {
                self.0.lock().unwrap().push(Call::Fixed);
                Ok(())
            }
            fn render(&mut self, _time: &mut Time, alpha: f64) -> ApplicationResult {
                self.0.lock().unwrap().push(Call::Render(alpha));
                Ok(())
            }
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut lifecycle = Lifecycle::new(RecordingApp(Arc::clone(&calls)));
        lifecycle.initialize().unwrap();
        let start = Instant::now();
        let mut frames = FrameRunner::new(start, Input::new(Default::default()).unwrap());
        let delta = FIXED_DELTA * 2 + FIXED_DELTA / 2;
        frames.frame(&mut lifecycle, start + delta, delta).unwrap();
        let events = calls.lock().unwrap();
        assert_eq!(events[0], Call::Variable(delta));
        assert_eq!(events[1..3], [Call::Fixed, Call::Fixed]);
        let Call::Render(alpha) = events[3] else {
            panic!("missing render")
        };
        assert!((alpha - 0.5).abs() < 0.000_001);
        assert!((crate::interpolate(10.0, 20.0, alpha) - 15.0).abs() < 0.000_01);
        drop(events);

        calls.lock().unwrap().clear();
        frames
            .frame(
                &mut lifecycle,
                start + Duration::from_secs(2),
                Duration::from_secs(2),
            )
            .unwrap();
        let events = calls.lock().unwrap();
        assert_eq!(events[0], Call::Variable(crate::MAX_FRAME_DELTA));
        assert_eq!(
            events
                .iter()
                .filter(|event| matches!(event, Call::Fixed))
                .count(),
            MAX_FIXED_UPDATES
        );
        assert!(
            matches!(events.last(), Some(Call::Render(alpha)) if *alpha >= 0.0 && *alpha < 1.0)
        );
        let pending = delta - FIXED_DELTA * 2 + crate::MAX_FRAME_DELTA
            - FIXED_DELTA * MAX_FIXED_UPDATES as u32;
        let remainder = Duration::from_nanos((pending.as_nanos() % FIXED_DELTA.as_nanos()) as u64);
        assert_eq!(frames.time.dropped_fixed_time(), pending - remainder);
        assert_eq!(
            frames.time.fixed_elapsed(),
            FIXED_DELTA * (2 + MAX_FIXED_UPDATES as u32)
        );
    }

    #[test]
    fn paused_step_runs_exactly_one_fixed_update() {
        struct Counter(Arc<Mutex<(usize, usize)>>);
        impl Application for Counter {
            fn update_with_time(&mut self, _: &mut Time) -> ApplicationResult {
                self.0.lock().unwrap().0 += 1;
                Ok(())
            }
            fn fixed_update(&mut self, _: &Time) -> ApplicationResult {
                self.0.lock().unwrap().1 += 1;
                Ok(())
            }
        }
        let counts = Arc::new(Mutex::new((0, 0)));
        let mut lifecycle = Lifecycle::new(Counter(counts.clone()));
        lifecycle.initialize().unwrap();
        let start = Instant::now();
        let mut frames = FrameRunner::new(start, Input::new(Default::default()).unwrap());
        assert!(frames.time.request_step().is_err());
        frames.time.set_paused(true);
        frames
            .frame(&mut lifecycle, start + FIXED_DELTA, FIXED_DELTA)
            .unwrap();
        assert_eq!(*counts.lock().unwrap(), (0, 0));
        frames.time.request_step().unwrap();
        frames.time.request_step().unwrap();
        frames
            .frame(&mut lifecycle, start + FIXED_DELTA * 2, FIXED_DELTA)
            .unwrap();
        assert_eq!(*counts.lock().unwrap(), (1, 1));
        assert!(frames.time.is_paused());
        frames
            .frame(&mut lifecycle, start + FIXED_DELTA * 3, FIXED_DELTA)
            .unwrap();
        assert_eq!(*counts.lock().unwrap(), (1, 1));
    }

    #[test]
    fn pause_and_scale_changes_apply_on_the_next_frame() {
        struct Controls {
            calls: Arc<Mutex<Vec<Duration>>>,
            fixed: Arc<Mutex<usize>>,
            renders: Arc<Mutex<usize>>,
        }
        impl Application for Controls {
            fn update_with_time(&mut self, time: &mut Time) -> ApplicationResult {
                let mut calls = self.calls.lock().unwrap();
                calls.push(time.delta());
                if calls.len() == 1 {
                    time.set_paused(true);
                }
                Ok(())
            }
            fn fixed_update(&mut self, _time: &Time) -> ApplicationResult {
                *self.fixed.lock().unwrap() += 1;
                Ok(())
            }
            fn render(&mut self, time: &mut Time, _alpha: f64) -> ApplicationResult {
                let mut renders = self.renders.lock().unwrap();
                *renders += 1;
                if *renders == 2 {
                    time.set_paused(false);
                    time.set_scale(2.0)?;
                }
                Ok(())
            }
        }
        let calls = Arc::new(Mutex::new(Vec::new()));
        let fixed = Arc::new(Mutex::new(0));
        let renders = Arc::new(Mutex::new(0));
        let mut lifecycle = Lifecycle::new(Controls {
            calls: Arc::clone(&calls),
            fixed: Arc::clone(&fixed),
            renders: Arc::clone(&renders),
        });
        lifecycle.initialize().unwrap();
        let start = Instant::now();
        let mut frames = FrameRunner::new(start, Input::new(Default::default()).unwrap());
        for step in 1..=3 {
            frames
                .frame(&mut lifecycle, start + FIXED_DELTA * step, FIXED_DELTA)
                .unwrap();
        }
        assert_eq!(*calls.lock().unwrap(), [FIXED_DELTA, FIXED_DELTA * 2]);
        assert_eq!(*fixed.lock().unwrap(), 3);
        assert_eq!(*renders.lock().unwrap(), 3);
    }

    #[test]
    fn input_snapshots_follow_frame_and_fixed_update_boundaries() {
        use crate::KeyCode;

        #[derive(Debug, PartialEq)]
        struct Call(&'static str, bool, bool);
        struct InputApp(Arc<Mutex<Vec<Call>>>);
        impl Application for InputApp {
            fn update_with_input(&mut self, _: &mut Time, input: &mut Input) -> ApplicationResult {
                self.0.lock().unwrap().push(Call(
                    "update",
                    input.key_pressed(KeyCode::Space),
                    input.key_released(KeyCode::Space),
                ));
                Ok(())
            }
            fn fixed_update_with_input(
                &mut self,
                _: &Time,
                input: &mut Input,
            ) -> ApplicationResult {
                self.0.lock().unwrap().push(Call(
                    "fixed",
                    input.key_pressed(KeyCode::Space),
                    input.key_released(KeyCode::Space),
                ));
                Ok(())
            }
            fn render_with_input(
                &mut self,
                _: &mut Time,
                input: &mut Input,
                _: f64,
            ) -> ApplicationResult {
                self.0.lock().unwrap().push(Call(
                    "render",
                    input.key_pressed(KeyCode::Space),
                    input.key_released(KeyCode::Space),
                ));
                Ok(())
            }
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut lifecycle = Lifecycle::new(InputApp(Arc::clone(&calls)));
        lifecycle.initialize().unwrap();
        let start = Instant::now();
        let mut frames = FrameRunner::new(start, Input::new(Default::default()).unwrap());
        frames.input.set_focused(true);
        frames.input.key_event(KeyCode::Space, true, false);
        frames
            .frame(&mut lifecycle, start + FIXED_DELTA / 2, FIXED_DELTA / 2)
            .unwrap();
        frames.input.key_event(KeyCode::Space, false, false);
        frames
            .frame(
                &mut lifecycle,
                start + FIXED_DELTA * 2 + FIXED_DELTA / 2,
                FIXED_DELTA * 2,
            )
            .unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            [
                Call("update", true, false),
                Call("render", true, false),
                Call("update", false, true),
                Call("fixed", true, true),
                Call("fixed", false, false),
                Call("render", false, true),
            ]
        );
    }

    #[test]
    fn paused_frames_discard_fixed_input_but_render_can_see_it() {
        use crate::KeyCode;

        struct PauseApp(Arc<Mutex<Vec<(&'static str, bool)>>>);
        impl Application for PauseApp {
            fn fixed_update_with_input(
                &mut self,
                _: &Time,
                input: &mut Input,
            ) -> ApplicationResult {
                self.0
                    .lock()
                    .unwrap()
                    .push(("fixed", input.key_pressed(KeyCode::Space)));
                Ok(())
            }
            fn render_with_input(
                &mut self,
                time: &mut Time,
                input: &mut Input,
                _: f64,
            ) -> ApplicationResult {
                self.0
                    .lock()
                    .unwrap()
                    .push(("render", input.key_pressed(KeyCode::Space)));
                time.set_paused(false);
                Ok(())
            }
        }

        let calls = Arc::new(Mutex::new(Vec::new()));
        let mut lifecycle = Lifecycle::new(PauseApp(Arc::clone(&calls)));
        lifecycle.initialize().unwrap();
        let start = Instant::now();
        let mut frames = FrameRunner::new(start, Input::new(Default::default()).unwrap());
        frames.time.set_paused(true);
        frames.input.set_focused(true);
        frames.input.key_event(KeyCode::Space, true, false);
        frames
            .frame(&mut lifecycle, start + FIXED_DELTA, FIXED_DELTA)
            .unwrap();
        frames
            .frame(&mut lifecycle, start + FIXED_DELTA * 2, FIXED_DELTA)
            .unwrap();
        assert_eq!(
            *calls.lock().unwrap(),
            [("render", true), ("fixed", false), ("render", false)]
        );
        assert!(frames.input.key_held(KeyCode::Space));
    }

    #[test]
    fn render_scene_is_rebuilt_per_frame_and_preserved_on_callback_error() {
        struct SceneApp(usize);
        impl Application for SceneApp {
            fn render_scene(
                &mut self,
                _: &mut Time,
                _: &mut Input,
                _: f64,
                scene: &mut RenderScene,
            ) -> ApplicationResult {
                self.0 += 1;
                if self.0 == 1 || self.0 == 3 {
                    scene.draw_triangle();
                }
                if self.0 == 3 {
                    return Err(io::Error::other("render failed").into());
                }
                Ok(())
            }
        }
        let mut lifecycle = Lifecycle::new(SceneApp(0));
        lifecycle.initialize().unwrap();
        let start = Instant::now();
        let mut frames = FrameRunner::new(start, Input::new(Default::default()).unwrap());
        frames
            .frame(&mut lifecycle, start + FIXED_DELTA, FIXED_DELTA)
            .unwrap();
        let mut triangle = RenderScene::default();
        triangle.draw_triangle();
        assert_eq!(frames.scene, triangle);
        frames
            .frame(&mut lifecycle, start + FIXED_DELTA * 2, FIXED_DELTA)
            .unwrap();
        assert_eq!(frames.scene, RenderScene::default());
        assert!(
            frames
                .frame(&mut lifecycle, start + FIXED_DELTA * 3, FIXED_DELTA)
                .is_err()
        );
        assert_eq!(frames.scene, RenderScene::default());
    }

    #[test]
    fn render_interpolates_between_fixed_simulation_states() {
        struct MovingObject {
            previous: f64,
            current: f64,
            rendered: Arc<Mutex<Vec<f64>>>,
        }
        impl Application for MovingObject {
            fn fixed_update(&mut self, _time: &Time) -> ApplicationResult {
                self.previous = self.current;
                self.current += 10.0;
                Ok(())
            }
            fn render(&mut self, _time: &mut Time, alpha: f64) -> ApplicationResult {
                self.rendered.lock().unwrap().push(crate::interpolate(
                    self.previous,
                    self.current,
                    alpha,
                ));
                Ok(())
            }
        }
        let rendered = Arc::new(Mutex::new(Vec::new()));
        let mut lifecycle = Lifecycle::new(MovingObject {
            previous: 0.0,
            current: 0.0,
            rendered: Arc::clone(&rendered),
        });
        lifecycle.initialize().unwrap();
        let start = Instant::now();
        let mut frames = FrameRunner::new(start, Input::new(Default::default()).unwrap());
        let delta = FIXED_DELTA * 2 + FIXED_DELTA / 2;
        frames.frame(&mut lifecycle, start + delta, delta).unwrap();
        assert!((rendered.lock().unwrap()[0] - 15.0).abs() < 0.000_01);
    }
}
