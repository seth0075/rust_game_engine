use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{SaveData, SaveError, SaveMetadata};

const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// A filesystem-safe save slot name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SaveSlot(String);

impl SaveSlot {
    /// Accepts ASCII letters, digits, hyphens, and underscores only.
    pub fn new(name: &str) -> Result<Self, SaveError> {
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(SaveError::Invalid("invalid save slot name".into()));
        }
        Ok(Self(name.to_owned()))
    }

    /// The slot's filename-safe name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Synchronous save/load stages, reported to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveProgress {
    /// Reading or encoding data.
    Preparing,
    /// Checking the payload and its invariants.
    Validating,
    /// Writing a backup and replacing the slot.
    Writing,
    /// The operation completed successfully.
    Complete,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u32,
    checksum: u32,
    payload: String,
}

type Migration = Box<dyn Fn(Value) -> Result<Value, SaveError>>;

/// A directory of independent save slots.
pub struct SaveStore {
    directory: PathBuf,
    migrations: BTreeMap<u32, Migration>,
}

impl SaveStore {
    /// Opens or creates a directory for save slots.
    pub fn new(directory: impl Into<PathBuf>) -> Result<Self, SaveError> {
        let directory = directory.into();
        fs::create_dir_all(&directory).map_err(|source| io_error(&directory, source))?;
        Ok(Self {
            directory,
            migrations: BTreeMap::new(),
        })
    }

    /// Registers a migration from `version` to `version + 1`.
    pub fn register_migration(
        &mut self,
        version: u32,
        migration: impl Fn(Value) -> Result<Value, SaveError> + 'static,
    ) -> Result<(), SaveError> {
        if version >= VERSION || self.migrations.contains_key(&version) {
            return Err(SaveError::Invalid("invalid or duplicate migration".into()));
        }
        self.migrations.insert(version, Box::new(migration));
        Ok(())
    }

    fn path(&self, slot: &SaveSlot, suffix: &str) -> PathBuf {
        self.directory.join(format!("{}{suffix}", slot.as_str()))
    }

    fn lock(&self, slot: &SaveSlot) -> Result<File, SaveError> {
        let path = self.path(slot, ".lock");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|source| io_error(&path, source))?;
        // The lock is released automatically when this file handle is dropped.
        file.lock().map_err(|source| io_error(&path, source))?;
        Ok(file)
    }

    /// Writes a validated save, preserving the previous valid version as a backup.
    pub fn save(
        &self,
        slot: &SaveSlot,
        data: &SaveData,
        mut progress: impl FnMut(SaveProgress),
    ) -> Result<(), SaveError> {
        progress(SaveProgress::Preparing);
        data.validate()?;
        let payload = serde_json::to_string(data)?;
        let bytes = serde_json::to_vec(&Envelope {
            version: VERSION,
            checksum: Self::checksum(VERSION, &payload),
            payload,
        })?;
        if bytes.len() as u64 > MAX_FILE_BYTES {
            return Err(SaveError::Invalid("save exceeds size limit".into()));
        }
        progress(SaveProgress::Validating);
        self.decode(&bytes)?;
        progress(SaveProgress::Writing);
        let _lock = self.lock(slot)?;
        let path = self.path(slot, ".save");
        let backup = self.path(slot, ".backup");
        match read_file(&path) {
            Ok(previous) => {
                self.decode(&previous)?;
                write_atomic(&backup, &previous)?;
            }
            Err(SaveError::Io { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        write_atomic(&path, &bytes)?;
        drop(_lock);
        progress(SaveProgress::Complete);
        Ok(())
    }

    /// Loads and validates the primary save, without silently falling back.
    pub fn load(
        &self,
        slot: &SaveSlot,
        mut progress: impl FnMut(SaveProgress),
    ) -> Result<SaveData, SaveError> {
        self.load_suffix(slot, ".save", &mut progress)
    }

    /// Explicitly loads a previous save after a failed primary load.
    pub fn load_backup(
        &self,
        slot: &SaveSlot,
        mut progress: impl FnMut(SaveProgress),
    ) -> Result<SaveData, SaveError> {
        self.load_suffix(slot, ".backup", &mut progress)
    }

    fn load_suffix(
        &self,
        slot: &SaveSlot,
        suffix: &str,
        progress: &mut impl FnMut(SaveProgress),
    ) -> Result<SaveData, SaveError> {
        progress(SaveProgress::Preparing);
        let _lock = self.lock(slot)?;
        let bytes = read_file(&self.path(slot, suffix))?;
        drop(_lock);
        progress(SaveProgress::Validating);
        let result = self.decode(&bytes)?;
        progress(SaveProgress::Complete);
        Ok(result)
    }

    fn decode(&self, bytes: &[u8]) -> Result<SaveData, SaveError> {
        let envelope: Envelope = serde_json::from_slice(bytes)?;
        if Self::checksum(envelope.version, &envelope.payload) != envelope.checksum {
            return Err(SaveError::Corrupt);
        }
        if envelope.version > VERSION {
            return Err(SaveError::UnsupportedVersion(envelope.version));
        }
        let mut value: Value = serde_json::from_str(&envelope.payload)?;
        for version in envelope.version..VERSION {
            value = self
                .migrations
                .get(&version)
                .ok_or(SaveError::UnsupportedVersion(version))?(value)?;
        }
        let data: SaveData = serde_json::from_value(value)?;
        data.validate()?;
        Ok(data)
    }

    /// Validates and explicitly restores the backup without replacing it.
    pub fn restore_backup(&self, slot: &SaveSlot) -> Result<(), SaveError> {
        let _lock = self.lock(slot)?;
        let bytes = read_file(&self.path(slot, ".backup"))?;
        self.decode(&bytes)?;
        write_atomic(&self.path(slot, ".save"), &bytes)
    }

    /// Reads validated metadata without changing the current game.
    pub fn metadata(&self, slot: &SaveSlot) -> Result<SaveMetadata, SaveError> {
        Ok(self.load(slot, |_| {})?.metadata)
    }

    fn checksum(version: u32, payload: &str) -> u32 {
        let mut hasher = crc32fast::Hasher::new();
        hasher.update(&version.to_le_bytes());
        hasher.update(payload.as_bytes());
        hasher.finalize()
    }

    /// Returns slot names in alphabetical order; corrupt slots are still listed.
    pub fn slots(&self) -> Result<Vec<SaveSlot>, SaveError> {
        let mut slots = Vec::new();
        for entry in
            fs::read_dir(&self.directory).map_err(|source| io_error(&self.directory, source))?
        {
            let entry = entry.map_err(|source| io_error(&self.directory, source))?;
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "save")
                && let Some(name) = path.file_stem().and_then(|name| name.to_str())
                && let Ok(slot) = SaveSlot::new(name)
            {
                slots.push(slot);
            }
        }
        slots.sort();
        Ok(slots)
    }

    /// Deletes the primary and backup for one explicitly selected slot.
    pub fn delete(&self, slot: &SaveSlot) -> Result<(), SaveError> {
        let _lock = self.lock(slot)?;
        let path = self.path(slot, ".save");
        fs::remove_file(&path).map_err(|source| io_error(&path, source))?;
        let backup = self.path(slot, ".backup");
        match fs::remove_file(&backup) {
            Ok(()) => Ok(()),
            Err(source) if source.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(io_error(&backup, source)),
        }
    }
}

fn io_error(path: &Path, source: std::io::Error) -> SaveError {
    SaveError::Io {
        path: path.to_owned(),
        source,
    }
}

fn read_file(path: &Path) -> Result<Vec<u8>, SaveError> {
    let file = File::open(path).map_err(|source| io_error(path, source))?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|source| io_error(path, source))?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(SaveError::Invalid("save exceeds size limit".into()));
    }
    Ok(bytes)
}

struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Writes bytes through a temporary file before replacing the destination.
#[doc(hidden)]
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), SaveError> {
    let parent = path
        .parent()
        .ok_or_else(|| SaveError::Invalid("save path has no parent".into()))?;
    let (temporary, mut file) = loop {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let temporary = parent.join(format!(".save-{}-{sequence}.tmp", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => break (Temporary(temporary), file),
            Err(source) if source.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(source) => return Err(io_error(&temporary, source)),
        }
    };
    file.write_all(bytes)
        .map_err(|source| io_error(&temporary.0, source))?;
    file.sync_all()
        .map_err(|source| io_error(&temporary.0, source))?;
    drop(file);
    fs::rename(&temporary.0, path).map_err(|source| io_error(path, source))?;
    Ok(())
}

/// Host-driven autosave timer. A failed save stays due until explicitly acknowledged.
#[derive(Debug, Clone)]
pub struct Autosave {
    interval: Duration,
    elapsed: Duration,
}

impl Autosave {
    /// Creates a timer with a nonzero interval.
    pub fn new(interval: Duration) -> Result<Self, SaveError> {
        if interval.is_zero() {
            return Err(SaveError::Invalid("autosave interval is zero".into()));
        }
        Ok(Self {
            interval,
            elapsed: Duration::ZERO,
        })
    }

    /// Advances the timer and returns whether a save is due.
    pub fn advance(&mut self, delta: Duration) -> bool {
        self.elapsed = self.elapsed.saturating_add(delta).min(self.interval);
        self.due()
    }

    /// Whether a save is due.
    pub fn due(&self) -> bool {
        self.elapsed >= self.interval
    }

    /// Resets the timer after the host has successfully saved.
    pub fn saved(&mut self) {
        self.elapsed = Duration::ZERO;
    }
}
