//! Pointer and keyboard events for the UI tree.
//!
//! [`UiInput`] is a plain snapshot of what the player did this frame, so the
//! logic can be tested without a window. [`Ui::update`] turns it into
//! [`UiEvent`]s and says whether the UI consumed the input.

use std::collections::HashMap;
use std::time::Duration;

use super::{Ui, UiId, UiInputMode, UiRect, WidgetEvent};
use crate::{Fonts, GamepadButton, Input, KeyCode, MouseButton, Time, Vec2, Viewport};

/// Two clicks count as a double-click when they are this close in time...
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(400);
/// ...and within this many UI pixels of each other.
const DOUBLE_CLICK_DISTANCE: f32 = 4.0;

/// Keys the UI listens for.
const UI_KEYS: [KeyCode; 13] = [
    KeyCode::Tab,
    KeyCode::Enter,
    KeyCode::NumpadEnter,
    KeyCode::Space,
    KeyCode::Escape,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::Backspace,
    KeyCode::Delete,
    KeyCode::Home,
    KeyCode::End,
];

/// Mouse wheel pixels that count as one scroll line (touchpads report pixels).
const PIXELS_PER_LINE: f32 = 40.0;

/// A gamepad action for navigating the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiNav {
    /// D-pad up.
    Up,
    /// D-pad down.
    Down,
    /// D-pad left.
    Left,
    /// D-pad right.
    Right,
    /// South face button: activate the focused node.
    Confirm,
    /// East face button: cancel or close.
    Cancel,
}

/// What happened to a node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UiEventKind {
    /// The pointer moved onto the node (or one of its descendants).
    PointerEnter,
    /// The pointer left the node.
    PointerLeave,
    /// A mouse button went down over the node.
    PointerDown(MouseButton),
    /// A mouse button was released.
    PointerUp(MouseButton),
    /// The pointer moved. Sent only to the node that has captured the pointer.
    PointerMove {
        /// Pointer position in UI pixels.
        position: [f32; 2],
        /// Movement since the previous update, in UI pixels.
        delta: [f32; 2],
    },
    /// A button was pressed and released on the same node. A right-click is
    /// `Click` with [`MouseButton::Right`].
    Click(MouseButton),
    /// A second click on the same node soon after the first, sent in
    /// addition to that second [`UiEventKind::Click`].
    DoubleClick(MouseButton),
    /// The node received keyboard focus.
    FocusGained,
    /// The node lost keyboard focus.
    FocusLost,
    /// A key was pressed while the node (or a descendant) had focus. Enter
    /// and Space become [`UiEventKind::Click`] instead.
    KeyPressed(KeyCode),
}

/// An event delivered to one node.
///
/// Events propagate from the node under the pointer upwards, producing one
/// `UiEvent` per receiving node. `target` is where it started, `receiver`
/// is the node being told about it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UiEvent {
    /// The node receiving the event.
    pub receiver: UiId,
    /// The node the event originated at.
    pub target: UiId,
    /// What happened.
    pub kind: UiEventKind,
}

/// A snapshot of the input the UI cares about, in UI-friendly units.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct UiInput {
    /// Pointer position in virtual screen pixels (top-left origin, y down),
    /// or `None` when it is outside the game image.
    pub pointer: Option<[f32; 2]>,
    /// Buttons pressed since the last update.
    pub pressed: Vec<MouseButton>,
    /// Buttons released since the last update.
    pub released: Vec<MouseButton>,
    /// Keys pressed (or repeated) since the last update.
    pub keys_pressed: Vec<KeyCode>,
    /// Whether Shift is held (Shift+Tab moves focus backwards).
    pub shift: bool,
    /// Time since the game started; used to time double-clicks.
    pub elapsed: Duration,
    /// Characters typed since the last update.
    pub text: String,
    /// Wheel movement in lines; positive scrolls up.
    pub scroll: f32,
    /// Gamepad navigation actions since the last update.
    pub nav: Vec<UiNav>,
}

impl UiInput {
    /// Reads the engine's [`Input`] and [`Time`].
    ///
    /// `resolution` is the camera's virtual resolution. The window position
    /// is mapped through the same letterboxed viewport the renderer uses.
    pub fn from_input(input: &Input, time: &Time, resolution: [u32; 2]) -> Self {
        let mut pointer = None;
        if !resolution.contains(&0)
            && let Some(position) = input.mouse_physical_position()
            && let Some(viewport) = Viewport::fit(input.window_size(), resolution)
            && let Ok(Some(local)) =
                viewport.window_to_viewport(Vec2::new(position.x as f32, position.y as f32))
        {
            // `local` is in physical pixels inside the viewport; rescale it
            // to the virtual resolution.
            pointer = Some([
                local.x * resolution[0] as f32 / viewport.width as f32,
                local.y * resolution[1] as f32 / viewport.height as f32,
            ]);
        }
        let buttons = [MouseButton::Left, MouseButton::Right, MouseButton::Middle];
        let pad_actions = [
            (GamepadButton::DPadUp, UiNav::Up),
            (GamepadButton::DPadDown, UiNav::Down),
            (GamepadButton::DPadLeft, UiNav::Left),
            (GamepadButton::DPadRight, UiNav::Right),
            (GamepadButton::South, UiNav::Confirm),
            (GamepadButton::East, UiNav::Cancel),
        ];
        let mut nav = Vec::new();
        for pad in input.gamepads() {
            for (button, action) in pad_actions {
                let direction = !matches!(action, UiNav::Confirm | UiNav::Cancel);
                if (input.gamepad_pressed(pad, button)
                    || (direction && input.gamepad_repeated(pad, button)))
                    && !nav.contains(&action)
                {
                    nav.push(action);
                }
            }
        }
        let (_, wheel_lines) = input.scroll_lines();
        let (_, wheel_pixels) = input.scroll_physical_pixels();
        Self {
            pointer,
            pressed: buttons
                .into_iter()
                .filter(|button| input.mouse_pressed(*button))
                .collect(),
            released: buttons
                .into_iter()
                .filter(|button| input.mouse_released(*button))
                .collect(),
            keys_pressed: UI_KEYS
                .into_iter()
                .filter(|key| {
                    let repeats = matches!(
                        key,
                        KeyCode::ArrowUp
                            | KeyCode::ArrowDown
                            | KeyCode::ArrowLeft
                            | KeyCode::ArrowRight
                            | KeyCode::Backspace
                            | KeyCode::Delete
                    );
                    input.key_pressed(*key) || (repeats && input.key_repeated(*key))
                })
                .collect(),
            shift: input.key_held(KeyCode::ShiftLeft) || input.key_held(KeyCode::ShiftRight),
            // Wall-clock time, so tooltips, double-clicks and menus keep
            // working while the simulation is paused.
            elapsed: time.real_elapsed(),
            text: input.typed_text().to_owned(),
            scroll: wheel_lines + wheel_pixels as f32 / PIXELS_PER_LINE,
            nav,
        }
    }
}

/// The result of one [`Ui::update`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct UiOutput {
    /// Events in the order they happened.
    pub events: Vec<UiEvent>,
    /// What widgets reported: clicks, value changes, drops and so on.
    pub widget_events: Vec<WidgetEvent>,
    /// The UI used the mouse: the pointer is over a node that takes pointer
    /// input, a node has captured it, or a press that started on the UI is
    /// still down (or just ended). The game should ignore the mouse.
    pub pointer_consumed: bool,
    /// A node has keyboard focus, so the game should ignore the keyboard.
    pub keyboard_consumed: bool,
}

#[derive(Debug, Clone)]
struct LastClick {
    button: MouseButton,
    target: UiId,
    position: [f32; 2],
    time: Duration,
}

/// Interaction state kept between updates.
#[derive(Debug, Clone, Default)]
pub(super) struct EventState {
    pub(super) hover: Vec<UiId>,
    // The node each held button went down on.
    pub(super) pressed: HashMap<MouseButton, UiId>,
    pub(super) capture: Option<UiId>,
    // Whether the capture was taken automatically (and ends on release).
    auto_capture: bool,
    pub(super) focus: Option<UiId>,
    last_click: Option<LastClick>,
    pub(super) last_pointer: Option<[f32; 2]>,
    // Events from direct calls such as `set_focus`, delivered by the next update.
    events: Vec<UiEvent>,
}

impl Ui {
    fn emit(&mut self, receiver: UiId, target: UiId, kind: UiEventKind) {
        self.state.events.push(UiEvent {
            receiver,
            target,
            kind,
        });
    }

    /// The nodes an event aimed at `target` is delivered to, in order: the
    /// target itself, then ancestors that take input, stopping after the first
    /// [`UiInputMode::Block`] node.
    pub fn propagation_path(&self, target: UiId) -> Vec<UiId> {
        let mut path = Vec::new();
        let mut current = Some(target);
        while let Some(id) = current {
            let Some(node) = self.node(id) else { break };
            // The target always receives its own event, even if it ignores
            // the pointer (a focused node still gets key presses).
            if id == target || node.input != UiInputMode::Ignore {
                path.push(id);
            }
            if node.input == UiInputMode::Block {
                break;
            }
            current = self.parent(id);
        }
        path
    }

    fn deliver(&mut self, target: UiId, kind: UiEventKind) {
        for receiver in self.propagation_path(target) {
            self.emit(receiver, target, kind);
        }
    }

    /// Whether the pointer is over the node or one of the descendants that
    /// delivers events to it.
    pub fn is_hovered(&self, id: UiId) -> bool {
        self.state.hover.contains(&id)
    }

    /// The node with keyboard focus.
    pub fn focused(&self) -> Option<UiId> {
        self.state.focus
    }

    /// The node that has captured the pointer.
    pub fn captured(&self) -> Option<UiId> {
        self.state.capture
    }

    /// Gives keyboard focus to a node, or clears it with `None`. Unknown
    /// nodes are ignored. Focus events are delivered by the next update.
    pub fn set_focus(&mut self, id: Option<UiId>) {
        if let Some(id) = id
            && !self.contains(id)
        {
            return;
        }
        if self.state.focus == id {
            return;
        }
        if let Some(old) = self.state.focus.take()
            && self.contains(old)
        {
            self.emit(old, old, UiEventKind::FocusLost);
        }
        self.state.focus = id;
        if let Some(new) = id {
            self.emit(new, new, UiEventKind::FocusGained);
        }
    }

    /// Sends every pointer event to this node until
    /// [`Ui::release_pointer`] is called, wherever the pointer goes. Useful
    /// for dragging.
    pub fn capture_pointer(&mut self, id: UiId) {
        if self.contains(id) {
            self.state.capture = Some(id);
            self.state.auto_capture = false;
        }
    }

    /// Ends pointer capture.
    pub fn release_pointer(&mut self) {
        self.state.capture = None;
        self.state.auto_capture = false;
    }

    // Drops interaction state that points at hidden or removed nodes.
    fn prune_state(&mut self) {
        let visible: Vec<UiId> = self.paint_order();
        if let Some(focus) = self.state.focus
            && (!visible.contains(&focus) || !self.is_enabled(focus))
        {
            self.set_focus(None);
        }
        if let Some(capture) = self.state.capture
            && !visible.contains(&capture)
        {
            self.release_pointer();
        }
        self.state.pressed.retain(|_, id| visible.contains(id));
    }

    // Visible, enabled, focusable nodes in paint order, limited to the open
    // dialog when there is one.
    fn focus_candidates(&self) -> Vec<UiId> {
        let scope = self.modal_scope();
        self.paint_order()
            .into_iter()
            .filter(|id| {
                self.node(*id).is_some_and(|node| node.focusable)
                    && self.is_enabled(*id)
                    && scope.is_none_or(|scope| self.in_scope(*id, scope))
            })
            .collect()
    }

    // Focus order is paint order, restricted to focus candidates.
    fn cycle_focus(&mut self, backwards: bool) {
        let order = self.focus_candidates();
        if order.is_empty() {
            return;
        }
        let current = self
            .state
            .focus
            .and_then(|focus| order.iter().position(|id| *id == focus));
        let len = order.len();
        let next = match (current, backwards) {
            (None, false) => 0,
            (None, true) => len - 1,
            (Some(index), false) => (index + 1) % len,
            (Some(index), true) => (index + len - 1) % len,
        };
        self.set_focus(Some(order[next]));
    }

    fn register_click(
        &mut self,
        button: MouseButton,
        target: UiId,
        position: [f32; 2],
        time: Duration,
    ) -> bool {
        let double = self.state.last_click.as_ref().is_some_and(|last| {
            last.button == button
                && last.target == target
                && time.saturating_sub(last.time) <= DOUBLE_CLICK_TIME
                && (last.position[0] - position[0]).hypot(last.position[1] - position[1])
                    <= DOUBLE_CLICK_DISTANCE
        });
        // After a double-click, the next click starts a new sequence.
        self.state.last_click = (!double).then_some(LastClick {
            button,
            target,
            position,
            time,
        });
        double
    }

    /// Lays the UI out, then turns `input` into events.
    ///
    /// Pointer handling, in order: hover changes, pointer movement for a
    /// capturing node, button presses (focus and capture), button releases
    /// (clicks and double-clicks). Keyboard handling follows: Tab cycles
    /// focus, Enter/Space click the focused node, Escape (after being
    /// delivered) clears focus, and other keys go to the focused node.
    pub fn update(&mut self, input: &UiInput, fonts: Option<&Fonts>) -> UiOutput {
        self.runtime.now = input.elapsed;
        self.layout(fonts);
        self.prune_state();

        let scale = self.scale();
        let pointer = input
            .pointer
            .map(|point| [point[0] / scale, point[1] / scale]);
        let hit = pointer.and_then(|point| self.hit_test(point));

        // Hover: everyone who would receive an event aimed at the hit node.
        let new_hover = hit.map_or_else(Vec::new, |hit| self.propagation_path(hit));
        let old_hover = std::mem::take(&mut self.state.hover);
        for &id in &old_hover {
            if !new_hover.contains(&id) && self.contains(id) {
                self.emit(id, id, UiEventKind::PointerLeave);
            }
        }
        for &id in &new_hover {
            if !old_hover.contains(&id) {
                self.emit(id, id, UiEventKind::PointerEnter);
            }
        }
        self.state.hover = new_hover;

        // Only a capturing node hears raw pointer movement.
        if let (Some(capture), Some(point)) = (self.state.capture, pointer)
            && self.state.last_pointer != Some(point)
        {
            let last = self.state.last_pointer.unwrap_or(point);
            self.emit(
                capture,
                capture,
                UiEventKind::PointerMove {
                    position: point,
                    delta: [point[0] - last[0], point[1] - last[1]],
                },
            );
        }
        self.state.last_pointer = pointer;

        for &button in &input.pressed {
            self.handle_press(button, hit);
            if button == MouseButton::Left {
                self.begin_drag_candidate(hit, pointer);
            }
        }
        self.update_drag(pointer, hit);
        let mut released_on_ui = false;
        for &button in &input.released {
            if button == MouseButton::Left && self.finish_drag() {
                // A drop is not a click.
                self.state.pressed.remove(&MouseButton::Left);
                released_on_ui = true;
            }
            released_on_ui |= self.handle_release(button, hit, pointer, input.elapsed);
        }
        // While a screen is listening for a key to bind, the UI ignores keys.
        if !self.runtime.keyboard_capture {
            for &key in &input.keys_pressed {
                self.handle_key(key, input.shift, false);
            }
            for &action in &input.nav {
                self.handle_nav(action, input.shift);
            }
        }

        let events = self.state.events.clone();
        self.process_widgets(input, &events);
        self.update_tooltip(input, pointer);
        self.restyle();
        self.sync_widgets(fonts);
        // Widgets changed nodes; lay out again so drawing and the next
        // frame's hit tests see the result.
        self.layout(fonts);

        UiOutput {
            events: std::mem::take(&mut self.state.events),
            widget_events: std::mem::take(&mut self.runtime.events),
            pointer_consumed: hit.is_some()
                || self.state.capture.is_some()
                || !self.state.pressed.is_empty()
                || released_on_ui,
            keyboard_consumed: self.state.focus.is_some()
                || self.modal_scope().is_some()
                || self.runtime.keyboard_capture,
        }
    }

    fn handle_press(&mut self, button: MouseButton, hit: Option<UiId>) {
        let Some(target) = self.state.capture.or(hit) else {
            // Pressing the game world takes focus away from the UI.
            if button == MouseButton::Left {
                self.set_focus(None);
            }
            return;
        };
        let path = self.propagation_path(target);
        self.deliver(target, UiEventKind::PointerDown(button));
        self.state.pressed.insert(button, target);
        if button == MouseButton::Left {
            let focusable = path.iter().copied().find(|id| {
                self.node(*id).is_some_and(|node| node.focusable) && self.is_enabled(*id)
            });
            self.set_focus(focusable);
        }
        if self.state.capture.is_none()
            && let Some(id) = path
                .iter()
                .copied()
                .find(|id| self.node(*id).is_some_and(|node| node.capture_on_press))
        {
            self.state.capture = Some(id);
            self.state.auto_capture = true;
        }
    }

    // Returns whether the release belongs to the UI.
    fn handle_release(
        &mut self,
        button: MouseButton,
        hit: Option<UiId>,
        pointer: Option<[f32; 2]>,
        now: Duration,
    ) -> bool {
        let down = self.state.pressed.remove(&button);
        let target = self.state.capture.or(hit).or(down);
        if let Some(target) = target {
            self.deliver(target, UiEventKind::PointerUp(button));
        }
        if let Some(down) = down
            && hit == Some(down)
        {
            self.deliver(down, UiEventKind::Click(button));
            if self.register_click(button, down, pointer.unwrap_or([0.0; 2]), now) {
                self.deliver(down, UiEventKind::DoubleClick(button));
            }
        }
        if self.state.auto_capture && self.state.pressed.is_empty() {
            self.release_pointer();
        }
        down.is_some()
    }

    fn handle_key(&mut self, key: KeyCode, shift: bool, from_pad: bool) {
        if key == KeyCode::Tab {
            self.cycle_focus(shift);
            return;
        }
        // Escape backs out of the innermost thing first: a drag, then an open
        // dropdown, then a dialog.
        if key == KeyCode::Escape
            && (self.cancel_drag() || self.close_open_dropdown() || self.dismiss_modal())
        {
            return;
        }
        let arrow = matches!(
            key,
            KeyCode::ArrowUp | KeyCode::ArrowDown | KeyCode::ArrowLeft | KeyCode::ArrowRight
        );
        let Some(focus) = self.state.focus else {
            // Keyboard arrows belong to the game until something is focused;
            // a gamepad D-pad can start UI navigation.
            if from_pad && arrow {
                let first = self.focus_candidates().first().copied();
                self.set_focus(first);
            }
            return;
        };
        match key {
            // Text inputs want these keys themselves.
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Space
                if !self.is_text_input(focus) =>
            {
                self.deliver(focus, UiEventKind::Click(MouseButton::Left));
            }
            KeyCode::Escape => {
                self.deliver(focus, UiEventKind::KeyPressed(key));
                self.set_focus(None);
            }
            _ => {
                self.deliver(focus, UiEventKind::KeyPressed(key));
                if arrow && !self.widget_uses_arrow(focus, key) {
                    self.move_focus(key);
                }
            }
        }
    }

    fn handle_nav(&mut self, action: UiNav, shift: bool) {
        let key = match action {
            UiNav::Up => KeyCode::ArrowUp,
            UiNav::Down => KeyCode::ArrowDown,
            UiNav::Left => KeyCode::ArrowLeft,
            UiNav::Right => KeyCode::ArrowRight,
            UiNav::Confirm => KeyCode::Enter,
            UiNav::Cancel => KeyCode::Escape,
        };
        self.handle_key(key, shift, true);
    }

    // Moves focus to the nearest focusable node in an arrow key's direction.
    // Candidates must lie on that side of the focused node (by rectangle
    // centers); sideways drift counts double so rows and columns win.
    fn move_focus(&mut self, key: KeyCode) {
        let Some(focus) = self.state.focus else {
            return;
        };
        let Some(from) = self.rect(focus) else { return };
        let center = |rect: UiRect| [rect.x + rect.width / 2.0, rect.y + rect.height / 2.0];
        let origin = center(from);
        let mut best: Option<(f32, UiId)> = None;
        for id in self.focus_candidates() {
            let Some(rect) = self.rect(id) else { continue };
            if id == focus {
                continue;
            }
            let point = center(rect);
            let (dx, dy) = (point[0] - origin[0], point[1] - origin[1]);
            let (primary, sideways) = match key {
                KeyCode::ArrowLeft => (-dx, dy.abs()),
                KeyCode::ArrowRight => (dx, dy.abs()),
                KeyCode::ArrowUp => (-dy, dx.abs()),
                _ => (dy, dx.abs()),
            };
            if primary <= 0.0 {
                continue;
            }
            let score = primary + 2.0 * sideways;
            if best.is_none_or(|(lowest, _)| score < lowest) {
                best = Some((score, id));
            }
        }
        if let Some((_, id)) = best {
            self.set_focus(Some(id));
        }
    }
}
