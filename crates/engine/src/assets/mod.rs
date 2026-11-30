//! A cache of loaded assets, meant to be stored as a world resource.
//!
//! Paths are relative to the asset root. The first request loads the file and
//! later requests for the same path return the shared copy, so several
//! sprites or animators can use one texture without loading it twice.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::{AnimationError, AnimationSet, Atlas, SpriteError, Texture};

/// Errors from loading assets.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// The path is absolute or leaves the asset directory with `..`.
    #[error("asset path {0:?} must be relative and stay inside the asset root")]
    InvalidPath(PathBuf),
    /// A texture or atlas failed to load.
    #[error(transparent)]
    Sprite(#[from] SpriteError),
    /// An animation file failed to load.
    #[error(transparent)]
    Animation(#[from] AnimationError),
}

/// Loads assets from a directory and remembers them.
#[derive(Debug)]
pub struct AssetManager {
    root: PathBuf,
    textures: HashMap<PathBuf, Texture>,
    atlases: HashMap<PathBuf, Arc<Atlas>>,
    animation_sets: HashMap<PathBuf, Arc<AnimationSet>>,
}

impl AssetManager {
    /// Creates a manager that reads files below `root`. Nothing is loaded yet.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            textures: HashMap::new(),
            atlases: HashMap::new(),
            animation_sets: HashMap::new(),
        }
    }

    /// The directory assets are loaded from.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Number of assets currently cached.
    pub fn loaded_count(&self) -> usize {
        self.textures.len() + self.atlases.len() + self.animation_sets.len()
    }

    /// Loads (or reuses) a PNG texture.
    pub fn texture(&mut self, path: impl AsRef<Path>) -> Result<Texture, AssetError> {
        let key = normalize(path.as_ref())?;
        if let Some(texture) = self.textures.get(&key) {
            return Ok(texture.clone());
        }
        let texture = Texture::load_png(self.root.join(&key))?;
        self.textures.insert(key, texture.clone());
        Ok(texture)
    }

    /// Loads (or reuses) a TOML sprite atlas.
    pub fn atlas(&mut self, path: impl AsRef<Path>) -> Result<Arc<Atlas>, AssetError> {
        let key = normalize(path.as_ref())?;
        if let Some(atlas) = self.atlases.get(&key) {
            return Ok(Arc::clone(atlas));
        }
        let atlas = Arc::new(Atlas::load(self.root.join(&key))?);
        self.atlases.insert(key, Arc::clone(&atlas));
        Ok(atlas)
    }

    /// Loads (or reuses) a TOML animation set.
    pub fn animation_set(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<Arc<AnimationSet>, AssetError> {
        let key = normalize(path.as_ref())?;
        if let Some(set) = self.animation_sets.get(&key) {
            return Ok(Arc::clone(set));
        }
        let set = AnimationSet::load_shared(self.root.join(&key))?;
        self.animation_sets.insert(key, Arc::clone(&set));
        Ok(set)
    }

    /// Forgets every cached asset. Values already handed out stay valid.
    pub fn clear(&mut self) {
        self.textures.clear();
        self.atlases.clear();
        self.animation_sets.clear();
    }
}

// Rejects paths that could escape the root and drops `.` parts so that
// "a/./b.png" and "a/b.png" share one cache entry.
fn normalize(path: &Path) -> Result<PathBuf, AssetError> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Normal(part) => normalized.push(part),
            Component::CurDir => {}
            _ => return Err(AssetError::InvalidPath(path.to_owned())),
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(AssetError::InvalidPath(path.to_owned()));
    }
    Ok(normalized)
}

#[cfg(test)]
mod tests;
