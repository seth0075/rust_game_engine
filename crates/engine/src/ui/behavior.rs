//! What widgets do each frame: react to events, keep their visuals in step
//! with their state, apply the theme, and run popups (dropdown lists,
//! dialogs, tooltips).
//!
//! The order inside [`Ui::update`](crate::Ui::update) is: events are
//! produced, [`Ui::process_widgets`] turns them into state changes and
//! [`WidgetEvent`]s, [`Ui::restyle`] applies theme styles, and
//! [`Ui::sync_widgets`] pushes state into the nodes (fill widths, caret
//! position, page visibility...). A final layout then makes the result
//! visible the same frame.

use std::collections::HashSet;
use std::time::Duration;

use super::event::{UiEvent, UiEventKind, UiInput};
use super::textedit::TextField;
use super::theme::WidgetState;
use super::widget::{Styled, Widget, Z_TOOLTIP};
use super::{
    Placement, Ui, UiContent, UiEdges, UiId, UiInputMode, UiNode, UiText, WidgetEvent,
    WidgetEventKind,
};
use crate::{Fonts, KeyCode, MouseButton, StyleRole, TextAlign, TextLayoutOptions};

/// How long the pointer must rest before a tooltip appears.
const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
/// Mouse wheel line size, in UI pixels.
const SCROLL_LINE: f32 = 20.0;
/// Caret blink half-period.
const BLINK_MS: u128 = 530;

#[derive(Debug, Clone, Default)]
pub(super) struct Runtime {
    pub(super) events: Vec<WidgetEvent>,
    pub(super) now: Duration,
    tooltip_owner: Option<UiId>,
    tooltip_since: Duration,
    tooltip_dismissed: bool,
    tooltip_popup: Option<UiId>,
    last_focus: Option<UiId>,
    // Nodes made modal with `Ui::set_modal`, besides dialogs.
    pub(super) modal_roots: HashSet<UiId>,
    // While true the UI ignores keys (a screen is listening for one).
    pub(super) keyboard_capture: bool,
}

impl Ui {
    pub(super) fn push_widget_event(&mut self, widget: UiId, kind: WidgetEventKind) {
        self.runtime.events.push(WidgetEvent { widget, kind });
    }

    /// Whether `node` is `ancestor` or lies under it.
    pub(super) fn is_within(&self, node: UiId, ancestor: UiId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            if id == ancestor {
                return true;
            }
            current = self.parent(id);
        }
        false
    }

    /// The topmost open dialog or modal region, if any. While one is open,
    /// focus movement and Escape are limited to it.
    pub(super) fn modal_scope(&self) -> Option<UiId> {
        self.paint_order().into_iter().rev().find(|id| {
            matches!(self.widgets.get(id), Some(Widget::Modal { .. }))
                || self.runtime.modal_roots.contains(id)
        })
    }

    /// Whether `node` may take focus under the modal region `scope`. A
    /// dropdown list is a separate root, so it counts when its dropdown does.
    pub(super) fn in_scope(&self, node: UiId, scope: UiId) -> bool {
        self.is_within(node, scope)
            || self.widgets.iter().any(|(owner, widget)| {
                matches!(widget, Widget::Dropdown { list, .. }
                    if self.is_within(node, *list) && self.is_within(*owner, scope))
            })
    }

    /// Makes a node a modal region (like a dialog, but you control it):
    /// while it is the topmost visible one, Tab and arrow focus stay inside
    /// it and the game does not get the keyboard. Escape sends
    /// [`WidgetEventKind::Cancelled`] to it. It should also block the
    /// pointer ([`UiInputMode::Block`]) so clicks do not reach what is
    /// behind it.
    pub fn set_modal(&mut self, id: UiId, modal: bool) {
        if modal && self.contains(id) {
            self.runtime.modal_roots.insert(id);
        } else {
            self.runtime.modal_roots.remove(&id);
        }
    }

    /// While `capture` is true the UI ignores every key press, so a screen
    /// can read raw keys (for example to bind a control) without them also
    /// activating widgets.
    pub fn set_keyboard_capture(&mut self, capture: bool) {
        self.runtime.keyboard_capture = capture;
    }

    /// The interaction state a node is drawn in, following `source`.
    pub(super) fn visual_state(&self, source: UiId) -> WidgetState {
        if !self.is_enabled(source) {
            WidgetState::Disabled
        } else if self.state.pressed.get(&MouseButton::Left) == Some(&source)
            && (self.is_hovered(source) || self.state.capture == Some(source))
        {
            WidgetState::Pressed
        } else if self.is_hovered(source) || self.drag.over == Some(source) {
            WidgetState::Hovered
        } else if self.state.focus == Some(source) {
            WidgetState::Focused
        } else {
            WidgetState::Normal
        }
    }

    /// Whether the focused widget uses this arrow key itself, so it must
    /// not also move focus.
    pub(super) fn widget_uses_arrow(&self, focus: UiId, key: KeyCode) -> bool {
        let horizontal = matches!(key, KeyCode::ArrowLeft | KeyCode::ArrowRight);
        let vertical = matches!(key, KeyCode::ArrowUp | KeyCode::ArrowDown);
        match self.widgets.get(&focus) {
            Some(Widget::TextInput { .. }) => horizontal || vertical,
            Some(Widget::Slider { .. } | Widget::TabButton { .. }) => horizontal,
            Some(Widget::Dropdown { open, .. }) => vertical && !open,
            _ => false,
        }
    }

    pub(super) fn is_text_input(&self, id: UiId) -> bool {
        matches!(self.widgets.get(&id), Some(Widget::TextInput { .. }))
    }

    // ----- Event handling -------------------------------------------------

    pub(super) fn process_widgets(&mut self, input: &UiInput, events: &[UiEvent]) {
        let now = self.runtime.now;
        for event in events {
            if event.receiver != event.target || !self.is_enabled(event.receiver) {
                continue;
            }
            let id = event.receiver;
            if !matches!(
                event.kind,
                UiEventKind::Click(MouseButton::Left)
                    | UiEventKind::PointerDown(MouseButton::Left)
                    | UiEventKind::PointerMove { .. }
                    | UiEventKind::KeyPressed(_)
            ) {
                continue;
            }
            let Some(widget) = self.widgets.get(&id).cloned() else {
                continue;
            };
            match (widget, event.kind) {
                (Widget::Button, UiEventKind::Click(_)) => {
                    self.push_widget_event(id, WidgetEventKind::Pressed);
                }
                (Widget::Checkbox { checked, .. }, UiEventKind::Click(_)) => {
                    if let Some(Widget::Checkbox { checked: state, .. }) = self.widgets.get_mut(&id)
                    {
                        *state = !checked;
                    }
                    self.push_widget_event(id, WidgetEventKind::Toggled(!checked));
                }
                (Widget::Slider { .. }, UiEventKind::PointerDown(_)) => {
                    if let Some(point) = self.state.last_pointer {
                        self.slider_to_pointer(id, point[0]);
                    }
                }
                (Widget::Slider { .. }, UiEventKind::PointerMove { position, .. }) => {
                    self.slider_to_pointer(id, position[0]);
                }
                (
                    Widget::Slider {
                        value,
                        min,
                        max,
                        step,
                        ..
                    },
                    UiEventKind::KeyPressed(key @ (KeyCode::ArrowLeft | KeyCode::ArrowRight)),
                ) => {
                    let amount = if step > 0.0 { step } else { (max - min) / 20.0 };
                    let sign = if key == KeyCode::ArrowLeft { -1.0 } else { 1.0 };
                    self.slider_set(id, value + sign * amount);
                }
                (Widget::TextInput { .. }, UiEventKind::KeyPressed(key)) => {
                    self.edit_text_key(id, key, now);
                }
                (Widget::TabButton { tabs, index }, UiEventKind::Click(_)) => {
                    self.choose_tab(tabs, index);
                }
                (
                    Widget::TabButton { tabs, index },
                    UiEventKind::KeyPressed(key @ (KeyCode::ArrowLeft | KeyCode::ArrowRight)),
                ) => {
                    let count = match self.widgets.get(&tabs) {
                        Some(Widget::Tabs { pages, .. }) => pages.len(),
                        _ => 0,
                    };
                    let next = if key == KeyCode::ArrowLeft {
                        index.checked_sub(1)
                    } else {
                        (index + 1 < count).then_some(index + 1)
                    };
                    if let Some(next) = next {
                        self.choose_tab(tabs, next);
                        if let Some(Widget::Tabs { buttons, .. }) = self.widgets.get(&tabs) {
                            let button = buttons[next];
                            self.set_focus(Some(button));
                        }
                    }
                }
                (Widget::Dropdown { open, .. }, UiEventKind::Click(_)) => {
                    if open {
                        self.close_dropdown(id, true);
                    } else {
                        self.open_dropdown(id);
                    }
                }
                (
                    Widget::Dropdown {
                        open: false,
                        selected,
                        options,
                        ..
                    },
                    UiEventKind::KeyPressed(key @ (KeyCode::ArrowUp | KeyCode::ArrowDown)),
                ) => {
                    let next = if key == KeyCode::ArrowUp {
                        selected.checked_sub(1)
                    } else {
                        (selected + 1 < options.len()).then_some(selected + 1)
                    };
                    if let Some(next) = next {
                        self.choose_option(id, next);
                    }
                }
                (Widget::DropdownItem { dropdown, index }, UiEventKind::Click(_)) => {
                    self.choose_option(dropdown, index);
                    self.close_dropdown(dropdown, true);
                }
                (Widget::ModalButton { dialog, index }, UiEventKind::Click(_)) => {
                    self.finish_dialog(dialog, Some(index));
                }
                (Widget::ScrollThumb(scroll), UiEventKind::PointerMove { delta, .. }) => {
                    if let Some((content, viewport, track)) = self.scroll_metrics(scroll)
                        && track > 0.0
                    {
                        self.scroll_by(scroll, delta[1] * content / track, content - viewport);
                    }
                }
                (Widget::ScrollTrack(scroll), UiEventKind::PointerDown(_)) => {
                    self.page_scroll(scroll);
                }
                _ => {}
            }
        }

        // Typed characters go to the focused text input.
        if !input.text.is_empty()
            && let Some(focus) = self.state.focus
            && self.is_enabled(focus)
            && let Some(Widget::TextInput {
                field,
                max_len,
                last_edit,
                ..
            }) = self.widgets.get_mut(&focus)
            && field.insert(&input.text, *max_len)
        {
            *last_edit = now;
            let text = field.text().to_owned();
            self.push_widget_event(focus, WidgetEventKind::TextChanged(text));
        }

        // Mouse wheel scrolls the nearest scroll view under the pointer.
        if input.scroll != 0.0
            && let Some(&hit) = self.state.hover.first()
            && let Some(scroll) = self.scroll_ancestor(hit)
            && let Some((content, viewport, _)) = self.scroll_metrics(scroll)
        {
            self.scroll_by(scroll, -input.scroll * SCROLL_LINE, content - viewport);
        }

        // A press outside an open dropdown closes it.
        if input.pressed.contains(&MouseButton::Left) {
            let hit = self.state.hover.first().copied();
            let open: Vec<(UiId, UiId)> = self
                .widgets
                .iter()
                .filter_map(|(id, widget)| match widget {
                    Widget::Dropdown {
                        open: true, list, ..
                    } => Some((*id, *list)),
                    _ => None,
                })
                .collect();
            for (header, list) in open {
                let inside =
                    hit.is_some_and(|hit| self.is_within(hit, header) || self.is_within(hit, list));
                if !inside {
                    self.close_dropdown(header, false);
                }
            }
        }
    }

    fn slider_set(&mut self, id: UiId, new: f32) {
        let before = self.slider_value(id);
        if self.set_slider_value(id, new).is_ok() {
            let after = self.slider_value(id);
            if before != after
                && let Some(value) = after
            {
                self.push_widget_event(id, WidgetEventKind::ValueChanged(value));
            }
        }
    }

    fn slider_to_pointer(&mut self, id: UiId, x: f32) {
        let Some(rect) = self.rect(id) else { return };
        let Some(Widget::Slider { min, max, .. }) = self.widgets.get(&id) else {
            return;
        };
        let t = if rect.width > 0.0 {
            ((x - rect.x) / rect.width).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let new = min + t * (max - min);
        self.slider_set(id, new);
    }

    fn edit_text_key(&mut self, id: UiId, key: KeyCode, now: Duration) {
        let Some(Widget::TextInput {
            field, last_edit, ..
        }) = self.widgets.get_mut(&id)
        else {
            return;
        };
        *last_edit = now;
        let changed = match key {
            KeyCode::Backspace => field.backspace(),
            KeyCode::Delete => field.delete(),
            KeyCode::ArrowLeft => {
                field.left();
                false
            }
            KeyCode::ArrowRight => {
                field.right();
                false
            }
            KeyCode::Home => {
                field.home();
                false
            }
            KeyCode::End => {
                field.end();
                false
            }
            KeyCode::Enter | KeyCode::NumpadEnter => {
                let text = field.text().to_owned();
                self.push_widget_event(id, WidgetEventKind::TextSubmitted(text));
                return;
            }
            _ => false,
        };
        if changed {
            let text = field.text().to_owned();
            self.push_widget_event(id, WidgetEventKind::TextChanged(text));
        }
    }

    fn choose_tab(&mut self, tabs: UiId, index: usize) {
        if let Some(Widget::Tabs {
            selected, pages, ..
        }) = self.widgets.get_mut(&tabs)
            && index < pages.len()
            && *selected != index
        {
            *selected = index;
            self.push_widget_event(tabs, WidgetEventKind::TabSelected(index));
        }
    }

    fn choose_option(&mut self, dropdown: UiId, index: usize) {
        if let Some(Widget::Dropdown {
            selected, options, ..
        }) = self.widgets.get_mut(&dropdown)
            && index < options.len()
            && *selected != index
        {
            *selected = index;
            self.push_widget_event(dropdown, WidgetEventKind::OptionSelected(index));
        }
    }

    // ----- Dropdowns --------------------------------------------------------

    fn open_dropdown(&mut self, id: UiId) {
        let Some(Widget::Dropdown {
            open,
            list,
            items,
            selected,
            ..
        }) = self.widgets.get_mut(&id)
        else {
            return;
        };
        *open = true;
        let (list, target) = (*list, items.get(*selected).copied());
        self.set_visible(list, true);
        self.set_focus(target);
    }

    /// Closes a dropdown. `restore_focus` moves focus back to the header.
    pub(super) fn close_dropdown(&mut self, id: UiId, restore_focus: bool) {
        let Some(Widget::Dropdown { open, list, .. }) = self.widgets.get_mut(&id) else {
            return;
        };
        if !*open {
            return;
        }
        *open = false;
        let list = *list;
        self.set_visible(list, false);
        if restore_focus {
            self.set_focus(Some(id));
        }
    }

    /// Closes the first open dropdown; returns whether there was one.
    pub(super) fn close_open_dropdown(&mut self) -> bool {
        let open = self.widgets.iter().find_map(|(id, widget)| match widget {
            Widget::Dropdown { open: true, .. } => Some(*id),
            _ => None,
        });
        match open {
            Some(id) => {
                self.close_dropdown(id, true);
                true
            }
            None => false,
        }
    }

    // ----- Dialogs ----------------------------------------------------------

    /// Shows a dialog and moves focus to its first button. Focus returns to
    /// where it was when the dialog closes.
    pub fn open_dialog(&mut self, id: UiId) {
        let focus = self.state.focus;
        let Some(Widget::Modal {
            buttons,
            restore_focus,
        }) = self.widgets.get_mut(&id)
        else {
            return;
        };
        *restore_focus = focus;
        let first = buttons.first().copied();
        self.set_visible(id, true);
        self.set_focus(first);
    }

    /// Hides a dialog without producing a [`WidgetEventKind::DialogClosed`].
    pub fn close_dialog(&mut self, id: UiId) {
        self.hide_dialog(id);
    }

    fn hide_dialog(&mut self, id: UiId) {
        let Some(Widget::Modal { restore_focus, .. }) = self.widgets.get_mut(&id) else {
            return;
        };
        let restore = restore_focus.take();
        self.set_visible(id, false);
        // `prune_state` also clears focus that was inside; restore explicitly.
        self.set_focus(restore.filter(|node| self.is_visible(*node)));
    }

    pub(super) fn finish_dialog(&mut self, id: UiId, result: Option<usize>) {
        self.hide_dialog(id);
        self.push_widget_event(id, WidgetEventKind::DialogClosed(result));
    }

    /// Escape on a dialog or modal region: closes the topmost dialog, or
    /// tells a modal region it was cancelled. Returns whether it did either.
    pub(super) fn dismiss_modal(&mut self) -> bool {
        match self.modal_scope() {
            Some(id) if matches!(self.widgets.get(&id), Some(Widget::Modal { .. })) => {
                self.finish_dialog(id, None);
                true
            }
            Some(id) => {
                self.push_widget_event(id, WidgetEventKind::Cancelled);
                true
            }
            None => false,
        }
    }

    // ----- Scrolling --------------------------------------------------------

    fn scroll_ancestor(&self, from: UiId) -> Option<UiId> {
        let mut current = Some(from);
        while let Some(id) = current {
            if matches!(self.widgets.get(&id), Some(Widget::Scroll { .. })) {
                return Some(id);
            }
            current = self.parent(id);
        }
        None
    }

    // (content height, viewport height, track height) in UI pixels.
    fn scroll_metrics(&self, scroll: UiId) -> Option<(f32, f32, f32)> {
        let Some(Widget::Scroll { content, track, .. }) = self.widgets.get(&scroll) else {
            return None;
        };
        Some((
            self.rect(*content)?.height,
            self.rect(scroll)?.height,
            self.rect(*track)?.height,
        ))
    }

    fn scroll_by(&mut self, scroll: UiId, amount: f32, max: f32) {
        if let Some(Widget::Scroll { offset, .. }) = self.widgets.get_mut(&scroll) {
            *offset = (*offset + amount).clamp(0.0, max.max(0.0));
        }
    }

    fn page_scroll(&mut self, scroll: UiId) {
        let (Some((content, viewport, _)), Some(pointer)) =
            (self.scroll_metrics(scroll), self.state.last_pointer)
        else {
            return;
        };
        let Some(Widget::Scroll { thumb, .. }) = self.widgets.get(&scroll) else {
            return;
        };
        let Some(thumb) = self.rect(*thumb) else {
            return;
        };
        let direction = if pointer[1] < thumb.y { -1.0 } else { 1.0 };
        self.scroll_by(scroll, direction * viewport, content - viewport);
    }

    // ----- Styling ----------------------------------------------------------

    /// Applies the theme to every themed node.
    pub(super) fn restyle(&mut self) {
        let Some(theme) = self.theme.take() else {
            return;
        };
        let entries: Vec<(UiId, Styled)> = self.styled.iter().map(|(id, s)| (*id, *s)).collect();
        for (id, styled) in entries {
            let state = self.visual_state(styled.source);
            let style = theme.style(styled.role).state(state);
            let Some(node) = self.node_mut(id) else {
                continue;
            };
            node.background = style.background;
            node.border = style.border;
            node.skin = style.skin.clone();
            if let UiContent::Text(text) = &mut node.content {
                text.style.color = style.text_color.unwrap_or(theme.text_color);
            }
        }
        self.theme = Some(theme);
    }

    // ----- Keeping nodes in step with widget state ---------------------------

    pub(super) fn sync_widgets(&mut self, fonts: Option<&Fonts>) {
        let ids: Vec<UiId> = self.widgets.keys().copied().collect();
        for id in ids {
            let Some(widget) = self.widgets.get(&id).cloned() else {
                continue;
            };
            match widget {
                Widget::Checkbox { checked, mark } => self.set_visible(mark, checked),
                Widget::Slider {
                    value,
                    min,
                    max,
                    fill,
                    thumb,
                    ..
                } => {
                    let t = if max > min {
                        (value - min) / (max - min)
                    } else {
                        0.0
                    };
                    self.set_placement(fill, Placement::stretch([0.0, 0.0], [t, 1.0]));
                    self.set_placement(thumb, Placement::anchored([t, 0.5], [0.5, 0.5], [0.0; 2]));
                }
                Widget::Progress { value, fill } => {
                    self.set_placement(fill, Placement::stretch([0.0, 0.0], [value, 1.0]));
                }
                Widget::TextInput {
                    field,
                    placeholder,
                    text,
                    caret,
                    last_edit,
                    ..
                } => self.sync_text_input(id, &field, &placeholder, text, caret, last_edit, fonts),
                Widget::Scroll {
                    content,
                    track,
                    thumb,
                    ..
                } => self.sync_scroll(id, content, track, thumb),
                Widget::Tabs {
                    buttons,
                    pages,
                    selected,
                } => {
                    for (index, page) in pages.iter().enumerate() {
                        self.set_visible(*page, index == selected);
                    }
                    for (index, button) in buttons.iter().enumerate() {
                        self.set_role(
                            *button,
                            if index == selected {
                                StyleRole::TabSelected
                            } else {
                                StyleRole::Button
                            },
                        );
                    }
                }
                Widget::Dropdown {
                    options,
                    selected,
                    label,
                    list,
                    items,
                    open,
                } => {
                    if let Some(option) = options.get(selected) {
                        let _ = self.set_label_text(label, option);
                    }
                    for (index, item) in items.iter().enumerate() {
                        self.set_role(
                            *item,
                            if index == selected {
                                StyleRole::TabSelected
                            } else {
                                StyleRole::Button
                            },
                        );
                    }
                    if open {
                        self.position_dropdown(id, list);
                    }
                }
                _ => {}
            }
        }
    }

    fn set_placement(&mut self, id: UiId, placement: Placement) {
        if let Some(node) = self.node_mut(id) {
            node.placement = placement;
        }
    }

    fn set_role(&mut self, id: UiId, role: StyleRole) {
        if let Some(styled) = self.styled.get_mut(&id) {
            styled.role = role;
        }
    }

    // The list opens under the header, or above it when there is no room.
    fn position_dropdown(&mut self, header: UiId, list: UiId) {
        let (Some(header_rect), Some(list_rect)) = (self.rect(header), self.rect(list)) else {
            return;
        };
        let canvas = self.canvas_size();
        let below = header_rect.bottom();
        let y = if below + list_rect.height > canvas[1] && header_rect.y >= list_rect.height {
            header_rect.y - list_rect.height
        } else {
            below
        };
        self.set_placement(list, Placement::absolute(header_rect.x, y));
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_text_input(
        &mut self,
        id: UiId,
        field: &TextField,
        placeholder: &str,
        text: UiId,
        caret: UiId,
        last_edit: Duration,
        fonts: Option<&Fonts>,
    ) {
        let showing_placeholder = field.text().is_empty();
        let theme_colors = self
            .theme
            .as_ref()
            .map(|theme| (theme.disabled_text_color, theme.padding));
        let style = match self.node(text).map(|node| &node.content) {
            Some(UiContent::Text(label)) => label.style.clone(),
            _ => return,
        };
        let shown = if showing_placeholder {
            placeholder
        } else {
            field.text()
        };
        if let Some(node) = self.node_mut(text)
            && let UiContent::Text(label) = &mut node.content
        {
            shown.clone_into(&mut label.content);
            if showing_placeholder && let Some((color, _)) = theme_colors {
                label.style.color = color;
            }
        }

        let caret_x = fonts
            .and_then(|fonts| {
                fonts
                    .layout(
                        field.before_cursor(),
                        &style,
                        &TextLayoutOptions {
                            max_width: None,
                            align: TextAlign::Left,
                        },
                    )
                    .ok()
            })
            .map_or(0.0, |layout| layout.size[0]);
        // Slide the text left when the caret would leave the box.
        let padding = theme_colors.map_or(0.0, |(_, padding)| padding);
        let inner = self
            .rect(id)
            .map_or(0.0, |rect| (rect.width - 2.0 * padding).max(0.0));
        let shift = (caret_x + 2.0 - inner).max(0.0);
        self.set_placement(text, Placement::absolute(-shift, 0.0));
        self.set_placement(caret, Placement::absolute(caret_x - shift, 0.0));

        let blink_on =
            (self.runtime.now.saturating_sub(last_edit).as_millis() / BLINK_MS).is_multiple_of(2);
        let show = self.state.focus == Some(id) && self.is_enabled(id) && blink_on;
        self.set_visible(caret, show);
    }

    fn sync_scroll(&mut self, root: UiId, content: UiId, track: UiId, thumb: UiId) {
        let (Some(content_rect), Some(root_rect)) = (self.rect(content), self.rect(root)) else {
            return;
        };
        let viewport = root_rect.height;
        let max = (content_rect.height - viewport).max(0.0);

        // Keep a newly focused node in view.
        let focus = self.state.focus;
        let focus_changed = focus != self.runtime.last_focus;
        self.runtime.last_focus = focus;
        let reveal = focus
            .filter(|focus| focus_changed && self.is_within(*focus, content))
            .and_then(|focus| self.rect(focus));

        let Some(Widget::Scroll { offset, .. }) = self.widgets.get_mut(&root) else {
            return;
        };
        if let Some(target) = reveal {
            // `target` is in screen UI space; convert to content space.
            let top = target.y - content_rect.y;
            let bottom = top + target.height;
            if top < *offset {
                *offset = top;
            } else if bottom > *offset + viewport {
                *offset = bottom - viewport;
            }
        }
        *offset = offset.clamp(0.0, max);
        let offset = *offset;

        self.set_placement(content, Placement::absolute(0.0, -offset));
        self.set_visible(track, max > 0.0);
        if content_rect.height > 0.0 {
            let start = offset / content_rect.height;
            let end = ((offset + viewport) / content_rect.height).min(1.0);
            self.set_placement(thumb, Placement::stretch([0.0, start], [1.0, end]));
        }
    }

    // ----- Tooltips ---------------------------------------------------------

    pub(super) fn update_tooltip(&mut self, input: &UiInput, pointer: Option<[f32; 2]>) {
        let now = self.runtime.now;
        let mut owner = None;
        let mut current = self.state.hover.first().copied();
        while let Some(id) = current {
            if self.tooltips.contains_key(&id) {
                owner = Some(id);
                break;
            }
            current = self.parent(id);
        }
        if owner != self.runtime.tooltip_owner {
            self.runtime.tooltip_owner = owner;
            self.runtime.tooltip_since = now;
            self.runtime.tooltip_dismissed = false;
        }
        if !input.pressed.is_empty() {
            self.runtime.tooltip_dismissed = true;
        }
        let show = owner.is_some()
            && pointer.is_some()
            && !self.runtime.tooltip_dismissed
            && self.drag.active.is_none()
            && now.saturating_sub(self.runtime.tooltip_since) >= TOOLTIP_DELAY;

        if !show {
            if let Some(popup) = self.runtime.tooltip_popup {
                self.set_visible(popup, false);
            }
            return;
        }
        let (Some(owner), Some(pointer)) = (owner, pointer) else {
            return;
        };
        let Some(content) = self.tooltips.get(&owner).cloned() else {
            return;
        };
        let popup = match self
            .runtime
            .tooltip_popup
            .filter(|popup| self.contains(*popup))
        {
            Some(popup) => popup,
            None => {
                let Some(theme) = &self.theme else { return };
                let node = UiNode::new()
                    .with_padding(UiEdges::all(theme.padding))
                    .with_text(UiText::new("", theme.text_style()))
                    .with_input(UiInputMode::Ignore)
                    .with_z(Z_TOOLTIP);
                let Ok(popup) = self.add_styled_tooltip(node) else {
                    return;
                };
                self.runtime.tooltip_popup = Some(popup);
                popup
            }
        };
        let canvas = self.canvas_size();
        let size = self.rect(popup).map_or([0.0; 2], |r| [r.width, r.height]);
        let x = (pointer[0] + 12.0).min(canvas[0] - size[0]).max(0.0);
        let y = (pointer[1] + 14.0).min(canvas[1] - size[1]).max(0.0);
        let _ = self.set_label_text(popup, &content);
        self.set_placement(popup, Placement::absolute(x, y));
        self.set_visible(popup, true);
    }

    fn add_styled_tooltip(&mut self, node: UiNode) -> Result<UiId, super::UiError> {
        let id = self.add(None, node)?;
        self.styled.insert(
            id,
            Styled {
                role: StyleRole::Tooltip,
                source: id,
            },
        );
        Ok(id)
    }
}
