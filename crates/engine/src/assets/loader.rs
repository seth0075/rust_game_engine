//! Asset loaders: how each kind of file becomes an asset.

use std::collections::HashMap;
use std::marker::PhantomData;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::SystemTime;

use serde::de::DeserializeOwned;

use super::{AssetError, AssetId};
use crate::sprite::TextureData;
use crate::{AnimationSet, Atlas, Font, LoadedMap, SpriteError, TextError, Texture};

/// Marker for types the [`AssetManager`](super::AssetManager) can store.
///
/// `Send + Sync` lets loaded assets cross from background threads to the
/// thread that owns the manager.
pub trait Asset: Send + Sync + 'static {}

impl Asset for Texture {}
impl Asset for Atlas {}
impl Asset for AnimationSet {}
impl Asset for LoadedMap {}
impl Asset for Font {}

/// Turns a file into an asset of one type.
///
/// Register one with [`AssetManager::register_loader`](super::AssetManager::register_loader).
/// `load` may run on a background thread, so it must not touch GPU state;
/// `finalize` always runs on the thread that polls the manager.
pub trait AssetLoader: Send + Sync + 'static {
    /// What this loader produces.
    type Asset: Asset;

    /// Reads and decodes the asset. Read every file through `ctx` so it is
    /// tracked as a dependency (and so textures are shared).
    fn load(&self, ctx: &mut LoadContext) -> Result<Self::Asset, AssetError>;

    /// A last step run on the thread that owns the manager, for work that
    /// must not happen on a worker thread. The default does nothing.
    fn finalize(&self, asset: Self::Asset) -> Self::Asset {
        asset
    }
}

// Texture pixels are shared through weak references: the cache never keeps a
// texture alive, but two assets loading the same file get the same texture
// (and therefore the same GPU upload) while either is still in use.
pub(super) type TextureCache = Arc<Mutex<HashMap<PathBuf, Weak<TextureData>>>>;

type Stamp = Option<SystemTime>;

/// What a loader may use while loading one asset.
pub struct LoadContext {
    root: PathBuf,
    id: AssetId,
    textures: TextureCache,
    // Every file the asset was built from, with its modification time when it
    // was first read. The first entry is the asset's own file.
    files: Vec<(PathBuf, Stamp)>,
}

impl LoadContext {
    pub(super) fn new(root: PathBuf, id: AssetId, textures: TextureCache) -> Self {
        let mut context = Self {
            root,
            id,
            textures,
            files: Vec::new(),
        };
        let path = context.path();
        context.track(&path);
        context
    }

    /// The asset being loaded.
    pub fn id(&self) -> &AssetId {
        &self.id
    }

    /// The asset's file on disk.
    pub fn path(&self) -> PathBuf {
        clean(&self.root.join(self.id.path()))
    }

    /// Records that the asset depends on `path`, so changing the file reloads it.
    pub fn track(&mut self, path: &Path) {
        let path = clean(path);
        if !self.files.iter().any(|(known, _)| *known == path) {
            let stamp = modified(&path);
            self.files.push((path, stamp));
        }
    }

    /// Reads a text file and tracks it as a dependency.
    pub fn read_to_string(&mut self, path: &Path) -> Result<String, AssetError> {
        self.track(path);
        std::fs::read_to_string(path).map_err(|source| AssetError::Io {
            path: path.to_owned(),
            source,
        })
    }

    /// Reads a binary file and tracks it as a dependency.
    pub fn read_bytes(&mut self, path: &Path) -> Result<Vec<u8>, AssetError> {
        self.track(path);
        std::fs::read(path).map_err(|source| AssetError::Io {
            path: path.to_owned(),
            source,
        })
    }

    /// Loads a PNG, reusing the texture if another asset already has it.
    pub fn texture(&mut self, path: &Path) -> Result<Texture, SpriteError> {
        let path = clean(path);
        self.track(&path);
        // The lock is held while decoding so two workers never decode the
        // same file twice. A poisoned lock only means another loader panicked.
        let mut cache = self.textures.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(data) = cache.get(&path).and_then(Weak::upgrade) {
            return Ok(Texture { data });
        }
        let texture = Texture::load_png(&path)?;
        cache.retain(|_, weak| weak.strong_count() > 0);
        cache.insert(path, Arc::downgrade(&texture.data));
        Ok(texture)
    }

    pub(super) fn into_files(self) -> Vec<(PathBuf, Stamp)> {
        self.files
    }
}

/// How the atlas, animation, and map loaders obtain their images. Loading
/// directly from disk and loading through the asset manager both implement it.
pub(crate) trait SourceFiles {
    fn texture(&mut self, path: &Path) -> Result<Texture, SpriteError>;
    fn note_file(&mut self, path: &Path);
}

/// Loads straight from disk with no sharing or tracking.
pub(crate) struct DirectSources;

impl SourceFiles for DirectSources {
    fn texture(&mut self, path: &Path) -> Result<Texture, SpriteError> {
        Texture::load_png(path)
    }

    fn note_file(&mut self, _path: &Path) {}
}

impl SourceFiles for LoadContext {
    fn texture(&mut self, path: &Path) -> Result<Texture, SpriteError> {
        LoadContext::texture(self, path)
    }

    fn note_file(&mut self, path: &Path) {
        self.track(path);
    }
}

// Removes `.` parts so the same file always has the same path string.
pub(super) fn clean(path: &Path) -> PathBuf {
    path.components()
        .filter(|component| !matches!(component, Component::CurDir))
        .collect()
}

pub(super) fn modified(path: &Path) -> Stamp {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
}

/// Loads PNG files as [`Texture`]s.
#[derive(Debug, Default)]
pub struct TextureLoader;

impl AssetLoader for TextureLoader {
    type Asset = Texture;

    fn load(&self, ctx: &mut LoadContext) -> Result<Texture, AssetError> {
        let path = ctx.path();
        Ok(ctx.texture(&path)?)
    }
}

/// Loads TOML sprite atlases; the image they name is a dependency.
#[derive(Debug, Default)]
pub struct AtlasLoader;

impl AssetLoader for AtlasLoader {
    type Asset = Atlas;

    fn load(&self, ctx: &mut LoadContext) -> Result<Atlas, AssetError> {
        let path = ctx.path();
        Ok(Atlas::load_with(&path, ctx)?)
    }
}

/// Loads TOML animation sets; the sprite sheet is a dependency.
#[derive(Debug, Default)]
pub struct AnimationLoader;

impl AssetLoader for AnimationLoader {
    type Asset = AnimationSet;

    fn load(&self, ctx: &mut LoadContext) -> Result<AnimationSet, AssetError> {
        let path = ctx.path();
        Ok(AnimationSet::load_with(&path, ctx)?)
    }
}

/// Loads TrueType/OpenType fonts, and bitmap fonts described by a `.toml`
/// file (whose PNG sheet is a dependency, so editing it reloads the font).
#[derive(Debug, Default)]
pub struct FontLoader;

impl AssetLoader for FontLoader {
    type Asset = Font;

    fn load(&self, ctx: &mut LoadContext) -> Result<Font, AssetError> {
        let path = ctx.path();
        Font::load_with(&path, &mut |file| {
            ctx.read_bytes(file).map_err(|error| TextError::Font {
                name: file.display().to_string(),
                message: error.to_string(),
            })
        })
        .map_err(|error| AssetError::Data {
            path: path.clone(),
            message: error.to_string(),
        })
    }
}

/// Loads tilemaps. Files named `*.native.json` use the engine's own format;
/// everything else is read as a Tiled JSON map. Tileset files and images are
/// dependencies.
#[derive(Debug, Default)]
pub struct MapLoader;

impl AssetLoader for MapLoader {
    type Asset = LoadedMap;

    fn load(&self, ctx: &mut LoadContext) -> Result<LoadedMap, AssetError> {
        let path = ctx.path();
        let native = path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(".native.json"));
        Ok(if native {
            LoadedMap::load_native_with(&path, ctx)?
        } else {
            LoadedMap::load_tiled_with(&path, ctx)?
        })
    }
}

/// A parsed TOML or JSON file of any serde type.
#[derive(Debug, Clone, PartialEq)]
pub struct DataFile<T>(pub T);

impl<T: Send + Sync + 'static> Asset for DataFile<T> {}

/// Loads `.toml` and `.json` files into [`DataFile<T>`].
#[derive(Debug)]
pub struct DataLoader<T>(PhantomData<fn() -> T>);

impl<T> DataLoader<T> {
    /// Creates a loader for `T`.
    pub fn new() -> Self {
        Self(PhantomData)
    }
}

impl<T> Default for DataLoader<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: DeserializeOwned + Send + Sync + 'static> AssetLoader for DataLoader<T> {
    type Asset = DataFile<T>;

    fn load(&self, ctx: &mut LoadContext) -> Result<DataFile<T>, AssetError> {
        let path = ctx.path();
        let text = ctx.read_to_string(&path)?;
        let invalid = |message: String| AssetError::Data {
            path: path.clone(),
            message,
        };
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase);
        let value = match extension.as_deref() {
            Some("toml") => toml::from_str(&text).map_err(|error| invalid(error.to_string()))?,
            Some("json") => {
                serde_json::from_str(&text).map_err(|error| invalid(error.to_string()))?
            }
            _ => return Err(invalid("expected a .toml or .json file".to_owned())),
        };
        Ok(DataFile(value))
    }
}
