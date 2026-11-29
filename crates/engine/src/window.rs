use std::sync::{Arc, Mutex};
use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Fullscreen, Window, WindowId};

use crate::application::{FrameRunner, Lifecycle, UpdateTimer, combine_results};
use crate::{Application, EngineConfig, EngineError, EngineResult, WindowMode};

/// A snapshot of the window's current state.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowState {
    /// Client-area size in physical pixels, including zero during minimization.
    pub physical_size: PhysicalSize<u32>,
    /// Physical pixels per logical pixel.
    pub scale_factor: f64,
    /// Whether the window currently has input focus.
    pub focused: bool,
    /// `None` means the platform cannot determine whether it is minimized.
    pub minimized: Option<bool>,
    /// The most recently requested mode; the window manager may adjust it.
    pub requested_mode: WindowMode,
}

impl WindowState {
    /// Returns the client-area size in logical pixels at the current scale.
    pub fn logical_size(&self) -> LogicalSize<f64> {
        self.physical_size.to_logical(self.scale_factor)
    }

    fn from_window(window: &Window, requested_mode: WindowMode) -> Self {
        Self {
            physical_size: window.inner_size(),
            scale_factor: window.scale_factor(),
            focused: window.has_focus(),
            minimized: window.is_minimized(),
            requested_mode,
        }
    }

    fn handle_event(&mut self, event: &WindowEvent, minimized: Option<bool>) {
        match event {
            WindowEvent::Resized(size) => self.physical_size = *size,
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale_factor = *scale_factor;
            }
            WindowEvent::Focused(focused) => self.focused = *focused,
            _ => {}
        }
        self.minimized = minimized;
    }
}

enum WindowCommand {
    SetMode(WindowMode),
}

/// A shareable handle for requesting window changes and reading state.
#[derive(Clone)]
pub struct WindowHandle {
    proxy: EventLoopProxy<WindowCommand>,
    state: Arc<Mutex<Option<WindowState>>>,
}

impl WindowHandle {
    /// Queues a mode change on the event-loop thread.
    ///
    /// Success means the request was queued, not that the window manager
    /// necessarily applied it. Requests after the event loop closes fail.
    pub fn set_mode(&self, mode: WindowMode) -> EngineResult<()> {
        self.proxy
            .send_event(WindowCommand::SetMode(mode))
            .map_err(|_| EngineError::EventLoopClosed)
    }

    /// Returns the latest snapshot, or `None` before creation or after exit.
    pub fn state(&self) -> EngineResult<Option<WindowState>> {
        let state = self
            .state
            .lock()
            .map_err(|_| EngineError::WindowStatePoisoned)?;
        Ok(state.clone())
    }
}

/// Owns the event loop. Create and run it on the main thread.
pub struct Engine {
    event_loop: EventLoop<WindowCommand>,
    config: EngineConfig,
    state: Arc<Mutex<Option<WindowState>>>,
}

impl Engine {
    /// Creates an engine and prepares its event loop.
    pub fn new(config: EngineConfig) -> EngineResult<Self> {
        let event_loop = EventLoop::<WindowCommand>::with_user_event().build()?;
        Ok(Self {
            event_loop,
            config,
            state: Arc::new(Mutex::new(None)),
        })
    }

    /// Returns a handle that can also be used from other threads.
    pub fn window_handle(&self) -> WindowHandle {
        WindowHandle {
            proxy: self.event_loop.create_proxy(),
            state: Arc::clone(&self.state),
        }
    }

    /// Runs the event loop until the window closes or an error occurs.
    pub fn run(self) -> EngineResult<()> {
        self.run_application(EmptyApplication)
    }

    /// Runs application callbacks on the event-loop thread.
    pub fn run_application<A: Application>(self, application: A) -> EngineResult<()> {
        let mut platform = PlatformApplication {
            config: self.config,
            window: None,
            state: self.state,
            error: None,
            lifecycle: Lifecycle::new(application),
            timer: None,
            frames: FrameRunner::new(Instant::now()),
        };
        let loop_result = self.event_loop.run_app(&mut platform).map_err(Into::into);
        let callback_result = match platform.error.take() {
            Some(error) => Err(error),
            None => Ok(()),
        };
        // Shutdown still runs after an update or event-loop error.
        let shutdown_result = platform.lifecycle.shutdown();
        let clear_result = platform.publish(None);
        combine_results(
            combine_results(
                combine_results(loop_result, callback_result),
                shutdown_result,
            ),
            clear_result,
        )
    }
}

struct EmptyApplication;
impl Application for EmptyApplication {}

/// Creates the application window and runs until it is closed.
pub fn run(config: EngineConfig) -> EngineResult<()> {
    Engine::new(config)?.run()
}

struct PlatformApplication<A> {
    config: EngineConfig,
    // The window must stay owned by the application for as long as it is open.
    window: Option<Window>,
    // Arc shares ownership across threads; Mutex protects the snapshot.
    state: Arc<Mutex<Option<WindowState>>>,
    error: Option<EngineError>,
    lifecycle: Lifecycle<A>,
    timer: Option<UpdateTimer>,
    frames: FrameRunner,
}

impl<A> PlatformApplication<A> {
    fn publish(&self, state: Option<WindowState>) -> EngineResult<()> {
        let mut current = self
            .state
            .lock()
            .map_err(|_| EngineError::WindowStatePoisoned)?;
        *current = state;
        Ok(())
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: EngineError) {
        // Callbacks cannot return errors, so save the error and exit the loop.
        self.error = Some(error);
        event_loop.exit();
    }
}

impl<A: Application> ApplicationHandler<WindowCommand> for PlatformApplication<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() || self.error.is_some() {
            return;
        }

        let settings = &self.config.window;
        let attributes = Window::default_attributes()
            .with_title(&settings.title)
            .with_inner_size(LogicalSize::new(settings.width, settings.height))
            .with_decorations(settings.mode != WindowMode::BorderlessWindowed)
            .with_fullscreen(match settings.mode {
                WindowMode::Fullscreen => Some(Fullscreen::Borderless(None)),
                _ => None,
            });
        match event_loop.create_window(attributes) {
            Ok(window) => {
                let state = WindowState::from_window(&window, settings.mode);
                log::info!("Created window: {}", settings.title);
                self.window = Some(window);
                if let Err(error) = self.publish(Some(state)) {
                    self.fail(event_loop, error);
                    return;
                }
                if let Err(error) = self.lifecycle.initialize() {
                    self.fail(event_loop, error);
                    return;
                }
                self.timer = Some(UpdateTimer::new(Instant::now()));
            }
            Err(error) => self.fail(event_loop, error.into()),
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: WindowCommand) {
        let WindowCommand::SetMode(mode) = event;
        self.config.window.mode = mode;
        if let Some(window) = &self.window {
            match mode {
                WindowMode::Fullscreen => window.set_fullscreen(Some(Fullscreen::Borderless(None))),
                WindowMode::Windowed | WindowMode::BorderlessWindowed => {
                    window.set_fullscreen(None);
                    window.set_decorations(mode == WindowMode::Windowed);
                }
            }
            // Mode changes are requests; later OS events provide the actual size.
            let result = self
                .state
                .lock()
                .map_err(|_| EngineError::WindowStatePoisoned)
                .map(|mut state| {
                    if let Some(state) = state.as_mut() {
                        state.requested_mode = mode;
                    }
                });
            if let Err(error) = result {
                self.fail(event_loop, error);
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(window) = &self.window else { return };
        if window.id() != window_id {
            return;
        }
        if matches!(event, WindowEvent::CloseRequested) {
            log::info!("Window close requested");
            event_loop.exit();
            return;
        }
        if matches!(event, WindowEvent::Destroyed) {
            event_loop.exit();
            return;
        }
        let minimized = window.is_minimized();
        let result = self
            .state
            .lock()
            .map_err(|_| EngineError::WindowStatePoisoned)
            .map(|mut state| {
                if let Some(state) = state.as_mut() {
                    state.handle_event(&event, minimized);
                }
            });
        if let Err(error) = result {
            self.fail(event_loop, error);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if !self.lifecycle.is_initialized() || self.error.is_some() {
            return;
        }

        // winit reports None when the platform cannot determine minimization.
        if self.window.as_ref().and_then(Window::is_minimized) == Some(true) {
            self.timer = None;
            event_loop.set_control_flow(ControlFlow::Wait);
            return;
        }

        let now = Instant::now();
        // Recreate the timer on restore so paused time is not included in delta.
        let timer = self.timer.get_or_insert_with(|| UpdateTimer::new(now));
        if let Some(elapsed) = timer.take_due(now)
            && let Err(error) = self.frames.frame(&mut self.lifecycle, now, elapsed)
        {
            self.fail(event_loop, error);
            return;
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(timer.next_update()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_update_size_focus_and_minimized_state() {
        let mut state = WindowState {
            physical_size: PhysicalSize::new(800, 600),
            scale_factor: 1.0,
            focused: true,
            minimized: Some(false),
            requested_mode: WindowMode::Windowed,
        };
        state.handle_event(&WindowEvent::Resized(PhysicalSize::new(0, 0)), Some(true));
        state.handle_event(&WindowEvent::Focused(false), Some(true));
        assert_eq!(state.physical_size, PhysicalSize::new(0, 0));
        assert_eq!(state.minimized, Some(true));
        assert!(!state.focused);

        state.handle_event(
            &WindowEvent::Resized(PhysicalSize::new(1024, 768)),
            Some(false),
        );
        state.handle_event(&WindowEvent::Focused(true), Some(false));
        assert_eq!(state.physical_size, PhysicalSize::new(1024, 768));
        assert_eq!(state.minimized, Some(false));
        assert!(state.focused);
        state.handle_event(&WindowEvent::Focused(true), None);
        assert_eq!(state.minimized, None);
    }

    #[test]
    fn logical_size_uses_the_current_dpi_scale() {
        let mut state = WindowState {
            physical_size: PhysicalSize::new(1200, 900),
            scale_factor: 1.0,
            focused: false,
            minimized: None,
            requested_mode: WindowMode::Windowed,
        };
        assert_eq!(state.logical_size(), LogicalSize::new(1200.0, 900.0));
        state.scale_factor = 1.5;
        assert_eq!(state.logical_size(), LogicalSize::new(800.0, 600.0));
    }
}
