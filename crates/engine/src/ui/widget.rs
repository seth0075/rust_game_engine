//! Widget types, builders, and getters/setters.
//!
//! A widget is a small tree of ordinary [`UiNode`]s plus an entry in the
//! [`Ui`]'s widget table, keyed by the widget's *root* node. The root is the
//! node that receives pointer and keyboard events; its visual children
//! ignore the pointer. [`Ui::update`](crate::Ui::update) reacts to the
//! events, changes the widget's state and reports it as [`WidgetEvent`]s.
//!
//! Setters such as [`Ui::set_checked`] change state directly and do **not**
//! produce events; events mean "the user did something".

use std::time::Duration;

use super::textedit::TextField;
use super::theme::{StyleRole, Theme};
use super::{
    Anchor, CrossAlign, Length, Placement, Ui, UiContent, UiEdges, UiError, UiId, UiImage,
    UiInputMode, UiLayout, UiNode, UiText,
};
use crate::{TextAlign, TextStyle};

/// Something a widget reports after the user interacts with it.
#[derive(Debug, Clone, PartialEq)]
pub struct WidgetEvent {
    /// The widget's root node. For [`WidgetEventKind::Dropped`] it is the
    /// drop target; for the other drag events it is the dragged widget.
    pub widget: UiId,
    /// What happened.
    pub kind: WidgetEventKind,
}

/// The kinds of [`WidgetEvent`].
#[derive(Debug, Clone, PartialEq)]
pub enum WidgetEventKind {
    /// A button was clicked (or activated with Enter/Space/gamepad).
    Pressed,
    /// A checkbox changed; holds the new state.
    Toggled(bool),
    /// A slider's value changed by user input.
    ValueChanged(f32),
    /// The text of a text input changed.
    TextChanged(String),
    /// Enter was pressed in a text input.
    TextSubmitted(String),
    /// A tab was chosen (zero-based index).
    TabSelected(usize),
    /// A dropdown option was chosen (zero-based index).
    OptionSelected(usize),
    /// A dialog closed: `Some(index)` of the button clicked, or `None` for
    /// Escape.
    DialogClosed(Option<usize>),
    /// Escape was pressed while this node (made modal with
    /// [`Ui::set_modal`]) was the topmost modal region.
    Cancelled,
    /// The pointer moved far enough to start dragging this widget.
    DragStarted,
    /// A drag of this widget was cancelled with Escape.
    DragCancelled,
    /// A dragged item was dropped on this widget.
    Dropped {
        /// The dragged widget.
        source: UiId,
        /// The numeric kind given to [`Ui::make_draggable`].
        kind: u32,
        /// The payload given to [`Ui::make_draggable`].
        data: u64,
    },
    /// This dragged widget was released where it could not be dropped.
    DropRejected {
        /// The drop target under the pointer that refused it, if any.
        target: Option<UiId>,
        /// The dragged item's kind.
        kind: u32,
        /// The dragged item's payload.
        data: u64,
    },
}

/// The nodes of a scroll view: put children under `content`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiScrollView {
    /// The clipped viewport (the widget root).
    pub root: UiId,
    /// The node to add scrolling children to.
    pub content: UiId,
}

/// The nodes of a tab container: put page contents under `pages[i]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiTabs {
    /// The widget root.
    pub root: UiId,
    /// One container per tab, in order.
    pub pages: Vec<UiId>,
}

/// The nodes of a modal dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UiDialog {
    /// The full-screen overlay; show it with [`Ui::open_dialog`].
    pub root: UiId,
    /// The dialog box in the middle of the overlay.
    pub panel: UiId,
}

/// The widget kinds. Internal bookkeeping; see the module docs.
#[derive(Debug, Clone)]
pub(super) enum Widget {
    Button,
    Checkbox {
        checked: bool,
        mark: UiId,
    },
    Slider {
        value: f32,
        min: f32,
        max: f32,
        step: f32,
        fill: UiId,
        thumb: UiId,
    },
    Progress {
        value: f32,
        fill: UiId,
    },
    TextInput {
        field: TextField,
        placeholder: String,
        max_len: Option<usize>,
        text: UiId,
        caret: UiId,
        last_edit: Duration,
    },
    Scroll {
        content: UiId,
        track: UiId,
        thumb: UiId,
        offset: f32,
    },
    ScrollTrack(UiId),
    ScrollThumb(UiId),
    Tabs {
        buttons: Vec<UiId>,
        pages: Vec<UiId>,
        selected: usize,
    },
    TabButton {
        tabs: UiId,
        index: usize,
    },
    Dropdown {
        options: Vec<String>,
        selected: usize,
        label: UiId,
        list: UiId,
        items: Vec<UiId>,
        open: bool,
    },
    DropdownItem {
        dropdown: UiId,
        index: usize,
    },
    Modal {
        buttons: Vec<UiId>,
        restore_focus: Option<UiId>,
    },
    ModalButton {
        dialog: UiId,
        index: usize,
    },
}

/// Which theme role a node uses and whose interaction state it follows.
#[derive(Debug, Clone, Copy)]
pub(super) struct Styled {
    pub(super) role: StyleRole,
    pub(super) source: UiId,
}

// Theme numbers copied out so builders can keep mutating the `Ui`.
struct Metrics {
    text: TextStyle,
    font_size: f32,
    padding: f32,
    spacing: f32,
    overlay: [f32; 4],
}

/// Z values that keep popups above ordinary nodes.
pub(super) const Z_POPUP: i32 = 1000;
pub(super) const Z_MODAL: i32 = 2000;
pub(super) const Z_TOOLTIP: i32 = 2500;
pub(super) const Z_DRAG: i32 = 3000;

pub(super) fn snap(value: f32, min: f32, max: f32, step: f32) -> f32 {
    let mut value = value.clamp(min, max);
    if step > 0.0 {
        value = (min + ((value - min) / step).round() * step).clamp(min, max);
    }
    value
}

impl Ui {
    /// Sets the theme and restyles every widget immediately.
    pub fn set_theme(&mut self, theme: Theme) {
        self.theme = Some(theme);
    }

    /// The current theme.
    pub fn theme(&self) -> Option<&Theme> {
        self.theme.as_ref()
    }

    fn metrics(&self) -> Result<Metrics, UiError> {
        let theme = self.theme.as_ref().ok_or(UiError::MissingTheme)?;
        Ok(Metrics {
            text: theme.text_style(),
            font_size: theme.font_size,
            padding: theme.padding,
            spacing: theme.spacing,
            overlay: theme.overlay,
        })
    }

    fn add_styled(
        &mut self,
        parent: Option<UiId>,
        node: UiNode,
        role: StyleRole,
        source: Option<UiId>,
    ) -> Result<UiId, UiError> {
        let id = self.add(parent, node)?;
        self.styled.insert(
            id,
            Styled {
                role,
                source: source.unwrap_or(id),
            },
        );
        Ok(id)
    }

    /// Enables or disables a node and everything under it.
    pub fn set_enabled(&mut self, id: UiId, enabled: bool) {
        if let Some(node) = self.node_mut(id) {
            node.enabled = enabled;
        }
    }

    /// Whether the node and all of its ancestors are enabled.
    pub fn is_enabled(&self, id: UiId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            let Some(entry) = self.entry(id) else {
                return false;
            };
            if !entry.node.enabled {
                return false;
            }
            current = entry.parent;
        }
        true
    }

    // ----- Basic widgets -------------------------------------------------

    /// A text label.
    pub fn add_label(&mut self, parent: Option<UiId>, text: &str) -> Result<UiId, UiError> {
        let m = self.metrics()?;
        let node = UiNode::new().with_text(UiText::new(text, m.text));
        self.add_styled(parent, node, StyleRole::Label, None)
    }

    /// An image of a fixed size in UI pixels.
    pub fn add_image(
        &mut self,
        parent: Option<UiId>,
        image: UiImage,
        size: [f32; 2],
    ) -> Result<UiId, UiError> {
        self.add(
            parent,
            UiNode::new()
                .with_fixed_size(size[0], size[1])
                .with_image(image),
        )
    }

    /// A themed container that blocks the pointer.
    pub fn add_panel(&mut self, parent: Option<UiId>, layout: UiLayout) -> Result<UiId, UiError> {
        let m = self.metrics()?;
        let node = UiNode::new()
            .with_layout(layout)
            .with_padding(UiEdges::all(m.padding))
            .with_input(UiInputMode::Block);
        self.add_styled(parent, node, StyleRole::Panel, None)
    }

    /// A push button. Listen for [`WidgetEventKind::Pressed`].
    pub fn add_button(&mut self, parent: Option<UiId>, label: &str) -> Result<UiId, UiError> {
        let m = self.metrics()?;
        let node = UiNode::new()
            .with_padding(UiEdges::symmetric(m.padding * 2.0, m.padding))
            .with_text(UiText::new(label, m.text).aligned(TextAlign::Center))
            .with_input(UiInputMode::Block)
            .with_focusable();
        let id = self.add_styled(parent, node, StyleRole::Button, None)?;
        self.widgets.insert(id, Widget::Button);
        Ok(id)
    }

    /// A checkbox with a label.
    pub fn add_checkbox(
        &mut self,
        parent: Option<UiId>,
        label: &str,
        checked: bool,
    ) -> Result<UiId, UiError> {
        let m = self.metrics()?;
        let root = self.add(
            parent,
            UiNode::new()
                .with_layout(UiLayout::Horizontal {
                    spacing: m.spacing,
                    align: CrossAlign::Center,
                })
                .with_input(UiInputMode::Block)
                .with_focusable(),
        )?;
        let size = m.font_size + 4.0;
        let frame = self.add_styled(
            Some(root),
            UiNode::new().with_fixed_size(size, size),
            StyleRole::Field,
            Some(root),
        )?;
        let mark = self.add_styled(
            Some(frame),
            UiNode::new()
                .with_placement(Placement::fill())
                .with_margin(UiEdges::all(2.0)),
            StyleRole::Fill,
            Some(root),
        )?;
        self.set_visible(mark, checked);
        if !label.is_empty() {
            self.add_styled(
                Some(root),
                UiNode::new().with_text(UiText::new(label, m.text)),
                StyleRole::Label,
                Some(root),
            )?;
        }
        self.widgets
            .insert(root, Widget::Checkbox { checked, mark });
        Ok(root)
    }

    /// A horizontal slider from `min` to `max`. A `step` above zero snaps the
    /// value to multiples of it.
    pub fn add_slider(
        &mut self,
        parent: Option<UiId>,
        range: [f32; 2],
        step: f32,
        value: f32,
        width: f32,
    ) -> Result<UiId, UiError> {
        let m = self.metrics()?;
        let height = m.font_size + 4.0;
        let root = self.add_styled(
            parent,
            UiNode::new()
                .with_fixed_size(width, height)
                .with_input(UiInputMode::Block)
                .with_focusable()
                .with_capture_on_press(),
            StyleRole::Track,
            None,
        )?;
        let fill = self.add_styled(
            Some(root),
            UiNode::new().with_margin(UiEdges::all(1.0)),
            StyleRole::Fill,
            Some(root),
        )?;
        let thumb = self.add_styled(
            Some(root),
            UiNode::new().with_fixed_size(6.0, height),
            StyleRole::Thumb,
            Some(root),
        )?;
        let (min, max) = (range[0], range[1].max(range[0]));
        self.widgets.insert(
            root,
            Widget::Slider {
                value: snap(value, min, max, step),
                min,
                max,
                step,
                fill,
                thumb,
            },
        );
        Ok(root)
    }

    /// A progress bar showing `value` from 0 to 1.
    pub fn add_progress_bar(
        &mut self,
        parent: Option<UiId>,
        value: f32,
        width: f32,
    ) -> Result<UiId, UiError> {
        let m = self.metrics()?;
        let root = self.add_styled(
            parent,
            UiNode::new().with_fixed_size(width, m.font_size),
            StyleRole::Track,
            None,
        )?;
        let fill = self.add_styled(
            Some(root),
            UiNode::new().with_margin(UiEdges::all(1.0)),
            StyleRole::Fill,
            Some(root),
        )?;
        self.widgets.insert(
            root,
            Widget::Progress {
                value: value.clamp(0.0, 1.0),
                fill,
            },
        );
        Ok(root)
    }

    /// A single-line text box. `max_len` limits the number of characters.
    pub fn add_text_input(
        &mut self,
        parent: Option<UiId>,
        placeholder: &str,
        width: f32,
        max_len: Option<usize>,
    ) -> Result<UiId, UiError> {
        let m = self.metrics()?;
        let root = self.add_styled(
            parent,
            UiNode::new()
                .with_fixed_size(width, m.font_size + m.padding * 2.0)
                .with_padding(UiEdges::all(m.padding))
                .with_input(UiInputMode::Block)
                .with_focusable()
                .with_clip_children(),
            StyleRole::Field,
            None,
        )?;
        let text = self.add_styled(
            Some(root),
            UiNode::new().with_text(UiText::new("", m.text)),
            StyleRole::Label,
            Some(root),
        )?;
        let caret = self.add_styled(
            Some(root),
            UiNode::new().with_fixed_size(1.0, m.font_size).hidden(),
            StyleRole::Fill,
            Some(root),
        )?;
        self.widgets.insert(
            root,
            Widget::TextInput {
                field: TextField::default(),
                placeholder: placeholder.to_owned(),
                max_len,
                text,
                caret,
                last_edit: Duration::ZERO,
            },
        );
        Ok(root)
    }

    // ----- Containers ----------------------------------------------------

    /// A vertically scrolling container of a fixed size.
    pub fn add_scroll_view(
        &mut self,
        parent: Option<UiId>,
        size: [f32; 2],
    ) -> Result<UiScrollView, UiError> {
        let m = self.metrics()?;
        let root = self.add_styled(
            parent,
            UiNode::new()
                .with_fixed_size(size[0], size[1])
                .with_clip_children()
                .with_input(UiInputMode::Bubble),
            StyleRole::Panel,
            None,
        )?;
        let content = self.add(
            Some(root),
            UiNode::new()
                .with_size(Length::Fill(1.0), Length::Auto)
                .with_margin(UiEdges {
                    right: 10.0,
                    ..UiEdges::default()
                })
                .with_layout(UiLayout::vertical(m.spacing)),
        )?;
        let track = self.add_styled(
            Some(root),
            UiNode::new()
                .with_placement(Placement::anchored(
                    Anchor::TOP_RIGHT,
                    Anchor::TOP_RIGHT,
                    [0.0, 0.0],
                ))
                .with_size(Length::Fixed(6.0), Length::Percent(1.0))
                .with_input(UiInputMode::Block),
            StyleRole::Track,
            None,
        )?;
        let thumb = self.add_styled(
            Some(track),
            UiNode::new()
                .with_input(UiInputMode::Block)
                .with_capture_on_press(),
            StyleRole::Thumb,
            None,
        )?;
        self.widgets.insert(
            root,
            Widget::Scroll {
                content,
                track,
                thumb,
                offset: 0.0,
            },
        );
        self.widgets.insert(track, Widget::ScrollTrack(root));
        self.widgets.insert(thumb, Widget::ScrollThumb(root));
        Ok(UiScrollView { root, content })
    }

    /// A tab bar over a page area of `size`. Pages fill the area and stack
    /// their children vertically.
    pub fn add_tabs(
        &mut self,
        parent: Option<UiId>,
        titles: &[&str],
        size: [f32; 2],
    ) -> Result<UiTabs, UiError> {
        let m = self.metrics()?;
        let root = self.add(parent, UiNode::new().with_layout(UiLayout::vertical(0.0)))?;
        let bar = self.add(
            Some(root),
            UiNode::new().with_layout(UiLayout::horizontal(m.spacing)),
        )?;
        let area = self.add_styled(
            Some(root),
            UiNode::new()
                .with_fixed_size(size[0], size[1])
                .with_input(UiInputMode::Block),
            StyleRole::Panel,
            None,
        )?;
        let mut buttons = Vec::new();
        let mut pages = Vec::new();
        for (index, title) in titles.iter().enumerate() {
            let button = self.add_styled(
                Some(bar),
                UiNode::new()
                    .with_padding(UiEdges::symmetric(m.padding * 2.0, m.padding))
                    .with_text(UiText::new(*title, m.text.clone()).aligned(TextAlign::Center))
                    .with_input(UiInputMode::Block)
                    .with_focusable(),
                StyleRole::Button,
                None,
            )?;
            self.widgets
                .insert(button, Widget::TabButton { tabs: root, index });
            buttons.push(button);
            let mut page = UiNode::new()
                .with_placement(Placement::fill())
                .with_padding(UiEdges::all(m.padding))
                .with_layout(UiLayout::vertical(m.spacing));
            page.visible = index == 0;
            pages.push(self.add(Some(area), page)?);
        }
        self.widgets.insert(
            root,
            Widget::Tabs {
                buttons,
                pages: pages.clone(),
                selected: 0,
            },
        );
        Ok(UiTabs { root, pages })
    }

    /// A dropdown menu. Its list opens over everything else.
    pub fn add_dropdown(
        &mut self,
        parent: Option<UiId>,
        options: &[&str],
        selected: usize,
        width: f32,
    ) -> Result<UiId, UiError> {
        let m = self.metrics()?;
        let selected = selected.min(options.len().saturating_sub(1));
        let root = self.add_styled(
            parent,
            UiNode::new()
                .with_fixed_size(width, m.font_size + m.padding * 2.0)
                .with_padding(UiEdges::all(m.padding))
                .with_input(UiInputMode::Block)
                .with_focusable(),
            StyleRole::Field,
            None,
        )?;
        let label = self.add_styled(
            Some(root),
            UiNode::new().with_text(UiText::new(
                options.get(selected).copied().unwrap_or(""),
                m.text.clone(),
            )),
            StyleRole::Label,
            Some(root),
        )?;
        self.add_styled(
            Some(root),
            UiNode::new()
                .with_placement(Placement::anchored(
                    Anchor::RIGHT,
                    Anchor::RIGHT,
                    [0.0, 0.0],
                ))
                .with_text(UiText::new("v", m.text.clone())),
            StyleRole::Label,
            Some(root),
        )?;
        let list = self.add_styled(
            None,
            UiNode::new()
                .with_size(Length::Fixed(width), Length::Auto)
                .with_padding(UiEdges::all(1.0))
                .with_layout(UiLayout::Vertical {
                    spacing: 0.0,
                    align: CrossAlign::Stretch,
                })
                .with_input(UiInputMode::Block)
                .with_z(Z_POPUP)
                .hidden(),
            StyleRole::Panel,
            None,
        )?;
        let mut items = Vec::new();
        for (index, option) in options.iter().enumerate() {
            let item = self.add_styled(
                Some(list),
                UiNode::new()
                    .with_padding(UiEdges::all(m.padding))
                    .with_text(UiText::new(*option, m.text.clone()))
                    .with_input(UiInputMode::Block)
                    .with_focusable(),
                StyleRole::Button,
                None,
            )?;
            self.widgets.insert(
                item,
                Widget::DropdownItem {
                    dropdown: root,
                    index,
                },
            );
            items.push(item);
        }
        self.widgets.insert(
            root,
            Widget::Dropdown {
                options: options.iter().map(|option| (*option).to_owned()).collect(),
                selected,
                label,
                list,
                items,
                open: false,
            },
        );
        Ok(root)
    }

    /// A modal dialog, hidden until [`Ui::open_dialog`]. While open it
    /// captures all pointer and keyboard input; Escape closes it. Listen for
    /// [`WidgetEventKind::DialogClosed`].
    pub fn add_dialog(
        &mut self,
        title: &str,
        message: &str,
        buttons: &[&str],
    ) -> Result<UiDialog, UiError> {
        let m = self.metrics()?;
        let root = self.add(
            None,
            UiNode::new()
                .with_placement(Placement::fill())
                .with_background(m.overlay)
                .with_input(UiInputMode::Block)
                .with_z(Z_MODAL)
                .hidden(),
        )?;
        let panel = self.add_styled(
            Some(root),
            UiNode::new()
                .with_placement(Placement::centered())
                .with_size(Length::Fixed(260.0), Length::Auto)
                .with_padding(UiEdges::all(m.padding * 2.0))
                .with_layout(UiLayout::Vertical {
                    spacing: m.spacing * 2.0,
                    align: CrossAlign::Stretch,
                })
                .with_input(UiInputMode::Block),
            StyleRole::Panel,
            None,
        )?;
        self.add_label(Some(panel), title)?;
        let body = self.add_label(Some(panel), message)?;
        if let Some(UiContent::Text(text)) = self.node_mut(body).map(|node| &mut node.content) {
            text.wrap = true;
        }
        let row = self.add(
            Some(panel),
            UiNode::new().with_layout(UiLayout::horizontal(m.spacing)),
        )?;
        let mut ids = Vec::new();
        for (index, label) in buttons.iter().enumerate() {
            let button = self.add_button(Some(row), label)?;
            self.widgets.insert(
                button,
                Widget::ModalButton {
                    dialog: root,
                    index,
                },
            );
            ids.push(button);
        }
        self.widgets.insert(
            root,
            Widget::Modal {
                buttons: ids,
                restore_focus: None,
            },
        );
        Ok(UiDialog { root, panel })
    }

    /// Text shown after the pointer rests on `id` (or its descendants) for a
    /// moment. `None` removes it.
    pub fn set_tooltip(&mut self, id: UiId, text: Option<&str>) {
        match text {
            Some(text) if self.contains(id) => {
                self.tooltips.insert(id, text.to_owned());
            }
            _ => {
                self.tooltips.remove(&id);
            }
        }
    }

    // ----- Reading and writing widget state -------------------------------

    /// A checkbox's state.
    pub fn checked(&self, id: UiId) -> Option<bool> {
        match self.widgets.get(&id)? {
            Widget::Checkbox { checked, .. } => Some(*checked),
            _ => None,
        }
    }

    /// Sets a checkbox without producing an event.
    pub fn set_checked(&mut self, id: UiId, value: bool) -> Result<(), UiError> {
        match self.widgets.get_mut(&id) {
            Some(Widget::Checkbox { checked, .. }) => {
                *checked = value;
                Ok(())
            }
            _ => Err(UiError::WrongWidget(id)),
        }
    }

    /// A slider's value.
    pub fn slider_value(&self, id: UiId) -> Option<f32> {
        match self.widgets.get(&id)? {
            Widget::Slider { value, .. } => Some(*value),
            _ => None,
        }
    }

    /// Sets a slider (clamped and snapped) without producing an event.
    pub fn set_slider_value(&mut self, id: UiId, new: f32) -> Result<(), UiError> {
        match self.widgets.get_mut(&id) {
            Some(Widget::Slider {
                value,
                min,
                max,
                step,
                ..
            }) => {
                *value = snap(new, *min, *max, *step);
                Ok(())
            }
            _ => Err(UiError::WrongWidget(id)),
        }
    }

    /// A progress bar's value from 0 to 1.
    pub fn progress(&self, id: UiId) -> Option<f32> {
        match self.widgets.get(&id)? {
            Widget::Progress { value, .. } => Some(*value),
            _ => None,
        }
    }

    /// Sets a progress bar (clamped to 0..=1).
    pub fn set_progress(&mut self, id: UiId, new: f32) -> Result<(), UiError> {
        match self.widgets.get_mut(&id) {
            Some(Widget::Progress { value, .. }) => {
                *value = new.clamp(0.0, 1.0);
                Ok(())
            }
            _ => Err(UiError::WrongWidget(id)),
        }
    }

    /// A text input's contents.
    pub fn text_value(&self, id: UiId) -> Option<&str> {
        match self.widgets.get(&id)? {
            Widget::TextInput { field, .. } => Some(field.text()),
            _ => None,
        }
    }

    /// Replaces a text input's contents (cut to its length limit) without
    /// producing an event.
    pub fn set_text_value(&mut self, id: UiId, text: &str) -> Result<(), UiError> {
        match self.widgets.get_mut(&id) {
            Some(Widget::TextInput { field, max_len, .. }) => {
                let limit = max_len.unwrap_or(usize::MAX);
                let kept: String = text
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(limit)
                    .collect();
                field.set_text(&kept);
                Ok(())
            }
            _ => Err(UiError::WrongWidget(id)),
        }
    }

    /// The selected tab.
    pub fn selected_tab(&self, id: UiId) -> Option<usize> {
        match self.widgets.get(&id)? {
            Widget::Tabs { selected, .. } => Some(*selected),
            _ => None,
        }
    }

    /// Chooses a tab without producing an event. Out-of-range is ignored.
    pub fn select_tab(&mut self, id: UiId, index: usize) -> Result<(), UiError> {
        match self.widgets.get_mut(&id) {
            Some(Widget::Tabs {
                selected, pages, ..
            }) => {
                if index < pages.len() {
                    *selected = index;
                }
                Ok(())
            }
            _ => Err(UiError::WrongWidget(id)),
        }
    }

    /// The selected dropdown option.
    pub fn selected_option(&self, id: UiId) -> Option<usize> {
        match self.widgets.get(&id)? {
            Widget::Dropdown { selected, .. } => Some(*selected),
            _ => None,
        }
    }

    /// Chooses a dropdown option without producing an event.
    pub fn select_option(&mut self, id: UiId, index: usize) -> Result<(), UiError> {
        match self.widgets.get_mut(&id) {
            Some(Widget::Dropdown {
                selected, options, ..
            }) => {
                if index < options.len() {
                    *selected = index;
                }
                Ok(())
            }
            _ => Err(UiError::WrongWidget(id)),
        }
    }

    /// A scroll view's offset in UI pixels.
    pub fn scroll_offset(&self, id: UiId) -> Option<f32> {
        match self.widgets.get(&id)? {
            Widget::Scroll { offset, .. } => Some(*offset),
            _ => None,
        }
    }

    /// Scrolls a view; the offset is clamped to the content on the next update.
    pub fn set_scroll_offset(&mut self, id: UiId, new: f32) -> Result<(), UiError> {
        match self.widgets.get_mut(&id) {
            Some(Widget::Scroll { offset, .. }) => {
                *offset = new.max(0.0);
                Ok(())
            }
            _ => Err(UiError::WrongWidget(id)),
        }
    }

    /// Changes the text of a label, button or any node that shows text.
    pub fn set_label_text(&mut self, id: UiId, text: &str) -> Result<(), UiError> {
        match self.node_mut(id).map(|node| &mut node.content) {
            Some(UiContent::Text(label)) => {
                text.clone_into(&mut label.content);
                Ok(())
            }
            Some(_) => Err(UiError::WrongWidget(id)),
            None => Err(UiError::UnknownNode(id)),
        }
    }

    /// Whether a dialog is currently open.
    pub fn is_dialog_open(&self, id: UiId) -> bool {
        matches!(self.widgets.get(&id), Some(Widget::Modal { .. })) && self.is_visible(id)
    }
}
