//! A small thread pool and the plumbing that carries finished loads back to
//! the thread that owns the asset manager.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::SystemTime;

use super::loader::{LoadContext, TextureCache};
use super::{Asset, AssetError, AssetId, AssetLoader, AssetManager};

type Job = Box<dyn FnOnce() + Send>;

/// A finished load: a closure the manager's thread runs to install the result.
pub(super) type Completion = Box<dyn FnOnce(&mut AssetManager) + Send>;

/// The result of running a loader, with the files it read.
pub(super) struct Outcome<A> {
    pub result: Result<A, AssetError>,
    pub files: Vec<(PathBuf, Option<SystemTime>)>,
}

// Runs a loader, turning a panic into an error so a buggy loader cannot kill
// a worker thread or leave the manager waiting forever.
pub(super) fn run_loader<A: Asset>(
    loader: &dyn AssetLoader<Asset = A>,
    mut context: LoadContext,
) -> Outcome<A> {
    let result = catch_unwind(AssertUnwindSafe(|| loader.load(&mut context)))
        .unwrap_or_else(|_| Err(AssetError::LoaderPanicked));
    Outcome {
        result,
        files: context.into_files(),
    }
}

struct Workers {
    sender: Option<Sender<Job>>,
    receiver: Arc<Mutex<Receiver<Job>>>,
    handles: Vec<JoinHandle<()>>,
}

impl Workers {
    fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            sender: Some(sender),
            receiver: Arc::new(Mutex::new(receiver)),
            handles: Vec::new(),
        }
    }

    // Threads start on first use, so a manager that only loads synchronously
    // never creates any.
    fn execute(&mut self, job: Job) {
        if self.handles.is_empty() {
            let count = std::thread::available_parallelism().map_or(2, |n| n.get().min(4));
            for _ in 0..count {
                let receiver = Arc::clone(&self.receiver);
                self.handles.push(std::thread::spawn(move || {
                    loop {
                        // The guard is dropped at the end of this block, so
                        // other workers can take jobs while this one runs.
                        let job = {
                            let queue = receiver.lock().unwrap_or_else(PoisonError::into_inner);
                            queue.recv()
                        };
                        match job {
                            Ok(job) => job(),
                            Err(_) => break,
                        }
                    }
                }));
            }
        }
        if let Some(sender) = &self.sender {
            let _ = sender.send(job);
        }
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        // Closing the queue makes every worker's `recv` fail, ending its loop.
        self.sender = None;
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

/// Everything needed to start loads: the root, the shared texture cache, the
/// worker pool, and the channel results come back on.
pub(super) struct Runtime {
    pub root: PathBuf,
    pub textures: TextureCache,
    sender: Sender<Completion>,
    workers: Workers,
    pub in_flight: usize,
}

impl Runtime {
    pub(crate) fn new(root: PathBuf) -> (Self, Receiver<Completion>) {
        let (sender, receiver) = channel();
        let runtime = Self {
            root,
            textures: TextureCache::default(),
            sender,
            workers: Workers::new(),
            in_flight: 0,
        };
        (runtime, receiver)
    }

    pub(crate) fn context(&self, id: AssetId) -> LoadContext {
        LoadContext::new(self.root.clone(), id, Arc::clone(&self.textures))
    }

    /// Starts loading `id` on a worker thread.
    pub(crate) fn dispatch<A: Asset>(
        &mut self,
        loader: Arc<dyn AssetLoader<Asset = A>>,
        id: AssetId,
    ) {
        // Created here so the primary file's timestamp is taken before loading starts.
        let context = self.context(id.clone());
        let sender = self.sender.clone();
        self.in_flight += 1;
        self.workers.execute(Box::new(move || {
            let outcome = run_loader(loader.as_ref(), context);
            // If the manager is gone nobody wants the result, so a failed send is fine.
            let _ = sender.send(Box::new(move |manager: &mut AssetManager| {
                manager.finish(id, loader.as_ref(), outcome);
            }));
        }));
    }
}
