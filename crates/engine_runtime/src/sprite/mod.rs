use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Deserialize;

use crate::assets::{DirectSources, SourceFiles};

pub(crate) mod renderer;

/// Errors loading textures and atlases or describing a sprite.
#[derive(Debug, thiserror::Error)]
pub enum SpriteError {
    /// An image or atlas file could not be read.
    #[error("failed to read {path:?}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The file could not be decoded as PNG.
    #[error("failed to decode PNG {path:?}: {source}")]
    Image {
        path: PathBuf,
        #[source]
        source: image::ImageError,
    },
    /// The atlas metadata is not valid TOML.
    #[error("failed to parse atlas {path:?}: {source}")]
    AtlasParse {
        path: PathBuf,
        #[source]
        source: Box<toml::de::Error>,
    },
    /// A named atlas region does not exist.
    #[error("atlas region {0:?} does not exist")]
    UnknownRegion(String),
    /// A region is empty or falls outside its texture.
    #[error("texture region {region:?} is outside texture size {size:?}")]
    InvalidRegion {
        region: TextureRegion,
        size: [u32; 2],
    },
    /// The sprite's transform, tint, or opacity is invalid.
    #[error(
        "sprite transform must be finite with positive size and scale; tint and opacity must be between 0 and 1"
    )]
    InvalidSprite,
}

/// A decoded PNG shared by sprites. Cloning a texture does not copy its pixels.
#[derive(Debug, Clone)]
pub struct Texture {
    pub(crate) data: Arc<TextureData>,
}

#[derive(Debug)]
pub(crate) struct TextureData {
    pub(crate) size: [u32; 2],
    pub(crate) pixels: Vec<u8>,
}

impl PartialEq for Texture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data)
    }
}

impl Texture {
    /// Loads a PNG from disk and converts it to 8-bit RGBA.
    pub fn load_png(path: impl AsRef<Path>) -> Result<Self, SpriteError> {
        let path = path.as_ref();
        let bytes = std::fs::read(path).map_err(|source| SpriteError::Read {
            path: path.to_owned(),
            source,
        })?;
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .map_err(|source| SpriteError::Image {
                path: path.to_owned(),
                source,
            })?
            .to_rgba8();
        Ok(Self {
            data: Arc::new(TextureData {
                size: [image.width(), image.height()],
                pixels: image.into_raw(),
            }),
        })
    }

    /// An 8x8 magenta-and-black checkerboard, the conventional stand-in for a
    /// texture that is missing or has not finished loading.
    pub fn placeholder() -> Self {
        let mut pixels = Vec::with_capacity(8 * 8 * 4);
        for y in 0..8_u32 {
            for x in 0..8_u32 {
                let magenta = (x + y) % 2 == 0;
                pixels.extend_from_slice(if magenta {
                    &[255, 0, 255, 255]
                } else {
                    &[0, 0, 0, 255]
                });
            }
        }
        Self {
            data: Arc::new(TextureData {
                size: [8, 8],
                pixels,
            }),
        }
    }

    /// Wraps raw 8-bit RGBA pixels (row-major, top row first) as a texture.
    ///
    /// Returns `None` when `pixels` is not exactly `width * height * 4` bytes
    /// or either dimension is zero.
    pub fn from_rgba8(size: [u32; 2], pixels: Vec<u8>) -> Option<Self> {
        let expected = size[0] as usize * size[1] as usize * 4;
        if size.contains(&0) || pixels.len() != expected {
            return None;
        }
        Some(Self {
            data: Arc::new(TextureData { size, pixels }),
        })
    }

    /// Texture dimensions in pixels.
    pub fn size(&self) -> [u32; 2] {
        self.data.size
    }
}

/// A rectangular region of an image, measured in pixels from its top-left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextureRegion {
    /// Left edge in pixels.
    pub x: u32,
    /// Top edge in pixels.
    pub y: u32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl TextureRegion {
    pub(crate) fn validate(self, size: [u32; 2]) -> Result<(), SpriteError> {
        if self.width == 0
            || self.height == 0
            || self.x.checked_add(self.width).is_none_or(|x| x > size[0])
            || self.y.checked_add(self.height).is_none_or(|y| y > size[1])
        {
            return Err(SpriteError::InvalidRegion { region: self, size });
        }
        Ok(())
    }

    pub(crate) fn uv(self, size: [u32; 2]) -> ([f32; 4], [f32; 4]) {
        let [width, height] = size.map(|value| value as f32);
        let x = self.x as f32;
        let y = self.y as f32;
        let right = (self.x + self.width) as f32;
        let bottom = (self.y + self.height) as f32;
        (
            [x / width, y / height, right / width, bottom / height],
            [
                (x + 0.5) / width,
                (y + 0.5) / height,
                (right - 0.5) / width,
                (bottom - 0.5) / height,
            ],
        )
    }
}

/// Texture magnification and minification filtering.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum TextureFilter {
    /// Preserve crisp pixel-art edges.
    #[default]
    Nearest,
    /// Blend neighboring pixels.
    Linear,
}

/// Optional animated horizontal UV waves for a water sprite.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterEffect {
    /// Horizontal displacement as a fraction of the sprite region (0 to 0.5).
    pub amplitude: f32,
    /// Wave cycles across the height of the sprite.
    pub frequency: f32,
    /// Current phase in cycles.
    pub phase: f32,
}

impl WaterEffect {
    /// Advances the phase by a finite number of cycles per second.
    pub fn advance(
        &mut self,
        delta: std::time::Duration,
        cycles_per_second: f32,
    ) -> Result<(), SpriteError> {
        if !cycles_per_second.is_finite() || !self.valid() {
            return Err(SpriteError::InvalidSprite);
        }
        self.phase = (f64::from(self.phase) + delta.as_secs_f64() * f64::from(cycles_per_second))
            .rem_euclid(1.0) as f32;
        Ok(())
    }

    fn valid(self) -> bool {
        self.amplitude.is_finite()
            && (0.0..=0.5).contains(&self.amplitude)
            && self.frequency.is_finite()
            && (0.0..=1024.0).contains(&self.frequency)
            && self.phase.is_finite()
    }
}

/// A textured quad in scene coordinates.
///
/// These are normalized device coordinates without a camera, or world units
/// when a camera is set on the scene.
#[derive(Debug, Clone, PartialEq)]
pub struct Sprite {
    /// Source image.
    pub texture: Texture,
    /// Source pixels within the image.
    pub region: TextureRegion,
    /// World position of the origin; x increases right and y increases up.
    pub position: [f32; 2],
    /// Unscaled width and height in scene coordinates.
    pub size: [f32; 2],
    /// Pivot in normalized local coordinates: [0, 0] bottom-left, [1, 1] top-right.
    pub origin: [f32; 2],
    /// Counterclockwise rotation in radians around the origin.
    pub rotation: f32,
    /// Positive horizontal and vertical scale multipliers.
    pub scale: [f32; 2],
    /// Mirror the image horizontally without moving the pivot.
    pub flip_x: bool,
    /// Mirror the image vertically without moving the pivot.
    pub flip_y: bool,
    /// Swap the texture's horizontal and vertical axes before other flips.
    pub flip_diagonal: bool,
    /// Linear RGB multiplier, with each component from 0 to 1.
    pub tint: [f32; 3],
    /// Alpha multiplier from 0 to 1.
    pub opacity: f32,
    /// Texture filtering; nearest is the default.
    pub filter: TextureFilter,
    /// Optional animated water distortion, disabled by default.
    pub water: Option<WaterEffect>,
}

impl crate::Component for Sprite {}

impl Sprite {
    /// Creates a centered sprite using the whole texture.
    pub fn new(texture: Texture) -> Self {
        let [width, height] = texture.size();
        Self {
            texture,
            region: TextureRegion {
                x: 0,
                y: 0,
                width,
                height,
            },
            position: [0.0, 0.0],
            size: [1.0, 1.0],
            origin: [0.5, 0.5],
            rotation: 0.0,
            scale: [1.0, 1.0],
            flip_x: false,
            flip_y: false,
            flip_diagonal: false,
            tint: [1.0; 3],
            opacity: 1.0,
            filter: TextureFilter::Nearest,
            water: None,
        }
    }

    pub(crate) fn validate(&self) -> Result<(), SpriteError> {
        self.region.validate(self.texture.size())?;
        let valid_unit = |value: &f32| value.is_finite() && (0.0..=1.0).contains(value);
        if !self
            .position
            .iter()
            .chain(&self.origin)
            .all(|value| value.is_finite())
            || !self.rotation.is_finite()
            || !self
                .size
                .iter()
                .chain(&self.scale)
                .all(|value| value.is_finite() && *value > 0.0)
            || !self.tint.iter().all(valid_unit)
            || !valid_unit(&self.opacity)
            || self.water.is_some_and(|water| !water.valid())
            || !(self.size[0] * self.scale[0]).is_finite()
            || !(self.size[1] * self.scale[1]).is_finite()
            || !self
                .matrix()
                .iter()
                .flatten()
                .all(|value| value.is_finite())
        {
            return Err(SpriteError::InvalidSprite);
        }
        Ok(())
    }

    /// Returns the sprite transform for engine rendering and debugging.
    #[doc(hidden)]
    pub fn matrix(&self) -> [[f32; 4]; 4] {
        let (sin, cos) = self.rotation.sin_cos();
        let width = self.size[0] * self.scale[0];
        let height = self.size[1] * self.scale[1];
        let x_axis = [cos * width, sin * width];
        let y_axis = [-sin * height, cos * height];
        // Move the chosen local pivot to the requested position.
        let x = self.position[0] - x_axis[0] * self.origin[0] - y_axis[0] * self.origin[1];
        let y = self.position[1] - x_axis[1] * self.origin[0] - y_axis[1] * self.origin[1];
        [
            [x_axis[0], x_axis[1], 0.0, 0.0],
            [y_axis[0], y_axis[1], 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, y, 0.0, 1.0],
        ]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AtlasFile {
    image: PathBuf,
    regions: BTreeMap<String, TextureRegion>,
}

/// A PNG and named rectangular regions loaded from TOML metadata.
#[derive(Debug, Clone)]
pub struct Atlas {
    texture: Texture,
    regions: BTreeMap<String, TextureRegion>,
}

impl Atlas {
    /// Loads metadata and its image, whose path is relative to the metadata file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, SpriteError> {
        Self::load_with(path.as_ref(), &mut DirectSources)
    }

    // `sources` decides how the image is loaded, so the asset manager can share textures.
    pub(crate) fn load_with(
        path: &Path,
        sources: &mut dyn SourceFiles,
    ) -> Result<Self, SpriteError> {
        let text = std::fs::read_to_string(path).map_err(|source| SpriteError::Read {
            path: path.to_owned(),
            source,
        })?;
        let metadata: AtlasFile =
            toml::from_str(&text).map_err(|source| SpriteError::AtlasParse {
                path: path.to_owned(),
                source: Box::new(source),
            })?;
        let image_path = path
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .join(metadata.image);
        let texture = sources.texture(&image_path)?;
        for region in metadata.regions.values() {
            region.validate(texture.size())?;
        }
        Ok(Self {
            texture,
            regions: metadata.regions,
        })
    }

    /// The shared image containing the regions.
    pub fn texture(&self) -> &Texture {
        &self.texture
    }

    /// Returns a region by name.
    pub fn region(&self, name: &str) -> Result<TextureRegion, SpriteError> {
        self.regions
            .get(name)
            .copied()
            .ok_or_else(|| SpriteError::UnknownRegion(name.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_image(path: &Path) {
        let mut image = image::RgbaImage::new(4, 2);
        image.put_pixel(1, 0, image::Rgba([10, 20, 30, 40]));
        image.save(path).unwrap();
    }

    #[test]
    fn png_and_atlas_load_relative_paths_and_preserve_rgba() {
        let dir = tempfile::tempdir().unwrap();
        let image_path = dir.path().join("sheet.png");
        write_image(&image_path);
        let atlas_path = dir.path().join("atlas.toml");
        std::fs::write(
            &atlas_path,
            "image = 'sheet.png'\n[regions.small]\nx = 1\ny = 0\nwidth = 2\nheight = 1\n",
        )
        .unwrap();
        let atlas = Atlas::load(&atlas_path).unwrap();
        assert_eq!(atlas.texture().size(), [4, 2]);
        assert_eq!(&atlas.texture().data.pixels[4..8], &[10, 20, 30, 40]);
        assert_eq!(
            atlas.region("small").unwrap(),
            TextureRegion {
                x: 1,
                y: 0,
                width: 2,
                height: 1
            }
        );
        assert!(matches!(
            atlas.region("missing"),
            Err(SpriteError::UnknownRegion(_))
        ));
        assert!(matches!(
            Texture::load_png(dir.path().join("missing.png")),
            Err(SpriteError::Read { .. })
        ));
        std::fs::write(&image_path, b"not a PNG").unwrap();
        assert!(matches!(
            Texture::load_png(&image_path),
            Err(SpriteError::Image { .. })
        ));
    }

    #[test]
    fn atlas_rejects_malformed_and_out_of_bounds_regions() {
        let dir = tempfile::tempdir().unwrap();
        write_image(&dir.path().join("sheet.png"));
        let atlas_path = dir.path().join("atlas.toml");
        std::fs::write(&atlas_path, "image = 'sheet.png'\nunknown = 1\n").unwrap();
        assert!(matches!(
            Atlas::load(&atlas_path),
            Err(SpriteError::AtlasParse { .. })
        ));
        for region in [
            TextureRegion {
                x: 0,
                y: 0,
                width: 0,
                height: 1,
            },
            TextureRegion {
                x: 3,
                y: 0,
                width: 2,
                height: 1,
            },
            TextureRegion {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1,
            },
        ] {
            std::fs::write(
                &atlas_path,
                format!(
                    "image = 'sheet.png'\n[regions.bad]\nx = {}\ny = {}\nwidth = {}\nheight = {}\n",
                    region.x, region.y, region.width, region.height
                ),
            )
            .unwrap();
            assert!(matches!(
                Atlas::load(&atlas_path),
                Err(SpriteError::InvalidRegion { .. })
            ));
        }
    }

    #[test]
    fn region_uvs_include_pixel_centers_for_linear_filtering() {
        let region = TextureRegion {
            x: 2,
            y: 1,
            width: 2,
            height: 1,
        };
        let (edges, centers) = region.uv([8, 4]);
        assert_eq!(edges, [0.25, 0.25, 0.5, 0.5]);
        assert_eq!(centers, [0.3125, 0.375, 0.4375, 0.375]);
    }

    #[test]
    fn sprite_pivot_scale_rotation_and_validation() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image.png");
        write_image(&path);
        let mut sprite = Sprite::new(Texture::load_png(path).unwrap());
        sprite.position = [0.3, -0.2];
        sprite.size = [0.4, 0.2];
        sprite.scale = [2.0, 3.0];
        sprite.origin = [0.25, 0.75];
        sprite.rotation = std::f32::consts::FRAC_PI_2;
        sprite.validate().unwrap();
        let m = sprite.matrix();
        let pivot_x = m[0][0] * sprite.origin[0] + m[1][0] * sprite.origin[1] + m[3][0];
        let pivot_y = m[0][1] * sprite.origin[0] + m[1][1] * sprite.origin[1] + m[3][1];
        assert!((pivot_x - 0.3).abs() < 0.00001);
        assert!((pivot_y + 0.2).abs() < 0.00001);
        assert!((m[0][1] - 0.8).abs() < 0.00001);
        assert!((m[1][0] + 0.6).abs() < 0.00001);
        sprite.scale[0] = 0.0;
        assert!(matches!(sprite.validate(), Err(SpriteError::InvalidSprite)));
        sprite.scale[0] = 1.0;
        sprite.opacity = 1.1;
        assert!(matches!(sprite.validate(), Err(SpriteError::InvalidSprite)));
        sprite.opacity = 1.0;
        sprite.origin[0] = f32::MAX;
        sprite.size[0] = f32::MAX;
        assert!(matches!(sprite.validate(), Err(SpriteError::InvalidSprite)));
    }

    #[test]
    fn scene_accepts_multiple_sprites_and_rejects_bad_regions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("image.png");
        write_image(&path);
        let mut sprite = Sprite::new(Texture::load_png(path).unwrap());
        let mut scene = crate::RenderScene::default();
        scene.draw_sprite(sprite.clone()).unwrap();
        let one_sprite = scene.clone();
        scene.draw_sprite(sprite.clone()).unwrap();
        assert_ne!(scene, one_sprite);
        let two_sprites = scene.clone();
        sprite.region.x = 4;
        assert!(matches!(
            scene.draw_sprite(sprite),
            Err(SpriteError::InvalidRegion { .. })
        ));
        assert_eq!(scene, two_sprites);
    }
}
