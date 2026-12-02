use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

use super::TextError;

/// Size and placement of one glyph at a given pixel size.
///
/// Distances are in pixels. `left` and `bottom` locate the glyph bitmap
/// relative to the pen position on the baseline: `left` is how far the bitmap
/// starts to the right of the pen, and `bottom` is how far its lowest row sits
/// *above* the baseline (negative for descenders).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlyphMetrics {
    /// How far the pen moves after drawing this glyph.
    pub advance: f32,
    /// Bitmap width in pixels.
    pub width: u32,
    /// Bitmap height in pixels.
    pub height: u32,
    /// Horizontal offset of the bitmap from the pen.
    pub left: f32,
    /// Vertical offset of the bitmap's bottom edge above the baseline.
    pub bottom: f32,
}

/// Vertical measurements of a font at a given pixel size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LineMetrics {
    /// Distance from the baseline to the top of a line (positive).
    pub ascent: f32,
    /// Distance from the baseline to the bottom of a line (negative).
    pub descent: f32,
    /// Distance from one baseline to the next.
    pub line_height: f32,
}

/// A glyph's metrics plus its coverage bitmap: one byte per pixel, top row
/// first, where 255 is fully covered.
#[derive(Debug, Clone)]
pub struct RasterGlyph {
    /// Placement of the bitmap.
    pub metrics: GlyphMetrics,
    /// `width * height` coverage values.
    pub coverage: Vec<u8>,
}

/// A source of glyphs: either a scalable TrueType/OpenType font or a
/// pixel-art font drawn on a fixed grid.
#[derive(Debug)]
pub struct Font {
    name: String,
    kind: Kind,
}

// An enum holds exactly one of several shapes of data; `match` picks the right
// code for each. Boxing the large variants keeps the enum small.
#[derive(Debug)]
enum Kind {
    Vector(Box<VectorFont>),
    Bitmap(Box<BitmapFont>),
}

// fontdue rasterizes; rustybuzz shapes. Shaping needs the raw font bytes, which
// are kept so a shaping face can be created on demand.
#[derive(Debug)]
struct VectorFont {
    raster: fontdue::Font,
    data: Arc<[u8]>,
}

/// One glyph produced by shaping a run of text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct ShapedGlyph {
    /// Glyph index inside the font.
    pub id: u32,
    /// Byte offset in the shaped string of the first character this glyph
    /// represents. Ligatures cover several characters with one glyph.
    pub cluster: usize,
    /// Pen movement in pixels.
    pub advance: f32,
    /// Shift from the pen position in pixels (x right, y up).
    pub offset: [f32; 2],
}

fn from_fontdue(metrics: fontdue::Metrics) -> GlyphMetrics {
    GlyphMetrics {
        advance: metrics.advance_width,
        width: metrics.width as u32,
        height: metrics.height as u32,
        left: metrics.xmin as f32,
        bottom: metrics.ymin as f32,
    }
}

impl Font {
    /// Parses a TrueType or OpenType font from memory.
    pub fn from_bytes(name: impl Into<String>, bytes: &[u8]) -> Result<Self, TextError> {
        let name = name.into();
        let raster = fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).map_err(
            |message| TextError::Font {
                name: name.clone(),
                message: message.to_owned(),
            },
        )?;
        Ok(Self {
            name,
            kind: Kind::Vector(Box::new(VectorFont {
                raster,
                data: Arc::from(bytes),
            })),
        })
    }

    /// Loads a font file. A `.toml` file describes a bitmap font (see
    /// [`Font::load_bitmap`]); anything else is read as a TrueType/OpenType font.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, TextError> {
        Self::load_with(path.as_ref(), &mut read_file)
    }

    /// Like [`Font::load`], but reads every file through `read`. The asset
    /// manager uses this so a bitmap font's image is tracked as a dependency.
    pub(crate) fn load_with(
        path: &Path,
        read: &mut dyn FnMut(&Path) -> Result<Vec<u8>, TextError>,
    ) -> Result<Self, TextError> {
        if path.extension().is_some_and(|ext| ext == "toml") {
            return Self::load_bitmap_with(path, read);
        }
        let bytes = read(path)?;
        Self::from_bytes(path.display().to_string(), &bytes)
    }

    /// Loads a pixel-art font from a TOML description and a PNG sheet.
    ///
    /// ```toml
    /// image = "font.png"        # relative to this file
    /// cell_width = 5            # size of one glyph cell in the sheet
    /// cell_height = 7
    /// characters = ["ABCDE", "FGHIJ"]  # one string per sheet row
    /// baseline = 6              # pixels from the cell's top to the baseline
    /// spacing = 1               # extra pixels after every glyph
    /// [kerning]
    /// AV = -1.0                 # pair adjustments at native size
    /// ```
    ///
    /// The PNG's alpha channel is the glyph shape. Requested sizes are
    /// rounded to a whole multiple of `cell_height` so pixels stay square.
    pub fn load_bitmap(path: impl AsRef<Path>) -> Result<Self, TextError> {
        Self::load_bitmap_with(path.as_ref(), &mut read_file)
    }

    fn load_bitmap_with(
        path: &Path,
        read: &mut dyn FnMut(&Path) -> Result<Vec<u8>, TextError>,
    ) -> Result<Self, TextError> {
        let text = String::from_utf8(read(path)?).map_err(|error| TextError::Font {
            name: path.display().to_string(),
            message: error.to_string(),
        })?;
        let file: BitmapFile = toml::from_str(&text).map_err(|error| TextError::Font {
            name: path.display().to_string(),
            message: error.to_string(),
        })?;
        let image_path: PathBuf = path.parent().unwrap_or(Path::new("")).join(&file.image);
        let bytes = read(&image_path)?;
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .map_err(|error| TextError::Font {
                name: image_path.display().to_string(),
                message: error.to_string(),
            })?
            .to_rgba8();
        let alpha = image.pixels().map(|pixel| pixel.0[3]).collect();
        let name = path.display().to_string();
        let font = BitmapFont::new(&name, file, image.width(), image.height(), alpha)?;
        Ok(Self {
            name,
            kind: Kind::Bitmap(Box::new(font)),
        })
    }

    /// A label for error messages (the file path for loaded fonts).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether this font draws `ch` itself (rather than a "missing" box).
    pub fn has_glyph(&self, ch: char) -> bool {
        match &self.kind {
            Kind::Vector(font) => font.raster.lookup_glyph_index(ch) != 0,
            Kind::Bitmap(font) => font.glyphs.contains_key(&ch),
        }
    }

    /// The glyph index that draws `ch`. Vector fonts use their own table;
    /// bitmap fonts use the character's code point.
    pub fn glyph_index(&self, ch: char) -> u32 {
        match &self.kind {
            Kind::Vector(font) => u32::from(font.raster.lookup_glyph_index(ch)),
            Kind::Bitmap(_) => u32::from(ch),
        }
    }

    /// Metrics for `ch` at `size` pixels, without rasterizing it.
    pub fn glyph_metrics(&self, ch: char, size: f32) -> GlyphMetrics {
        self.glyph_metrics_by_index(self.glyph_index(ch), size)
    }

    /// Metrics for a glyph index (see [`Font::glyph_index`]).
    pub fn glyph_metrics_by_index(&self, glyph: u32, size: f32) -> GlyphMetrics {
        match &self.kind {
            Kind::Vector(font) => {
                from_fontdue(font.raster.metrics_indexed(vector_index(glyph), size))
            }
            Kind::Bitmap(font) => font.metrics(size),
        }
    }

    /// Rasterizes `ch` at `size` pixels.
    pub fn rasterize(&self, ch: char, size: f32) -> RasterGlyph {
        self.rasterize_glyph(self.glyph_index(ch), size)
    }

    /// Rasterizes a glyph index (see [`Font::glyph_index`]).
    pub fn rasterize_glyph(&self, glyph: u32, size: f32) -> RasterGlyph {
        match &self.kind {
            Kind::Vector(font) => {
                let (metrics, coverage) = font.raster.rasterize_indexed(vector_index(glyph), size);
                RasterGlyph {
                    metrics: from_fontdue(metrics),
                    coverage,
                }
            }
            Kind::Bitmap(font) => font.rasterize(char::from_u32(glyph).unwrap_or('\0'), size),
        }
    }

    /// Whether text in this font goes through the shaper. Bitmap fonts map
    /// characters straight to glyphs.
    pub fn is_shaped(&self) -> bool {
        matches!(self.kind, Kind::Vector(_))
    }

    /// Shapes `text` as one run at `size` pixels: applies ligatures, contextual
    /// forms, mark positioning and kerning from the font's tables. Glyphs come
    /// back in *logical* order (reading order) even for right-to-left runs.
    /// Returns `None` for bitmap fonts or fonts the shaper cannot read.
    pub(super) fn shape(
        &self,
        text: &str,
        size: f32,
        right_to_left: bool,
        kerning: bool,
    ) -> Option<Vec<ShapedGlyph>> {
        let Kind::Vector(font) = &self.kind else {
            return None;
        };
        let face = rustybuzz::Face::from_slice(&font.data, 0)?;
        let scale = size / face.units_per_em() as f32;
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(text);
        buffer.set_direction(if right_to_left {
            rustybuzz::Direction::RightToLeft
        } else {
            rustybuzz::Direction::LeftToRight
        });
        // Fills in the script from the text itself.
        buffer.guess_segment_properties();
        let features = [rustybuzz::Feature::new(
            rustybuzz::ttf_parser::Tag::from_bytes(b"kern"),
            u32::from(kerning),
            ..,
        )];
        let shaped = rustybuzz::shape(&face, &features, buffer);
        let mut glyphs: Vec<ShapedGlyph> = shaped
            .glyph_infos()
            .iter()
            .zip(shaped.glyph_positions())
            .map(|(info, position)| ShapedGlyph {
                id: info.glyph_id,
                cluster: info.cluster as usize,
                advance: position.x_advance as f32 * scale,
                offset: [
                    position.x_offset as f32 * scale,
                    position.y_offset as f32 * scale,
                ],
            })
            .collect();
        // The shaper returns right-to-left runs in visual order; layout
        // reorders whole lines later, so hand back reading order.
        if right_to_left {
            glyphs.reverse();
        }
        Some(glyphs)
    }

    /// Extra pen movement between two adjacent glyphs of this font.
    pub fn kerning(&self, left: char, right: char, size: f32) -> f32 {
        match &self.kind {
            Kind::Vector(font) => font
                .raster
                .horizontal_kern(left, right, size)
                .unwrap_or(0.0),
            Kind::Bitmap(font) => font.kerning(left, right, size),
        }
    }

    /// Ascent, descent and line height at `size` pixels.
    pub fn line_metrics(&self, size: f32) -> LineMetrics {
        match &self.kind {
            Kind::Vector(font) => match font.raster.horizontal_line_metrics(size) {
                Some(metrics) => LineMetrics {
                    ascent: metrics.ascent,
                    descent: metrics.descent,
                    line_height: metrics.new_line_size,
                },
                // Fonts without line metrics get a reasonable estimate.
                None => LineMetrics {
                    ascent: size * 0.8,
                    descent: -size * 0.2,
                    line_height: size * 1.2,
                },
            },
            Kind::Bitmap(font) => font.line_metrics(size),
        }
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, TextError> {
    std::fs::read(path).map_err(|source| TextError::Read {
        path: path.to_owned(),
        source,
    })
}

// fontdue glyph indices are 16-bit; anything larger cannot be a real glyph.
fn vector_index(glyph: u32) -> u16 {
    u16::try_from(glyph).unwrap_or(0)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BitmapFile {
    image: PathBuf,
    cell_width: u32,
    cell_height: u32,
    characters: Vec<String>,
    baseline: Option<u32>,
    #[serde(default)]
    spacing: u32,
    #[serde(default)]
    kerning: BTreeMap<String, f32>,
}

#[derive(Debug)]
struct BitmapFont {
    sheet_width: u32,
    alpha: Vec<u8>,
    cell: [u32; 2],
    baseline: u32,
    spacing: u32,
    // Where each character's cell starts in the sheet.
    glyphs: HashMap<char, [u32; 2]>,
    kerning: HashMap<(char, char), f32>,
}

impl BitmapFont {
    fn new(
        name: &str,
        file: BitmapFile,
        sheet_width: u32,
        sheet_height: u32,
        alpha: Vec<u8>,
    ) -> Result<Self, TextError> {
        let invalid = |message: String| TextError::Font {
            name: name.to_owned(),
            message,
        };
        if file.cell_width == 0 || file.cell_height == 0 {
            return Err(invalid("cell size must be positive".into()));
        }
        let baseline = file.baseline.unwrap_or(file.cell_height);
        if baseline > file.cell_height {
            return Err(invalid("baseline lies below the cell".into()));
        }
        let mut glyphs = HashMap::new();
        for (row, line) in file.characters.iter().enumerate() {
            for (column, ch) in line.chars().enumerate() {
                let x = column as u32 * file.cell_width;
                let y = row as u32 * file.cell_height;
                if x + file.cell_width > sheet_width || y + file.cell_height > sheet_height {
                    return Err(invalid(format!("character {ch:?} lies outside the sheet")));
                }
                glyphs.insert(ch, [x, y]);
            }
        }
        let mut kerning = HashMap::new();
        for (pair, amount) in file.kerning {
            let mut chars = pair.chars();
            let (Some(a), Some(b), None) = (chars.next(), chars.next(), chars.next()) else {
                return Err(invalid(format!(
                    "kerning key {pair:?} needs two characters"
                )));
            };
            kerning.insert((a, b), amount);
        }
        Ok(Self {
            sheet_width,
            alpha,
            cell: [file.cell_width, file.cell_height],
            baseline,
            spacing: file.spacing,
            glyphs,
            kerning,
        })
    }

    // Whole-number scale so each source pixel becomes a square block.
    fn scale(&self, size: f32) -> u32 {
        ((size / self.cell[1] as f32).round() as u32).max(1)
    }

    fn metrics(&self, size: f32) -> GlyphMetrics {
        let scale = self.scale(size);
        GlyphMetrics {
            advance: ((self.cell[0] + self.spacing) * scale) as f32,
            width: self.cell[0] * scale,
            height: self.cell[1] * scale,
            left: 0.0,
            bottom: -(((self.cell[1] - self.baseline) * scale) as f32),
        }
    }

    fn rasterize(&self, ch: char, size: f32) -> RasterGlyph {
        let metrics = self.metrics(size);
        let scale = self.scale(size) as usize;
        let [width, height] = [metrics.width as usize, metrics.height as usize];
        let mut coverage = vec![0; width * height];
        if let Some(&[x, y]) = self.glyphs.get(&ch) {
            for row in 0..height {
                for column in 0..width {
                    let source_x = x as usize + column / scale;
                    let source_y = y as usize + row / scale;
                    coverage[row * width + column] =
                        self.alpha[source_y * self.sheet_width as usize + source_x];
                }
            }
        }
        RasterGlyph { metrics, coverage }
    }

    fn kerning(&self, left: char, right: char, size: f32) -> f32 {
        self.kerning.get(&(left, right)).copied().unwrap_or(0.0) * self.scale(size) as f32
    }

    fn line_metrics(&self, size: f32) -> LineMetrics {
        let scale = self.scale(size) as f32;
        LineMetrics {
            ascent: self.baseline as f32 * scale,
            descent: -((self.cell[1] - self.baseline) as f32) * scale,
            line_height: self.cell[1] as f32 * scale,
        }
    }
}
