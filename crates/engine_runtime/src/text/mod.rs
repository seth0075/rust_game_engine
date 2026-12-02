//! Text rendering: font loading, glyph atlases, layout and styling.
//!
//! The pieces fit together like this:
//!
//! 1. A [`Font`] supplies glyph metrics and coverage bitmaps (TrueType/OpenType
//!    through `fontdue`, or pixel-art sheets described in TOML).
//! 2. [`Fonts`] owns the fonts and a [`glyph atlas`](Fonts::atlas_size): every
//!    glyph is rasterized once into one shared texture.
//! 3. [`Fonts::layout`] turns a string into [`PositionedGlyph`]s (spacing,
//!    kerning, wrapping, alignment) using only metrics.
//! 4. [`Fonts::draw`] submits one sprite per glyph, plus optional shadow and
//!    outline copies, to a [`RenderScene`].

mod atlas;
mod component;
mod font;
mod layout;
#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::Arc;

use atlas::{GlyphAtlas, GlyphKey};
pub use component::{Text, font_system};
pub use font::{Font, GlyphMetrics, LineMetrics, RasterGlyph};
pub use layout::{PositionedGlyph, StyledChar, TextAlign, TextLayout, TextLayoutOptions, TextLine};

use crate::{
    AssetError, AssetManager, DrawOptions, Handle, RenderScene, Sprite, SpriteDrawCommand,
    SpriteError, TextureFilter,
};

/// Errors loading fonts or laying out and drawing text.
#[derive(Debug, thiserror::Error)]
pub enum TextError {
    /// A font file could not be read.
    #[error("failed to read {path:?}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// A font file is malformed.
    #[error("invalid font {name:?}: {message}")]
    Font { name: String, message: String },
    /// The asset manager could not load a font. Boxed because asset errors
    /// can themselves contain text errors.
    #[error("font asset error: {0}")]
    Asset(Box<AssetError>),
    /// A font handle's asset has not finished loading.
    #[error("font asset is not ready")]
    FontNotReady,
    /// A style or layout option has an unusable value.
    #[error("invalid text style: {0}")]
    InvalidStyle(&'static str),
    /// Rich-text markup could not be parsed.
    #[error("invalid text markup: {0}")]
    Markup(String),
    /// A [`FontId`] does not belong to this [`Fonts`].
    #[error("unknown font id {0}")]
    UnknownFont(usize),
    /// The glyph atlas reached its maximum size.
    #[error("the glyph atlas is full; use fewer sizes or characters")]
    AtlasFull,
    /// A glyph sprite was rejected.
    #[error(transparent)]
    Sprite(#[from] SpriteError),
}

/// Identifies a font registered with [`Fonts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontId(usize);

/// A colored shadow drawn behind text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextShadow {
    /// Pixels to the right and *down* from the text.
    pub offset: [f32; 2],
    /// RGBA color.
    pub color: [f32; 4],
}

/// A colored outline drawn around text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextOutline {
    /// Outline thickness in pixels.
    pub width: f32,
    /// RGBA color.
    pub color: [f32; 4],
}

/// How text looks: which fonts, how big, what color and decoration.
#[derive(Debug, Clone, PartialEq)]
pub struct TextStyle {
    /// The primary font first, then fallbacks tried in order for characters
    /// the earlier fonts lack.
    pub fonts: Vec<FontId>,
    /// Size in pixels (bitmap fonts round to a whole scale of their cell height).
    pub size: f32,
    /// RGBA color, each component from 0 to 1.
    pub color: [f32; 4],
    /// Extra pixels added after every glyph.
    pub letter_spacing: f32,
    /// Extra pixels added between lines.
    pub line_spacing: f32,
    /// Apply the font's kerning pairs.
    pub kerning: bool,
    /// Optional drop shadow.
    pub shadow: Option<TextShadow>,
    /// Optional outline.
    pub outline: Option<TextOutline>,
    /// Threshold glyph edges to fully on/off pixels instead of smooth
    /// anti-aliasing; use it with pixel-art fonts.
    pub crisp: bool,
}

impl TextStyle {
    /// White text in `font` at `size` pixels with no decoration.
    pub fn new(font: FontId, size: f32) -> Self {
        Self {
            fonts: vec![font],
            size,
            color: [1.0; 4],
            letter_spacing: 0.0,
            line_spacing: 0.0,
            kerning: true,
            shadow: None,
            outline: None,
            crisp: false,
        }
    }

    /// Adds a font to try when earlier ones lack a character.
    pub fn with_fallback(mut self, font: FontId) -> Self {
        self.fonts.push(font);
        self
    }

    /// Sets the text color.
    pub fn with_color(mut self, color: [f32; 4]) -> Self {
        self.color = color;
        self
    }

    /// Adds a drop shadow.
    pub fn with_shadow(mut self, offset: [f32; 2], color: [f32; 4]) -> Self {
        self.shadow = Some(TextShadow { offset, color });
        self
    }

    /// Adds an outline.
    pub fn with_outline(mut self, width: f32, color: [f32; 4]) -> Self {
        self.outline = Some(TextOutline { width, color });
        self
    }

    /// Switches to hard-edged pixel rendering.
    pub fn crisp(mut self) -> Self {
        self.crisp = true;
        self
    }

    fn validate(&self, fonts: &Fonts) -> Result<(), TextError> {
        if self.fonts.is_empty() {
            return Err(TextError::InvalidStyle("at least one font is required"));
        }
        if let Some(id) = self.fonts.iter().find(|id| fonts.font(**id).is_none()) {
            return Err(TextError::UnknownFont(id.0));
        }
        layout::validate_size(self.size)?;
        layout::validate_color(self.color)?;
        if !self.letter_spacing.is_finite() || !self.line_spacing.is_finite() {
            return Err(TextError::InvalidStyle("spacing must be finite"));
        }
        if let Some(shadow) = self.shadow {
            layout::validate_color(shadow.color)?;
            if !shadow.offset.iter().all(|value| value.is_finite()) {
                return Err(TextError::InvalidStyle("shadow offset must be finite"));
            }
        }
        if let Some(outline) = self.outline {
            layout::validate_color(outline.color)?;
            if !outline.width.is_finite() || !(0.0..=16.0).contains(&outline.width) {
                return Err(TextError::InvalidStyle("outline width must be 0 to 16"));
            }
        }
        Ok(())
    }
}

/// The font collection and shared glyph atlas. Store one as a world resource.
#[derive(Debug)]
pub struct Fonts {
    fonts: Vec<FontSlot>,
    atlas: GlyphAtlas,
}

// A registered font. Fonts that came from the asset manager remember their
// handle and the version they were loaded at, so hot reloads can be noticed.
#[derive(Debug)]
struct FontSlot {
    font: Arc<Font>,
    source: Option<(Handle<Font>, u32)>,
}

impl Default for Fonts {
    fn default() -> Self {
        Self::new()
    }
}

impl Fonts {
    /// An empty collection.
    pub fn new() -> Self {
        Self {
            fonts: Vec::new(),
            atlas: GlyphAtlas::new(),
        }
    }

    /// Registers a font and returns its id.
    pub fn add(&mut self, font: Font) -> FontId {
        self.fonts.push(FontSlot {
            font: Arc::new(font),
            source: None,
        });
        FontId(self.fonts.len() - 1)
    }

    /// Loads a font file (TrueType/OpenType, or a bitmap font `.toml`) and
    /// registers it.
    pub fn load(&mut self, path: impl AsRef<std::path::Path>) -> Result<FontId, TextError> {
        Ok(self.add(Font::load(path)?))
    }

    /// Loads a font through the [`AssetManager`] (path relative to the asset
    /// root) and registers it. The font is shared with other users of the same
    /// asset, and [`Fonts::sync_assets`] picks up hot reloads.
    pub fn load_asset(
        &mut self,
        assets: &mut AssetManager,
        path: impl AsRef<std::path::Path>,
    ) -> Result<FontId, TextError> {
        let handle = assets
            .load::<Font>(path)
            .map_err(|error| TextError::Asset(Box::new(error)))?;
        self.add_asset(assets, handle)
    }

    /// Registers a font that was loaded through the asset manager, for example
    /// with `load_async`. The handle must already be ready.
    pub fn add_asset(
        &mut self,
        assets: &AssetManager,
        handle: Handle<Font>,
    ) -> Result<FontId, TextError> {
        let font = assets.shared(&handle).ok_or(TextError::FontNotReady)?;
        let version = assets.version(&handle);
        self.fonts.push(FontSlot {
            font,
            source: Some((handle, version)),
        });
        Ok(FontId(self.fonts.len() - 1))
    }

    /// Swaps in fonts the asset manager has hot reloaded since the last call
    /// and clears the glyph atlas so their glyphs are drawn again from the new
    /// data. Returns how many fonts changed. [`font_system`] calls this every
    /// frame.
    pub fn sync_assets(&mut self, assets: &AssetManager) -> usize {
        let mut changed = 0;
        for slot in &mut self.fonts {
            let Some((handle, version)) = &mut slot.source else {
                continue;
            };
            let current = assets.version(handle);
            if current == *version {
                continue;
            }
            if let Some(font) = assets.shared(handle) {
                slot.font = font;
                *version = current;
                changed += 1;
            }
        }
        if changed > 0 {
            self.atlas.clear();
        }
        changed
    }

    /// The font behind an id.
    pub fn font(&self, id: FontId) -> Option<&Font> {
        self.fonts.get(id.0).map(|slot| &*slot.font)
    }

    /// Current atlas dimensions in pixels (it grows as glyphs are added).
    pub fn atlas_size(&self) -> [u32; 2] {
        self.atlas.size()
    }

    /// How many distinct glyphs have been rasterized into the atlas.
    pub fn cached_glyphs(&self) -> usize {
        self.atlas.len()
    }

    /// Lays out plain text, with every character in `style`.
    pub fn layout(
        &self,
        text: &str,
        style: &TextStyle,
        options: &TextLayoutOptions,
    ) -> Result<TextLayout, TextError> {
        let styled: Vec<StyledChar> = text
            .chars()
            .map(|ch| StyledChar {
                ch,
                color: style.color,
                size: style.size,
            })
            .collect();
        layout::layout(self, &styled, style, options)
    }

    /// Lays out text with `[color=...]` and `[size=...]` markup (see
    /// [`TextStyle`] for the base values the tags override).
    pub fn layout_rich(
        &self,
        markup: &str,
        style: &TextStyle,
        options: &TextLayoutOptions,
    ) -> Result<TextLayout, TextError> {
        let styled = layout::parse_markup(markup, style.color, style.size)?;
        layout::layout(self, &styled, style, options)
    }

    /// Width and height of plain text in pixels.
    pub fn measure(
        &self,
        text: &str,
        style: &TextStyle,
        options: &TextLayoutOptions,
    ) -> Result<[f32; 2], TextError> {
        Ok(self.layout(text, style, options)?.size)
    }

    /// Draws plain text with its top-left corner at `position`.
    pub fn draw_text(
        &mut self,
        scene: &mut RenderScene,
        text: &str,
        style: &TextStyle,
        layout_options: &TextLayoutOptions,
        position: [f32; 2],
        options: DrawOptions,
    ) -> Result<(), TextError> {
        let layout = self.layout(text, style, layout_options)?;
        self.draw(scene, &layout, style, position, options)
    }

    /// Draws marked-up text with its top-left corner at `position`.
    pub fn draw_rich_text(
        &mut self,
        scene: &mut RenderScene,
        markup: &str,
        style: &TextStyle,
        layout_options: &TextLayoutOptions,
        position: [f32; 2],
        options: DrawOptions,
    ) -> Result<(), TextError> {
        let layout = self.layout_rich(markup, style, layout_options)?;
        self.draw(scene, &layout, style, position, options)
    }

    /// Draws a finished layout with its top-left corner at `position`.
    ///
    /// See [`Fonts::sprites`] for how the glyphs are placed.
    pub fn draw(
        &mut self,
        scene: &mut RenderScene,
        layout: &TextLayout,
        style: &TextStyle,
        position: [f32; 2],
        options: DrawOptions,
    ) -> Result<(), TextError> {
        for sprite in self.sprites(layout, style, position)? {
            scene.submit_sprite(SpriteDrawCommand { sprite, options })?;
        }
        Ok(())
    }

    /// Turns a layout into one sprite per glyph, in draw order.
    ///
    /// Scene coordinates have y pointing up, so the text extends *down* from
    /// `position` (its top-left corner). Glyphs missing from the atlas are
    /// rasterized now. Shadow and outline copies come first so the text
    /// covers them.
    pub fn sprites(
        &mut self,
        layout: &TextLayout,
        style: &TextStyle,
        position: [f32; 2],
    ) -> Result<Vec<Sprite>, TextError> {
        style.validate(self)?;
        if !position.iter().all(|value| value.is_finite()) {
            return Err(TextError::InvalidStyle("position must be finite"));
        }
        let mut regions = Vec::with_capacity(layout.glyphs.len());
        for glyph in &layout.glyphs {
            let font = self
                .fonts
                .get(glyph.font.0)
                .map(|slot| &*slot.font)
                .ok_or(TextError::UnknownFont(glyph.font.0))?;
            let key = GlyphKey {
                font: glyph.font.0,
                glyph: glyph.glyph,
                size_bits: glyph.size.to_bits(),
                crisp: style.crisp,
            };
            regions.push(self.atlas.insert(key, font)?.region);
        }
        // Take the texture only after every glyph is in, so it contains them all.
        let texture = self.atlas.texture();
        let filter = if style.crisp {
            TextureFilter::Nearest
        } else {
            TextureFilter::Linear
        };
        let mut sprites: Vec<Sprite> = Vec::new();
        let mut emit = |offset: [f32; 2], color: Option<[f32; 4]>| {
            for (glyph, region) in layout.glyphs.iter().zip(&regions) {
                let Some(region) = region else { continue };
                let color = color.unwrap_or(glyph.color);
                let mut sprite = Sprite::new(texture.clone());
                sprite.region = *region;
                sprite.size = [glyph.width as f32, glyph.height as f32];
                sprite.origin = [0.0, 0.0];
                sprite.position = [
                    position[0] + glyph.position[0] + offset[0],
                    position[1] - (glyph.position[1] + glyph.height as f32) - offset[1],
                ];
                sprite.tint = [color[0], color[1], color[2]];
                sprite.opacity = color[3];
                sprite.filter = filter;
                sprites.push(sprite);
            }
        };
        if let Some(shadow) = style.shadow {
            emit(shadow.offset, Some(shadow.color));
        }
        if let Some(outline) = style.outline
            && outline.width > 0.0
        {
            for dy in [-1.0, 0.0, 1.0] {
                for dx in [-1.0, 0.0, 1.0] {
                    if dx != 0.0 || dy != 0.0 {
                        emit(
                            [dx * outline.width, dy * outline.width],
                            Some(outline.color),
                        );
                    }
                }
            }
        }
        emit([0.0, 0.0], None);
        Ok(sprites)
    }
}
