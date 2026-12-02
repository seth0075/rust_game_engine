use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Deserialize;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};

pub use gilrs::{Axis as GamepadAxis, Button as GamepadButton};
pub use winit::event::MouseButton;
pub use winit::keyboard::KeyCode;

/// A configuration or input-context operation failed.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum InputError {
    /// The named context is not defined.
    #[error("input context {0:?} is not defined")]
    UnknownContext(String),
    /// The named context is not active.
    #[error("input context {0:?} is not active")]
    InactiveContext(String),
    /// The same context cannot appear twice in the active stack.
    #[error("input context {0:?} is already active")]
    DuplicateContext(String),
    /// The requested action is not defined.
    #[error("action {action:?} is not defined in context {context:?}")]
    UnknownAction { context: String, action: String },
    /// The requested axis is not defined.
    #[error("axis {axis:?} is not defined in context {context:?}")]
    UnknownAxis { context: String, axis: String },
}

/// Errors from initializing the gamepad backend.
#[derive(Debug, thiserror::Error)]
pub enum GamepadError {
    /// The current platform does not have a supported gamepad backend.
    #[error("gamepad support is unavailable on this platform")]
    Unsupported,
    /// The backend rejected its axis-to-button thresholds.
    #[error("invalid gamepad axis thresholds")]
    InvalidThresholds,
    /// The operating system or gamepad backend reported an error.
    #[error("{0}")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// Another gamepad initialization error.
    #[error("{0}")]
    Other(String),
}

impl From<gilrs::Error> for GamepadError {
    fn from(error: gilrs::Error) -> Self {
        match error {
            gilrs::Error::NotImplemented(_) => Self::Unsupported,
            gilrs::Error::InvalidAxisToBtn => Self::InvalidThresholds,
            gilrs::Error::Other(source) => Self::Backend(source),
            other => Self::Other(other.to_string()),
        }
    }
}

/// Input contexts and the initial active stack, from lowest to highest priority.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InputConfig {
    /// Named sets of action and axis bindings.
    pub contexts: BTreeMap<String, InputContext>,
    /// Names of contexts initially active; the last entry has highest priority.
    pub active_contexts: Vec<String>,
}

/// Physical-key bindings belonging to one context.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct InputContext {
    /// Each named action may have multiple physical-key bindings.
    pub actions: BTreeMap<String, Vec<KeyCode>>,
    /// Named digital axes built from negative and positive keys.
    pub axes: BTreeMap<String, AxisBinding>,
}

/// Keys contributing -1 or +1 to a digital axis.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AxisBinding {
    /// Keys contributing -1.
    pub negative: Vec<KeyCode>,
    /// Keys contributing +1.
    pub positive: Vec<KeyCode>,
}

/// Aggregated state of a named action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ActionState {
    /// At least one visible binding is held.
    pub held: bool,
    /// The action transitioned from inactive to active.
    pub pressed: bool,
    /// The action transitioned from active to inactive.
    pub released: bool,
    /// A visible binding received an operating-system repeat event.
    pub repeated: bool,
}

/// A physical button that can be consumed by an input context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputButton {
    /// A physical keyboard key.
    Key(KeyCode),
    /// A mouse button.
    Mouse(MouseButton),
    /// A button on a particular connected controller.
    Gamepad { id: usize, button: GamepadButton },
}

type ActionId = (String, String);
type ActionEdges = HashMap<ActionId, HashSet<KeyCode>>;
type GamepadKey = (usize, GamepadButton);

#[derive(Debug, Clone, Default)]
struct Transitions {
    pressed_keys: HashSet<KeyCode>,
    released_keys: HashSet<KeyCode>,
    repeated_keys: HashSet<KeyCode>,
    pressed_actions: ActionEdges,
    released_actions: ActionEdges,
    pressed_mouse: HashSet<MouseButton>,
    released_mouse: HashSet<MouseButton>,
    pressed_gamepad: HashSet<GamepadKey>,
    released_gamepad: HashSet<GamepadKey>,
    repeated_gamepad: HashSet<GamepadKey>,
    mouse_delta: (f64, f64),
    mouse_logical_delta: (f64, f64),
    scroll_lines: (f32, f32),
    scroll_pixels: (f64, f64),
    scroll_logical_pixels: (f64, f64),
}

/// Input state for the current callback.
///
/// Frame transitions are available to variable update and render. Fixed
/// transitions are delivered only to the first fixed update that can receive
/// them, even if a frame runs no fixed updates.
#[derive(Debug, Clone)]
pub struct Input {
    config: InputConfig,
    focused: bool,
    keys: HashSet<KeyCode>,
    mouse_buttons: HashSet<MouseButton>,
    mouse_position: Option<PhysicalPosition<f64>>,
    scale_factor: f64,
    gamepads: HashSet<usize>,
    gamepad_buttons: HashSet<GamepadKey>,
    gamepad_axes: HashMap<(usize, GamepadAxis), f32>,
    pending_frame: Transitions,
    pending_fixed: Transitions,
    frame: Transitions,
    fixed: Transitions,
    in_fixed: bool,
    consumed_frame: HashMap<InputButton, usize>,
    consumed_fixed: HashMap<InputButton, usize>,
    window_size: [u32; 2],
    // Set by the UI each frame so game contexts do not see input the UI used.
    pointer_blocked: bool,
    keyboard_blocked: bool,
    // Characters typed since the last frame (what the keyboard layout
    // produced, not key codes), and the snapshot for the current frame.
    pending_text: String,
    text: String,
}

impl Input {
    /// Constructs input state for the runtime's event loop.
    #[doc(hidden)]
    pub fn new(config: InputConfig) -> Result<Self, InputError> {
        let mut active = HashSet::new();
        for name in &config.active_contexts {
            if !config.contexts.contains_key(name) {
                return Err(InputError::UnknownContext(name.clone()));
            }
            if !active.insert(name) {
                return Err(InputError::DuplicateContext(name.clone()));
            }
        }
        Ok(Self {
            config,
            focused: false,
            keys: HashSet::new(),
            mouse_buttons: HashSet::new(),
            mouse_position: None,
            scale_factor: 1.0,
            gamepads: HashSet::new(),
            gamepad_buttons: HashSet::new(),
            gamepad_axes: HashMap::new(),
            pending_frame: Transitions::default(),
            pending_fixed: Transitions::default(),
            frame: Transitions::default(),
            fixed: Transitions::default(),
            in_fixed: false,
            consumed_frame: HashMap::new(),
            consumed_fixed: HashMap::new(),
            window_size: [0, 0],
            pointer_blocked: false,
            keyboard_blocked: false,
            pending_text: String::new(),
            text: String::new(),
        })
    }
}

impl Input {
    fn transitions(&self) -> &Transitions {
        if self.in_fixed {
            &self.fixed
        } else {
            &self.frame
        }
    }

    /// Whether a physical key is currently held.
    pub fn key_held(&self, key: KeyCode) -> bool {
        self.keys.contains(&key)
    }

    /// Whether a physical key was newly pressed in this input snapshot.
    pub fn key_pressed(&self, key: KeyCode) -> bool {
        self.transitions().pressed_keys.contains(&key)
    }

    /// Every key newly pressed in this input snapshot, in no particular
    /// order. Useful for "press a key to bind" screens.
    pub fn pressed_keys(&self) -> impl Iterator<Item = KeyCode> + '_ {
        self.transitions().pressed_keys.iter().copied()
    }

    /// The bindings of a context, whether or not it is active.
    pub fn context_bindings(&self, name: &str) -> Option<&InputContext> {
        self.config.contexts.get(name)
    }

    /// Whether a physical key was released in this input snapshot.
    pub fn key_released(&self, key: KeyCode) -> bool {
        self.transitions().released_keys.contains(&key)
    }

    /// Whether the OS repeated a held key in this input snapshot.
    pub fn key_repeated(&self, key: KeyCode) -> bool {
        self.transitions().repeated_keys.contains(&key)
    }

    /// Physical cursor position relative to the window, if known.
    pub fn mouse_physical_position(&self) -> Option<PhysicalPosition<f64>> {
        self.mouse_position
    }

    /// Logical cursor position relative to the window, if known.
    pub fn mouse_logical_position(&self) -> Option<LogicalPosition<f64>> {
        self.mouse_position
            .map(|position| position.to_logical(self.scale_factor))
    }

    /// Accumulated physical cursor movement in this snapshot.
    pub fn mouse_physical_delta(&self) -> (f64, f64) {
        self.transitions().mouse_delta
    }

    /// Accumulated logical cursor movement in this snapshot.
    pub fn mouse_logical_delta(&self) -> LogicalSize<f64> {
        let (x, y) = self.transitions().mouse_logical_delta;
        LogicalSize::new(x, y)
    }

    /// Accumulated wheel movement measured in lines.
    pub fn scroll_lines(&self) -> (f32, f32) {
        self.transitions().scroll_lines
    }

    /// Accumulated wheel movement measured in physical pixels.
    pub fn scroll_physical_pixels(&self) -> (f64, f64) {
        self.transitions().scroll_pixels
    }

    /// Accumulated wheel movement measured in logical pixels.
    pub fn scroll_logical_pixels(&self) -> (f64, f64) {
        self.transitions().scroll_logical_pixels
    }

    /// Whether a mouse button is held.
    pub fn mouse_held(&self, button: MouseButton) -> bool {
        self.mouse_buttons.contains(&button)
    }

    /// Whether a mouse button was pressed in this snapshot.
    pub fn mouse_pressed(&self, button: MouseButton) -> bool {
        self.transitions().pressed_mouse.contains(&button)
    }

    /// Whether a mouse button was released in this snapshot.
    pub fn mouse_released(&self, button: MouseButton) -> bool {
        self.transitions().released_mouse.contains(&button)
    }

    /// IDs of connected controllers; IDs remain stable during a gilrs session.
    pub fn gamepads(&self) -> impl Iterator<Item = usize> + '_ {
        self.gamepads.iter().copied()
    }

    /// Whether a controller button is held.
    pub fn gamepad_held(&self, id: usize, button: GamepadButton) -> bool {
        self.gamepad_buttons.contains(&(id, button))
    }

    /// Whether a controller button was pressed in this snapshot.
    pub fn gamepad_pressed(&self, id: usize, button: GamepadButton) -> bool {
        self.transitions().pressed_gamepad.contains(&(id, button))
    }

    /// Whether a controller button was released in this snapshot.
    pub fn gamepad_released(&self, id: usize, button: GamepadButton) -> bool {
        self.transitions().released_gamepad.contains(&(id, button))
    }

    /// Whether a controller button repeated in this snapshot.
    pub fn gamepad_repeated(&self, id: usize, button: GamepadButton) -> bool {
        self.transitions().repeated_gamepad.contains(&(id, button))
    }

    /// Current controller axis value, if the controller reported this axis.
    pub fn gamepad_axis(&self, id: usize, axis: GamepadAxis) -> Option<f32> {
        self.gamepad_axes.get(&(id, axis)).copied()
    }

    /// The active context stack, ordered from lowest to highest priority.
    pub fn active_contexts(&self) -> &[String] {
        &self.config.active_contexts
    }

    /// Adds or replaces a context's bindings.
    pub fn set_context(&mut self, name: String, context: InputContext) {
        self.config.contexts.insert(name.clone(), context);
        self.clear_context_edges(&name);
        self.consumed_frame.clear();
        self.consumed_fixed.clear();
    }

    fn clear_context_edges(&mut self, name: &str) {
        // Old edges no longer necessarily correspond to the new bindings.
        for edges in [
            &mut self.pending_frame.pressed_actions,
            &mut self.pending_frame.released_actions,
            &mut self.pending_fixed.pressed_actions,
            &mut self.pending_fixed.released_actions,
            &mut self.frame.pressed_actions,
            &mut self.frame.released_actions,
            &mut self.fixed.pressed_actions,
            &mut self.fixed.released_actions,
        ] {
            edges.retain(|(context, _), _| context != name);
        }
    }

    /// Pushes an existing context to the top of the priority stack.
    pub fn push_context(&mut self, name: &str) -> Result<(), InputError> {
        if !self.config.contexts.contains_key(name) {
            return Err(InputError::UnknownContext(name.to_owned()));
        }
        if self
            .config
            .active_contexts
            .iter()
            .any(|active| active == name)
        {
            return Err(InputError::DuplicateContext(name.to_owned()));
        }
        self.clear_context_edges(name);
        self.config.active_contexts.push(name.to_owned());
        Ok(())
    }

    /// Pops the highest-priority context, if one is active.
    pub fn pop_context(&mut self) -> Option<String> {
        let removed = self.config.active_contexts.pop();
        if let Some(name) = &removed {
            self.clear_context_edges(name);
        }
        // Priority indices may have changed; avoid carrying stale consumption.
        self.consumed_frame.clear();
        self.consumed_fixed.clear();
        removed
    }

    fn context(&self, name: &str) -> Result<(usize, &InputContext), InputError> {
        let context = self
            .config
            .contexts
            .get(name)
            .ok_or_else(|| InputError::UnknownContext(name.to_owned()))?;
        let priority = self
            .config
            .active_contexts
            .iter()
            .position(|active| active == name)
            .ok_or_else(|| InputError::InactiveContext(name.to_owned()))?;
        Ok((priority, context))
    }

    fn visible(&self, key: KeyCode, priority: usize) -> bool {
        self.button_visible(InputButton::Key(key), priority)
    }

    fn button_visible(&self, button: InputButton, priority: usize) -> bool {
        match button {
            InputButton::Mouse(_) if self.pointer_blocked => return false,
            // A focused UI node also owns the controller, so menus do not
            // move the character.
            InputButton::Key(_) | InputButton::Gamepad { .. } if self.keyboard_blocked => {
                return false;
            }
            _ => {}
        }
        let consumed = if self.in_fixed {
            &self.consumed_fixed
        } else {
            &self.consumed_frame
        };
        !consumed.get(&button).is_some_and(|owner| *owner > priority)
    }

    /// Reads a physical button through an active context.
    ///
    /// The low-level `key_*`, `mouse_*`, and `gamepad_*` methods bypass
    /// consumption; use this method when routing input between contexts.
    pub fn button(&self, context: &str, button: InputButton) -> Result<ActionState, InputError> {
        let (priority, _) = self.context(context)?;
        if !self.button_visible(button, priority) {
            return Ok(ActionState::default());
        }
        Ok(match button {
            InputButton::Key(key) => ActionState {
                held: self.key_held(key),
                pressed: self.key_pressed(key),
                released: self.key_released(key),
                repeated: self.key_repeated(key),
            },
            InputButton::Mouse(button) => ActionState {
                held: self.mouse_held(button),
                pressed: self.mouse_pressed(button),
                released: self.mouse_released(button),
                repeated: false,
            },
            InputButton::Gamepad { id, button } => ActionState {
                held: self.gamepad_held(id, button),
                pressed: self.gamepad_pressed(id, button),
                released: self.gamepad_released(id, button),
                repeated: self.gamepad_repeated(id, button),
            },
        })
    }

    /// Reads a physical button and hides it from lower-priority contexts.
    pub fn consume_button(
        &mut self,
        context: &str,
        button: InputButton,
    ) -> Result<ActionState, InputError> {
        let state = self.button(context, button)?;
        let (priority, _) = self.context(context)?;
        self.consume(button, priority);
        Ok(state)
    }

    fn consume(&mut self, button: InputButton, priority: usize) {
        let consumed = if self.in_fixed {
            &mut self.consumed_fixed
        } else {
            &mut self.consumed_frame
        };
        consumed
            .entry(button)
            .and_modify(|owner| *owner = (*owner).max(priority))
            .or_insert(priority);
    }

    /// Reads an action in an active context.
    ///
    /// Process contexts highest-first so an upper context can consume keys
    /// before lower contexts inspect them.
    pub fn action(&self, context: &str, action: &str) -> Result<ActionState, InputError> {
        let (priority, bindings) = self.context(context)?;
        let keys = bindings
            .actions
            .get(action)
            .ok_or_else(|| InputError::UnknownAction {
                context: context.to_owned(),
                action: action.to_owned(),
            })?;
        let transitions = self.transitions();
        let id = (context.to_owned(), action.to_owned());
        let visible_edge = |edges: &ActionEdges| {
            edges
                .get(&id)
                .is_some_and(|keys| keys.iter().any(|key| self.visible(*key, priority)))
        };
        Ok(ActionState {
            held: keys
                .iter()
                .any(|key| self.visible(*key, priority) && self.keys.contains(key)),
            pressed: visible_edge(&transitions.pressed_actions),
            released: visible_edge(&transitions.released_actions),
            repeated: keys
                .iter()
                .any(|key| self.visible(*key, priority) && transitions.repeated_keys.contains(key)),
        })
    }

    /// Reads an action and hides its bound keys from lower-priority contexts.
    pub fn consume_action(
        &mut self,
        context: &str,
        action: &str,
    ) -> Result<ActionState, InputError> {
        let result = self.action(context, action)?;
        let (priority, bindings) = self.context(context)?;
        let keys = bindings
            .actions
            .get(action)
            .expect("action checked above")
            .clone();
        for key in keys {
            self.consume(InputButton::Key(key), priority);
        }
        Ok(result)
    }

    /// Reads a digital axis, with opposite directions canceling each other.
    pub fn axis(&self, context: &str, axis: &str) -> Result<f32, InputError> {
        let (priority, bindings) = self.context(context)?;
        let binding = bindings
            .axes
            .get(axis)
            .ok_or_else(|| InputError::UnknownAxis {
                context: context.to_owned(),
                axis: axis.to_owned(),
            })?;
        let active = |keys: &[KeyCode]| {
            keys.iter()
                .any(|key| self.visible(*key, priority) && self.keys.contains(key))
        };
        Ok(f32::from(active(&binding.positive)) - f32::from(active(&binding.negative)))
    }

    /// Reads an axis and hides its keys from lower-priority contexts.
    pub fn consume_axis(&mut self, context: &str, axis: &str) -> Result<f32, InputError> {
        let result = self.axis(context, axis)?;
        let (priority, bindings) = self.context(context)?;
        let binding = bindings.axes.get(axis).expect("axis checked above").clone();
        for key in binding.negative.into_iter().chain(binding.positive) {
            self.consume(InputButton::Key(key), priority);
        }
        Ok(result)
    }

    /// Advances input state for a new frame.
    #[doc(hidden)]
    pub fn begin_frame(&mut self, paused: bool) {
        self.frame = std::mem::take(&mut self.pending_frame);
        self.text = std::mem::take(&mut self.pending_text);
        self.consumed_frame.clear();
        // Cleared only here (not in `begin_fixed`): a block set during the
        // frame update must also hide input from that frame's fixed updates.
        self.pointer_blocked = false;
        self.keyboard_blocked = false;
        self.in_fixed = false;
        if paused {
            self.pending_fixed = Transitions::default();
        }
    }

    /// Starts input delivery for a fixed update.
    #[doc(hidden)]
    pub fn begin_fixed(&mut self, first: bool) {
        self.fixed = if first {
            std::mem::take(&mut self.pending_fixed)
        } else {
            Transitions::default()
        };
        self.consumed_fixed.clear();
        self.in_fixed = true;
    }

    /// Ends input delivery for a fixed update.
    #[doc(hidden)]
    pub fn end_fixed(&mut self) {
        self.in_fixed = false;
    }

    /// Clears pending fixed-update transitions.
    #[doc(hidden)]
    pub fn discard_fixed(&mut self) {
        self.pending_fixed = Transitions::default();
    }

    /// Clears pending gamepad transitions.
    #[doc(hidden)]
    pub fn discard_gamepad_transitions(&mut self) {
        for transitions in [&mut self.pending_frame, &mut self.pending_fixed] {
            transitions.pressed_gamepad.clear();
            transitions.released_gamepad.clear();
            transitions.repeated_gamepad.clear();
        }
    }

    /// Text typed since the previous frame, as produced by the keyboard
    /// layout (so `Shift+a` is `"A"`). Unlike key codes this respects
    /// layouts and key repeat. It is not hidden by UI blocking.
    pub fn typed_text(&self) -> &str {
        &self.text
    }

    /// Receives text from the platform event loop.
    #[doc(hidden)]
    pub fn text_input(&mut self, text: &str) {
        if self.focused {
            self.pending_text.push_str(text);
        }
    }

    /// Window size in physical pixels, as last reported by the window.
    pub fn window_size(&self) -> [u32; 2] {
        self.window_size
    }

    /// Updates the physical window size.
    #[doc(hidden)]
    pub fn set_window_size(&mut self, size: [u32; 2]) {
        self.window_size = size;
    }

    /// Hides mouse buttons from contexts for the rest of this frame.
    ///
    /// Reads through [`Input::button`], [`Input::action`] and friends see
    /// nothing; the low-level `mouse_*` methods are unaffected.
    pub fn block_pointer(&mut self) {
        self.pointer_blocked = true;
    }

    /// Hides keyboard keys from contexts for the rest of this frame.
    pub fn block_keyboard(&mut self) {
        self.keyboard_blocked = true;
    }

    /// Whether the pointer was blocked this frame.
    pub fn pointer_blocked(&self) -> bool {
        self.pointer_blocked
    }

    /// Whether the keyboard was blocked this frame.
    pub fn keyboard_blocked(&self) -> bool {
        self.keyboard_blocked
    }

    /// Updates the platform DPI scale.
    #[doc(hidden)]
    pub fn set_scale_factor(&mut self, scale: f64) {
        if self.scale_factor != scale {
            // Coordinates from different scales cannot be compared directly.
            self.mouse_position = None;
        }
        self.scale_factor = scale;
    }

    /// Updates the platform focus state.
    #[doc(hidden)]
    pub fn set_focused(&mut self, focused: bool) {
        if self.focused == focused {
            return;
        }
        if !focused {
            self.pending_frame = Transitions::default();
            self.pending_fixed = Transitions::default();
            for key in self.keys.clone() {
                self.key_event(key, false, false);
            }
            for button in self.mouse_buttons.clone() {
                self.mouse_event(button, false);
            }
            for (id, button) in self.gamepad_buttons.clone() {
                self.gamepad_button_event(id, button, false, false);
            }
            self.mouse_position = None;
            self.gamepad_axes.clear();
        }
        self.focused = focused;
    }

    /// Receives a platform keyboard event.
    #[doc(hidden)]
    pub fn key_event(&mut self, key: KeyCode, pressed: bool, repeat: bool) {
        if !self.focused {
            return;
        }
        if pressed && self.keys.contains(&key) {
            if repeat {
                self.pending_frame.repeated_keys.insert(key);
                self.pending_fixed.repeated_keys.insert(key);
            }
            return;
        }
        if !pressed && !self.keys.contains(&key) {
            return;
        }

        // Compare whole action states before and after the key change, so a
        // second binding does not create an extra action press or release.
        let mut before = Vec::new();
        for (context, bindings) in &self.config.contexts {
            for (action, keys) in &bindings.actions {
                if keys.contains(&key) {
                    before.push((
                        (context.clone(), action.clone()),
                        keys.iter().any(|bound| self.keys.contains(bound)),
                    ));
                }
            }
        }
        if pressed {
            self.keys.insert(key);
            self.pending_frame.pressed_keys.insert(key);
            self.pending_fixed.pressed_keys.insert(key);
        } else {
            self.keys.remove(&key);
            self.pending_frame.released_keys.insert(key);
            self.pending_fixed.released_keys.insert(key);
        }
        for (id, was_held) in before {
            let held = self.config.contexts[&id.0].actions[&id.1]
                .iter()
                .any(|bound| self.keys.contains(bound));
            let edges = if !was_held && held {
                Some((
                    &mut self.pending_frame.pressed_actions,
                    &mut self.pending_fixed.pressed_actions,
                ))
            } else if was_held && !held {
                Some((
                    &mut self.pending_frame.released_actions,
                    &mut self.pending_fixed.released_actions,
                ))
            } else {
                None
            };
            if let Some((frame, fixed)) = edges {
                frame.entry(id.clone()).or_default().insert(key);
                fixed.entry(id).or_default().insert(key);
            }
        }
    }

    /// Receives a platform mouse-button event.
    #[doc(hidden)]
    pub fn mouse_event(&mut self, button: MouseButton, pressed: bool) {
        if !self.focused {
            return;
        }
        if pressed && self.mouse_buttons.insert(button) {
            self.pending_frame.pressed_mouse.insert(button);
            self.pending_fixed.pressed_mouse.insert(button);
        } else if !pressed && self.mouse_buttons.remove(&button) {
            self.pending_frame.released_mouse.insert(button);
            self.pending_fixed.released_mouse.insert(button);
        }
    }

    /// Receives a platform pointer position.
    #[doc(hidden)]
    pub fn cursor_moved(&mut self, position: PhysicalPosition<f64>) {
        if !self.focused {
            return;
        }
        if let Some(previous) = self.mouse_position {
            let (x, y) = (position.x - previous.x, position.y - previous.y);
            for transient in [&mut self.pending_frame, &mut self.pending_fixed] {
                transient.mouse_delta.0 += x;
                transient.mouse_delta.1 += y;
                transient.mouse_logical_delta.0 += x / self.scale_factor;
                transient.mouse_logical_delta.1 += y / self.scale_factor;
            }
        }
        self.mouse_position = Some(position);
    }

    /// Receives a platform pointer-leave event.
    #[doc(hidden)]
    pub fn cursor_left(&mut self) {
        self.mouse_position = None;
    }

    /// Receives a platform scroll event.
    #[doc(hidden)]
    pub fn scroll(&mut self, delta: winit::event::MouseScrollDelta) {
        if !self.focused {
            return;
        }
        for transient in [&mut self.pending_frame, &mut self.pending_fixed] {
            match delta {
                winit::event::MouseScrollDelta::LineDelta(x, y) => {
                    transient.scroll_lines.0 += x;
                    transient.scroll_lines.1 += y;
                }
                winit::event::MouseScrollDelta::PixelDelta(position) => {
                    transient.scroll_pixels.0 += position.x;
                    transient.scroll_pixels.1 += position.y;
                    transient.scroll_logical_pixels.0 += position.x / self.scale_factor;
                    transient.scroll_logical_pixels.1 += position.y / self.scale_factor;
                }
            }
        }
    }

    /// Receives a controller connection.
    #[doc(hidden)]
    pub fn gamepad_connected(&mut self, id: usize) {
        self.gamepads.insert(id);
    }

    /// Receives a controller disconnection.
    #[doc(hidden)]
    pub fn gamepad_disconnected(&mut self, id: usize) {
        for (_, button) in self
            .gamepad_buttons
            .clone()
            .into_iter()
            .filter(|(gamepad, _)| *gamepad == id)
        {
            self.gamepad_button_event(id, button, false, false);
        }
        self.gamepad_axes.retain(|(gamepad, _), _| *gamepad != id);
        self.gamepads.remove(&id);
    }

    /// Receives a controller-button event.
    #[doc(hidden)]
    pub fn gamepad_button_event(
        &mut self,
        id: usize,
        button: GamepadButton,
        pressed: bool,
        repeat: bool,
    ) {
        if !self.focused {
            return;
        }
        let key = (id, button);
        if pressed && repeat && self.gamepad_buttons.contains(&key) {
            self.pending_frame.repeated_gamepad.insert(key);
            self.pending_fixed.repeated_gamepad.insert(key);
        } else if pressed && self.gamepad_buttons.insert(key) {
            self.pending_frame.pressed_gamepad.insert(key);
            self.pending_fixed.pressed_gamepad.insert(key);
        } else if !pressed && self.gamepad_buttons.remove(&key) {
            self.pending_frame.released_gamepad.insert(key);
            self.pending_fixed.released_gamepad.insert(key);
        }
    }

    /// Receives a controller-axis event.
    #[doc(hidden)]
    pub fn gamepad_axis_event(&mut self, id: usize, axis: GamepadAxis, value: f32) {
        if self.focused {
            self.gamepad_axes.insert((id, axis), value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::event::MouseScrollDelta;

    fn configured_input() -> Input {
        let mut gameplay = InputContext::default();
        gameplay
            .actions
            .insert("jump".into(), vec![KeyCode::Space, KeyCode::KeyW]);
        gameplay.axes.insert(
            "horizontal".into(),
            AxisBinding {
                negative: vec![KeyCode::KeyA],
                positive: vec![KeyCode::KeyD, KeyCode::ArrowRight],
            },
        );
        let mut menu = InputContext::default();
        menu.actions.insert("confirm".into(), vec![KeyCode::Space]);
        let mut config = InputConfig::default();
        config.contexts.insert("gameplay".into(), gameplay);
        config.contexts.insert("menu".into(), menu);
        config.active_contexts = vec!["gameplay".into(), "menu".into()];
        let mut input = Input::new(config).unwrap();
        input.set_focused(true);
        input
    }

    #[test]
    fn ui_blocks_hide_game_input_for_the_frame() {
        let mut input = configured_input();
        input.key_event(KeyCode::Space, true, false);
        input.begin_frame(false);
        assert!(input.action("gameplay", "jump").unwrap().held);
        input.block_keyboard();
        assert!(!input.action("gameplay", "jump").unwrap().held);
        assert!(
            !input
                .button("gameplay", InputButton::Key(KeyCode::Space))
                .unwrap()
                .held
        );
        input.block_pointer();
        assert!(input.pointer_blocked() && input.keyboard_blocked());
        input.begin_frame(false);
        assert!(!input.keyboard_blocked() && !input.pointer_blocked());
        assert!(input.action("gameplay", "jump").unwrap().held);
    }

    #[test]
    fn keyboard_actions_track_aggregate_edges_repeats_and_focus_loss() {
        let mut input = configured_input();
        input.key_event(KeyCode::Space, true, false);
        input.key_event(KeyCode::Space, true, true);
        input.begin_frame(false);
        let action = input.action("gameplay", "jump").unwrap();
        assert!(action.held && action.pressed && action.repeated && !action.released);
        input.key_event(KeyCode::KeyW, true, false);
        input.key_event(KeyCode::Space, false, false);
        input.begin_frame(false);
        let action = input.action("gameplay", "jump").unwrap();
        assert!(action.held && !action.pressed && !action.released);
        assert!(input.key_pressed(KeyCode::KeyW));
        assert!(input.key_released(KeyCode::Space));

        input.set_focused(false);
        input.set_focused(false);
        input.key_event(KeyCode::KeyW, true, true);
        input.begin_frame(false);
        assert!(!input.key_held(KeyCode::KeyW));
        assert!(input.key_released(KeyCode::KeyW));
        assert!(input.action("gameplay", "jump").unwrap().released);
        assert!(!input.key_repeated(KeyCode::KeyW));
        input.set_focused(true);
        input.key_event(KeyCode::KeyW, true, true);
        input.begin_frame(false);
        assert!(input.key_pressed(KeyCode::KeyW));
        assert!(!input.key_repeated(KeyCode::KeyW));
    }

    #[test]
    fn fixed_transitions_survive_zero_updates_but_are_not_repeated() {
        let mut input = configured_input();
        input.key_event(KeyCode::Space, true, false);
        input.begin_frame(false);
        assert!(input.key_pressed(KeyCode::Space));
        input.key_event(KeyCode::Space, false, false);
        input.begin_frame(false);
        assert!(!input.key_pressed(KeyCode::Space));
        assert!(input.key_released(KeyCode::Space));
        input.begin_fixed(true);
        assert!(input.key_pressed(KeyCode::Space));
        assert!(input.key_released(KeyCode::Space));
        let state = input.action("gameplay", "jump").unwrap();
        assert!(state.pressed && state.released && !state.held);
        input.end_fixed();
        input.begin_fixed(false);
        assert!(!input.key_pressed(KeyCode::Space));
        assert!(!input.key_released(KeyCode::Space));
        input.end_fixed();
        assert!(input.key_released(KeyCode::Space));

        input.key_event(KeyCode::Space, true, false);
        input.begin_frame(true);
        assert!(input.key_pressed(KeyCode::Space));
        input.begin_fixed(true);
        assert!(!input.key_pressed(KeyCode::Space));
    }

    #[test]
    fn contexts_consume_actions_buttons_and_axes_by_priority() {
        let mut input = configured_input();
        input.key_event(KeyCode::Space, true, false);
        input.key_event(KeyCode::KeyD, true, false);
        input.mouse_event(MouseButton::Left, true);
        input.gamepad_connected(2);
        input.gamepad_button_event(2, GamepadButton::South, true, false);
        input.begin_frame(false);
        assert!(input.consume_action("menu", "confirm").unwrap().pressed);
        assert_eq!(
            input.action("gameplay", "jump").unwrap(),
            ActionState::default()
        );
        assert_eq!(input.axis("gameplay", "horizontal").unwrap(), 1.0);
        let mouse = InputButton::Mouse(MouseButton::Left);
        let pad = InputButton::Gamepad {
            id: 2,
            button: GamepadButton::South,
        };
        assert!(input.consume_button("menu", mouse).unwrap().pressed);
        assert!(input.consume_button("menu", pad).unwrap().pressed);
        assert_eq!(
            input.button("gameplay", mouse).unwrap(),
            ActionState::default()
        );
        assert_eq!(
            input.button("gameplay", pad).unwrap(),
            ActionState::default()
        );
        assert!(input.mouse_pressed(MouseButton::Left)); // Raw input bypasses consumption.
        input.key_event(KeyCode::KeyA, true, false);
        input.begin_frame(false);
        assert_eq!(input.axis("gameplay", "horizontal").unwrap(), 0.0);
        assert!(matches!(
            input.push_context("menu"),
            Err(InputError::DuplicateContext(_))
        ));
        assert!(matches!(
            input.action("menu", "missing"),
            Err(InputError::UnknownAction { .. })
        ));
        assert_eq!(input.pop_context().as_deref(), Some("menu"));
        assert!(matches!(
            input.action("menu", "confirm"),
            Err(InputError::InactiveContext(_))
        ));
    }

    #[test]
    fn mouse_coordinates_deltas_scroll_and_focus_reset_are_consistent() {
        let mut input = configured_input();
        input.set_scale_factor(2.0);
        input.cursor_moved(PhysicalPosition::new(200.0, 100.0));
        input.cursor_moved(PhysicalPosition::new(220.0, 104.0));
        input.scroll(MouseScrollDelta::LineDelta(1.0, -2.0));
        input.scroll(MouseScrollDelta::PixelDelta(PhysicalPosition::new(
            8.0, 4.0,
        )));
        input.mouse_event(MouseButton::Right, true);
        input.begin_frame(false);
        assert_eq!(
            input.mouse_logical_position(),
            Some(LogicalPosition::new(110.0, 52.0))
        );
        assert_eq!(input.mouse_physical_delta(), (20.0, 4.0));
        assert_eq!(input.mouse_logical_delta(), LogicalSize::new(10.0, 2.0));
        assert_eq!(input.scroll_lines(), (1.0, -2.0));
        assert_eq!(input.scroll_logical_pixels(), (4.0, 2.0));
        assert!(input.mouse_pressed(MouseButton::Right));
        input.set_scale_factor(1.0);
        input.cursor_moved(PhysicalPosition::new(50.0, 20.0));
        input.begin_frame(false);
        assert_eq!(input.mouse_physical_delta(), (0.0, 0.0));
        assert_eq!(
            input.mouse_logical_position(),
            Some(LogicalPosition::new(50.0, 20.0))
        );
        input.set_focused(false);
        input.begin_frame(false);
        assert!(input.mouse_released(MouseButton::Right));
        assert!(!input.mouse_held(MouseButton::Right));
        assert_eq!(input.mouse_physical_position(), None);
    }

    #[test]
    fn controller_state_handles_edges_axes_disconnect_and_focus() {
        let mut input = configured_input();
        input.gamepad_connected(7);
        input.gamepad_button_event(7, GamepadButton::South, true, false);
        input.gamepad_axis_event(7, GamepadAxis::LeftStickX, 0.75);
        input.begin_frame(false);
        assert_eq!(input.gamepads().collect::<Vec<_>>(), vec![7]);
        assert!(input.gamepad_pressed(7, GamepadButton::South));
        assert_eq!(input.gamepad_axis(7, GamepadAxis::LeftStickX), Some(0.75));
        input.gamepad_button_event(7, GamepadButton::South, true, true);
        input.begin_frame(false);
        assert!(input.gamepad_repeated(7, GamepadButton::South));
        input.gamepad_disconnected(7);
        input.begin_frame(false);
        assert!(input.gamepad_released(7, GamepadButton::South));
        assert!(!input.gamepad_held(7, GamepadButton::South));
        assert_eq!(input.gamepad_axis(7, GamepadAxis::LeftStickX), None);
        assert_eq!(input.gamepads().count(), 0);
    }

    #[test]
    fn parses_bindings_and_rejects_invalid_context_stacks() {
        let config: InputConfig = toml::from_str(
            r#"
                        active_contexts = ["gameplay"]
                        [contexts.gameplay.actions]
                        jump = ["Space", "KeyW"]
                        [contexts.gameplay.axes.horizontal]
                        negative = ["KeyA"]
                        positive = ["KeyD", "ArrowRight"]
                    "#,
        )
        .unwrap();
        assert_eq!(
            config.contexts["gameplay"].actions["jump"],
            [KeyCode::Space, KeyCode::KeyW]
        );
        assert!(Input::new(config.clone()).is_ok());
        let mut missing = config.clone();
        missing.active_contexts.push("missing".into());
        assert!(matches!(
            Input::new(missing),
            Err(InputError::UnknownContext(_))
        ));
        let mut duplicate = config;
        duplicate.active_contexts.push("gameplay".into());
        assert!(matches!(
            Input::new(duplicate),
            Err(InputError::DuplicateContext(_))
        ));
        assert!(
            toml::from_str::<InputConfig>("[contexts.gameplay.actions]\njump = ['not_a_key']")
                .is_err()
        );
    }

    #[test]
    fn rebinding_and_context_activation_do_not_replay_stale_edges() {
        let mut input = configured_input();
        input.key_event(KeyCode::Space, true, false);
        input.begin_frame(false);
        input.consume_action("menu", "confirm").unwrap();
        assert!(!input.action("gameplay", "jump").unwrap().held);
        let mut replacement = InputContext::default();
        replacement
            .actions
            .insert("confirm".into(), vec![KeyCode::KeyD]);
        input.set_context("menu".into(), replacement);
        assert!(input.action("gameplay", "jump").unwrap().held);
        assert!(!input.action("menu", "confirm").unwrap().pressed);
        input.pop_context();
        input.push_context("menu").unwrap();
        assert!(!input.action("menu", "confirm").unwrap().pressed);
    }

    #[test]
    fn pressed_keys_lists_new_presses_and_contexts_are_readable() {
        let mut input = configured_input();
        input.key_event(KeyCode::KeyQ, true, false);
        input.begin_frame(false);
        assert_eq!(
            input.pressed_keys().collect::<Vec<_>>(),
            vec![KeyCode::KeyQ]
        );
        // Held keys are not "newly pressed" in the next snapshot.
        input.begin_frame(false);
        assert_eq!(input.pressed_keys().count(), 0);
        let gameplay = input.context_bindings("gameplay").unwrap();
        assert_eq!(
            gameplay.actions["jump"],
            vec![KeyCode::Space, KeyCode::KeyW]
        );
        assert!(input.context_bindings("missing").is_none());
    }
}
