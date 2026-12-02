//! Per-type storage for loaded assets.

use std::any::Any;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use super::loader::modified;
use super::worker::Runtime;
use super::{Asset, AssetId, AssetLoader};

pub(super) enum State<A> {
    /// A load is in flight.
    Loading,
    Ready(Arc<A>),
    /// The load failed; the message is kept for [`AssetStatus`](super::AssetStatus).
    Failed(String),
}

pub(super) struct Entry<A> {
    // One owner here, one more per live handle.
    pub token: Arc<()>,
    pub state: State<A>,
    // Files the asset was built from, with their timestamps at load time.
    // The first entry is the asset's own file.
    pub files: Vec<(PathBuf, Option<SystemTime>)>,
    // Counts successful reloads.
    pub version: u32,
    // A hot reload is in flight.
    pub reloading: bool,
}

impl<A> Entry<A> {
    // True if any file differs from the timestamp seen when it was read.
    fn changed_files(&self) -> impl Iterator<Item = &PathBuf> {
        self.files
            .iter()
            .filter(|(path, stamp)| modified(path) != *stamp)
            .map(|(path, _)| path)
    }

    fn is_stale(&self) -> bool {
        !self.reloading
            && !matches!(self.state, State::Loading)
            && self.changed_files().next().is_some()
    }
}

pub(super) struct Store<A: Asset> {
    pub loader: Option<Arc<dyn AssetLoader<Asset = A>>>,
    pub fallback: Option<Arc<A>>,
    pub entries: HashMap<AssetId, Entry<A>>,
}

impl<A: Asset> Store<A> {
    pub(crate) fn new() -> Self {
        Self {
            loader: None,
            fallback: None,
            entries: HashMap::new(),
        }
    }
}

/// The type-independent operations the manager needs to run over every store.
pub(super) trait ErasedStore: Any {
    fn as_any(&self) -> &dyn Any;
    fn as_any_mut(&mut self) -> &mut dyn Any;
    fn asset_type(&self) -> &'static str;
    fn len(&self) -> usize;
    fn clear(&mut self);
    /// Removes assets no handle refers to and returns their ids.
    fn unload_unused(&mut self) -> Vec<AssetId>;
    /// Files that changed on disk since their asset was loaded.
    fn changed_files(&self) -> Vec<PathBuf>;
    /// Starts reloading every stale asset and returns how many.
    fn reload_stale(&mut self, runtime: &mut Runtime) -> usize;
}

impl<A: Asset> ErasedStore for Store<A> {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn asset_type(&self) -> &'static str {
        std::any::type_name::<A>()
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn clear(&mut self) {
        self.entries.clear();
    }

    fn unload_unused(&mut self) -> Vec<AssetId> {
        let unused: Vec<AssetId> = self
            .entries
            .iter()
            .filter(|(_, entry)| Arc::strong_count(&entry.token) == 1)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &unused {
            self.entries.remove(id);
        }
        unused
    }

    fn changed_files(&self) -> Vec<PathBuf> {
        self.entries
            .values()
            .filter(|entry| entry.is_stale())
            .flat_map(|entry| entry.changed_files().cloned())
            .collect()
    }

    fn reload_stale(&mut self, runtime: &mut Runtime) -> usize {
        let Some(loader) = self.loader.clone() else {
            return 0;
        };
        let mut started = 0;
        for (id, entry) in &mut self.entries {
            if entry.is_stale() {
                entry.reloading = true;
                runtime.dispatch(Arc::clone(&loader), id.clone());
                started += 1;
            }
        }
        started
    }
}
