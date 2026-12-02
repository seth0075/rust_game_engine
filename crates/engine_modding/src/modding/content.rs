use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::Deserialize;
use toml::Value;

use engine_gameplay::{
    DialogueGraph, DialogueRegistry, ItemDefinition, ItemRegistry, RecipeDefinition, RecipeRegistry,
};

use super::{ContentId, ModError, PackSet};

/// A kind of definition accepted by a patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContentKind {
    /// An item definition.
    Item,
    /// A crafting recipe.
    Recipe,
    /// A dialogue graph.
    Dialogue,
}

/// Map and character files exposed to the host after pack validation.
#[derive(Debug, Default)]
pub struct PackFiles {
    /// Map IDs and canonical file paths. The host chooses how to load each map.
    pub maps: BTreeMap<ContentId, PathBuf>,
    /// Character IDs and canonical paths; NPC definitions currently require host code.
    pub characters: BTreeMap<ContentId, PathBuf>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PatchFile {
    patches: Vec<Patch>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patch {
    kind: ContentKind,
    target: String,
    /// Dot-separated table keys. Array indexing and changing IDs are not supported.
    path: String,
    op: PatchOperation,
    value: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum PatchOperation {
    Set,
    Remove,
}

#[derive(Clone)]
struct Definition {
    value: Value,
    owner: Option<String>,
}

type Key = (ContentKind, String);

fn insert_base<T: serde::Serialize>(
    definitions: &mut BTreeMap<Key, Definition>,
    kind: ContentKind,
    id: &str,
    value: &T,
) -> Result<(), ModError> {
    let value = Value::try_from(value)
        .map_err(|error| ModError::Invalid(format!("{kind:?} {id}: {error}")))?;
    definitions.insert((kind, id.to_owned()), Definition { value, owner: None });
    Ok(())
}

fn add_definitions(
    pack: &super::ContentPack,
    definitions: &mut BTreeMap<Key, Definition>,
    kind: ContentKind,
    field: &str,
    paths: &[String],
) -> Result<(), ModError> {
    for path in paths {
        let file_path = pack.file(path)?;
        let text = pack.read_text(path)?;
        let mut file: toml::Table = toml::from_str(&text).map_err(|source| ModError::Parse {
            path: file_path,
            source: Box::new(source),
        })?;
        let values = file
            .remove(field)
            .ok_or_else(|| ModError::Invalid(format!("{path}: missing {field}")))?;
        if !file.is_empty() {
            return Err(ModError::Invalid(format!("{path}: unknown top-level keys")));
        }
        let values = values
            .as_array()
            .ok_or_else(|| ModError::Invalid(format!("{path}: {field} must be an array")))?;
        for value in values {
            let id = value
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| ModError::Invalid(format!("{path}: definition has no string ID")))?;
            let parsed = ContentId::parse(id)?;
            if parsed.namespace() != pack.manifest.id {
                return Err(ModError::Invalid(format!(
                    "{path}: {id} is not in pack {}'s namespace",
                    pack.manifest.id
                )));
            }
            let key = (kind, id.to_owned());
            if definitions.contains_key(&key) {
                return Err(ModError::Invalid(format!(
                    "content conflict: {kind:?} {id} is already registered"
                )));
            }
            definitions.insert(
                key,
                Definition {
                    value: value.clone(),
                    owner: Some(pack.manifest.id.clone()),
                },
            );
        }
    }
    Ok(())
}

fn register_files(
    pack: &super::ContentPack,
    paths: &[String],
    files: &mut BTreeMap<ContentId, PathBuf>,
) -> Result<(), ModError> {
    for name in paths {
        let path = pack.file(name)?;
        let stem = std::path::Path::new(name)
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| ModError::Invalid(format!("{name}: invalid file name")))?;
        let id = ContentId::new(&pack.manifest.id, stem)?;
        if files.insert(id.clone(), path).is_some() {
            return Err(ModError::Invalid(format!(
                "file content conflict: {}",
                id.as_str()
            )));
        }
    }
    Ok(())
}

fn apply_patch(
    pack: &super::ContentPack,
    patch: Patch,
    definitions: &mut BTreeMap<Key, Definition>,
    writes: &mut BTreeMap<(ContentKind, String, String), String>,
) -> Result<(), ModError> {
    let parts: Vec<_> = patch.path.split('.').collect();
    if parts.is_empty() || parts.iter().any(|part| part.is_empty()) || parts[0] == "id" {
        return Err(ModError::Invalid(format!(
            "invalid patch path {:?}",
            patch.path
        )));
    }
    let definition = definitions
        .get_mut(&(patch.kind, patch.target.clone()))
        .ok_or_else(|| {
            ModError::Invalid(format!(
                "patch target {:?} {} not found",
                patch.kind, patch.target
            ))
        })?;
    if let Some(owner) = &definition.owner
        && owner != &pack.manifest.id
        && !pack.manifest.dependencies.contains_key(owner)
    {
        return Err(ModError::Invalid(format!(
            "{} must depend on {owner} to patch {}",
            pack.manifest.id, patch.target
        )));
    }
    for ((kind, target, previous), owner) in writes.iter() {
        let overlaps = previous == &patch.path
            || previous.starts_with(&format!("{}.", patch.path))
            || patch.path.starts_with(&format!("{previous}."));
        if *kind == patch.kind && target == &patch.target && owner != &pack.manifest.id && overlaps
        {
            return Err(ModError::Invalid(format!(
                "patch conflict on {}.{} between {owner} and {}",
                patch.target, patch.path, pack.manifest.id
            )));
        }
    }
    let mut value = &mut definition.value;
    for part in &parts[..parts.len() - 1] {
        value = value
            .as_table_mut()
            .and_then(|table| table.get_mut(*part))
            .ok_or_else(|| {
                ModError::Invalid(format!("patch path {:?} does not exist", patch.path))
            })?;
    }
    let table = value
        .as_table_mut()
        .ok_or_else(|| ModError::Invalid(format!("patch parent is not a table: {}", patch.path)))?;
    let key = parts[parts.len() - 1];
    match (patch.op, patch.value) {
        (PatchOperation::Set, Some(value)) => {
            table.insert(key.to_owned(), value);
        }
        (PatchOperation::Remove, None) => {
            if table.remove(key).is_none() {
                return Err(ModError::Invalid(format!(
                    "patch path {:?} does not exist",
                    patch.path
                )));
            }
        }
        _ => {
            return Err(ModError::Invalid(
                "set requires a value; remove must not have one".into(),
            ));
        }
    }
    writes.insert(
        (patch.kind, patch.target, patch.path),
        pack.manifest.id.clone(),
    );
    Ok(())
}

/// Loads items, recipes and dialogue and applies patches atomically to the supplied registries.
///
/// Map and character file paths are returned for host-specific loading. A
/// patch of another pack's definition requires a direct dependency on it.
pub fn load_pack_content(
    packs: &PackSet,
    items: &mut ItemRegistry,
    recipes: &mut RecipeRegistry,
    dialogues: &mut DialogueRegistry,
) -> Result<PackFiles, ModError> {
    let mut definitions = BTreeMap::new();
    for value in items.iter() {
        insert_base(
            &mut definitions,
            ContentKind::Item,
            value.id.as_str(),
            value,
        )?;
    }
    for value in recipes.iter() {
        insert_base(
            &mut definitions,
            ContentKind::Recipe,
            value.id.as_str(),
            value,
        )?;
    }
    for value in dialogues.iter() {
        insert_base(&mut definitions, ContentKind::Dialogue, &value.id, value)?;
    }
    let base: BTreeSet<Key> = definitions.keys().cloned().collect();
    let mut writes = BTreeMap::new();
    let mut files = PackFiles::default();
    for pack in packs.packs() {
        let content = &pack.manifest.content;
        add_definitions(
            pack,
            &mut definitions,
            ContentKind::Item,
            "items",
            &content.items,
        )?;
        add_definitions(
            pack,
            &mut definitions,
            ContentKind::Recipe,
            "recipes",
            &content.recipes,
        )?;
        add_definitions(
            pack,
            &mut definitions,
            ContentKind::Dialogue,
            "dialogues",
            &content.dialogues,
        )?;
        register_files(pack, &content.maps, &mut files.maps)?;
        register_files(pack, &content.characters, &mut files.characters)?;
        for path in &content.patches {
            let file_path = pack.file(path)?;
            let text = pack.read_text(path)?;
            let patch_file: PatchFile =
                toml::from_str(&text).map_err(|source| ModError::Parse {
                    path: file_path,
                    source: Box::new(source),
                })?;
            for patch in patch_file.patches {
                apply_patch(pack, patch, &mut definitions, &mut writes)?;
            }
        }
    }

    // Stage all registries so a bad definition never partially changes the game.
    let (mut staged_items, mut staged_recipes, mut staged_dialogues) =
        (items.clone(), recipes.clone(), dialogues.clone());
    for ((kind, id), definition) in definitions {
        let is_base = base.contains(&(kind, id.clone()));
        match kind {
            ContentKind::Item => {
                let value: ItemDefinition = definition
                    .value
                    .try_into()
                    .map_err(|error| ModError::Invalid(format!("item {id}: {error}")))?;
                if is_base {
                    staged_items.replace(value)
                } else {
                    staged_items.register(value)
                }
                .map_err(|error| ModError::Invalid(format!("item {id}: {error}")))?;
            }
            ContentKind::Recipe => {
                let value: RecipeDefinition = definition
                    .value
                    .try_into()
                    .map_err(|error| ModError::Invalid(format!("recipe {id}: {error}")))?;
                if is_base {
                    staged_recipes.replace(value)
                } else {
                    staged_recipes.register(value)
                }
                .map_err(|error| ModError::Invalid(format!("recipe {id}: {error}")))?;
            }
            ContentKind::Dialogue => {
                let value: DialogueGraph = definition
                    .value
                    .try_into()
                    .map_err(|error| ModError::Invalid(format!("dialogue {id}: {error}")))?;
                if is_base {
                    staged_dialogues.replace(value)
                } else {
                    staged_dialogues.register(value)
                }
                .map_err(|error| ModError::Invalid(format!("dialogue {id}: {error}")))?;
            }
        }
    }
    staged_recipes
        .validate_items(&staged_items)
        .map_err(|error| ModError::Invalid(format!("recipe references: {error}")))?;
    *items = staged_items;
    *recipes = staged_recipes;
    *dialogues = staged_dialogues;
    Ok(files)
}
