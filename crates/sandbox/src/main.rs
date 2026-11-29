use rust_game_engine::{
    Application, ApplicationResult, Atlas, Camera2d, DrawOptions, Engine, EngineConfig, Grid,
    GridCoord, Input, KeyCode, LoadedMap, Rectangle, RenderScene, RenderSpace, Sprite,
    TextureFilter, TileDefinition, TileId, TileProperties, Tilemap, Tileset, Time, Vec2,
};
use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

struct Sandbox {
    rectangle: Rectangle,
    sprites: [Sprite; 2],
    camera: Camera2d,
    camera_mode: bool,
    tilemap: Tilemap,
    tilemap_mode: bool,
    detail_layer: usize,
    example_map_path: PathBuf,
    loaded_map: Option<LoadedMap>,
    loaded_map_mode: bool,
}

impl Sandbox {
    fn new(atlas: &Atlas, asset_root: &Path) -> Result<Self, Box<dyn Error>> {
        let mut flower = Sprite::new(atlas.texture().clone());
        flower.region = atlas.region("flower")?;
        flower.position = [-0.5, -0.7];
        flower.size = [0.3, 0.4];
        let mut gem = Sprite::new(atlas.texture().clone());
        gem.region = atlas.region("gem")?;
        gem.position = [0.5, -0.7];
        gem.size = [0.3, 0.4];
        gem.flip_x = true;
        gem.opacity = 0.8;
        let mut tileset = Tileset::default();
        for (id, name) in [(TileId(1), "flower"), (TileId(2), "gem")] {
            tileset.register(
                id,
                TileDefinition {
                    texture: atlas.texture().clone(),
                    region: atlas.region(name)?,
                    filter: TextureFilter::Nearest,
                    properties: TileProperties::default(),
                },
            )?;
        }
        let grid = Grid::new(GridCoord::new(-8, -4), 16, 8, Vec2::splat(16.0))?;
        let mut tilemap = Tilemap::new(grid, tileset);
        let ground = tilemap.add_layer(1)?;
        let detail_layer = tilemap.add_layer(2)?;
        for y in -4..4 {
            for x in -8..8 {
                if (x + y) % 2 == 0 {
                    tilemap.set_tile(ground, GridCoord::new(x, y), TileId(1))?;
                }
                if x % 4 == 0 && y % 3 == 0 {
                    tilemap.set_tile(detail_layer, GridCoord::new(x, y), TileId(2))?;
                }
            }
        }
        Ok(Self {
            rectangle: Rectangle {
                position: [0.5, 0.0],
                size: [0.55, 0.65],
                rotation: 0.0,
            },
            sprites: [flower, gem],
            camera: Camera2d::new([320, 180])?,
            camera_mode: false,
            tilemap,
            tilemap_mode: false,
            detail_layer,
            example_map_path: asset_root.join("example-map.json"),
            loaded_map: None,
            loaded_map_mode: false,
        })
    }

    fn draw_scene(&mut self, scene: &mut RenderScene, elapsed: Duration) -> ApplicationResult {
        scene.draw_triangle();
        let mut rectangle = self.rectangle;
        if self.camera_mode {
            scene.set_camera(self.camera.clone());
            rectangle.position[0] *= 160.0;
            rectangle.position[1] *= 90.0;
            rectangle.size[0] *= 160.0;
            rectangle.size[1] *= 90.0;
        }
        scene.draw_rectangle(rectangle)?;
        for sprite in &self.sprites {
            let mut sprite = sprite.clone();
            if self.camera_mode {
                sprite.position[0] *= 160.0;
                sprite.position[1] *= 90.0;
                sprite.size[0] *= 160.0;
                sprite.size[1] *= 90.0;
            }
            scene.draw_sprite(sprite)?;
        }
        if self.camera_mode && self.tilemap_mode {
            self.tilemap.draw_visible(scene)?;
        }
        if self.camera_mode
            && self.loaded_map_mode
            && let Some(map) = &mut self.loaded_map
        {
            map.tiles.draw_visible(scene, elapsed)?;
        }
        if self.camera_mode {
            let hud = DrawOptions {
                space: RenderSpace::Screen,
                ..DrawOptions::default()
            };
            let bar = Rectangle {
                position: [36.0, 164.0],
                size: [56.0, 10.0],
                rotation: 0.0,
            };
            scene.draw_filled_rectangle(bar, [0.1, 0.2, 0.1, 0.8], hud)?;
            scene.draw_filled_rectangle(
                Rectangle {
                    position: [30.0, 164.0],
                    size: [42.0, 6.0],
                    rotation: 0.0,
                },
                [0.2, 0.9, 0.3, 1.0],
                hud,
            )?;
            scene.draw_rectangle_outline(bar, 1.0, [1.0; 4], hud)?;
            scene.draw_line([8.0, 151.0], [64.0, 151.0], 1.0, [1.0; 4], hud)?;
        }
        Ok(())
    }
}

// The engine drives these callbacks; sandbox logic does not depend on winit.
impl Application for Sandbox {
    fn initialize(&mut self) -> ApplicationResult {
        log::info!("Sandbox initialized");
        Ok(())
    }

    fn update_with_input(&mut self, time: &mut Time, input: &mut Input) -> ApplicationResult {
        let delta = time.delta().as_secs_f32();
        let direction = |positive, negative| {
            f32::from(input.key_held(positive)) - f32::from(input.key_held(negative))
        };
        if input.key_pressed(KeyCode::KeyC) {
            self.camera_mode = !self.camera_mode;
            log::info!("Camera mode: {}", self.camera_mode);
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyT) {
            self.tilemap_mode = !self.tilemap_mode;
            log::info!("Tilemap demo: {}", self.tilemap_mode);
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyM) {
            if self.loaded_map.is_none() {
                self.loaded_map = Some(LoadedMap::load_tiled(&self.example_map_path)?);
            }
            self.loaded_map_mode = !self.loaded_map_mode;
            log::info!("Loaded map demo: {}", self.loaded_map_mode);
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyL) {
            let visible = !self.tilemap.layer_visible(self.detail_layer)?;
            self.tilemap.set_layer_visible(self.detail_layer, visible)?;
            log::info!("Tilemap detail layer visible: {visible}");
        }
        let movement = Vec2::new(
            direction(KeyCode::ArrowRight, KeyCode::ArrowLeft),
            direction(KeyCode::ArrowUp, KeyCode::ArrowDown),
        );
        if self.camera_mode {
            self.camera
                .set_position(self.camera.position() + movement * 70.0 * delta)?;
            if input.key_pressed(KeyCode::KeyZ) {
                self.camera.set_zoom((self.camera.zoom() * 2.0).min(8.0))?;
            }
            if input.key_pressed(KeyCode::KeyX) {
                self.camera.set_zoom((self.camera.zoom() / 2.0).max(0.25))?;
            }
        } else {
            self.rectangle.position[0] += movement.x * delta;
            self.rectangle.position[1] += movement.y * delta;
        }
        self.rectangle.size[0] = (self.rectangle.size[0]
            + direction(KeyCode::KeyD, KeyCode::KeyA) * delta)
            .clamp(0.05, 2.0);
        self.rectangle.size[1] = (self.rectangle.size[1]
            + direction(KeyCode::KeyW, KeyCode::KeyS) * delta)
            .clamp(0.05, 2.0);
        self.rectangle.rotation =
            (self.rectangle.rotation + delta).rem_euclid(std::f32::consts::TAU);
        Ok(())
    }

    fn render_scene(
        &mut self,
        time: &mut Time,
        _input: &mut Input,
        _alpha: f64,
        scene: &mut RenderScene,
    ) -> ApplicationResult {
        self.draw_scene(scene, time.elapsed())
    }

    fn shutdown(&mut self) -> ApplicationResult {
        log::info!("Sandbox shutting down");
        Ok(())
    }
}

// The executable can return different error types in one Result. `()` is the
// success value, while Box<dyn Error> holds any compatible error on the heap.
fn run() -> Result<(), Box<dyn Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .try_init()?;

    // args_os preserves paths that are not valid Unicode; skip the program name.
    let mut args = std::env::args_os().skip(1);
    let config_path = args.next();
    if args.next().is_some() {
        return Err(
            io::Error::new(io::ErrorKind::InvalidInput, "usage: sandbox [config.toml]").into(),
        );
    }
    // An Option is either Some(value) or None; match handles both cases.
    // The ? operator propagates a loading error instead of using defaults.
    let config = match config_path {
        Some(path) => EngineConfig::from_file(path)?,
        None => EngineConfig::default(),
    };
    log::info!("Engine configuration: {config:?}");
    let atlas = Atlas::load(config.asset_root.join("sprites.toml"))?;
    let sandbox = Sandbox::new(&atlas, &config.asset_root)?;
    Engine::new(config)?.run_application(sandbox)?;
    Ok(())
}

fn main() -> ExitCode {
    // Report errors once at the application boundary and return a failure code.
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_atlas_loads_for_the_sandbox() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let sandbox = Sandbox::new(&atlas, &assets).unwrap();
        assert_eq!(sandbox.sprites[0].region.width, 16);
        assert_eq!(sandbox.sprites[1].region.width, 12);
    }

    #[test]
    fn camera_mode_keeps_the_triangle_in_the_scene() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.camera_mode = true;
        let mut scene = RenderScene::default();
        sandbox.draw_scene(&mut scene, Duration::ZERO).unwrap();

        let mut expected = RenderScene::default();
        expected.set_camera(sandbox.camera.clone());
        expected
            .draw_rectangle(Rectangle {
                position: [80.0, 0.0],
                size: [
                    sandbox.rectangle.size[0] * 160.0,
                    sandbox.rectangle.size[1] * 90.0,
                ],
                rotation: 0.0,
            })
            .unwrap();
        for original in &sandbox.sprites {
            let mut sprite = original.clone();
            sprite.position = [original.position[0] * 160.0, original.position[1] * 90.0];
            sprite.size = [original.size[0] * 160.0, original.size[1] * 90.0];
            expected.draw_sprite(sprite).unwrap();
        }
        let hud = DrawOptions {
            space: RenderSpace::Screen,
            ..DrawOptions::default()
        };
        let bar = Rectangle {
            position: [36.0, 164.0],
            size: [56.0, 10.0],
            rotation: 0.0,
        };
        expected
            .draw_filled_rectangle(bar, [0.1, 0.2, 0.1, 0.8], hud)
            .unwrap();
        expected
            .draw_filled_rectangle(
                Rectangle {
                    position: [30.0, 164.0],
                    size: [42.0, 6.0],
                    rotation: 0.0,
                },
                [0.2, 0.9, 0.3, 1.0],
                hud,
            )
            .unwrap();
        expected
            .draw_rectangle_outline(bar, 1.0, [1.0; 4], hud)
            .unwrap();
        expected
            .draw_line([8.0, 151.0], [64.0, 151.0], 1.0, [1.0; 4], hud)
            .unwrap();
        assert_ne!(scene, expected);
        expected.draw_triangle();
        assert_eq!(scene, expected);
    }

    #[test]
    fn tilemap_demo_and_detail_visibility_change_the_scene() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.camera_mode = true;
        let mut original = RenderScene::default();
        sandbox.draw_scene(&mut original, Duration::ZERO).unwrap();
        sandbox.tilemap_mode = true;
        let mut with_tiles = RenderScene::default();
        sandbox.draw_scene(&mut with_tiles, Duration::ZERO).unwrap();
        assert_ne!(original, with_tiles);
        sandbox
            .tilemap
            .set_layer_visible(sandbox.detail_layer, false)
            .unwrap();
        let mut without_detail = RenderScene::default();
        sandbox
            .draw_scene(&mut without_detail, Duration::ZERO)
            .unwrap();
        assert_ne!(with_tiles, without_detail);
    }

    #[test]
    fn bundled_tiled_map_changes_the_scene() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.camera_mode = true;
        let mut original = RenderScene::default();
        sandbox.draw_scene(&mut original, Duration::ZERO).unwrap();
        sandbox.loaded_map = Some(LoadedMap::load_tiled(&sandbox.example_map_path).unwrap());
        sandbox.loaded_map_mode = true;
        let mut loaded = RenderScene::default();
        sandbox.draw_scene(&mut loaded, Duration::ZERO).unwrap();
        assert_ne!(original, loaded);
    }
}
