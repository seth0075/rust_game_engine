//! Connecting widgets to game state, and widget input back to the game.

use std::collections::HashMap;

use crate::{EventCursor, SystemResult, Ui, UiContent, UiId, WidgetEvent, WidgetEventKind, World};

/// A value moving between the game and a widget.
#[derive(Debug, Clone, PartialEq)]
pub enum UiValue {
    /// No value (a button press, for example).
    None,
    /// A checkbox state or a flag.
    Bool(bool),
    /// A slider or progress value.
    Number(f32),
    /// A chosen option or tab.
    Index(usize),
    /// Text.
    Text(String),
}

impl From<bool> for UiValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<f32> for UiValue {
    fn from(value: f32) -> Self {
        Self::Number(value)
    }
}

impl From<String> for UiValue {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<&str> for UiValue {
    fn from(value: &str) -> Self {
        Self::Text(value.to_owned())
    }
}

/// What a bound value controls on its widget.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindTarget {
    /// A label's text (`UiValue::Text`).
    Text,
    /// A checkbox (`UiValue::Bool`).
    Checked,
    /// A slider (`UiValue::Number`).
    Slider,
    /// A progress bar (`UiValue::Number`, 0 to 1).
    Progress,
    /// A dropdown's selection (`UiValue::Index`).
    Selected,
    /// A text input's contents (`UiValue::Text`).
    TextValue,
    /// Whether the node is shown (`UiValue::Bool`).
    Visible,
    /// Whether the node is enabled (`UiValue::Bool`).
    Enabled,
}

/// Sent when the user operates a widget registered with
/// [`Bindings::on_action`]: the UI telling the game that something happened.
#[derive(Debug, Clone, PartialEq)]
pub struct UiAction {
    /// The widget the user operated.
    pub source: UiId,
    /// The name given to [`Bindings::on_action`].
    pub action: String,
    /// The widget's new value, when it has one.
    pub value: UiValue,
}

type Reader = Box<dyn FnMut(&World) -> Option<UiValue>>;

struct Source {
    node: UiId,
    target: BindTarget,
    read: Reader,
    // The last value written to the widget; only a different value is applied.
    last: Option<UiValue>,
}

/// Widget bindings and action names.
///
/// A *binding* pulls a value out of the game each frame and pushes it into a
/// widget, but only when the value changed since last time, so unchanged
/// widgets are never touched. An *action* works in the other direction.
#[derive(Default)]
pub struct Bindings {
    sources: Vec<Source>,
    actions: HashMap<UiId, String>,
    cursor: EventCursor<WidgetEvent>,
    applied: usize,
}

impl Bindings {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps `target` of `node` equal to whatever `read` returns each frame
    /// (`None` leaves the widget alone).
    ///
    /// The reader only gets `&World`, and must not borrow [`Bindings`].
    pub fn bind(
        &mut self,
        node: UiId,
        target: BindTarget,
        read: impl FnMut(&World) -> Option<UiValue> + 'static,
    ) {
        self.sources.push(Source {
            node,
            target,
            read: Box::new(read),
            last: None,
        });
    }

    /// Makes operating `widget` send a [`UiAction`] named `action`.
    pub fn on_action(&mut self, widget: UiId, action: &str) {
        self.actions.insert(widget, action.to_owned());
    }

    /// The action name registered for a widget.
    pub fn action_for(&self, widget: UiId) -> Option<&str> {
        self.actions.get(&widget).map(String::as_str)
    }

    /// How many bindings exist.
    pub fn len(&self) -> usize {
        self.sources.len()
    }

    /// Whether there are no bindings.
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    /// How many times a widget has actually been changed by a binding. Frames
    /// where nothing changed do not add to this.
    pub fn updates_applied(&self) -> usize {
        self.applied
    }
}

/// Writes `value` into the widget if it differs. Returns whether it changed.
fn apply(ui: &mut Ui, node: UiId, target: BindTarget, value: &UiValue) -> bool {
    match (target, value) {
        (BindTarget::Text, UiValue::Text(text)) => {
            let current = match ui.node(node).map(|n| &n.content) {
                Some(UiContent::Text(label)) => label.content.as_str(),
                _ => return false,
            };
            current != text && ui.set_label_text(node, text).is_ok()
        }
        (BindTarget::Checked, UiValue::Bool(flag)) => {
            ui.checked(node).is_some_and(|c| c != *flag) && ui.set_checked(node, *flag).is_ok()
        }
        (BindTarget::Slider, UiValue::Number(number)) => {
            ui.slider_value(node)
                .is_some_and(|v| (v - number).abs() > f32::EPSILON)
                && ui.set_slider_value(node, *number).is_ok()
        }
        (BindTarget::Progress, UiValue::Number(number)) => {
            ui.progress(node)
                .is_some_and(|v| (v - number).abs() > f32::EPSILON)
                && ui.set_progress(node, *number).is_ok()
        }
        (BindTarget::Selected, UiValue::Index(index)) => {
            ui.selected_option(node).is_some_and(|i| i != *index)
                && ui.select_option(node, *index).is_ok()
        }
        (BindTarget::TextValue, UiValue::Text(text)) => {
            ui.text_value(node).is_some_and(|t| t != text) && ui.set_text_value(node, text).is_ok()
        }
        (BindTarget::Visible, UiValue::Bool(flag)) => {
            let changed = ui.node(node).is_some_and(|n| n.visible != *flag);
            if changed {
                ui.set_visible(node, *flag);
            }
            changed
        }
        (BindTarget::Enabled, UiValue::Bool(flag)) => {
            let changed = ui.node(node).is_some_and(|n| n.enabled != *flag);
            if changed {
                ui.set_enabled(node, *flag);
            }
            changed
        }
        _ => false,
    }
}

/// Pushes changed game values into their widgets.
pub fn binding_sync_system(world: &mut World) -> SystemResult {
    if !world.has_resource::<Bindings>() || !world.has_resource::<Ui>() {
        return Ok(());
    }
    let mut bindings = world.resource_mut::<Bindings>()?;
    // Phase one reads the game without touching the UI, so readers may use
    // any resource (including `Ui`) freely.
    let mut changes = Vec::new();
    for source in &mut bindings.sources {
        if let Some(value) = (source.read)(world)
            && source.last.as_ref() != Some(&value)
        {
            source.last = Some(value.clone());
            changes.push((source.node, source.target, value));
        }
    }
    // Phase two writes the UI.
    let mut ui = world.resource_mut::<Ui>()?;
    bindings.sources.retain(|source| ui.contains(source.node));
    bindings.actions.retain(|node, _| ui.contains(*node));
    for (node, target, value) in changes {
        if apply(&mut ui, node, target, &value) {
            bindings.applied += 1;
        }
    }
    Ok(())
}

/// Turns widget events into [`UiAction`] events for registered widgets.
pub fn ui_action_system(world: &mut World) -> SystemResult {
    if !world.has_resource::<Bindings>() {
        return Ok(());
    }
    let mut bindings = world.resource_mut::<Bindings>()?;
    let events: Vec<WidgetEvent> = {
        let queue = world.events::<WidgetEvent>()?;
        queue.read(&mut bindings.cursor).cloned().collect()
    };
    for event in events {
        let Some(action) = bindings.actions.get(&event.widget) else {
            continue;
        };
        let value = match event.kind {
            WidgetEventKind::Pressed => UiValue::None,
            WidgetEventKind::Toggled(flag) => UiValue::Bool(flag),
            WidgetEventKind::ValueChanged(number) => UiValue::Number(number),
            WidgetEventKind::OptionSelected(index) | WidgetEventKind::TabSelected(index) => {
                UiValue::Index(index)
            }
            WidgetEventKind::TextSubmitted(text) => UiValue::Text(text),
            _ => continue,
        };
        world.send_event(UiAction {
            source: event.widget,
            action: action.clone(),
            value,
        })?;
    }
    Ok(())
}
