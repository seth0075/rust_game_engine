use std::path::Path;

use eframe::egui;
use rust_game_engine::{
    AssetManager, Camera2d, DataLoader, OffscreenRenderer, Prefab, PrefabRegistry, RenderScene,
    SceneDef, Vec2, World,
};

const SIZE: [u32; 2] = [640, 360];

fn build_world(root: &Path, scene: &SceneDef) -> Result<World, String> {
    let mut world = World::new();
    let mut assets = AssetManager::new(root);
    assets.register_loader(DataLoader::<Prefab>::new());
    let registry = PrefabRegistry::with_builtins();
    for prefab in &scene.entities {
        registry
            .instantiate(&mut world, &mut assets, prefab)
            .map_err(|error| error.to_string())?;
    }
    Ok(world)
}

pub struct Viewport {
    state: eframe::egui_wgpu::RenderState,
    renderer: OffscreenRenderer,
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    image: egui::TextureId,
    cached: Option<SceneDef>,
    world: Option<World>,
}

impl Viewport {
    pub fn new(state: eframe::egui_wgpu::RenderState) -> Self {
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let texture = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("editor viewport"),
            size: wgpu::Extent3d {
                width: SIZE[0],
                height: SIZE[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let image = state.renderer.write().register_native_texture(
            &state.device,
            &view,
            wgpu::FilterMode::Nearest,
        );
        let renderer = OffscreenRenderer::new(&state.device, format);
        Self {
            state,
            renderer,
            _texture: texture,
            view,
            image,
            cached: None,
            world: None,
        }
    }

    pub fn invalidate(&mut self) {
        self.cached = None;
        self.world = None;
    }

    pub fn render(
        &mut self,
        root: &Path,
        scene: &SceneDef,
        position: [f32; 2],
        zoom: f32,
    ) -> Result<egui::TextureId, String> {
        if self.cached.as_ref() != Some(scene) {
            self.world = Some(build_world(root, scene)?);
            self.cached = Some(scene.clone());
        }

        let mut camera = Camera2d::new(SIZE).map_err(|error| error.to_string())?;
        camera
            .set_position(Vec2::from_array(position))
            .map_err(|error| error.to_string())?;
        camera.set_zoom(zoom).map_err(|error| error.to_string())?;
        let mut render_scene = RenderScene::default();
        render_scene.set_camera(camera);
        if let Some(world) = &self.world {
            world
                .draw_sprites(&mut render_scene)
                .map_err(|error| error.to_string())?;
        }
        self.renderer
            .render(
                &self.state.device,
                &self.state.queue,
                &self.view,
                &render_scene,
            )
            .map_err(|error| error.to_string())?;
        Ok(self.image)
    }
}

impl Drop for Viewport {
    fn drop(&mut self) {
        self.state.renderer.write().free_texture(&self.image);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_instantiates_builtin_prefabs_and_reports_missing_content() {
        let assets = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let text = std::fs::read_to_string(assets.join("scenes").join("meadow.toml")).unwrap();
        let scene: SceneDef = toml::from_str(&text).unwrap();
        let world = build_world(&assets, &scene).unwrap();
        let mut render_scene = RenderScene::default();
        assert_eq!(world.draw_sprites(&mut render_scene).unwrap(), 3);

        let missing = SceneDef {
            entities: vec![Prefab::from_path("prefabs/missing.toml")],
        };
        assert!(build_world(&assets, &missing).is_err());
    }
}
