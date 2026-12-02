use std::io::Write;
use std::path::{Component, Path, PathBuf};

use eframe::egui;
use rust_game_engine::Prefab;
use serde::{Deserialize, Serialize};

use crate::scene::{SceneDocument, node, node_mut};
use crate::viewport::Viewport;

const PROJECT_FILE: &str = ".game-editor.toml";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProjectConfig {
    version: u32,
    scene: String,
    camera: [f32; 2],
    zoom: f32,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            version: 1,
            scene: "scenes/main.toml".into(),
            camera: [0.0, 0.0],
            zoom: 1.0,
        }
    }
}

struct Project {
    root: PathBuf,
    config: ProjectConfig,
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("File has no parent directory")?;
    let mut temporary =
        tempfile::NamedTempFile::new_in(parent).map_err(|error| error.to_string())?;
    temporary
        .write_all(bytes)
        .map_err(|error| error.to_string())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|error| error.to_string())?;
    temporary.persist(path).map_err(|error| error.to_string())?;
    Ok(())
}

fn scene_path(root: &Path, name: &str) -> Result<PathBuf, String> {
    let path = Path::new(name);
    if path.as_os_str().is_empty()
        || !path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
    {
        return Err("Scene path must be relative to assets without '..' or a drive prefix.".into());
    }
    Ok(root.join("assets").join(path))
}

impl Project {
    fn create(root: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(root.join("assets")).map_err(|error| error.to_string())?;
        let config = ProjectConfig::default();
        let text = toml::to_string_pretty(&config).map_err(|error| error.to_string())?;
        // create_new avoids overwriting an existing project's settings.
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(root.join(PROJECT_FILE))
            .map_err(|error| error.to_string())?;
        file.write_all(text.as_bytes())
            .map_err(|error| error.to_string())?;
        file.sync_all().map_err(|error| error.to_string())?;
        Ok(Self {
            root: root.to_owned(),
            config,
        })
    }

    fn open(root: &Path) -> Result<Self, String> {
        let text =
            std::fs::read_to_string(root.join(PROJECT_FILE)).map_err(|error| error.to_string())?;
        let config: ProjectConfig = toml::from_str(&text).map_err(|error| error.to_string())?;
        if config.version != 1
            || !config.camera.iter().all(|v| v.is_finite())
            || !config.zoom.is_finite()
            || !(0.1..=8.0).contains(&config.zoom)
        {
            return Err("Unsupported project version or invalid camera settings.".into());
        }
        scene_path(root, &config.scene)?;
        if !root.join("assets").is_dir() {
            return Err("Project assets directory is missing.".into());
        }
        Ok(Self {
            root: root.to_owned(),
            config,
        })
    }

    fn save_config(&self) -> Result<(), String> {
        scene_path(&self.root, &self.config.scene)?;
        let text = toml::to_string_pretty(&self.config).map_err(|error| error.to_string())?;
        atomic_write(&self.root.join(PROJECT_FILE), text.as_bytes())
    }
}

pub struct Editor {
    path: String,
    project: Option<Project>,
    document: Option<SceneDocument>,
    selected: Option<Vec<usize>>,
    component_text: String,
    message: String,
    viewport: Viewport,
    confirm_close: bool,
    allow_close: bool,
}

impl Editor {
    pub fn new(
        context: &eframe::CreationContext<'_>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let state = context
            .wgpu_render_state
            .clone()
            .ok_or("wgpu renderer is unavailable")?;
        Ok(Self {
            path: String::new(),
            project: None,
            document: None,
            selected: None,
            component_text: String::new(),
            message: String::new(),
            viewport: Viewport::new(state),
            confirm_close: false,
            allow_close: false,
        })
    }

    fn select(&mut self, path: Option<Vec<usize>>) {
        if let Some(node) = path.as_ref().and_then(|path| {
            self.document
                .as_ref()
                .and_then(|document| node(&document.scene, path))
        }) {
            match node.to_toml() {
                Ok(text) => self.component_text = text,
                Err(error) => {
                    self.message = error.to_string();
                    return;
                }
            }
        } else {
            self.component_text.clear();
        }
        self.selected = path;
    }

    fn has_unapplied_edit(&self) -> bool {
        self.selected
            .as_ref()
            .and_then(|path| {
                self.document
                    .as_ref()
                    .and_then(|document| node(&document.scene, path))
            })
            .and_then(|node| node.to_toml().ok())
            .is_some_and(|text| text != self.component_text)
    }

    fn open_scene(&mut self, create: bool) -> Result<(), String> {
        let project = self.project.as_ref().ok_or("Open a project first")?;
        let path = scene_path(&project.root, &project.config.scene)?;
        if create {
            let parent = path.parent().ok_or("Scene has no parent directory")?;
            std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
                .map_err(|error| error.to_string())?;
            file.write_all(b"entities = []\n")
                .map_err(|error| error.to_string())?;
        }
        let document = SceneDocument::open(&path)?;
        self.document = Some(document);
        self.select(None);
        self.viewport.invalidate();
        Ok(())
    }

    fn show_result(&mut self, result: Result<(), String>) {
        self.message = match result {
            Ok(()) => "Done.".into(),
            Err(error) => error,
        };
    }
}

fn hierarchy(
    ui: &mut egui::Ui,
    nodes: &[Prefab],
    prefix: &[usize],
    selected: &Option<Vec<usize>>,
    clicked: &mut Option<Vec<usize>>,
) {
    for (index, prefab) in nodes.iter().enumerate() {
        let mut path = prefix.to_vec();
        path.push(index);
        let label = prefab.prefab.as_deref().unwrap_or("Entity");
        ui.push_id(&path, |ui| {
            if prefab.children.is_empty() {
                if ui
                    .selectable_label(
                        selected.as_ref() == Some(&path),
                        format!("{label} [{index}]"),
                    )
                    .clicked()
                {
                    *clicked = Some(path.clone());
                }
            } else {
                egui::CollapsingHeader::new(format!("{label} [{index}]"))
                    .default_open(true)
                    .show(ui, |ui| {
                        if ui
                            .selectable_label(selected.as_ref() == Some(&path), "Select")
                            .clicked()
                        {
                            *clicked = Some(path.clone());
                        }
                        hierarchy(ui, &prefab.children, &path, selected, clicked);
                    });
            }
        });
    }
}

impl eframe::App for Editor {
    fn update(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|input| input.viewport().close_requested())
            && !self.allow_close
            && (self.has_unapplied_edit()
                || self.document.as_ref().is_some_and(SceneDocument::is_dirty))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
        }
        if self.confirm_close {
            egui::Window::new("Unsaved changes")
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.label("Close the editor and discard unsaved changes?");
                    ui.horizontal(|ui| {
                        if ui.button("Keep editing").clicked() {
                            self.confirm_close = false;
                        }
                        if ui.button("Discard and close").clicked() {
                            self.allow_close = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
        }
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            let unapplied = self.has_unapplied_edit();
            let can_open = !unapplied && self.document.as_ref().is_none_or(|doc| !doc.is_dirty());
            ui.horizontal(|ui| {
                ui.label("Project directory:");
                ui.text_edit_singleline(&mut self.path);
                if ui
                    .add_enabled(can_open, egui::Button::new("Open project"))
                    .clicked()
                {
                    let result = Project::open(Path::new(&self.path));
                    match result {
                        Ok(project) => {
                            self.project = Some(project);
                            self.document = None;
                            self.select(None);
                            self.viewport.invalidate();
                            self.message.clear();
                        }
                        Err(error) => self.message = error,
                    }
                }
                if ui
                    .add_enabled(
                        can_open && !self.path.trim().is_empty(),
                        egui::Button::new("Create project"),
                    )
                    .clicked()
                {
                    let result = Project::create(Path::new(&self.path));
                    match result {
                        Ok(project) => {
                            self.project = Some(project);
                            self.document = None;
                            self.select(None);
                            self.viewport.invalidate();
                            self.message = "Project created.".into();
                        }
                        Err(error) => self.message = error,
                    }
                }
            });
            if self.project.is_some() {
                ui.horizontal(|ui| {
                    ui.label("Scene (relative to assets):");
                    ui.add_enabled(
                        self.document.is_none(),
                        egui::TextEdit::singleline(
                            &mut self.project.as_mut().unwrap().config.scene,
                        ),
                    );
                    if ui
                        .add_enabled(can_open, egui::Button::new("Open scene"))
                        .clicked()
                    {
                        let result = self.open_scene(false);
                        self.show_result(result);
                    }
                    if ui
                        .add_enabled(can_open, egui::Button::new("New scene"))
                        .clicked()
                    {
                        let result = self.open_scene(true);
                        self.show_result(result);
                    }
                    if ui.button("Save settings").clicked() {
                        let result = self.project.as_ref().unwrap().save_config();
                        self.show_result(result);
                    }
                    if ui
                        .add_enabled(
                            self.document.is_some() && !unapplied,
                            egui::Button::new("Save scene"),
                        )
                        .clicked()
                    {
                        let result = self.document.as_mut().unwrap().save();
                        self.show_result(result);
                    }
                    if self.document.as_ref().is_some_and(SceneDocument::is_dirty) {
                        ui.label("Unsaved changes");
                    }
                    if self.document.is_some() && !unapplied {
                        let label = if can_open {
                            "Close scene"
                        } else {
                            "Discard changes and close scene"
                        };
                        if ui.button(label).clicked() {
                            self.document = None;
                            self.select(None);
                            self.viewport.invalidate();
                        }
                    }
                });
            }
            if !self.message.is_empty() {
                ui.label(&self.message);
            }
        });

        if self.document.is_none() {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.label("Open or create a project, then open or create a scene.");
            });
            return;
        }

        egui::SidePanel::left("hierarchy").show(ctx, |ui| {
            ui.heading("Scene hierarchy");
            let mut clicked = None;
            ui.add_enabled_ui(!self.has_unapplied_edit(), |ui| {
                hierarchy(
                    ui,
                    &self.document.as_ref().unwrap().scene.entities,
                    &[],
                    &self.selected,
                    &mut clicked,
                );
            });
            if let Some(path) = clicked {
                self.select(Some(path));
            }
            let can_edit = !self.has_unapplied_edit();
            if ui
                .add_enabled(can_edit, egui::Button::new("Add root"))
                .clicked()
            {
                let document = self.document.as_mut().unwrap();
                document.change(|scene| scene.entities.push(Prefab::default()));
                self.select(Some(vec![
                    document_len(self.document.as_ref().unwrap()) - 1,
                ]));
            }
            if ui
                .add_enabled(
                    can_edit && self.selected.is_some(),
                    egui::Button::new("Add child"),
                )
                .clicked()
            {
                let path = self.selected.clone().unwrap();
                self.document.as_mut().unwrap().change(|scene| {
                    if let Some(parent) = node_mut(scene, &path) {
                        parent.children.push(Prefab::default());
                    }
                });
                self.select(Some(path.clone()));
            }
            if ui
                .add_enabled(
                    can_edit && self.selected.is_some(),
                    egui::Button::new("Delete selected"),
                )
                .clicked()
            {
                let mut path = self.selected.clone().unwrap();
                let index = path.pop().unwrap();
                self.document.as_mut().unwrap().change(|scene| {
                    if path.is_empty() {
                        scene.entities.remove(index);
                    } else if let Some(parent) = node_mut(scene, &path) {
                        parent.children.remove(index);
                    }
                });
                self.select(None);
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(can_edit, egui::Button::new("Undo"))
                    .clicked()
                {
                    self.document.as_mut().unwrap().undo();
                    self.select(None);
                }
                if ui
                    .add_enabled(can_edit, egui::Button::new("Redo"))
                    .clicked()
                {
                    self.document.as_mut().unwrap().redo();
                    self.select(None);
                }
            });
        });
        egui::SidePanel::right("inspector")
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.heading("Prefab / components");
                if let Some(path) = self.selected.clone() {
                    ui.label("Edit this node as prefab TOML, including components and children.");
                    ui.add(
                        egui::TextEdit::multiline(&mut self.component_text)
                            .desired_rows(20)
                            .code_editor(),
                    );
                    if ui.button("Apply").clicked() {
                        match Prefab::from_toml(&self.component_text) {
                            Ok(prefab) => {
                                self.document.as_mut().unwrap().change(|scene| {
                                    if let Some(target) = node_mut(scene, &path) {
                                        *target = prefab;
                                    }
                                });
                                self.select(Some(path.clone()));
                                self.message.clear();
                            }
                            Err(error) => self.message = error.to_string(),
                        }
                    }
                    if self.has_unapplied_edit() && ui.button("Discard text edits").clicked() {
                        self.select(Some(path));
                        self.message.clear();
                    }
                } else {
                    ui.label("Select an entity to inspect it.");
                }
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Engine viewport");
            let project = self.project.as_mut().unwrap();
            ui.horizontal(|ui| {
                ui.label("Zoom:");
                ui.add(egui::Slider::new(&mut project.config.zoom, 0.1..=8.0));
                if ui.button("Center").clicked() {
                    project.config.camera = [0.0, 0.0];
                }
                if ui.button("Reload preview").clicked() {
                    self.viewport.invalidate();
                }
            });
            match self.viewport.render(
                &project.root.join("assets"),
                &self.document.as_ref().unwrap().scene,
                project.config.camera,
                project.config.zoom,
            ) {
                Ok(image) => {
                    let width = ui.available_width().clamp(1.0, 640.0);
                    let response = ui.add(
                        egui::Image::new((image, egui::vec2(width, width * 360.0 / 640.0)))
                            .sense(egui::Sense::drag()),
                    );
                    if response.dragged() {
                        let delta = ui.input(|input| input.pointer.delta())
                            * (640.0 / width / project.config.zoom);
                        project.config.camera[0] -= delta.x;
                        project.config.camera[1] += delta.y;
                        ctx.request_repaint();
                    }
                    ui.label("Drag to pan. Preview supports built-in sprite components only.");
                }
                Err(error) => {
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("Preview: {error}"));
                }
            }
        });
    }
}

fn document_len(document: &SceneDocument) -> usize {
    document.scene.entities.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_creation_does_not_replace_existing_settings() {
        let dir = tempfile::tempdir().unwrap();
        let project = Project::create(dir.path()).unwrap();
        assert!(Project::create(dir.path()).is_err());
        assert_eq!(
            Project::open(dir.path()).unwrap().config.scene,
            project.config.scene
        );
    }

    #[test]
    fn scene_paths_cannot_escape_assets() {
        assert!(scene_path(Path::new("project"), "scenes/main.toml").is_ok());
        assert!(scene_path(Path::new("project"), "../other.toml").is_err());
        assert!(scene_path(Path::new("project"), "").is_err());
    }
}
