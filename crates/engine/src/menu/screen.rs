//! Screens: named pieces of UI that open on a stack.

use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use crate::{
    EventCursor, Placement, SystemResult, Time, Ui, UiId, UiInputMode, UiNode, WidgetEvent,
    WidgetEventKind, World,
};

use super::{Bindings, MenuError, Templates};

/// The name of a screen, such as `"main_menu"`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScreenId(pub String);

// `From<&str>` lets callers write `"settings".into()` instead of building a
// `ScreenId` by hand.
impl From<&str> for ScreenId {
    fn from(name: &str) -> Self {
        Self(name.to_owned())
    }
}

impl std::fmt::Display for ScreenId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether an open screen freezes the simulation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PausePolicy {
    /// The game keeps running underneath (a HUD, for example).
    Run,
    /// While the screen is open, [`Time`] is paused.
    Pause,
}

/// How a screen appears and disappears.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScreenTransition {
    /// Appear and vanish instantly.
    None,
    /// Fade in and out over this many seconds of real time.
    Fade {
        /// Duration of each fade.
        seconds: f32,
    },
}

/// How a screen behaves while it is open.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenOptions {
    /// A modal screen takes all pointer and keyboard input; screens and
    /// widgets beneath it cannot be reached.
    pub modal: bool,
    /// Whether the screen pauses the simulation.
    pub pause: PausePolicy,
    /// The open and close animation.
    pub transition: ScreenTransition,
    /// Whether Escape closes the screen.
    pub closable: bool,
}

impl Default for ScreenOptions {
    /// A modal, closable screen that fades but does not pause the game.
    fn default() -> Self {
        Self {
            modal: true,
            pause: PausePolicy::Run,
            transition: ScreenTransition::Fade { seconds: 0.15 },
            closable: true,
        }
    }
}

impl ScreenOptions {
    /// A modal screen that pauses the game, such as a menu.
    pub fn pausing() -> Self {
        Self {
            pause: PausePolicy::Pause,
            ..Self::default()
        }
    }

    /// A non-modal, permanent overlay such as a HUD: it ignores Escape,
    /// lets input through, and does not pause.
    pub fn overlay() -> Self {
        Self {
            modal: false,
            closable: false,
            transition: ScreenTransition::None,
            ..Self::default()
        }
    }
}

/// What a screen's builder gets to work with.
pub struct ScreenContext<'a> {
    /// The UI to add widgets to.
    pub ui: &'a mut Ui,
    /// Register data bindings and widget actions here.
    pub bindings: &'a mut Bindings,
    /// Reusable UI templates.
    pub templates: &'a Templates,
    /// Read-only access to game state, for initial widget values.
    pub world: &'a World,
    /// The screen's root node; add everything under it.
    pub root: UiId,
}

// `Rc<dyn Fn(..)>` is a shared, callable value. `dyn` means "any closure with
// this signature" and `Rc` lets us clone the handle cheaply, so the builder can
// run while the registry that stores it is mutably borrowed.
type ScreenBuilder = Rc<dyn Fn(&mut ScreenContext<'_>) -> Result<(), MenuError>>;

struct ScreenDef {
    options: ScreenOptions,
    build: ScreenBuilder,
}

struct OpenScreen {
    id: ScreenId,
    root: UiId,
    options: ScreenOptions,
    // Focus to give back when a modal screen closes.
    restore_focus: Option<UiId>,
}

struct Closing {
    root: UiId,
    seconds: f32,
}

enum Request {
    Push(ScreenId),
    Replace(ScreenId),
    Pop,
    Close(ScreenId),
    Toggle(ScreenId),
    Clear,
}

/// Whether a screen opened or closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenEventKind {
    /// The screen was built and added to the stack.
    Opened,
    /// The screen left the stack (it may still be fading out).
    Closed,
}

/// Sent when a screen opens or closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenEvent {
    /// Which screen.
    pub screen: ScreenId,
    /// What happened to it.
    pub kind: ScreenEventKind,
}

/// The registry of screens and the stack of the ones that are open.
///
/// Requests ([`push`](Self::push), [`pop`](Self::pop) and friends) are queued
/// and applied the next time the `"screens"` system runs, so they are safe to
/// make from anywhere.
#[derive(Default)]
pub struct Screens {
    defs: HashMap<ScreenId, ScreenDef>,
    stack: Vec<OpenScreen>,
    closing: Vec<Closing>,
    requests: VecDeque<Request>,
    // True only while the pause currently in effect was caused by a screen, so
    // closing the last screen never un-pauses a pause the game asked for.
    paused_time: bool,
    cursor: EventCursor<WidgetEvent>,
}

impl Screens {
    /// An empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Defines a screen. `build` runs each time the screen opens and adds
    /// widgets under [`ScreenContext::root`].
    pub fn register(
        &mut self,
        id: impl Into<ScreenId>,
        options: ScreenOptions,
        build: impl Fn(&mut ScreenContext<'_>) -> Result<(), MenuError> + 'static,
    ) -> Result<(), MenuError> {
        let id = id.into();
        if self.defs.contains_key(&id) {
            return Err(MenuError::DuplicateScreen(id));
        }
        self.defs.insert(
            id,
            ScreenDef {
                options,
                build: Rc::new(build),
            },
        );
        Ok(())
    }

    fn check(&self, id: &ScreenId) -> Result<(), MenuError> {
        if self.defs.contains_key(id) {
            Ok(())
        } else {
            Err(MenuError::UnknownScreen(id.clone()))
        }
    }

    /// Opens a screen on top of the stack (ignored if it is already open).
    pub fn push(&mut self, id: impl Into<ScreenId>) -> Result<(), MenuError> {
        let id = id.into();
        self.check(&id)?;
        self.requests.push_back(Request::Push(id));
        Ok(())
    }

    /// Closes the top screen and opens another in its place.
    pub fn replace(&mut self, id: impl Into<ScreenId>) -> Result<(), MenuError> {
        let id = id.into();
        self.check(&id)?;
        self.requests.push_back(Request::Replace(id));
        Ok(())
    }

    /// Closes the top screen.
    pub fn pop(&mut self) {
        self.requests.push_back(Request::Pop);
    }

    /// Closes a screen wherever it is in the stack.
    pub fn close(&mut self, id: impl Into<ScreenId>) {
        self.requests.push_back(Request::Close(id.into()));
    }

    /// Opens the screen if it is closed, or closes it if it is open.
    pub fn toggle(&mut self, id: impl Into<ScreenId>) -> Result<(), MenuError> {
        let id = id.into();
        self.check(&id)?;
        self.requests.push_back(Request::Toggle(id));
        Ok(())
    }

    /// Closes every screen.
    pub fn clear(&mut self) {
        self.requests.push_back(Request::Clear);
    }

    /// Whether the screen is on the stack.
    pub fn is_open(&self, id: impl Into<ScreenId>) -> bool {
        let id = id.into();
        self.stack.iter().any(|open| open.id == id)
    }

    /// The topmost open screen.
    pub fn top(&self) -> Option<&ScreenId> {
        self.stack.last().map(|open| &open.id)
    }

    /// Open screens from bottom to top.
    pub fn stack(&self) -> impl Iterator<Item = &ScreenId> {
        self.stack.iter().map(|open| &open.id)
    }

    /// How many screens are open.
    pub fn len(&self) -> usize {
        self.stack.len()
    }

    /// Whether no screen is open.
    pub fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    /// The root UI node of an open screen.
    pub fn root_of(&self, id: impl Into<ScreenId>) -> Option<UiId> {
        let id = id.into();
        self.stack
            .iter()
            .find(|open| open.id == id)
            .map(|open| open.root)
    }

    /// Whether any open screen modally captures input.
    pub fn has_modal(&self) -> bool {
        self.stack.iter().any(|open| open.options.modal)
    }
}

/// Everything the system needs, borrowed once so helpers can share it.
struct Env<'a> {
    screens: &'a mut Screens,
    ui: &'a mut Ui,
    bindings: &'a mut Bindings,
    templates: &'a Templates,
    world: &'a World,
}

fn first_focusable(ui: &Ui, id: UiId) -> Option<UiId> {
    let node = ui.node(id)?;
    if !node.visible || !node.enabled {
        return None;
    }
    if node.focusable {
        return Some(id);
    }
    ui.children(id)
        .iter()
        .find_map(|child| first_focusable(ui, *child))
}

impl Env<'_> {
    fn open(&mut self, id: ScreenId) -> Result<(), MenuError> {
        if self.screens.is_open(id.clone()) {
            return Ok(());
        }
        let def = self
            .screens
            .defs
            .get(&id)
            .ok_or_else(|| MenuError::UnknownScreen(id.clone()))?;
        let (options, build) = (def.options, Rc::clone(&def.build));
        // Screens stack upward in z, staying below popups (1000) and dialogs.
        let z = 100 + self.screens.stack.len() as i32 * 10;
        let mut node = UiNode::new()
            .with_placement(Placement::fill())
            .with_z(z)
            .with_input(if options.modal {
                UiInputMode::Block
            } else {
                UiInputMode::Ignore
            });
        if matches!(options.transition, ScreenTransition::Fade { .. }) {
            node = node.with_opacity(0.0);
        }
        let root = self.ui.add(None, node)?;
        let built = build(&mut ScreenContext {
            ui: self.ui,
            bindings: self.bindings,
            templates: self.templates,
            world: self.world,
            root,
        });
        if let Err(error) = built {
            self.ui.remove(root);
            return Err(error);
        }
        let mut restore_focus = None;
        if options.modal {
            self.ui.set_modal(root, true);
            restore_focus = self.ui.focused();
            let first = first_focusable(self.ui, root);
            self.ui.set_focus(first);
        }
        self.screens.stack.push(OpenScreen {
            id: id.clone(),
            root,
            options,
            restore_focus,
        });
        let _ = self.world.send_event(ScreenEvent {
            screen: id,
            kind: ScreenEventKind::Opened,
        });
        Ok(())
    }

    fn close_at(&mut self, index: usize) {
        let open = self.screens.stack.remove(index);
        let was_top = index == self.screens.stack.len();
        self.ui.set_modal(open.root, false);
        // A closing screen must not catch clicks while it fades.
        if let Some(node) = self.ui.node_mut(open.root) {
            node.input = UiInputMode::Ignore;
        }
        match open.options.transition {
            ScreenTransition::Fade { seconds } if seconds > 0.0 => {
                self.screens.closing.push(Closing {
                    root: open.root,
                    seconds,
                });
            }
            _ => {
                self.ui.remove(open.root);
            }
        }
        if open.options.modal && was_top {
            let focus = open.restore_focus.filter(|id| self.ui.contains(*id));
            self.ui.set_focus(focus);
        }
        let _ = self.world.send_event(ScreenEvent {
            screen: open.id,
            kind: ScreenEventKind::Closed,
        });
    }

    fn close_screen(&mut self, id: &ScreenId) {
        if let Some(index) = self.screens.stack.iter().position(|open| &open.id == id) {
            self.close_at(index);
        }
    }

    fn pop_top(&mut self) {
        if !self.screens.stack.is_empty() {
            self.close_at(self.screens.stack.len() - 1);
        }
    }

    fn apply(&mut self, request: Request) -> Result<(), MenuError> {
        match request {
            Request::Push(id) => self.open(id)?,
            Request::Replace(id) => {
                self.pop_top();
                self.open(id)?;
            }
            Request::Pop => self.pop_top(),
            Request::Close(id) => self.close_screen(&id),
            Request::Toggle(id) => {
                if self.screens.is_open(id.clone()) {
                    self.close_screen(&id);
                } else {
                    self.open(id)?;
                }
            }
            Request::Clear => {
                while !self.screens.stack.is_empty() {
                    self.pop_top();
                }
            }
        }
        Ok(())
    }
}

/// Opens, closes, fades and pauses for [`Screens`]. Runs once per frame.
pub fn screens_system(world: &mut World) -> SystemResult {
    if !world.has_resource::<Screens>()
        || !world.has_resource::<Ui>()
        || !world.has_resource::<Time>()
    {
        return Ok(());
    }
    let mut screens = world.resource_mut::<Screens>()?;
    let mut ui = world.resource_mut::<Ui>()?;
    let mut bindings = world.resource_mut::<Bindings>()?;
    let templates = world.resource::<Templates>()?;
    let mut time = world.resource_mut::<Time>()?;

    // Escape on a modal screen's root arrives as `Cancelled`.
    let cancelled: Vec<UiId> = {
        let events = world.events::<WidgetEvent>()?;
        events
            .read(&mut screens.cursor)
            .filter(|event| event.kind == WidgetEventKind::Cancelled)
            .map(|event| event.widget)
            .collect()
    };
    for root in cancelled {
        let target = screens
            .stack
            .iter()
            .find(|open| open.root == root && open.options.closable)
            .map(|open| open.id.clone());
        if let Some(id) = target {
            screens.requests.push_back(Request::Close(id));
        }
    }

    let requests: Vec<Request> = screens.requests.drain(..).collect();
    let mut first_error = None;
    {
        let mut env = Env {
            screens: &mut screens,
            ui: &mut ui,
            bindings: &mut bindings,
            templates: &templates,
            world,
        };
        for request in requests {
            if let Err(error) = env.apply(request) {
                first_error.get_or_insert(error);
            }
        }
    }

    // Fades use real time, so they keep animating while the game is paused.
    let dt = time.real_delta().as_secs_f32();
    for open in &screens.stack {
        if let ScreenTransition::Fade { seconds } = open.options.transition
            && let Some(node) = ui.node_mut(open.root)
        {
            node.opacity = (node.opacity + dt / seconds.max(f32::EPSILON)).min(1.0);
        }
    }
    screens.closing.retain(|closing| {
        let Some(node) = ui.node_mut(closing.root) else {
            return false;
        };
        node.opacity -= dt / closing.seconds;
        if node.opacity <= 0.0 {
            ui.remove(closing.root);
            false
        } else {
            true
        }
    });

    let wants_pause = screens
        .stack
        .iter()
        .any(|open| open.options.pause == PausePolicy::Pause);
    if wants_pause && !time.is_paused() {
        time.set_paused(true);
        screens.paused_time = true;
    } else if !wants_pause && screens.paused_time {
        time.set_paused(false);
        screens.paused_time = false;
    }

    match first_error {
        Some(error) => Err(Box::new(error)),
        None => Ok(()),
    }
}
