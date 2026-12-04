//! Drawing the UI tree as screen-space sprites.
//!
//! Every node becomes a few sprites (background, border, text glyphs or an
//! image) submitted on one render layer in paint order. Clipping is done on
//! the CPU: sprites that cross a clip rectangle are cropped before they are
//! submitted, so the renderer needs no scissor support.

use super::{NineSlice, Ui, UiContent, UiError, UiId, UiRect};
use crate::{
    DrawOptions, Fonts, RenderScene, RenderSpace, Sprite, SpriteDrawCommand, TextAlign,
    TextLayoutOptions, TextStyle, Texture, TextureRegion, World,
};

impl Ui {
    // A node's opacity times those of all its ancestors.
    pub(super) fn effective_opacity(&self, id: UiId) -> f32 {
        let mut alpha = 1.0;
        let mut current = Some(id);
        while let Some(id) = current {
            let Some(entry) = self.entry(id) else { break };
            alpha *= entry.node.opacity.clamp(0.0, 1.0);
            current = entry.parent;
        }
        alpha
    }

    // A shared 1x1 white texture; solid rectangles are tinted copies of it.
    fn white_texture(&mut self) -> Texture {
        self.white
            .get_or_insert_with(|| {
                Texture::from_rgba8([1, 1], vec![255; 4]).expect("a 1x1 RGBA image is valid")
            })
            .clone()
    }

    /// Lays out and draws the UI into `scene`.
    ///
    /// Needs a scene camera, because UI is drawn in the camera's virtual
    /// pixels; without one nothing is drawn. The UI adopts the camera's
    /// resolution as its screen size. Text needs `fonts`.
    pub fn draw(
        &mut self,
        scene: &mut RenderScene,
        mut fonts: Option<&mut Fonts>,
    ) -> Result<(), UiError> {
        let Some(camera) = scene.camera() else {
            return Ok(());
        };
        self.screen = camera.resolution();
        self.layout(fonts.as_deref());

        let scale = self.scale();
        let screen_height = self.screen[1] as f32;
        let white = self.white_texture();
        let options = DrawOptions {
            layer: self.layer,
            space: RenderSpace::Screen,
            ..DrawOptions::default()
        };
        // Engine screen space has y pointing up from the bottom-left, UI
        // space points down from the top-left; this flips a UI rectangle.
        let to_screen = |rect: UiRect| {
            UiRect::new(
                rect.x * scale,
                screen_height - rect.bottom() * scale,
                rect.width * scale,
                rect.height * scale,
            )
        };

        for (id, clip) in self.paint_list() {
            let Some(entry) = self.entry(id) else {
                continue;
            };
            let node = &entry.node;
            let rect = entry.rect;
            let clip = clip.map(to_screen);
            let alpha = self.effective_opacity(id);
            if alpha <= 0.0 {
                continue;
            }
            let submit = |scene: &mut RenderScene, mut sprite: Sprite| -> Result<(), UiError> {
                sprite.opacity *= alpha;
                let sprite = match &clip {
                    Some(clip) => match clip_sprite(sprite, clip) {
                        Some(sprite) => sprite,
                        None => return Ok(()),
                    },
                    None => sprite,
                };
                scene.submit_sprite(SpriteDrawCommand { sprite, options })?;
                Ok(())
            };

            if let Some(color) = node.background
                && let Some(sprite) = solid(&white, to_screen(rect), color)
            {
                submit(scene, sprite)?;
            }
            if let Some(skin) = &node.skin {
                for (cell, region) in nine_slice_cells(skin, rect) {
                    let target = to_screen(cell);
                    let mut sprite = Sprite::new(skin.texture.clone());
                    sprite.region = region;
                    sprite.origin = [0.0, 0.0];
                    sprite.position = [target.x, target.y];
                    sprite.size = [target.width, target.height];
                    sprite.tint = [skin.tint[0], skin.tint[1], skin.tint[2]];
                    sprite.opacity = skin.tint[3];
                    submit(scene, sprite)?;
                }
            }
            if let Some((width, color)) = node.border {
                for edge in border_edges(rect, width) {
                    if let Some(sprite) = solid(&white, to_screen(edge), color) {
                        submit(scene, sprite)?;
                    }
                }
            }

            let content_box = UiRect::new(
                rect.x + node.padding.left,
                rect.y + node.padding.top,
                (rect.width - node.padding.horizontal()).max(0.0),
                (rect.height - node.padding.vertical()).max(0.0),
            );
            match &node.content {
                UiContent::Empty => {}
                UiContent::Text(text) => {
                    let Some(fonts) = fonts.as_deref_mut() else {
                        continue;
                    };
                    // Lay the text out at its final pixel size so glyphs are
                    // crisp at any UI scale.
                    let style = scaled_style(&text.style, scale);
                    let box_width = content_box.width * scale;
                    let layout = fonts.layout(
                        &text.content,
                        &style,
                        &TextLayoutOptions {
                            max_width: text.wrap.then_some(box_width),
                            align: text.align,
                        },
                    )?;
                    // Wrapped text is aligned by the layout; single lines are
                    // shifted here.
                    let free = (box_width - layout.size[0]).max(0.0);
                    let shift = match (text.wrap, text.align) {
                        (true, _) | (_, TextAlign::Left) => 0.0,
                        (false, TextAlign::Center) => free / 2.0,
                        (false, _) => free,
                    };
                    // Scaling and centering can undo the layout's glyph pixel alignment.
                    let position = [
                        content_box.x * scale + shift,
                        screen_height - content_box.y * scale,
                    ]
                    .map(f32::round);
                    for sprite in fonts.sprites(&layout, &style, position)? {
                        submit(scene, sprite)?;
                    }
                }
                UiContent::Image(image) => {
                    let mut sprite = Sprite::new(image.texture.clone());
                    if let Some(region) = image.region {
                        sprite.region = region;
                    }
                    let target = to_screen(content_box);
                    if target.is_empty() {
                        continue;
                    }
                    sprite.origin = [0.0, 0.0];
                    sprite.position = [target.x, target.y];
                    sprite.size = [target.width, target.height];
                    sprite.tint = [image.tint[0], image.tint[1], image.tint[2]];
                    sprite.opacity = image.tint[3];
                    submit(scene, sprite)?;
                }
            }
        }
        Ok(())
    }
}

impl World {
    /// Draws the [`Ui`] resource (and its text, using [`Fonts`] when present)
    /// into `scene`. Does nothing when the world has no `Ui`.
    pub fn draw_ui(&self, scene: &mut RenderScene) -> Result<(), UiError> {
        if !self.has_resource::<Ui>() {
            return Ok(());
        }
        let mut ui = self.resource_mut::<Ui>()?;
        if self.has_resource::<Fonts>() {
            let mut fonts = self.resource_mut::<Fonts>()?;
            // `&mut *fonts` turns the guard into a plain `&mut Fonts`.
            ui.draw(scene, Some(&mut *fonts))
        } else {
            ui.draw(scene, None)
        }
    }
}

// A solid-color sprite covering `rect` (already in engine screen space).
fn solid(white: &Texture, rect: UiRect, color: [f32; 4]) -> Option<Sprite> {
    if rect.is_empty() || color[3] <= 0.0 {
        return None;
    }
    let mut sprite = Sprite::new(white.clone());
    sprite.origin = [0.0, 0.0];
    sprite.position = [rect.x, rect.y];
    sprite.size = [rect.width, rect.height];
    sprite.tint = [color[0], color[1], color[2]];
    sprite.opacity = color[3];
    Some(sprite)
}

// The four strips of a border drawn inside `rect`, in UI space.
fn border_edges(rect: UiRect, width: f32) -> [UiRect; 4] {
    let width = width.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0);
    let inner_height = (rect.height - 2.0 * width).max(0.0);
    [
        UiRect::new(rect.x, rect.y, rect.width, width),
        UiRect::new(rect.x, rect.bottom() - width, rect.width, width),
        UiRect::new(rect.x, rect.y + width, width, inner_height),
        UiRect::new(rect.right() - width, rect.y + width, width, inner_height),
    ]
}

/// Cuts `rect` (UI space) into the up to nine cells of a nine-slice, each
/// with the texture region it shows.
///
/// Borders keep their natural size (`insets * scale`) and shrink together,
/// proportionally, when `rect` is too small for both sides. Cells with no
/// area, on screen or in the texture, are left out.
pub(super) fn nine_slice_cells(skin: &NineSlice, rect: UiRect) -> Vec<(UiRect, TextureRegion)> {
    let region = skin.region.unwrap_or_else(|| {
        let [width, height] = skin.texture.size();
        TextureRegion {
            x: 0,
            y: 0,
            width,
            height,
        }
    });
    let scale = skin.scale.max(0.0);

    // Per axis: texel offsets of the two cuts, and where they land on screen.
    let axis = |low: f32, high: f32, texels: u32, extent: f32| {
        let texels_f = texels as f32;
        // The insets cannot take more of the image than it has.
        let squeeze = if low + high > texels_f && low + high > 0.0 {
            texels_f / (low + high)
        } else {
            1.0
        };
        let (low_texels, high_texels) = ((low * squeeze).round(), (high * squeeze).round());
        let (mut low_px, mut high_px) = (low_texels * scale, high_texels * scale);
        // Borders shrink together when the rectangle is too small for both.
        if low_px + high_px > extent && low_px + high_px > 0.0 {
            let fit = extent / (low_px + high_px);
            low_px *= fit;
            high_px *= fit;
        }
        (
            [0.0, low_texels, texels_f - high_texels, texels_f],
            [0.0, low_px, extent - high_px, extent],
        )
    };
    let (tex_x, px_x) = axis(skin.insets[0], skin.insets[2], region.width, rect.width);
    let (tex_y, px_y) = axis(skin.insets[1], skin.insets[3], region.height, rect.height);

    let mut cells = Vec::new();
    for row in 0..3 {
        for column in 0..3 {
            let width = px_x[column + 1] - px_x[column];
            let height = px_y[row + 1] - px_y[row];
            let texel_width = tex_x[column + 1] - tex_x[column];
            let texel_height = tex_y[row + 1] - tex_y[row];
            if width <= 0.0 || height <= 0.0 || texel_width < 1.0 || texel_height < 1.0 {
                continue;
            }
            cells.push((
                UiRect::new(rect.x + px_x[column], rect.y + px_y[row], width, height),
                TextureRegion {
                    x: region.x + tex_x[column] as u32,
                    y: region.y + tex_y[row] as u32,
                    width: texel_width as u32,
                    height: texel_height as u32,
                },
            ));
        }
    }
    cells
}

fn scaled_style(style: &TextStyle, scale: f32) -> TextStyle {
    let mut style = style.clone();
    style.size *= scale;
    style.letter_spacing *= scale;
    style.line_spacing *= scale;
    if let Some(shadow) = &mut style.shadow {
        shadow.offset = shadow.offset.map(|value| value * scale);
    }
    if let Some(outline) = &mut style.outline {
        outline.width *= scale;
    }
    style
}

// Crops one axis. Returns the new start and length, and the matching part of
// the texture region as (start, length).
//
// Textured quads are cropped on whole texels, so the cropped edge snaps to
// the nearest texel boundary. A region only one texel wide (a solid color)
// is cropped by geometry alone, as there is nothing to sample differently.
fn crop_axis(
    start: f32,
    length: f32,
    new_start: f32,
    new_end: f32,
    region_start: u32,
    region_length: u32,
) -> Option<(f32, f32, u32, u32)> {
    if region_length <= 1 {
        return Some((new_start, new_end - new_start, region_start, region_length));
    }
    let texels = region_length as f32;
    let first = ((new_start - start) / length * texels)
        .round()
        .clamp(0.0, texels);
    let last = ((new_end - start) / length * texels)
        .round()
        .clamp(0.0, texels);
    if last <= first {
        return None;
    }
    Some((
        start + first / texels * length,
        (last - first) / texels * length,
        region_start + first as u32,
        (last - first) as u32,
    ))
}

/// Crops an axis-aligned sprite (origin `[0, 0]`, scale 1, no rotation or
/// flips, as the UI creates them) to `clip`. Both are in engine screen space
/// (y up). Returns `None` when nothing remains visible.
pub(super) fn clip_sprite(mut sprite: Sprite, clip: &UiRect) -> Option<Sprite> {
    let [x, y] = sprite.position;
    let [width, height] = sprite.size;
    let left = x.max(clip.x);
    let right = (x + width).min(clip.right());
    let bottom = y.max(clip.y);
    let top = (y + height).min(clip.bottom());
    if left >= right || bottom >= top {
        return None;
    }
    if left == x && right == x + width && bottom == y && top == y + height {
        return Some(sprite);
    }

    let region: TextureRegion = sprite.region;
    let (new_x, new_width, region_x, region_width) =
        crop_axis(x, width, left, right, region.x, region.width)?;
    // Texture rows count downward but scene y counts upward, so measure the
    // vertical crop from the sprite's top edge.
    let sprite_top = y + height;
    let (from_top, new_height, region_y, region_height) = crop_axis(
        0.0,
        height,
        sprite_top - top,
        sprite_top - bottom,
        region.y,
        region.height,
    )?;
    sprite.position = [new_x, sprite_top - from_top - new_height];
    sprite.size = [new_width, new_height];
    sprite.region = TextureRegion {
        x: region_x,
        y: region_y,
        width: region_width,
        height: region_height,
    };
    Some(sprite)
}
