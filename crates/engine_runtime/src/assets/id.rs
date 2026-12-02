//! Asset identifiers and typed handles.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use super::AssetError;

/// Names an asset by its path below the asset root.
///
/// Paths are normalized (`a/./b.png` and `a/b.png` are the same id), and
/// absolute paths or `..` are rejected so an id can never leave the root.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AssetId(PathBuf);

impl AssetId {
    /// Creates an id from a relative path.
    pub fn new(path: impl AsRef<Path>) -> Result<Self, AssetError> {
        let path = path.as_ref();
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
        Ok(Self(normalized))
    }

    /// The normalized path relative to the asset root.
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl fmt::Display for AssetId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.display().fmt(f)
    }
}

/// A cheap, cloneable reference to an asset of type `A`.
///
/// A handle is only an id: look the asset up with [`AssetManager::get`].
/// The type parameter stops a texture handle being used as an atlas handle.
/// Every live handle counts as one use of the asset, which is what
/// [`AssetManager::unload_unused`] checks.
///
/// [`AssetManager::get`]: super::AssetManager::get
/// [`AssetManager::unload_unused`]: super::AssetManager::unload_unused
pub struct Handle<A> {
    id: AssetId,
    // Only its reference count matters: one owner is the manager, the rest are handles.
    token: Arc<()>,
    // `fn() -> A` makes the handle Send/Sync regardless of `A` and tells the
    // compiler the type is used without owning an `A`.
    marker: PhantomData<fn() -> A>,
}

impl<A> Handle<A> {
    pub(super) fn new(id: AssetId, token: Arc<()>) -> Self {
        Self {
            id,
            token,
            marker: PhantomData,
        }
    }

    /// The asset's identifier.
    pub fn id(&self) -> &AssetId {
        &self.id
    }

    /// How many handles (including this one) currently refer to the asset.
    pub fn use_count(&self) -> usize {
        Arc::strong_count(&self.token) - 1
    }
}

// These are written by hand because `#[derive]` would demand `A: Clone`,
// `A: Debug`, and so on, which a handle does not need.
impl<A> Clone for Handle<A> {
    fn clone(&self) -> Self {
        Self::new(self.id.clone(), Arc::clone(&self.token))
    }
}

impl<A> fmt::Debug for Handle<A> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Handle").field(&self.id).finish()
    }
}

impl<A> PartialEq for Handle<A> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<A> Eq for Handle<A> {}

impl<A> Hash for Handle<A> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}
