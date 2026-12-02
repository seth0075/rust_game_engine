use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use semver::{Version, VersionReq};
use serde::{Deserialize, Serialize};

/// Content format supported by this implementation.
pub const CONTENT_SCHEMA_VERSION: u32 = 1;
/// Scripting interface supported by this implementation.
pub const SCRIPT_API_VERSION: u32 = 1;

/// A pack, content, dependency, or compatibility error.
#[derive(Debug, thiserror::Error)]
pub enum ModError {
    /// A file or directory could not be read.
    #[error("cannot read {path}: {source}")]
    Read {
        /// Affected path.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// A manifest or settings file was not valid TOML.
    #[error("invalid TOML in {path}: {source}")]
    Parse {
        /// Affected path.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: Box<toml::de::Error>,
    },
    /// The data or requested operation is invalid.
    #[error("{0}")]
    Invalid(String),
}

fn valid_segment(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A dot-separated content identifier, compatible with the engine's item IDs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentId(String);

impl ContentId {
    /// Combines a single-segment pack ID with one or more local ID segments.
    pub fn new(pack: &str, local: &str) -> Result<Self, ModError> {
        if !valid_segment(pack) || !local.split('.').all(valid_segment) {
            return Err(ModError::Invalid(format!(
                "invalid content identifier {pack}.{local}"
            )));
        }
        Ok(Self(format!("{pack}.{local}")))
    }

    /// Parses a fully qualified identifier.
    pub fn parse(value: &str) -> Result<Self, ModError> {
        let (pack, local) = value.split_once('.').ok_or_else(|| {
            ModError::Invalid(format!("content identifier must be namespaced: {value}"))
        })?;
        Self::new(pack, local)
    }

    /// The complete ID.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The owning pack.
    pub fn namespace(&self) -> &str {
        // `new` guarantees that a separator exists.
        self.0.split_once('.').expect("validated content id").0
    }
}

/// File lists inside one pack, relative to its directory.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PackContent {
    /// TOML files containing `[[items]]` definitions.
    pub items: Vec<String>,
    /// TOML files containing `[[recipes]]` definitions.
    pub recipes: Vec<String>,
    /// TOML files containing `[[dialogues]]` definitions.
    pub dialogues: Vec<String>,
    /// Native map files, assigned IDs by the host.
    pub maps: Vec<String>,
    /// Game-specific character data files.
    pub characters: Vec<String>,
    /// TOML patch files.
    pub patches: Vec<String>,
    /// Rhai script files.
    pub scripts: Vec<String>,
}

/// The `pack.toml` file at the root of a content pack.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackManifest {
    /// Single-segment lowercase pack namespace.
    pub id: String,
    /// Semantic version of this pack.
    pub version: Version,
    /// Required content schema version.
    pub schema_version: u32,
    /// Required scripting API version.
    pub script_api_version: u32,
    /// Required packs and semver requirements.
    #[serde(default)]
    pub dependencies: BTreeMap<String, VersionReq>,
    /// Files contributed by this pack.
    #[serde(default)]
    pub content: PackContent,
}

/// User-selected disabled packs and game-defined per-pack configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ModSettings {
    /// Installed IDs to exclude from loading.
    pub disabled: BTreeSet<String>,
    /// Values supplied by the game to individual packs.
    pub config: BTreeMap<String, toml::Table>,
}

impl ModSettings {
    /// Reads settings from a TOML file.
    pub fn load(path: impl AsRef<Path>) -> Result<Self, ModError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| ModError::Read {
            path: path.into(),
            source,
        })?;
        toml::from_str(&text).map_err(|source| ModError::Parse {
            path: path.into(),
            source: Box::new(source),
        })
    }

    /// Atomically writes settings to an existing directory.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), ModError> {
        let text =
            toml::to_string_pretty(self).map_err(|error| ModError::Invalid(error.to_string()))?;
        engine_save::write_atomic(path.as_ref(), text.as_bytes())
            .map_err(|error| ModError::Invalid(error.to_string()))
    }

    /// Enables or disables an installed pack by ID.
    pub fn set_enabled(&mut self, id: &str, enabled: bool) -> Result<(), ModError> {
        if !valid_segment(id) {
            return Err(ModError::Invalid(format!("invalid pack id {id:?}")));
        }
        if enabled {
            self.disabled.remove(id);
        } else {
            self.disabled.insert(id.to_owned());
        }
        Ok(())
    }
}

/// A discovered pack and its canonical directory.
#[derive(Debug, Clone)]
pub struct ContentPack {
    /// Validated manifest.
    pub manifest: PackManifest,
    root: PathBuf,
}

impl ContentPack {
    /// Canonical path of the pack directory.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolves an existing pack file, rejecting parent traversal and symlink escapes.
    pub fn file(&self, path: &str) -> Result<PathBuf, ModError> {
        let relative = Path::new(path);
        if relative.as_os_str().is_empty()
            || !relative
                .components()
                .all(|component| matches!(component, Component::Normal(_)))
        {
            return Err(ModError::Invalid(format!("invalid pack path {path:?}")));
        }
        let path = self.root.join(relative);
        let canonical =
            std::fs::canonicalize(&path).map_err(|source| ModError::Read { path, source })?;
        if !canonical.starts_with(&self.root) || !canonical.is_file() {
            return Err(ModError::Invalid(format!(
                "pack file escapes its root or is not a file: {}",
                canonical.display()
            )));
        }
        Ok(canonical)
    }

    /// Reads a UTF-8 pack file.
    pub fn read_text(&self, path: &str) -> Result<String, ModError> {
        let path = self.file(path)?;
        std::fs::read_to_string(&path).map_err(|source| ModError::Read { path, source })
    }
}

/// Enabled packs ordered so dependencies are loaded first.
#[derive(Debug, Clone, Default)]
pub struct PackSet {
    packs: Vec<ContentPack>,
}

impl PackSet {
    /// Discovers one-level pack directories, validates manifests, and resolves
    /// enabled dependencies in a deterministic order.
    pub fn discover(root: impl AsRef<Path>, settings: &ModSettings) -> Result<Self, ModError> {
        let root = root.as_ref();
        let root = std::fs::canonicalize(root).map_err(|source| ModError::Read {
            path: root.into(),
            source,
        })?;
        let entries = std::fs::read_dir(&root).map_err(|source| ModError::Read {
            path: root.clone(),
            source,
        })?;
        let mut paths = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|source| ModError::Read {
                path: root.clone(),
                source,
            })?;
            let kind = entry.file_type().map_err(|source| ModError::Read {
                path: entry.path(),
                source,
            })?;
            let directory = if kind.is_symlink() {
                std::fs::metadata(entry.path())
                    .map_err(|source| ModError::Read {
                        path: entry.path(),
                        source,
                    })?
                    .is_dir()
            } else {
                kind.is_dir()
            };
            if directory {
                paths.push(entry.path());
            }
        }
        paths.sort();
        let mut all = BTreeMap::new();
        for path in paths {
            let canonical = std::fs::canonicalize(&path).map_err(|source| ModError::Read {
                path: path.clone(),
                source,
            })?;
            if !canonical.starts_with(&root) {
                return Err(ModError::Invalid(format!(
                    "pack directory escapes root: {}",
                    path.display()
                )));
            }
            let manifest_path = canonical.join("pack.toml");
            let resolved_manifest =
                std::fs::canonicalize(&manifest_path).map_err(|source| ModError::Read {
                    path: manifest_path.clone(),
                    source,
                })?;
            if !resolved_manifest.starts_with(&canonical) || !resolved_manifest.is_file() {
                return Err(ModError::Invalid(format!(
                    "manifest escapes pack root: {}",
                    manifest_path.display()
                )));
            }
            let text =
                std::fs::read_to_string(&resolved_manifest).map_err(|source| ModError::Read {
                    path: resolved_manifest.clone(),
                    source,
                })?;
            let manifest: PackManifest =
                toml::from_str(&text).map_err(|source| ModError::Parse {
                    path: resolved_manifest,
                    source: Box::new(source),
                })?;
            if !valid_segment(&manifest.id) {
                return Err(ModError::Invalid(format!(
                    "invalid pack id {:?}",
                    manifest.id
                )));
            }
            for dependency in manifest.dependencies.keys() {
                if !valid_segment(dependency) || dependency == &manifest.id {
                    return Err(ModError::Invalid(format!(
                        "invalid dependency {dependency:?} in {}",
                        manifest.id
                    )));
                }
            }
            let id = manifest.id.clone();
            if all
                .insert(
                    id.clone(),
                    ContentPack {
                        manifest,
                        root: canonical,
                    },
                )
                .is_some()
            {
                return Err(ModError::Invalid(format!("duplicate pack id {id}")));
            }
        }
        let enabled: BTreeMap<_, _> = all
            .into_iter()
            .filter(|(id, _)| !settings.disabled.contains(id))
            .collect();
        for (id, pack) in &enabled {
            if pack.manifest.schema_version != CONTENT_SCHEMA_VERSION
                || pack.manifest.script_api_version != SCRIPT_API_VERSION
            {
                return Err(ModError::Invalid(format!(
                    "pack {id} requires unsupported schema/API versions"
                )));
            }
            for (dependency, requirement) in &pack.manifest.dependencies {
                let required = enabled.get(dependency).ok_or_else(|| {
                    ModError::Invalid(format!(
                        "pack {id} requires missing or disabled pack {dependency}"
                    ))
                })?;
                if !requirement.matches(&required.manifest.version) {
                    return Err(ModError::Invalid(format!(
                        "pack {id} requires {dependency} {requirement}, found {}",
                        required.manifest.version
                    )));
                }
            }
        }
        let mut sorted = Vec::with_capacity(enabled.len());
        let mut done = BTreeSet::new();
        while done.len() < enabled.len() {
            let next = enabled.iter().find(|(id, pack)| {
                !done.contains(*id)
                    && pack
                        .manifest
                        .dependencies
                        .keys()
                        .all(|dependency| done.contains(dependency))
            });
            let Some((id, pack)) = next else {
                let remaining: Vec<_> = enabled
                    .keys()
                    .filter(|id| !done.contains(*id))
                    .cloned()
                    .collect();
                return Err(ModError::Invalid(format!(
                    "cyclic pack dependencies: {}",
                    remaining.join(", ")
                )));
            };
            done.insert(id.clone());
            sorted.push(pack.clone());
        }
        Ok(Self { packs: sorted })
    }

    /// Ordered enabled packs.
    pub fn packs(&self) -> &[ContentPack] {
        &self.packs
    }

    /// Exact pack versions to store alongside a save.
    pub fn versions(&self) -> BTreeMap<String, Version> {
        self.packs
            .iter()
            .map(|pack| (pack.manifest.id.clone(), pack.manifest.version.clone()))
            .collect()
    }

    /// Reports saved pack versions which are missing or differ from those enabled now.
    pub fn incompatible_saved_packs(&self, saved: &BTreeMap<String, Version>) -> Vec<String> {
        let current = self.versions();
        saved
            .iter()
            .filter_map(|(id, version)| {
                if current.get(id) == Some(version) {
                    None
                } else {
                    Some(format!(
                        "{id}: saved {version}, enabled {}",
                        current
                            .get(id)
                            .map_or_else(|| "missing".to_owned(), ToString::to_string)
                    ))
                }
            })
            .collect()
    }

    /// Records enabled pack versions in the save's reserved resource entry.
    pub fn record_in_save(&self, save: &mut engine_save::SaveData) -> Result<(), ModError> {
        let value = serde_json::to_value(self.versions())
            .map_err(|error| ModError::Invalid(error.to_string()))?;
        save.resources
            .insert("rust_game_engine.mod_packs".into(), value);
        Ok(())
    }

    /// Checks recorded packs without modifying the save. `None` means the save
    /// predates pack recording and its requirements are unknown.
    pub fn check_save(
        &self,
        save: &engine_save::SaveData,
    ) -> Result<Option<Vec<String>>, ModError> {
        let Some(value) = save.resources.get("rust_game_engine.mod_packs") else {
            return Ok(None);
        };
        let saved: BTreeMap<String, Version> = serde_json::from_value(value.clone())
            .map_err(|error| ModError::Invalid(format!("invalid saved pack list: {error}")))?;
        Ok(Some(self.incompatible_saved_packs(&saved)))
    }
}
