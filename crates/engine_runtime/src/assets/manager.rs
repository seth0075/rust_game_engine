//! The asset manager: typed handles, loading, usage tracking, and hot reload.

use std::any::TypeId;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use super::loader::clean;
use super::store::{Entry, ErasedStore, State, Store};
use super::worker::{Completion, Outcome, Runtime, run_loader};
use super::{
    AnimationLoader, Asset, AssetError, AssetEvent, AssetEventKind, AssetId, AssetLoader,
    AssetStatus, AtlasLoader, FontLoader, Handle, MapLoader, TextureLoader,
};
use crate::{AnimationSet, Atlas, Texture};

struct HotReload {
    interval: Duration,
    last_check: Option<Instant>,
}

/// Loads assets from a directory, shares them, and tracks their use.
///
/// Every asset type has one loader. Loads can be synchronous
/// ([`load`](Self::load)) or run on worker threads
/// ([`load_async`](Self::load_async)); results of background loads are
/// installed when [`poll`](Self::poll) or [`update`](Self::update) runs on the
/// thread that owns the manager. Keep it as a world resource.
pub struct AssetManager {
    // `TypeId` identifies a Rust type at runtime, so each asset type gets its own store.
    stores: HashMap<TypeId, Box<dyn ErasedStore>>,
    runtime: Runtime,
    receiver: Receiver<Completion>,
    events: Vec<AssetEvent>,
    hot_reload: Option<HotReload>,
}

impl std::fmt::Debug for AssetManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AssetManager")
            .field("root", &self.runtime.root)
            .field("loaded", &self.loaded_count())
            .field("pending", &self.runtime.in_flight)
            .finish()
    }
}

// Finds (or creates) the store for `A`. A free function so callers can keep
// borrowing the manager's other fields at the same time.
fn store_in<A: Asset>(stores: &mut HashMap<TypeId, Box<dyn ErasedStore>>) -> &mut Store<A> {
    stores
        .entry(TypeId::of::<A>())
        .or_insert_with(|| Box::new(Store::<A>::new()))
        .as_any_mut()
        .downcast_mut::<Store<A>>()
        .expect("store type matches its TypeId")
}

impl AssetManager {
    /// Creates a manager that reads files below `root`. Texture, atlas,
    /// animation, map, font, sound, and emitter loaders are registered, and missing
    /// textures fall back to a magenta checkerboard.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let (runtime, receiver) = Runtime::new(clean(&root.into()));
        let mut manager = Self {
            stores: HashMap::new(),
            runtime,
            receiver,
            events: Vec::new(),
            hot_reload: None,
        };
        manager.register_loader(TextureLoader);
        manager.register_loader(AtlasLoader);
        manager.register_loader(AnimationLoader);
        manager.register_loader(MapLoader);
        manager.register_loader(FontLoader);
        manager.register_loader(crate::SoundLoader);
        manager.register_loader(crate::EmitterLoader);
        manager.set_fallback(Texture::placeholder());
        manager
    }

    /// The directory assets are loaded from.
    pub fn root(&self) -> &Path {
        &self.runtime.root
    }

    /// Sets the loader for `L::Asset`, replacing any previous one.
    pub fn register_loader<L: AssetLoader>(&mut self, loader: L) {
        store_in::<L::Asset>(&mut self.stores).loader = Some(Arc::new(loader));
    }

    /// Sets the asset [`get`](Self::get) returns while one is loading or missing.
    pub fn set_fallback<A: Asset>(&mut self, fallback: A) {
        store_in::<A>(&mut self.stores).fallback = Some(Arc::new(fallback));
    }

    fn loader<A: Asset>(&mut self) -> Result<Arc<dyn AssetLoader<Asset = A>>, AssetError> {
        store_in::<A>(&mut self.stores)
            .loader
            .clone()
            .ok_or(AssetError::NoLoader(std::any::type_name::<A>()))
    }

    fn status_of<A: Asset>(&mut self, id: &AssetId) -> AssetStatus {
        match store_in::<A>(&mut self.stores).entries.get(id) {
            None => AssetStatus::Unloaded,
            Some(entry) => match &entry.state {
                State::Loading => AssetStatus::Loading,
                State::Ready(_) => AssetStatus::Ready,
                State::Failed(message) => AssetStatus::Failed(message.clone()),
            },
        }
    }

    fn handle_for<A: Asset>(&mut self, id: &AssetId) -> Handle<A> {
        let entry = &store_in::<A>(&mut self.stores).entries[id];
        Handle::new(id.clone(), Arc::clone(&entry.token))
    }

    /// Loads an asset and waits for it. Loading the same path again returns an
    /// equal handle without reading the file again.
    pub fn load<A: Asset>(&mut self, path: impl AsRef<Path>) -> Result<Handle<A>, AssetError> {
        let id = AssetId::new(path)?;
        match self.status_of::<A>(&id) {
            AssetStatus::Ready => return Ok(self.handle_for(&id)),
            AssetStatus::Loading => {
                self.wait_while_loading::<A>(&id);
                return match self.status_of::<A>(&id) {
                    AssetStatus::Ready => Ok(self.handle_for(&id)),
                    AssetStatus::Failed(message) => Err(AssetError::Failed { id, message }),
                    _ => Err(AssetError::Failed {
                        id,
                        message: "asset was unloaded while loading".to_owned(),
                    }),
                };
            }
            // A failed load is retried.
            AssetStatus::Failed(_) => {
                store_in::<A>(&mut self.stores).entries.remove(&id);
            }
            AssetStatus::Unloaded => {}
        }
        let loader = self.loader::<A>()?;
        let outcome = run_loader(loader.as_ref(), self.runtime.context(id.clone()));
        // A failed synchronous load reports its error and leaves nothing behind.
        let outcome = Outcome {
            result: Ok(outcome.result?),
            files: outcome.files,
        };
        self.insert_loading::<A>(&id);
        self.install(id.clone(), loader.as_ref(), outcome);
        Ok(self.handle_for(&id))
    }

    /// Starts loading on a worker thread and returns a handle immediately.
    /// Check [`status`](Self::status) or wait with [`wait_idle`](Self::wait_idle).
    pub fn load_async<A: Asset>(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<Handle<A>, AssetError> {
        let id = AssetId::new(path)?;
        match self.status_of::<A>(&id) {
            AssetStatus::Ready | AssetStatus::Loading => return Ok(self.handle_for(&id)),
            AssetStatus::Failed(_) => {
                store_in::<A>(&mut self.stores).entries.remove(&id);
            }
            AssetStatus::Unloaded => {}
        }
        let loader = self.loader::<A>()?;
        self.insert_loading::<A>(&id);
        self.runtime.dispatch(loader, id.clone());
        Ok(self.handle_for(&id))
    }

    /// Starts background loads for many assets of one type.
    pub fn preload<A: Asset, P: AsRef<Path>>(
        &mut self,
        paths: impl IntoIterator<Item = P>,
    ) -> Result<Vec<Handle<A>>, AssetError> {
        paths
            .into_iter()
            .map(|path| self.load_async(path))
            .collect()
    }

    fn insert_loading<A: Asset>(&mut self, id: &AssetId) {
        store_in::<A>(&mut self.stores).entries.insert(
            id.clone(),
            Entry {
                token: Arc::new(()),
                state: State::Loading,
                files: Vec::new(),
                version: 0,
                reloading: false,
            },
        );
    }

    /// Installs finished background loads. Returns how many were installed.
    /// Loaders' `finalize` steps run here, on the calling thread.
    pub fn poll(&mut self) -> usize {
        let mut installed = 0;
        while let Ok(completion) = self.receiver.try_recv() {
            completion(self);
            installed += 1;
        }
        installed
    }

    /// Blocks until every background load has finished and been installed.
    pub fn wait_idle(&mut self) {
        while self.runtime.in_flight > 0 {
            // The runtime keeps a sender alive, so this only ends with a result.
            let Ok(completion) = self.receiver.recv() else {
                break;
            };
            completion(self);
        }
        self.poll();
    }

    fn wait_while_loading<A: Asset>(&mut self, id: &AssetId) {
        while self.status_of::<A>(id) == AssetStatus::Loading && self.runtime.in_flight > 0 {
            let Ok(completion) = self.receiver.recv() else {
                break;
            };
            completion(self);
        }
    }

    /// Number of background loads (including reloads) not yet installed.
    pub fn pending(&self) -> usize {
        self.runtime.in_flight
    }

    // Called on the manager's thread when a worker finishes.
    pub(super) fn finish<A: Asset>(
        &mut self,
        id: AssetId,
        loader: &dyn AssetLoader<Asset = A>,
        outcome: Outcome<A>,
    ) {
        self.runtime.in_flight = self.runtime.in_flight.saturating_sub(1);
        self.install(id, loader, outcome);
    }

    fn install<A: Asset>(
        &mut self,
        id: AssetId,
        loader: &dyn AssetLoader<Asset = A>,
        outcome: Outcome<A>,
    ) {
        let store = store_in::<A>(&mut self.stores);
        // The asset was unloaded while it loaded: drop the result.
        let Some(entry) = store.entries.get_mut(&id) else {
            return;
        };
        entry.reloading = false;
        entry.files = outcome.files;
        let asset_type = std::any::type_name::<A>();
        let kind = match outcome.result {
            Ok(asset) => {
                let asset = loader.finalize(asset);
                let reloaded = matches!(entry.state, State::Ready(_));
                entry.state = State::Ready(Arc::new(asset));
                if reloaded {
                    entry.version += 1;
                    AssetEventKind::Reloaded
                } else {
                    AssetEventKind::Loaded
                }
            }
            Err(error) => {
                let message = error.to_string();
                // A failed reload keeps the previous asset.
                if !matches!(entry.state, State::Ready(_)) {
                    entry.state = State::Failed(message.clone());
                }
                AssetEventKind::Failed(message)
            }
        };
        self.events.push(AssetEvent {
            id,
            asset_type,
            kind,
        });
    }

    /// The asset, or the fallback if it is loading, failed, or unloaded.
    pub fn get<A: Asset>(&self, handle: &Handle<A>) -> Option<&A> {
        let store = self.store::<A>()?;
        match store.entries.get(handle.id()).map(|entry| &entry.state) {
            Some(State::Ready(asset)) => Some(asset),
            _ => store.fallback.as_deref(),
        }
    }

    /// A shared copy of the asset if it is ready (never the fallback).
    pub fn shared<A: Asset>(&self, handle: &Handle<A>) -> Option<Arc<A>> {
        match &self.store::<A>()?.entries.get(handle.id())?.state {
            State::Ready(asset) => Some(Arc::clone(asset)),
            _ => None,
        }
    }

    fn store<A: Asset>(&self) -> Option<&Store<A>> {
        self.stores
            .get(&TypeId::of::<A>())?
            .as_any()
            .downcast_ref::<Store<A>>()
    }

    /// Where the asset is in its lifecycle.
    pub fn status<A: Asset>(&self, handle: &Handle<A>) -> AssetStatus {
        match self
            .store::<A>()
            .and_then(|store| store.entries.get(handle.id()))
        {
            None => AssetStatus::Unloaded,
            Some(entry) => match &entry.state {
                State::Loading => AssetStatus::Loading,
                State::Ready(_) => AssetStatus::Ready,
                State::Failed(message) => AssetStatus::Failed(message.clone()),
            },
        }
    }

    /// How many handles to the asset currently exist.
    pub fn usage<A: Asset>(&self, handle: &Handle<A>) -> usize {
        match self
            .store::<A>()
            .and_then(|store| store.entries.get(handle.id()))
        {
            Some(entry) => Arc::strong_count(&entry.token) - 1,
            None => 0,
        }
    }

    /// Files the asset was built from besides its own, relative to the root
    /// where possible.
    pub fn dependencies<A: Asset>(&self, handle: &Handle<A>) -> Vec<PathBuf> {
        let Some(entry) = self
            .store::<A>()
            .and_then(|store| store.entries.get(handle.id()))
        else {
            return Vec::new();
        };
        entry
            .files
            .iter()
            .skip(1)
            .map(|(path, _)| {
                path.strip_prefix(&self.runtime.root)
                    .unwrap_or(path)
                    .to_owned()
            })
            .collect()
    }

    /// How many times the asset has been hot reloaded.
    pub fn version<A: Asset>(&self, handle: &Handle<A>) -> u32 {
        self.store::<A>()
            .and_then(|store| store.entries.get(handle.id()))
            .map_or(0, |entry| entry.version)
    }

    /// Removes one asset even if handles remain; `get` then returns the fallback.
    pub fn unload<A: Asset>(&mut self, handle: &Handle<A>) -> bool {
        let removed = store_in::<A>(&mut self.stores)
            .entries
            .remove(handle.id())
            .is_some();
        if removed {
            self.events.push(AssetEvent {
                id: handle.id().clone(),
                asset_type: std::any::type_name::<A>(),
                kind: AssetEventKind::Unloaded,
            });
        }
        removed
    }

    /// Unloads every asset that no handle refers to. Returns how many.
    pub fn unload_unused(&mut self) -> usize {
        let mut count = 0;
        for store in self.stores.values_mut() {
            let asset_type = store.asset_type();
            for id in store.unload_unused() {
                self.events.push(AssetEvent {
                    id,
                    asset_type,
                    kind: AssetEventKind::Unloaded,
                });
                count += 1;
            }
        }
        count
    }

    /// Forgets every loaded asset (loaders and fallbacks stay). Existing
    /// `Arc`s stay valid.
    pub fn clear(&mut self) {
        for store in self.stores.values_mut() {
            store.clear();
        }
    }

    /// Number of assets currently stored, in any state.
    pub fn loaded_count(&self) -> usize {
        self.stores.values().map(|store| store.len()).sum()
    }

    /// Returns and clears the events recorded since the last call.
    pub fn take_events(&mut self) -> Vec<AssetEvent> {
        std::mem::take(&mut self.events)
    }

    /// Turns hot reloading on (checking files every `interval`) or off.
    pub fn set_hot_reload(&mut self, interval: Option<Duration>) {
        self.hot_reload = interval.map(|interval| HotReload {
            interval,
            last_check: None,
        });
    }

    /// Checks file timestamps now and starts reloading assets whose files
    /// changed. Returns how many reloads started.
    pub fn reload_changed(&mut self) -> usize {
        let changed: Vec<PathBuf> = self
            .stores
            .values()
            .flat_map(|store| store.changed_files())
            .collect();
        if changed.is_empty() {
            return 0;
        }
        // Forget changed textures so reloads decode the new pixels.
        {
            let mut cache = self
                .runtime
                .textures
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for path in &changed {
                cache.remove(path);
            }
        }
        let mut started = 0;
        for store in self.stores.values_mut() {
            started += store.reload_stale(&mut self.runtime);
        }
        started
    }

    /// Per-frame upkeep: installs finished loads and, if hot reload is on,
    /// checks for changed files.
    pub fn update(&mut self) {
        self.poll();
        let Some(hot) = &mut self.hot_reload else {
            return;
        };
        let due = hot
            .last_check
            .is_none_or(|last| last.elapsed() >= hot.interval);
        if due {
            hot.last_check = Some(Instant::now());
            self.reload_changed();
        }
    }

    fn load_shared<A: Asset>(&mut self, path: impl AsRef<Path>) -> Result<Arc<A>, AssetError> {
        let handle = self.load::<A>(path)?;
        self.shared(&handle).ok_or_else(|| AssetError::Failed {
            id: handle.id().clone(),
            message: "asset is not ready".to_owned(),
        })
    }

    /// Loads (or reuses) a PNG texture.
    pub fn texture(&mut self, path: impl AsRef<Path>) -> Result<Texture, AssetError> {
        Ok((*self.load_shared::<Texture>(path)?).clone())
    }

    /// Loads (or reuses) a TOML sprite atlas.
    pub fn atlas(&mut self, path: impl AsRef<Path>) -> Result<Arc<Atlas>, AssetError> {
        self.load_shared(path)
    }

    /// Loads (or reuses) a TOML animation set.
    pub fn animation_set(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<Arc<AnimationSet>, AssetError> {
        self.load_shared(path)
    }
}
