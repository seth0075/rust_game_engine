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

    /// Low and high sides along an axis (0 = x, 1 = y).
    #[doc(hidden)]
    pub fn axis(&self, axis: usize) -> [f32; 2] {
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
