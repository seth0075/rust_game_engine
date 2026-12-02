use std::io::Write;
use std::path::{Path, PathBuf};

use rust_game_engine::{Prefab, SceneDef};

/// Editing snapshots are separate from the on-disk scene and the preview world.
pub struct SceneDocument {
    pub scene: SceneDef,
    pub path: PathBuf,
    saved: Vec<u8>,
    saved_scene: SceneDef,
    undo: Vec<SceneDef>,
    redo: Vec<SceneDef>,
}

impl SceneDocument {
    pub fn open(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let text = std::str::from_utf8(&bytes).map_err(|error| error.to_string())?;
        let scene: SceneDef =
            toml::from_str(text).map_err(|error| format!("Invalid scene: {error}"))?;
        Ok(Self {
            saved_scene: scene.clone(),
            scene,
            path: path.to_owned(),
            saved: bytes,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    pub fn is_dirty(&self) -> bool {
        self.scene != self.saved_scene
    }

    pub fn change(&mut self, edit: impl FnOnce(&mut SceneDef)) {
        let previous = self.scene.clone();
        edit(&mut self.scene);
        if self.scene != previous {
            self.undo.push(previous);
            self.redo.clear();
        }
    }

    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.scene, previous));
        }
    }

    pub fn redo(&mut self) {
        if let Some(next) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.scene, next));
        }
    }

    pub fn save(&mut self) -> Result<(), String> {
        let current = std::fs::read(&self.path).map_err(|error| error.to_string())?;
        if current != self.saved {
            return Err("The scene changed on disk; reopen it before saving.".into());
        }
        let text = toml::to_string_pretty(&self.scene).map_err(|error| error.to_string())?;
        let parent = self.path.parent().ok_or("Scene has no parent directory")?;
        let mut temporary =
            tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
        temporary
            .write_all(text.as_bytes())
            .map_err(|error| error.to_string())?;
        temporary
            .as_file()
            .sync_all()
            .map_err(|error| error.to_string())?;
        temporary
            .persist(&self.path)
            .map_err(|error| error.to_string())?;
        self.saved = text.into_bytes();
        self.saved_scene = self.scene.clone();
        Ok(())
    }
}

pub fn node<'a>(scene: &'a SceneDef, path: &[usize]) -> Option<&'a Prefab> {
    let (first, rest) = path.split_first()?;
    let mut node = scene.entities.get(*first)?;
    for index in rest {
        node = node.children.get(*index)?;
    }
    Some(node)
}

pub fn node_mut<'a>(scene: &'a mut SceneDef, path: &[usize]) -> Option<&'a mut Prefab> {
    let (first, rest) = path.split_first()?;
    let mut node = scene.entities.get_mut(*first)?;
    for index in rest {
        node = node.children.get_mut(*index)?;
    }
    Some(node)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_undo_redo_and_round_trip_nested_prefabs() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scene.toml");
        std::fs::write(&path, "[[entities]]\nprefab = 'prefabs/tree.toml'\n").unwrap();
        let mut document = SceneDocument::open(&path).unwrap();
        document.change(|scene| {
            node_mut(scene, &[0])
                .unwrap()
                .children
                .push(Prefab::default())
        });
        assert_eq!(node(&document.scene, &[0]).unwrap().children.len(), 1);
        document.undo();
        assert!(node(&document.scene, &[0]).unwrap().children.is_empty());
        document.redo();
        document.save().unwrap();
        assert_eq!(SceneDocument::open(&path).unwrap().scene, document.scene);
    }

    #[test]
    fn refuses_to_overwrite_an_external_change() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scene.toml");
        std::fs::write(&path, "").unwrap();
        let mut document = SceneDocument::open(&path).unwrap();
        std::fs::write(&path, "# external change").unwrap();
        assert!(document.save().is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "# external change");
    }
}
