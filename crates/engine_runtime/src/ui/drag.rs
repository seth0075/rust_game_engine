//! Drag and drop.
//!
//! A *draggable* is any node registered with [`Ui::make_draggable`]; a *drop
//! target* is registered with [`Ui::make_drop_target`]. Items have a numeric
//! `kind` (what sort of thing is being dragged) and a `u64` payload (for
//! example an inventory slot or item id). Targets say which kinds they
//! accept, which is the drop validation.
//!
//! A drag begins once the pointer travels a few pixels with the left button
//! held, so plain clicks on draggable buttons still work. While dragging, a
//! preview node follows the pointer. Releasing over a valid target reports
//! [`WidgetEventKind::Dropped`]; anywhere else reports
//! [`WidgetEventKind::DropRejected`]; Escape cancels.

use super::widget::Z_DRAG;
use super::{
    Length, Placement, Ui, UiContent, UiError, UiId, UiInputMode, UiNode, WidgetEventKind,
};
use crate::MouseButton;

/// Pointer travel, in UI pixels, before a press turns into a drag.
const DRAG_THRESHOLD: f32 = 4.0;

#[derive(Debug, Clone)]
pub(super) struct Draggable {
    kind: u32,
    data: u64,
    preview: Option<UiNode>,
}

#[derive(Debug, Clone)]
pub(super) struct DropTarget {
    accepts: Vec<u32>,
}

#[derive(Debug, Clone)]
pub(super) struct ActiveDrag {
    pub(super) source: UiId,
    kind: u32,
    data: u64,
    preview: UiId,
    // Where inside the source the pointer grabbed it.
    grab: [f32; 2],
}

#[derive(Debug, Clone, Default)]
pub(super) struct DragState {
    // A pressed draggable and where the pointer was, before the threshold.
    candidate: Option<(UiId, [f32; 2])>,
    pub(super) active: Option<ActiveDrag>,
    // The valid drop target under the pointer.
    pub(super) over: Option<UiId>,
    // A drop target under the pointer that does not accept the item.
    refused: Option<UiId>,
}

impl Ui {
    /// Lets the user drag `id`. `kind` classifies the item and `data` is
    /// handed to whoever receives the drop.
    pub fn make_draggable(&mut self, id: UiId, kind: u32, data: u64) -> Result<(), UiError> {
        let node = self.node_mut(id).ok_or(UiError::UnknownNode(id))?;
        // Ignored nodes are invisible to the pointer and could never be grabbed.
        if node.input == UiInputMode::Ignore {
            node.input = UiInputMode::Bubble;
        }
        self.draggables.insert(
            id,
            Draggable {
                kind,
                data,
                preview: None,
            },
        );
        Ok(())
    }

    /// Replaces the default drag preview (a copy of the node's look) with a
    /// custom node. Its placement, input and z are overridden.
    pub fn set_drag_preview(&mut self, id: UiId, preview: UiNode) -> Result<(), UiError> {
        match self.draggables.get_mut(&id) {
            Some(draggable) => {
                draggable.preview = Some(preview);
                Ok(())
            }
            None => Err(UiError::WrongWidget(id)),
        }
    }

    /// Lets items be dropped on `id`. An empty `accepts` list takes every kind.
    pub fn make_drop_target(&mut self, id: UiId, accepts: &[u32]) -> Result<(), UiError> {
        let node = self.node_mut(id).ok_or(UiError::UnknownNode(id))?;
        if node.input == UiInputMode::Ignore {
            node.input = UiInputMode::Bubble;
        }
        self.drop_targets.insert(
            id,
            DropTarget {
                accepts: accepts.to_vec(),
            },
        );
        Ok(())
    }

    /// The node currently being dragged.
    pub fn dragging(&self) -> Option<UiId> {
        self.drag.active.as_ref().map(|drag| drag.source)
    }

    /// The drop target that would accept the dragged item right now.
    pub fn drop_hover(&self) -> Option<UiId> {
        self.drag.over
    }

    /// Remembers which draggable the pointer went down on.
    pub(super) fn begin_drag_candidate(&mut self, hit: Option<UiId>, pointer: Option<[f32; 2]>) {
        self.drag.candidate = None;
        let (Some(hit), Some(pointer)) = (hit, pointer) else {
            return;
        };
        let mut current = Some(hit);
        while let Some(id) = current {
            if self.draggables.contains_key(&id) && self.is_enabled(id) {
                self.drag.candidate = Some((id, pointer));
                return;
            }
            current = self.parent(id);
        }
    }

    /// Starts a drag once the pointer has moved far enough, and keeps the
    /// preview and drop target up to date.
    pub(super) fn update_drag(&mut self, pointer: Option<[f32; 2]>, hit: Option<UiId>) {
        let held = self.state.pressed.contains_key(&MouseButton::Left);
        if self.drag.active.is_none() {
            let Some((source, start)) = self.drag.candidate else {
                return;
            };
            if !held || !self.contains(source) {
                self.drag.candidate = None;
                return;
            }
            let Some(pointer) = pointer else { return };
            if (pointer[0] - start[0]).hypot(pointer[1] - start[1]) <= DRAG_THRESHOLD {
                return;
            }
            self.start_drag(source, start);
        }

        let Some(active) = self.drag.active.clone() else {
            return;
        };
        if !self.contains(active.source) {
            self.remove(active.preview);
            self.drag = DragState::default();
            return;
        }
        if let Some(pointer) = pointer {
            let position = [pointer[0] - active.grab[0], pointer[1] - active.grab[1]];
            if let Some(node) = self.node_mut(active.preview) {
                node.placement = Placement::absolute(position[0], position[1]);
            }
        }
        self.drag.over = None;
        self.drag.refused = None;
        let mut current = hit;
        while let Some(id) = current {
            if let Some(target) = self.drop_targets.get(&id) {
                let valid = self.is_enabled(id)
                    && !self.is_within(id, active.source)
                    && (target.accepts.is_empty() || target.accepts.contains(&active.kind));
                if valid {
                    self.drag.over = Some(id);
                } else {
                    self.drag.refused = Some(id);
                }
                break;
            }
            current = self.parent(id);
        }
    }

    fn start_drag(&mut self, source: UiId, start: [f32; 2]) {
        let Some(draggable) = self.draggables.get(&source).cloned() else {
            return;
        };
        let Some(rect) = self.rect(source) else {
            return;
        };
        let mut preview = match draggable.preview {
            Some(node) => node,
            None => {
                let mut node = self.node(source).cloned().unwrap_or_default();
                // Show something even when the source draws only through
                // child nodes, which the copy does not include.
                if node.background.is_none()
                    && node.skin.is_none()
                    && node.content == UiContent::Empty
                {
                    node.background = Some([1.0, 1.0, 1.0, 0.35]);
                }
                node.size = [Length::Fixed(rect.width), Length::Fixed(rect.height)];
                node.margin = Default::default();
                node.min_size = [0.0; 2];
                node.max_size = [f32::INFINITY; 2];
                node.layout = Default::default();
                node.clip_children = false;
                node.focusable = false;
                node.capture_on_press = false;
                node.visible = true;
                node.enabled = true;
                node
            }
        };
        preview.placement = Placement::absolute(rect.x, rect.y);
        preview.input = UiInputMode::Ignore;
        preview.z = Z_DRAG;
        preview.visible = true;
        let Ok(preview) = self.add(None, preview) else {
            return;
        };
        self.drag.active = Some(ActiveDrag {
            source,
            kind: draggable.kind,
            data: draggable.data,
            preview,
            grab: [start[0] - rect.x, start[1] - rect.y],
        });
        self.push_widget_event(source, WidgetEventKind::DragStarted);
    }

    /// Ends the drag when the left button was released. Returns whether a
    /// drag was in progress (so the release must not also count as a click).
    pub(super) fn finish_drag(&mut self) -> bool {
        self.drag.candidate = None;
        let Some(active) = self.drag.active.take() else {
            return false;
        };
        self.remove(active.preview);
        match self.drag.over.take() {
            Some(target) => self.push_widget_event(
                target,
                WidgetEventKind::Dropped {
                    source: active.source,
                    kind: active.kind,
                    data: active.data,
                },
            ),
            None => self.push_widget_event(
                active.source,
                WidgetEventKind::DropRejected {
                    target: self.drag.refused,
                    kind: active.kind,
                    data: active.data,
                },
            ),
        }
        self.drag.refused = None;
        true
    }

    /// Escape: abandons the drag. Returns whether one was in progress.
    pub(super) fn cancel_drag(&mut self) -> bool {
        self.drag.candidate = None;
        let Some(active) = self.drag.active.take() else {
            return false;
        };
        self.remove(active.preview);
        self.drag.over = None;
        self.drag.refused = None;
        // The button is still down; its release must not click the source.
        self.state.pressed.remove(&MouseButton::Left);
        self.push_widget_event(active.source, WidgetEventKind::DragCancelled);
        true
    }
}
