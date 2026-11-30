use std::collections::HashMap;

use super::TextError;
use super::font::{Font, GlyphMetrics};
use crate::{Texture, TextureRegion};

const INITIAL_SIZE: u32 = 256;
const MAX_SIZE: u32 = 4096;
// Empty pixels around every glyph so linear filtering never samples a neighbor.
const PADDING: u32 = 1;

/// Identifies one rasterized glyph: which font, glyph index, size and style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct GlyphKey {
    pub font: usize,
    // A glyph index (see `Font::glyph_index`), not a character: shaping can
    // pick several different glyphs for one character.
    pub glyph: u32,
    // f32 cannot be hashed directly, so its bit pattern stands in for it.
    pub size_bits: u32,
    pub crisp: bool,
}

/// Where a glyph lives in the atlas. `region` is `None` for glyphs with no
/// pixels, such as spaces.
#[derive(Debug, Clone, Copy)]
pub(super) struct AtlasGlyph {
    pub region: Option<TextureRegion>,
}

// A shelf is one horizontal strip of the atlas; glyphs are placed left to right.
#[derive(Debug)]
struct Shelf {
    y: u32,
    height: u32,
    next_x: u32,
}

/// A growing RGBA texture holding every glyph drawn so far.
///
/// Glyphs are white with the coverage in the alpha channel, so a sprite's tint
/// colors the text. When new glyphs arrive the CPU pixels change and
/// [`GlyphAtlas::texture`] builds a fresh [`Texture`]; the renderer uploads it
/// to the GPU on first use and frees the old one once nothing references it.
#[derive(Debug)]
pub(super) struct GlyphAtlas {
    size: [u32; 2],
    pixels: Vec<u8>,
    shelves: Vec<Shelf>,
    glyphs: HashMap<GlyphKey, AtlasGlyph>,
    texture: Option<Texture>,
}

impl GlyphAtlas {
    pub(super) fn new() -> Self {
        Self {
            size: [INITIAL_SIZE; 2],
            pixels: vec![0; (INITIAL_SIZE * INITIAL_SIZE * 4) as usize],
            shelves: Vec::new(),
            glyphs: HashMap::new(),
            texture: None,
        }
    }

    pub(super) fn size(&self) -> [u32; 2] {
        self.size
    }

    pub(super) fn len(&self) -> usize {
        self.glyphs.len()
    }

    /// Forgets every glyph and returns to the initial size, for example after
    /// a font was hot reloaded. Glyphs are rasterized again on demand.
    pub(super) fn clear(&mut self) {
        *self = Self::new();
    }

    /// Rasterizes the glyph and packs it, unless it is already present.
    pub(super) fn insert(&mut self, key: GlyphKey, font: &Font) -> Result<AtlasGlyph, TextError> {
        if let Some(glyph) = self.glyphs.get(&key) {
            return Ok(*glyph);
        }
        let size = f32::from_bits(key.size_bits);
        let mut raster = font.rasterize_glyph(key.glyph, size);
        let GlyphMetrics { width, height, .. } = raster.metrics;
        if key.crisp {
            // Pixel-art text: every pixel is either fully on or fully off.
            for value in &mut raster.coverage {
                *value = if *value >= 128 { 255 } else { 0 };
            }
        }
        let glyph = if width == 0 || height == 0 {
            AtlasGlyph { region: None }
        } else {
            let (x, y) = self.allocate(width, height)?;
            let stride = self.size[0] as usize * 4;
            for row in 0..height as usize {
                for column in 0..width as usize {
                    let offset = (y as usize + row) * stride + (x as usize + column) * 4;
                    let coverage = raster.coverage[row * width as usize + column];
                    self.pixels[offset..offset + 4].copy_from_slice(&[255, 255, 255, coverage]);
                }
            }
            self.texture = None;
            AtlasGlyph {
                region: Some(TextureRegion {
                    x,
                    y,
                    width,
                    height,
                }),
            }
        };
        self.glyphs.insert(key, glyph);
        Ok(glyph)
    }

    /// The current atlas image, rebuilt only if glyphs were added since last time.
    pub(super) fn texture(&mut self) -> Texture {
        if self.texture.is_none() {
            self.texture = Texture::from_rgba8(self.size, self.pixels.clone());
        }
        self.texture
            .clone()
            .expect("the atlas size is never zero and the pixel buffer matches it")
    }

    // Finds room for a width x height bitmap, growing the atlas when full.
    // Returns the top-left pixel of the bitmap itself (inside its padding).
    fn allocate(&mut self, width: u32, height: u32) -> Result<(u32, u32), TextError> {
        let cell_w = width + PADDING * 2;
        let cell_h = height + PADDING * 2;
        loop {
            if cell_w <= self.size[0] {
                // Best fit: the shortest existing shelf that is tall enough.
                let best = self
                    .shelves
                    .iter_mut()
                    .filter(|shelf| shelf.height >= cell_h && shelf.next_x + cell_w <= self.size[0])
                    .min_by_key(|shelf| shelf.height);
                if let Some(shelf) = best {
                    let position = (shelf.next_x + PADDING, shelf.y + PADDING);
                    shelf.next_x += cell_w;
                    return Ok(position);
                }
                let next_y = self
                    .shelves
                    .last()
                    .map_or(0, |shelf| shelf.y + shelf.height);
                if next_y + cell_h <= self.size[1] {
                    // Round shelf heights up so similar glyphs can share a shelf.
                    let shelf_height = cell_h.next_multiple_of(4).min(self.size[1] - next_y);
                    self.shelves.push(Shelf {
                        y: next_y,
                        height: shelf_height,
                        next_x: cell_w,
                    });
                    return Ok((PADDING, next_y + PADDING));
                }
            }
            self.grow()?;
        }
    }

    // Doubles both dimensions. Existing glyphs keep their pixel coordinates.
    fn grow(&mut self) -> Result<(), TextError> {
        let [old_w, old_h] = self.size;
        if old_w >= MAX_SIZE || old_h >= MAX_SIZE {
            return Err(TextError::AtlasFull);
        }
        let [new_w, new_h] = [old_w * 2, old_h * 2];
        let mut pixels = vec![0; (new_w * new_h * 4) as usize];
        for row in 0..old_h as usize {
            let from = row * old_w as usize * 4;
            let to = row * new_w as usize * 4;
            pixels[to..to + old_w as usize * 4]
                .copy_from_slice(&self.pixels[from..from + old_w as usize * 4]);
        }
        self.pixels = pixels;
        self.size = [new_w, new_h];
        self.texture = None;
        Ok(())
    }
}
