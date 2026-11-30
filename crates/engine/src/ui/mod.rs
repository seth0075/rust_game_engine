//! A retained-mode UI framework: a tree of rectangles with layout, drawing,
//! and pointer/keyboard events.
//!
//! # Coordinates
//!
//! UI space has its origin at the **top-left**, with **y pointing down**, and
//! is measured in *logical UI pixels*. Multiplying by [`Ui::scale`] gives the
//! engine's virtual screen pixels (which the scene camera's resolution
//! defines). When drawing, those are flipped to the engine's bottom-left
//! screen space.
//!
//! # Using it
//!
//! 1. Build a tree with [`Ui::add`] and [`UiNode`].
//! 2. [`Ui::update`] lays the tree out and turns a [`UiInput`] snapshot into
//!    [`UiEvent`]s. [`UiPlugin`](crate::UiPlugin) does this every frame.
//! 3. [`Ui::draw`] (or [`World::draw_ui`](crate::World::draw_ui)) submits
//!    sprites to a scene.

mod behavior;
mod drag;
mod event;
mod layout;
mod render;
#[cfg(test)]
mod tests;
mod textedit;
mod theme;
mod widget;

use std::collections::HashMap;

use crate::{
    Fonts, Input, ResourceError, SpriteError, SystemResult, TextAlign, TextError, TextStyle,
    Texture, TextureRegion, Time, World,
};

pub use event::{UiEvent, UiEventKind, UiInput, UiNav, UiOutput};
pub use theme::{NineSlice, StateStyle, StyleRole, Theme, WidgetState, WidgetStyle};
pub use widget::{UiDialog, UiScrollView, UiTabs, WidgetEvent, WidgetEventKind};

/// Errors from building or drawing a UI.
#[derive(Debug, thiserror::Error)]
pub enum UiError {
    /// The id does not refer to an existing node (it may have been removed).
    #[error("UI node {0:?} does not exist")]
    UnknownNode(UiId),
    /// A node cannot become its own descendant.
    #[error("a UI node cannot be moved under itself or its descendants")]
    Cycle,
    /// Text could not be laid out or drawn.
    #[error(transparent)]
    Text(#[from] TextError),
    /// A generated sprite was rejected.
    #[error(transparent)]
    Sprite(#[from] SpriteError),
    /// A required world resource is missing or already borrowed.
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// Widgets need a theme; call [`Ui::set_theme`] first.
    #[error("the UI has no theme; call Ui::set_theme before adding widgets")]
    MissingTheme,
    /// A theme file could not be read or parsed.
    #[error("invalid theme: {0}")]
    Theme(String),
    /// The node is not the kind of widget the call needs.
    #[error("UI node {0:?} is not the right kind of widget for this call")]
    WrongWidget(UiId),
}

/// Identifies a UI node.
///
/// The `generation` makes an id from a removed node invalid even when its slot
/// is reused by a newer node, so stale ids are detected instead of silently
/// pointing at the wrong node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct UiId {
    index: u32,
    generation: u32,
}

/// A rectangle in UI space (top-left origin, y down).
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct UiRect {
    /// Left edge.
    pub x: f32,
    /// Top edge.
    pub y: f32,
    /// Width.
    pub width: f32,
    /// Height.
    pub height: f32,
}

impl UiRect {
    /// Creates a rectangle from its top-left corner and size.
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    /// Right edge.
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    /// Bottom edge (larger y, since y points down).
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    /// Whether the point is inside; the left and top edges count, the right
    /// and bottom edges do not.
    pub fn contains(&self, point: [f32; 2]) -> bool {
        point[0] >= self.x
            && point[0] < self.right()
            && point[1] >= self.y
            && point[1] < self.bottom()
    }

    /// The overlapping area, with zero size when the rectangles do not overlap.
    pub fn intersect(&self, other: &UiRect) -> UiRect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        UiRect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
    }

    /// Whether the rectangle covers no area.
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }
}

/// Space on each side of a rectangle; used for margins and padding.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct UiEdges {
    /// Left side.
    pub left: f32,
    /// Top side.
    pub top: f32,
    /// Right side.
    pub right: f32,
    /// Bottom side.
    pub bottom: f32,
}

impl UiEdges {
    /// The same amount on every side.
    pub const fn all(amount: f32) -> Self {
        Self::symmetric(amount, amount)
    }

    /// `horizontal` on the left and right, `vertical` on the top and bottom.
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }

    /// Left plus right.
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }

    /// Top plus bottom.
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }

    // [low side, high side] along an axis (0 = x, 1 = y).
    fn axis(&self, axis: usize) -> [f32; 2] {
        if axis == 0 {
            [self.left, self.right]
        } else {
            [self.top, self.bottom]
        }
    }
}

/// Named anchor points as fractions of the parent: `[0, 0]` is the top-left
/// corner and `[1, 1]` the bottom-right.
#[derive(Debug, Clone, Copy)]
pub struct Anchor;

impl Anchor {
    /// Top-left corner.
    pub const TOP_LEFT: [f32; 2] = [0.0, 0.0];
    /// Middle of the top edge.
    pub const TOP: [f32; 2] = [0.5, 0.0];
    /// Top-right corner.
    pub const TOP_RIGHT: [f32; 2] = [1.0, 0.0];
    /// Middle of the left edge.
    pub const LEFT: [f32; 2] = [0.0, 0.5];
    /// Center.
    pub const CENTER: [f32; 2] = [0.5, 0.5];
    /// Middle of the right edge.
    pub const RIGHT: [f32; 2] = [1.0, 0.5];
    /// Bottom-left corner.
    pub const BOTTOM_LEFT: [f32; 2] = [0.0, 1.0];
    /// Middle of the bottom edge.
    pub const BOTTOM: [f32; 2] = [0.5, 1.0];
    /// Bottom-right corner.
    pub const BOTTOM_RIGHT: [f32; 2] = [1.0, 1.0];
}

/// Where a node sits inside its parent's content box (the parent's rectangle
/// minus its padding). Parents with a stack or grid layout ignore this.
///
/// Each axis is handled separately:
/// - If `anchor_min` and `anchor_max` are equal on that axis, the node is
///   *pinned* to that point. It is moved by `offset`, and its own `pivot`
///   point (a fraction of the node's size) lands on the anchor.
/// - If they differ, the node *stretches* between the two anchor lines, each
///   inset by the matching margin.
///
/// For a pinned node, margins push it inwards from the anchored side.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    /// Lower anchor, as fractions of the parent's content box.
    pub anchor_min: [f32; 2],
    /// Upper anchor; equal to `anchor_min` to pin instead of stretch.
    pub anchor_max: [f32; 2],
    /// Which point of the node sits on the anchor, as fractions of its size.
    pub pivot: [f32; 2],
    /// Extra shift in UI pixels (pinned axes only).
    pub offset: [f32; 2],
}

impl Default for Placement {
    fn default() -> Self {
        Self::absolute(0.0, 0.0)
    }
}

impl Placement {
    /// Absolute position: the node's top-left corner at (`x`, `y`) in the
    /// parent's content box.
    pub const fn absolute(x: f32, y: f32) -> Self {
        Self {
            anchor_min: [0.0, 0.0],
            anchor_max: [0.0, 0.0],
            pivot: [0.0, 0.0],
            offset: [x, y],
        }
    }

    /// Pins `pivot` on the node to `anchor` on the parent, shifted by `offset`.
    pub const fn anchored(anchor: [f32; 2], pivot: [f32; 2], offset: [f32; 2]) -> Self {
        Self {
            anchor_min: anchor,
            anchor_max: anchor,
            pivot,
            offset,
        }
    }

    /// Pins the node's center to the parent's center.
    pub const fn centered() -> Self {
        Self::anchored(Anchor::CENTER, Anchor::CENTER, [0.0, 0.0])
    }

    /// Stretches between two anchors (use margins to inset).
    pub const fn stretch(anchor_min: [f32; 2], anchor_max: [f32; 2]) -> Self {
        Self {
            anchor_min,
            anchor_max,
            pivot: [0.0, 0.0],
            offset: [0.0, 0.0],
        }
    }

    /// Fills the whole parent content box (minus margins).
    pub const fn fill() -> Self {
        Self::stretch([0.0, 0.0], [1.0, 1.0])
    }
}

/// How one dimension of a node is sized.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Length {
    /// An exact number of UI pixels.
    Fixed(f32),
    /// A fraction (1.0 is 100%) of the parent's content size.
    Percent(f32),
    /// Just big enough for the node's content and children.
    #[default]
    Auto,
    /// Takes a share of the leftover space along a stack's main axis, in
    /// proportion to the weight. Across a stack, and in other layouts, it
    /// fills the available space.
    Fill(f32),
}

/// Where children sit across a stack's cross axis (vertically for a
/// horizontal stack, horizontally for a vertical one).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CrossAlign {
    /// Against the start edge (top or left).
    #[default]
    Start,
    /// Centered.
    Center,
    /// Against the end edge (bottom or right).
    End,
    /// Stretched to fill, unless the child has a fixed or percent size.
    Stretch,
}

/// How a node arranges its children.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum UiLayout {
    /// Children position themselves using their [`Placement`].
    #[default]
    Free,
    /// Children left to right.
    Horizontal {
        /// Gap between children.
        spacing: f32,
        /// Vertical alignment.
        align: CrossAlign,
    },
    /// Children top to bottom.
    Vertical {
        /// Gap between children.
        spacing: f32,
        /// Horizontal alignment.
        align: CrossAlign,
    },
    /// Children in rows of `columns` cells, filled left to right then down.
    /// Column widths and row heights fit the largest child in each.
    Grid {
        /// Cells per row (at least 1).
        columns: usize,
        /// Gap between rows and columns.
        spacing: f32,
    },
}

impl UiLayout {
    /// A horizontal stack with start alignment.
    pub const fn horizontal(spacing: f32) -> Self {
        Self::Horizontal {
            spacing,
            align: CrossAlign::Start,
        }
    }

    /// A vertical stack with start alignment.
    pub const fn vertical(spacing: f32) -> Self {
        Self::Vertical {
            spacing,
            align: CrossAlign::Start,
        }
    }

    /// A grid with `columns` columns.
    pub const fn grid(columns: usize, spacing: f32) -> Self {
        Self::Grid { columns, spacing }
    }
}

/// Text shown by a node.
#[derive(Debug, Clone, PartialEq)]
pub struct UiText {
    /// The string to draw.
    pub content: String,
    /// Fonts, size, color and decoration, in logical UI pixels.
    pub style: TextStyle,
    /// Wrap lines at the node's content width.
    pub wrap: bool,
    /// Horizontal alignment inside the node's content box.
    pub align: TextAlign,
}

impl UiText {
    /// Unwrapped, left-aligned text.
    pub fn new(content: impl Into<String>, style: TextStyle) -> Self {
        Self {
            content: content.into(),
            style,
            wrap: false,
            align: TextAlign::Left,
        }
    }

    /// Wraps lines at the node's width.
    pub fn wrapped(mut self) -> Self {
        self.wrap = true;
        self
    }

    /// Sets the alignment.
    pub fn aligned(mut self, align: TextAlign) -> Self {
        self.align = align;
        self
    }
}

/// An image shown by a node, stretched to the node's rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct UiImage {
    /// Source texture.
    pub texture: Texture,
    /// Part of the texture to show; `None` is all of it.
    pub region: Option<TextureRegion>,
    /// RGBA multiplier.
    pub tint: [f32; 4],
}

impl UiImage {
    /// The whole texture, untinted.
    pub fn new(texture: Texture) -> Self {
        Self {
            texture,
            region: None,
            tint: [1.0; 4],
        }
    }
}

/// What a node draws inside its rectangle, besides its background and border.
#[derive(Debug, Default, Clone, PartialEq)]
pub enum UiContent {
    /// Nothing.
    #[default]
    Empty,
    /// A text label.
    Text(UiText),
    /// A picture.
    Image(UiImage),
}

/// How a node takes part in pointer hit testing and event delivery.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum UiInputMode {
    /// Transparent to the pointer. Its children can still be hit.
    #[default]
    Ignore,
    /// Receives pointer events and stops them from reaching its ancestors.
    Block,
    /// Receives pointer events, then lets its ancestors receive them too.
    Bubble,
}

/// One element of the UI tree: how it is sized, placed, drawn and how it
/// reacts to input. The tree links (parent, children) and the computed
/// rectangle live in the [`Ui`], not here.
#[derive(Debug, Clone, PartialEq)]
pub struct UiNode {
    /// Position within the parent (ignored inside stacks and grids).
    pub placement: Placement,
    /// Width and height rules.
    pub size: [Length; 2],
    /// Smallest allowed width and height.
    pub min_size: [f32; 2],
    /// Largest allowed width and height.
    pub max_size: [f32; 2],
    /// Space around the node.
    pub margin: UiEdges,
    /// Space between the node's edge and its children and content.
    pub padding: UiEdges,
    /// How children are arranged.
    pub layout: UiLayout,
    /// What the node itself draws.
    pub content: UiContent,
    /// Optional RGBA fill behind the content.
    pub background: Option<[f32; 4]>,
    /// Optional border: thickness in UI pixels and RGBA color.
    pub border: Option<(f32, [f32; 4])>,
    /// Hidden nodes, and their descendants, are not laid out, drawn or hit.
    pub visible: bool,
    /// Paint order among siblings: higher draws on top (ties keep insertion order).
    pub z: i32,
    /// Crop descendants to this node's rectangle.
    pub clip_children: bool,
    /// Whether keyboard focus can land on this node.
    pub focusable: bool,
    /// Capture the pointer automatically while a button is pressed on this node.
    pub capture_on_press: bool,
    /// How the node reacts to the pointer.
    pub input: UiInputMode,
    /// A textured nine-slice drawn over the background and under the border.
    pub skin: Option<NineSlice>,
    /// Disabled nodes (and their descendants) still block the pointer, but
    /// widgets ignore their input and focus skips them.
    pub enabled: bool,
    /// How opaque the node and everything under it is, from 0.0 (invisible)
    /// to 1.0. Opacities multiply down the tree, so fading a screen's root
    /// fades the whole screen.
    pub opacity: f32,
}

impl Default for UiNode {
    fn default() -> Self {
        Self {
            placement: Placement::default(),
            size: [Length::Auto; 2],
            min_size: [0.0; 2],
            max_size: [f32::INFINITY; 2],
            margin: UiEdges::default(),
            padding: UiEdges::default(),
            layout: UiLayout::default(),
            content: UiContent::default(),
            background: None,
            border: None,
            visible: true,
            z: 0,
            clip_children: false,
            focusable: false,
            capture_on_press: false,
            input: UiInputMode::default(),
            skin: None,
            enabled: true,
            opacity: 1.0,
        }
    }
}

// Builder methods take and return `self` by value so calls chain:
// `UiNode::new().with_fixed_size(10.0, 4.0).with_background(color)`.
impl UiNode {
    /// An empty, visible, auto-sized node.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the placement.
    pub fn with_placement(mut self, placement: Placement) -> Self {
        self.placement = placement;
        self
    }

    /// Sets the width and height rules.
    pub fn with_size(mut self, width: Length, height: Length) -> Self {
        self.size = [width, height];
        self
    }

    /// Sets an exact width and height.
    pub fn with_fixed_size(self, width: f32, height: f32) -> Self {
        self.with_size(Length::Fixed(width), Length::Fixed(height))
    }

    /// Sets the minimum size.
    pub fn with_min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = [width, height];
        self
    }

    /// Sets the maximum size.
    pub fn with_max_size(mut self, width: f32, height: f32) -> Self {
        self.max_size = [width, height];
        self
    }

    /// Sets the margin.
    pub fn with_margin(mut self, margin: UiEdges) -> Self {
        self.margin = margin;
        self
    }

    /// Sets the padding.
    pub fn with_padding(mut self, padding: UiEdges) -> Self {
        self.padding = padding;
        self
    }

    /// Sets how children are arranged.
    pub fn with_layout(mut self, layout: UiLayout) -> Self {
        self.layout = layout;
        self
    }

    /// Shows text.
    pub fn with_text(mut self, text: UiText) -> Self {
        self.content = UiContent::Text(text);
        self
    }

    /// Shows an image.
    pub fn with_image(mut self, image: UiImage) -> Self {
        self.content = UiContent::Image(image);
        self
    }

    /// Fills the background with an RGBA color.
    pub fn with_background(mut self, color: [f32; 4]) -> Self {
        self.background = Some(color);
        self
    }

    /// Draws a border inside the node's edge.
    pub fn with_border(mut self, width: f32, color: [f32; 4]) -> Self {
        self.border = Some((width, color));
        self
    }

    /// Sets the pointer mode.
    pub fn with_input(mut self, input: UiInputMode) -> Self {
        self.input = input;
        self
    }

    /// Sets the paint order among siblings.
    pub fn with_z(mut self, z: i32) -> Self {
        self.z = z;
        self
    }

    /// Crops descendants to this node's rectangle.
    pub fn with_clip_children(mut self) -> Self {
        self.clip_children = true;
        self
    }

    /// Lets keyboard focus land on this node.
    pub fn with_focusable(mut self) -> Self {
        self.focusable = true;
        self
    }

    /// Captures the pointer while a button is pressed on this node.
    pub fn with_capture_on_press(mut self) -> Self {
        self.capture_on_press = true;
        self
    }

    /// Starts hidden.
    pub fn hidden(mut self) -> Self {
        self.visible = false;
        self
    }

    /// Draws a nine-slice skin.
    pub fn with_skin(mut self, skin: NineSlice) -> Self {
        self.skin = Some(skin);
        self
    }

    /// Starts disabled.
    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    /// Sets the opacity (see [`UiNode::opacity`]).
    pub fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity;
        self
    }
}

/// How UI pixels relate to the engine's virtual screen pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UiScaling {
    /// One UI pixel is this many virtual pixels.
    Fixed(f32),
    /// Fit scaling: the UI is authored for a reference size and scaled by the
    /// largest factor that keeps all of it on screen
    /// (`min(width / ref_width, height / ref_height)`). The canvas you lay
    /// out against is then the screen size divided by that scale, so it can
    /// be larger than the reference in one direction.
    Reference {
        /// The size the UI was designed for.
        size: [f32; 2],
    },
}

// Slots are reused after removal. The generation counts reuses.
#[derive(Debug, Clone)]
struct Slot {
    generation: u32,
    entry: Option<Entry>,
}

#[derive(Debug, Clone)]
struct Entry {
    node: UiNode,
    parent: Option<UiId>,
    children: Vec<UiId>,
    // Computed by `Ui::layout`, in UI space.
    rect: UiRect,
}

/// The UI tree and its interaction state (hover, focus, capture).
///
/// Nodes live in an arena (a `Vec` of slots) and refer to each other by
/// [`UiId`], which avoids the ownership tangles of pointer-linked trees.
#[derive(Debug, Clone)]
pub struct Ui {
    slots: Vec<Slot>,
    free: Vec<u32>,
    roots: Vec<UiId>,
    screen: [u32; 2],
    scaling: UiScaling,
    layer: i32,
    state: event::EventState,
    white: Option<Texture>,
    theme: Option<Theme>,
    // Widget bookkeeping, keyed by the widget's root node.
    widgets: HashMap<UiId, widget::Widget>,
    styled: HashMap<UiId, widget::Styled>,
    tooltips: HashMap<UiId, String>,
    runtime: behavior::Runtime,
    drag: drag::DragState,
    draggables: HashMap<UiId, drag::Draggable>,
    drop_targets: HashMap<UiId, drag::DropTarget>,
}

impl Default for Ui {
    fn default() -> Self {
        Self::new()
    }
}

impl Ui {
    /// An empty UI with a zero-sized screen; call [`Ui::set_screen`] (drawing
    /// does it for you when the scene has a camera).
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            roots: Vec::new(),
            screen: [0, 0],
            scaling: UiScaling::Fixed(1.0),
            layer: 1000,
            state: event::EventState::default(),
            white: None,
            theme: None,
            widgets: HashMap::new(),
            styled: HashMap::new(),
            tooltips: HashMap::new(),
            runtime: behavior::Runtime::default(),
            drag: drag::DragState::default(),
            draggables: HashMap::new(),
            drop_targets: HashMap::new(),
        }
    }

    /// Sets the virtual screen size in pixels. It must equal the scene
    /// camera's resolution for the UI to line up with the picture.
    pub fn set_screen(&mut self, size: [u32; 2]) {
        self.screen = size;
    }

    /// The virtual screen size in pixels.
    pub fn screen(&self) -> [u32; 2] {
        self.screen
    }

    /// Chooses how UI pixels map to screen pixels.
    pub fn set_scaling(&mut self, scaling: UiScaling) {
        self.scaling = scaling;
    }

    /// The current scaling rule.
    pub fn scaling(&self) -> UiScaling {
        self.scaling
    }

    /// Virtual pixels per UI pixel. Invalid configurations fall back to 1.
    pub fn scale(&self) -> f32 {
        let scale = match self.scaling {
            UiScaling::Fixed(scale) => scale,
            UiScaling::Reference { size } => {
                (self.screen[0] as f32 / size[0]).min(self.screen[1] as f32 / size[1])
            }
        };
        if scale.is_finite() && scale > 0.0 {
            scale
        } else {
            1.0
        }
    }

    /// The size of the area UI is laid out in, in UI pixels.
    pub fn canvas_size(&self) -> [f32; 2] {
        let scale = self.scale();
        [self.screen[0] as f32 / scale, self.screen[1] as f32 / scale]
    }

    /// Sets the render layer UI is drawn on (default 1000). Screen-space
    /// layers draw after world-space ones, higher layers on top.
    pub fn set_layer(&mut self, layer: i32) {
        self.layer = layer;
    }

    fn entry(&self, id: UiId) -> Option<&Entry> {
        let slot = self.slots.get(id.index as usize)?;
        if slot.generation == id.generation {
            slot.entry.as_ref()
        } else {
            None
        }
    }

    fn entry_mut(&mut self, id: UiId) -> Option<&mut Entry> {
        let slot = self.slots.get_mut(id.index as usize)?;
        if slot.generation == id.generation {
            slot.entry.as_mut()
        } else {
            None
        }
    }

    /// Whether `id` refers to a node that still exists.
    pub fn contains(&self, id: UiId) -> bool {
        self.entry(id).is_some()
    }

    /// Adds a node as the last child of `parent`, or as a new root when
    /// `parent` is `None`. Roots are laid out against the whole screen.
    pub fn add(&mut self, parent: Option<UiId>, node: UiNode) -> Result<UiId, UiError> {
        if let Some(parent) = parent
            && !self.contains(parent)
        {
            return Err(UiError::UnknownNode(parent));
        }
        let entry = Entry {
            node,
            parent,
            children: Vec::new(),
            rect: UiRect::default(),
        };
        let id = match self.free.pop() {
            Some(index) => {
                let slot = &mut self.slots[index as usize];
                slot.entry = Some(entry);
                UiId {
                    index,
                    generation: slot.generation,
                }
            }
            None => {
                self.slots.push(Slot {
                    generation: 0,
                    entry: Some(entry),
                });
                UiId {
                    index: (self.slots.len() - 1) as u32,
                    generation: 0,
                }
            }
        };
        match parent {
            Some(parent) => self
                .entry_mut(parent)
                .expect("parent checked above")
                .children
                .push(id),
            None => self.roots.push(id),
        }
        Ok(id)
    }

    /// Removes a node and all of its descendants. Returns `false` if it did
    /// not exist.
    pub fn remove(&mut self, id: UiId) -> bool {
        let Some(entry) = self.entry(id) else {
            return false;
        };
        let parent = entry.parent;
        self.detach(id, parent);
        // Walk the subtree with an explicit stack and free every node.
        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            // A dropdown's list is a separate root; it goes with its header.
            if let Some(widget::Widget::Dropdown { list, .. }) = self.widgets.get(&current) {
                let list = *list;
                if list != id {
                    self.remove(list);
                }
            }
            self.widgets.remove(&current);
            self.styled.remove(&current);
            self.tooltips.remove(&current);
            self.draggables.remove(&current);
            self.drop_targets.remove(&current);
            self.runtime.modal_roots.remove(&current);
            if let Some(entry) = self.entry_mut(current) {
                stack.append(&mut entry.children);
                let slot = &mut self.slots[current.index as usize];
                slot.entry = None;
                slot.generation = slot.generation.wrapping_add(1);
                self.free.push(current.index);
            }
        }
        true
    }

    // Removes `id` from its parent's child list (or from the roots).
    fn detach(&mut self, id: UiId, parent: Option<UiId>) {
        match parent.and_then(|parent| self.entry_mut(parent)) {
            Some(parent) => parent.children.retain(|child| *child != id),
            None => self.roots.retain(|root| *root != id),
        }
    }

    /// Moves a node (with its subtree) under a new parent, or makes it a root.
    pub fn set_parent(&mut self, id: UiId, parent: Option<UiId>) -> Result<(), UiError> {
        let old_parent = self.entry(id).ok_or(UiError::UnknownNode(id))?.parent;
        if let Some(parent) = parent {
            if !self.contains(parent) {
                return Err(UiError::UnknownNode(parent));
            }
            // A node cannot move under itself or one of its own descendants.
            let mut ancestor = Some(parent);
            while let Some(current) = ancestor {
                if current == id {
                    return Err(UiError::Cycle);
                }
                ancestor = self.entry(current).and_then(|entry| entry.parent);
            }
        }
        self.detach(id, old_parent);
        match parent {
            Some(parent) => self
                .entry_mut(parent)
                .expect("parent checked above")
                .children
                .push(id),
            None => self.roots.push(id),
        }
        self.entry_mut(id).expect("checked above").parent = parent;
        Ok(())
    }

    /// The node's data.
    pub fn node(&self, id: UiId) -> Option<&UiNode> {
        self.entry(id).map(|entry| &entry.node)
    }

    /// The node's data, for editing.
    pub fn node_mut(&mut self, id: UiId) -> Option<&mut UiNode> {
        self.entry_mut(id).map(|entry| &mut entry.node)
    }

    /// The node's parent; `None` for roots and unknown nodes.
    pub fn parent(&self, id: UiId) -> Option<UiId> {
        self.entry(id).and_then(|entry| entry.parent)
    }

    /// The node's children in insertion order.
    pub fn children(&self, id: UiId) -> &[UiId] {
        self.entry(id)
            .map_or(&[], |entry| entry.children.as_slice())
    }

    /// The root nodes in insertion order.
    pub fn roots(&self) -> &[UiId] {
        &self.roots
    }

    /// Shows or hides a node (and with it, its descendants).
    pub fn set_visible(&mut self, id: UiId, visible: bool) {
        if let Some(node) = self.node_mut(id) {
            node.visible = visible;
        }
    }

    /// Whether the node and all of its ancestors are visible.
    pub fn is_visible(&self, id: UiId) -> bool {
        let mut current = Some(id);
        while let Some(id) = current {
            let Some(entry) = self.entry(id) else {
                return false;
            };
            if !entry.node.visible {
                return false;
            }
            current = entry.parent;
        }
        true
    }

    /// The rectangle computed by the last [`Ui::layout`], in UI pixels.
    pub fn rect(&self, id: UiId) -> Option<UiRect> {
        self.entry(id).map(|entry| entry.rect)
    }

    /// The same rectangle in virtual screen pixels (top-left origin, y down).
    pub fn screen_rect(&self, id: UiId) -> Option<UiRect> {
        let scale = self.scale();
        self.rect(id).map(|rect| {
            UiRect::new(
                rect.x * scale,
                rect.y * scale,
                rect.width * scale,
                rect.height * scale,
            )
        })
    }

    /// The area descendants of `id` are cropped to: the intersection of every
    /// ancestor's rectangle that has `clip_children` set. `None` means no
    /// cropping. The node's own `clip_children` does not affect itself.
    pub fn clip_rect(&self, id: UiId) -> Option<UiRect> {
        let mut clip: Option<UiRect> = None;
        let mut current = self.entry(id)?.parent;
        while let Some(ancestor) = current {
            let entry = self.entry(ancestor)?;
            if entry.node.clip_children {
                clip = Some(match clip {
                    Some(clip) => clip.intersect(&entry.rect),
                    None => entry.rect,
                });
            }
            current = entry.parent;
        }
        clip
    }

    // Children sorted by `z`; the sort is stable, so ties keep insertion order.
    fn sorted(&self, ids: &[UiId]) -> Vec<UiId> {
        let mut sorted = ids.to_vec();
        sorted.sort_by_key(|id| self.entry(*id).map_or(0, |entry| entry.node.z));
        sorted
    }

    /// Visible nodes in paint order (parents before children, lower `z`
    /// first), each with the crop area that applies to it.
    pub(crate) fn paint_list(&self) -> Vec<(UiId, Option<UiRect>)> {
        let mut list = Vec::new();
        for root in self.sorted(&self.roots) {
            self.collect_paint(root, None, &mut list);
        }
        list
    }

    fn collect_paint(
        &self,
        id: UiId,
        clip: Option<UiRect>,
        list: &mut Vec<(UiId, Option<UiRect>)>,
    ) {
        let Some(entry) = self.entry(id) else { return };
        if !entry.node.visible {
            return;
        }
        list.push((id, clip));
        let child_clip = if entry.node.clip_children {
            Some(clip.map_or(entry.rect, |clip| clip.intersect(&entry.rect)))
        } else {
            clip
        };
        for child in self.sorted(&entry.children) {
            self.collect_paint(child, child_clip, list);
        }
    }

    /// The visible nodes in paint order, bottom first.
    pub fn paint_order(&self) -> Vec<UiId> {
        self.paint_list().into_iter().map(|(id, _)| id).collect()
    }

    /// The topmost node under `point` (UI pixels) that takes part in pointer
    /// input, respecting visibility and clipping.
    pub fn hit_test(&self, point: [f32; 2]) -> Option<UiId> {
        // Reverse paint order: whatever was painted last is on top.
        self.paint_list().into_iter().rev().find_map(|(id, clip)| {
            let entry = self.entry(id)?;
            let hit = entry.node.input != UiInputMode::Ignore
                && entry.rect.contains(point)
                && clip.is_none_or(|clip| clip.contains(point));
            hit.then_some(id)
        })
    }
}

/// Runs [`Ui::update`] from the world's [`Input`] and [`Time`], sends the
/// resulting [`UiEvent`]s, and hides input the UI used from game contexts.
///
/// Does nothing unless the world has `Ui`, `Input` and `Time` resources.
pub fn ui_system(world: &mut World) -> SystemResult {
    if !world.has_resource::<Ui>()
        || !world.has_resource::<Input>()
        || !world.has_resource::<Time>()
    {
        return Ok(());
    }
    let output = {
        let mut ui = world.resource_mut::<Ui>()?;
        let ui_input = {
            let input = world.resource::<Input>()?;
            let time = world.resource::<Time>()?;
            UiInput::from_input(&input, &time, ui.screen())
        };
        // `transpose` turns Option<Result<..>> into Result<Option<..>>, so
        // `?` can report a borrow error while a missing resource is fine.
        let fonts = world
            .has_resource::<Fonts>()
            .then(|| world.resource::<Fonts>())
            .transpose()?;
        ui.update(&ui_input, fonts.as_deref())
    };
    if output.pointer_consumed || output.keyboard_consumed {
        let mut input = world.resource_mut::<Input>()?;
        if output.pointer_consumed {
            input.block_pointer();
        }
        if output.keyboard_consumed {
            input.block_keyboard();
        }
    }
    for event in output.events {
        world.send_event(event)?;
    }
    for event in output.widget_events {
        world.send_event(event)?;
    }
    Ok(())
}
