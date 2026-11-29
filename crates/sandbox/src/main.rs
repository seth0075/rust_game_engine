use rust_game_engine::{
    Application, ApplicationResult, Atlas, Engine, EngineConfig, Input, KeyCode, Rectangle,
    RenderScene, Sprite, Time,
};
use std::error::Error;
use std::io;
use std::process::ExitCode;

struct Sandbox {
    rectangle: Rectangle,
    sprites: [Sprite; 2],
}

impl Sandbox {
    fn new(atlas: &Atlas) -> Result<Self, Box<dyn Error>> {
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
        Ok(Self {
            rectangle: Rectangle {
                position: [0.5, 0.0],
                size: [0.55, 0.65],
                rotation: 0.0,
            },
            sprites: [flower, gem],
        })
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
        self.rectangle.position[0] += direction(KeyCode::ArrowRight, KeyCode::ArrowLeft) * delta;
        self.rectangle.position[1] += direction(KeyCode::ArrowUp, KeyCode::ArrowDown) * delta;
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
        _time: &mut Time,
        _input: &mut Input,
        _alpha: f64,
        scene: &mut RenderScene,
    ) -> ApplicationResult {
        scene.draw_triangle();
        scene.draw_rectangle(self.rectangle)?;
        for sprite in &self.sprites {
            scene.draw_sprite(sprite.clone())?;
        }
        Ok(())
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
    let sandbox = Sandbox::new(&atlas)?;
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
        let sandbox = Sandbox::new(&atlas).unwrap();
        assert_eq!(sandbox.sprites[0].region.width, 16);
        assert_eq!(sandbox.sprites[1].region.width, 12);
    }
}
