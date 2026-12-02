//! Measuring and arranging UI nodes.
//!
//! Layout has two steps. *Measure* asks a node how big it wants to be (given
//! the space its parent can offer). *Arrange* then hands each node its final
//! rectangle and recurses into its children.

use super::{CrossAlign, Entry, Length, Ui, UiContent, UiId, UiLayout, UiRect};
use crate::{Fonts, TextLayoutOptions};

impl Ui {
    /// Computes every visible node's rectangle for the current screen size
    /// and scaling. Text sizes need `fonts`; without it text measures 0x0.
    ///
    /// [`Ui::update`] and [`Ui::draw`] call this for you.
    pub fn layout(&mut self, fonts: Option<&Fonts>) {
        let canvas = self.canvas_size();
        let screen = UiRect::new(0.0, 0.0, canvas[0], canvas[1]);
        for root in self.sorted(&self.roots) {
            if self.entry(root).is_some_and(|entry| entry.node.visible) {
                let rect = self.place(root, screen, fonts);
                self.arrange(root, rect, fonts);
            }
        }
    }

    fn visible_children(&self, id: UiId) -> Vec<UiId> {
        let Some(entry) = self.entry(id) else {
            return Vec::new();
        };
        self.sorted(&entry.children)
            .into_iter()
            .filter(|child| self.entry(*child).is_some_and(|entry| entry.node.visible))
            .collect()
    }

    // [[left, right], [top, bottom]] margins of a node.
    fn margins(&self, id: UiId) -> [[f32; 2]; 2] {
        self.entry(id).map_or([[0.0; 2]; 2], |entry| {
            [entry.node.margin.axis(0), entry.node.margin.axis(1)]
        })
    }

    fn clamp_axis(entry: &Entry, axis: usize, value: f32) -> f32 {
        value
            .max(entry.node.min_size[axis])
            .min(entry.node.max_size[axis])
    }

    /// Finds the rectangle for a node placed by its own [`Placement`] inside
    /// `content`, its parent's content box.
    fn place(&self, id: UiId, content: UiRect, fonts: Option<&Fonts>) -> UiRect {
        let Some(entry) = self.entry(id) else {
            return UiRect::default();
        };
        let node = &entry.node;
        let placement = node.placement;
        let margins = self.margins(id);
        let origin = [content.x, content.y];
        let extent = [content.width, content.height];

        let mut forced = [None; 2];
        let mut stretched = [false; 2];
        for axis in 0..2 {
            if placement.anchor_min[axis] != placement.anchor_max[axis] {
                let low =
                    origin[axis] + placement.anchor_min[axis] * extent[axis] + margins[axis][0];
                let high =
                    origin[axis] + placement.anchor_max[axis] * extent[axis] - margins[axis][1];
                forced[axis] = Some((high - low).max(0.0));
                stretched[axis] = true;
            } else if matches!(node.size[axis], Length::Fill(_)) {
                forced[axis] = Some((extent[axis] - margins[axis][0] - margins[axis][1]).max(0.0));
            }
        }
        let size = self.measure(id, extent, forced, fonts);

        let mut position = [0.0; 2];
        for axis in 0..2 {
            let anchor = placement.anchor_min[axis];
            let base = origin[axis] + anchor * extent[axis];
            position[axis] = if stretched[axis] {
                base + margins[axis][0]
            } else {
                // Margins push away from the anchored edge: the low margin at
                // anchor 0, the high margin at anchor 1, blended in between.
                let margin_shift = margins[axis][0] * (1.0 - anchor) - margins[axis][1] * anchor;
                base + placement.offset[axis] + margin_shift - placement.pivot[axis] * size[axis]
            };
        }
        UiRect::new(position[0], position[1], size[0], size[1])
    }

    /// How big a node wants to be, as `[width, height]` of its border box.
    ///
    /// `available` is the parent's content size (what percentages refer to and
    /// what text wraps against). `forced` pins a dimension from outside, for
    /// example when a parent stretches the node.
    fn measure(
        &self,
        id: UiId,
        available: [f32; 2],
        forced: [Option<f32>; 2],
        fonts: Option<&Fonts>,
    ) -> [f32; 2] {
        let Some(entry) = self.entry(id) else {
            return [0.0; 2];
        };
        let node = &entry.node;
        let padding = [node.padding.horizontal(), node.padding.vertical()];

        // Dimensions that do not depend on the content.
        let mut known = [None; 2];
        for axis in 0..2 {
            let rule = match node.size[axis] {
                Length::Fixed(value) => Some(value),
                Length::Percent(fraction) => Some(fraction * available[axis]),
                // `Fill` is resolved by the parent; on its own it is `Auto`.
                Length::Auto | Length::Fill(_) => None,
            };
            known[axis] = forced[axis]
                .or(rule)
                .map(|value| Self::clamp_axis(entry, axis, value));
        }

        let content_available =
            [0, 1].map(|axis| (known[axis].unwrap_or(available[axis]) - padding[axis]).max(0.0));
        let content = if known[0].is_some() && known[1].is_some() {
            [0.0; 2]
        } else {
            self.content_size(id, content_available, fonts)
        };
        [0, 1].map(|axis| {
            known[axis]
                .unwrap_or_else(|| Self::clamp_axis(entry, axis, content[axis] + padding[axis]))
        })
    }

    // The size of a node's text/image and children, excluding its padding.
    fn content_size(&self, id: UiId, available: [f32; 2], fonts: Option<&Fonts>) -> [f32; 2] {
        let Some(entry) = self.entry(id) else {
            return [0.0; 2];
        };
        let mut size = [0.0_f32; 2];
        match &entry.node.content {
            UiContent::Empty => {}
            UiContent::Text(text) => {
                if let Some(fonts) = fonts {
                    let options = TextLayoutOptions {
                        max_width: text.wrap.then_some(available[0]),
                        ..TextLayoutOptions::default()
                    };
                    if let Ok(layout) = fonts.layout(&text.content, &text.style, &options) {
                        size = layout.size;
                    }
                }
            }
            UiContent::Image(image) => {
                let region = image.region;
                size = match region {
                    Some(region) => [region.width as f32, region.height as f32],
                    None => image.texture.size().map(|value| value as f32),
                };
            }
        }

        let children = self.visible_children(id);
        let children_size = match entry.node.layout {
            UiLayout::Free => self.free_extent(&children, available, fonts),
            UiLayout::Horizontal { spacing, .. } => {
                self.stack_extent(&children, available, 0, spacing, fonts)
            }
            UiLayout::Vertical { spacing, .. } => {
                self.stack_extent(&children, available, 1, spacing, fonts)
            }
            UiLayout::Grid { columns, spacing } => {
                self.grid_extent(&children, available, columns, spacing, fonts)
            }
        };
        [size[0].max(children_size[0]), size[1].max(children_size[1])]
    }

    // Children placed by their own placement: the furthest edge any reaches.
    fn free_extent(
        &self,
        children: &[UiId],
        available: [f32; 2],
        fonts: Option<&Fonts>,
    ) -> [f32; 2] {
        let mut extent = [0.0_f32; 2];
        for &child in children {
            let Some(entry) = self.entry(child) else {
                continue;
            };
            let placement = entry.node.placement;
            let margins = self.margins(child);
            let size = self.measure(child, available, [None; 2], fonts);
            for axis in 0..2 {
                let stretched = placement.anchor_min[axis] != placement.anchor_max[axis];
                let own = if stretched { 0.0 } else { size[axis] };
                let shift = if placement.anchor_min[axis] == 0.0 && !stretched {
                    placement.offset[axis].max(0.0)
                } else {
                    0.0
                };
                extent[axis] = extent[axis].max(own + margins[axis][0] + margins[axis][1] + shift);
            }
        }
        extent
    }

    fn stack_extent(
        &self,
        children: &[UiId],
        available: [f32; 2],
        main: usize,
        spacing: f32,
        fonts: Option<&Fonts>,
    ) -> [f32; 2] {
        let cross = 1 - main;
        let mut total_main = 0.0;
        let mut total_cross = 0.0_f32;
        for &child in children {
            let size = self.measure(child, available, [None; 2], fonts);
            let margins = self.margins(child);
            total_main += size[main] + margins[main][0] + margins[main][1];
            total_cross = total_cross.max(size[cross] + margins[cross][0] + margins[cross][1]);
        }
        total_main += spacing * children.len().saturating_sub(1) as f32;
        let mut extent = [0.0; 2];
        extent[main] = total_main;
        extent[cross] = total_cross;
        extent
    }

    // Column widths and row heights that fit the largest child in each.
    fn grid_tracks(
        &self,
        children: &[UiId],
        available: [f32; 2],
        columns: usize,
        fonts: Option<&Fonts>,
    ) -> (Vec<f32>, Vec<f32>) {
        let columns = columns.max(1);
        let rows = children.len().div_ceil(columns);
        let mut widths = vec![0.0_f32; columns.min(children.len().max(1))];
        let mut heights = vec![0.0_f32; rows];
        for (index, &child) in children.iter().enumerate() {
            let size = self.measure(child, available, [None; 2], fonts);
            let margins = self.margins(child);
            let (column, row) = (index % columns, index / columns);
            widths[column] = widths[column].max(size[0] + margins[0][0] + margins[0][1]);
            heights[row] = heights[row].max(size[1] + margins[1][0] + margins[1][1]);
        }
        (widths, heights)
    }

    fn grid_extent(
        &self,
        children: &[UiId],
        available: [f32; 2],
        columns: usize,
        spacing: f32,
        fonts: Option<&Fonts>,
    ) -> [f32; 2] {
        let (widths, heights) = self.grid_tracks(children, available, columns, fonts);
        let total = |tracks: &[f32]| {
            tracks.iter().sum::<f32>() + spacing * tracks.len().saturating_sub(1) as f32
        };
        [total(&widths), total(&heights)]
    }

    /// Stores `rect` for a node, then arranges its children inside its
    /// content box (the rectangle minus padding).
    fn arrange(&mut self, id: UiId, rect: UiRect, fonts: Option<&Fonts>) {
        let Some(entry) = self.entry_mut(id) else {
            return;
        };
        entry.rect = rect;
        let padding = entry.node.padding;
        let layout = entry.node.layout;
        let content = UiRect::new(
            rect.x + padding.left,
            rect.y + padding.top,
            (rect.width - padding.horizontal()).max(0.0),
            (rect.height - padding.vertical()).max(0.0),
        );
        let children = self.visible_children(id);
        match layout {
            UiLayout::Free => {
                for child in children {
                    let child_rect = self.place(child, content, fonts);
                    self.arrange(child, child_rect, fonts);
                }
            }
            UiLayout::Horizontal { spacing, align } => {
                self.arrange_stack(&children, content, 0, spacing, align, fonts);
            }
            UiLayout::Vertical { spacing, align } => {
                self.arrange_stack(&children, content, 1, spacing, align, fonts);
            }
            UiLayout::Grid { columns, spacing } => {
                self.arrange_grid(&children, content, columns, spacing, fonts);
            }
        }
    }

    // `main` is the axis children flow along (0 = x, 1 = y).
    fn arrange_stack(
        &mut self,
        children: &[UiId],
        content: UiRect,
        main: usize,
        spacing: f32,
        align: CrossAlign,
        fonts: Option<&Fonts>,
    ) {
        let cross = 1 - main;
        let origin = [content.x, content.y];
        let extent = [content.width, content.height];

        struct Item {
            id: UiId,
            margins: [[f32; 2]; 2],
            size: [f32; 2],
            weight: Option<f32>,
        }
        let items: Vec<Item> = children
            .iter()
            .map(|&id| {
                let weight = match self.entry(id).map(|entry| entry.node.size[main]) {
                    Some(Length::Fill(weight)) => Some(weight.max(0.0)),
                    _ => None,
                };
                Item {
                    id,
                    margins: self.margins(id),
                    size: self.measure(id, extent, [None; 2], fonts),
                    weight,
                }
            })
            .collect();

        // Space left after everything that is not `Fill`, shared by weight.
        let mut used = spacing * items.len().saturating_sub(1) as f32;
        let mut weight_sum = 0.0;
        for item in &items {
            used += item.margins[main][0] + item.margins[main][1];
            match item.weight {
                Some(weight) => weight_sum += weight,
                None => used += item.size[main],
            }
        }
        let leftover = (extent[main] - used).max(0.0);

        let mut cursor = origin[main];
        for item in items {
            let cross_rule = self.entry(item.id).map(|entry| entry.node.size[cross]);
            let stretch = matches!(cross_rule, Some(Length::Fill(_)))
                || (align == CrossAlign::Stretch
                    && matches!(cross_rule, Some(Length::Auto | Length::Fill(_))));

            let mut forced = [None; 2];
            if let Some(weight) = item.weight
                && weight_sum > 0.0
            {
                forced[main] = Some(leftover * weight / weight_sum);
            }
            if stretch {
                forced[cross] = Some(
                    (extent[cross] - item.margins[cross][0] - item.margins[cross][1]).max(0.0),
                );
            }
            let size = if forced == [None; 2] {
                item.size
            } else {
                self.measure(item.id, extent, forced, fonts)
            };

            let cross_total = size[cross] + item.margins[cross][0] + item.margins[cross][1];
            let cross_start = match align {
                CrossAlign::Start | CrossAlign::Stretch => origin[cross],
                CrossAlign::Center => origin[cross] + (extent[cross] - cross_total) / 2.0,
                CrossAlign::End => origin[cross] + extent[cross] - cross_total,
            };
            let mut position = [0.0; 2];
            position[main] = cursor + item.margins[main][0];
            position[cross] = cross_start + item.margins[cross][0];
            cursor += item.margins[main][0] + size[main] + item.margins[main][1] + spacing;

            let rect = UiRect::new(position[0], position[1], size[0], size[1]);
            self.arrange(item.id, rect, fonts);
        }
    }

    fn arrange_grid(
        &mut self,
        children: &[UiId],
        content: UiRect,
        columns: usize,
        spacing: f32,
        fonts: Option<&Fonts>,
    ) {
        let columns = columns.max(1);
        let extent = [content.width, content.height];
        let (widths, heights) = self.grid_tracks(children, extent, columns, fonts);

        // Where each column and row starts.
        let starts = |tracks: &[f32], origin: f32| {
            let mut position = origin;
            tracks
                .iter()
                .map(|track| {
                    let start = position;
                    position += track + spacing;
                    start
                })
                .collect::<Vec<f32>>()
        };
        let column_starts = starts(&widths, content.x);
        let row_starts = starts(&heights, content.y);

        for (index, &child) in children.iter().enumerate() {
            let (column, row) = (index % columns, index / columns);
            let margins = self.margins(child);
            let cell = [widths[column], heights[row]];
            // `Fill` children expand to their cell.
            let mut forced = [None; 2];
            for axis in 0..2 {
                let fills = self
                    .entry(child)
                    .is_some_and(|entry| matches!(entry.node.size[axis], Length::Fill(_)));
                if fills {
                    forced[axis] =
                        Some((cell[axis] - margins[axis][0] - margins[axis][1]).max(0.0));
                }
            }
            let size = self.measure(child, extent, forced, fonts);
            let rect = UiRect::new(
                column_starts[column] + margins[0][0],
                row_starts[row] + margins[1][0],
                size[0],
                size[1],
            );
            self.arrange(child, rect, fonts);
        }
    }
}
