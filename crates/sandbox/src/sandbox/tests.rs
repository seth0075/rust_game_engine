use super::*;
use rust_game_engine::{
    CollisionWorld, DrawOptions, MovementInput, RenderScene, RenderSpace, Time,
};
use std::time::Instant;

// Time::begin_frame never admits more than this much simulation time at once.
const MAX_STEP: Duration = Duration::from_millis(250);

impl Sandbox {
    // Runs the frame schedule for `delta` of simulation time, in chunks
    // because a single Time frame is clamped to MAX_STEP.
    fn update_player_animation(&mut self, delta: Duration, wave: bool) -> ApplicationResult {
        if wave {
            self.game.world().send_event(WaveRequested)?;
        }
        let mut remaining = delta;
        loop {
            let step = remaining.min(MAX_STEP);
            let mut time = Time::new(Instant::now());
            time.begin_frame(Instant::now(), step)?;
            self.game.run_frame_with_time(&mut time)?;
            remaining -= step;
            if remaining.is_zero() {
                return Ok(());
            }
        }
    }

    fn player_touching(&self) -> bool {
        let collisions = self.player_world().resource::<CollisionWorld>().unwrap();
        !collisions.touching(self.player).is_empty()
    }
}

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
fn asset_validation_checks_lazy_scene_and_map_files() {
    fn copy_directory(source: &Path, destination: &Path) {
        std::fs::create_dir_all(destination).unwrap();
        for entry in std::fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            let target = destination.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_directory(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets");
    let directory = tempfile::tempdir().unwrap();
    copy_directory(&source, directory.path());
    validate_assets(directory.path()).unwrap();

    std::fs::remove_file(directory.path().join(CAVE_FILE)).unwrap();
    assert!(validate_assets(directory.path()).is_err());
    std::fs::copy(source.join(CAVE_FILE), directory.path().join(CAVE_FILE)).unwrap();

    std::fs::remove_file(directory.path().join(EXAMPLE_MAP_FILE)).unwrap();
    assert!(validate_assets(directory.path()).is_err());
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
fn camera_render_mode_toggles_only_with_p() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets");
    let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
    let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
    sandbox
        .update_camera_render_mode(|key| key == KeyCode::KeyG)
        .unwrap();
    assert_eq!(sandbox.camera.render_mode(), CameraRenderMode::PixelPerfect);

    sandbox.camera_mode = true;
    sandbox.set_player_enabled(true).unwrap();
    sandbox
        .update_camera_render_mode(|key| key == KeyCode::KeyG)
        .unwrap();
    assert_eq!(sandbox.camera.render_mode(), CameraRenderMode::PixelPerfect);
    assert!(sandbox.player_enabled);
    sandbox
        .update_camera_render_mode(|key| key == KeyCode::KeyP)
        .unwrap();
    assert_eq!(sandbox.camera.render_mode(), CameraRenderMode::Smooth);
    sandbox
        .update_camera_render_mode(|key| key == KeyCode::KeyP)
        .unwrap();
    assert_eq!(sandbox.camera.render_mode(), CameraRenderMode::PixelPerfect);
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

#[test]
fn object_demo_changes_the_scene_and_tracks_its_parent() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets");
    let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
    let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
    sandbox.camera_mode = true;
    let mut original = RenderScene::default();
    sandbox.draw_scene(&mut original, Duration::ZERO).unwrap();
    sandbox.object_mode = true;
    let mut with_objects = RenderScene::default();
    sandbox
        .draw_scene(&mut with_objects, Duration::ZERO)
        .unwrap();
    assert_ne!(original, with_objects);
    let mut transform = *sandbox
        .objects
        .get::<Transform2d>(sandbox.object_root)
        .unwrap();
    transform.rotation = std::f32::consts::FRAC_PI_2;
    sandbox
        .objects
        .set_transform(sandbox.object_root, transform)
        .unwrap();
    let mut rotated = RenderScene::default();
    sandbox.draw_scene(&mut rotated, Duration::ZERO).unwrap();
    assert_ne!(with_objects, rotated);
}

#[test]
fn player_moves_and_renders_without_changing_simulation_position() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets");
    let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
    let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
    sandbox.camera_mode = true;
    sandbox.set_player_enabled(true).unwrap();
    let input = MovementInput::new(Vec2::X, Vec2::X, false).unwrap();
    sandbox
        .game
        .world_mut()
        .fixed_update_character(sandbox.player, input, Duration::from_secs_f32(1.0 / 60.0))
        .unwrap();
    let before = sandbox
        .player_world()
        .get::<Transform2d>(sandbox.player)
        .unwrap()
        .position;
    assert!(before.x >= 0.49 && before.x <= 0.51);
    let mut moving_scene = RenderScene::default();
    sandbox
        .draw_scene(&mut moving_scene, Duration::ZERO)
        .unwrap();
    sandbox
        .game
        .world_mut()
        .fixed_update_character(
            sandbox.player,
            MovementInput::new(Vec2::ZERO, Vec2::ZERO, false).unwrap(),
            Duration::from_secs_f32(1.0 / 60.0),
        )
        .unwrap();
    let mut stopped_scene = RenderScene::default();
    sandbox
        .draw_scene(&mut stopped_scene, Duration::ZERO)
        .unwrap();
    assert_eq!(moving_scene, stopped_scene);
    assert_eq!(
        sandbox
            .player_world()
            .get::<Transform2d>(sandbox.player)
            .unwrap()
            .position,
        before
    );
    sandbox.set_player_enabled(false).unwrap();
    sandbox.set_player_enabled(true).unwrap();
    assert_eq!(sandbox.character().position(), before);
    assert_eq!(sandbox.character().velocity(), Vec2::ZERO);
}

#[test]
fn player_animation_follows_movement_and_wave_overrides_walking() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets");
    let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
    let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
    sandbox.set_player_enabled(true).unwrap();
    assert_eq!(sandbox.animator().base().state(), "idle");
    for _ in 0..10 {
        let input = MovementInput::new(Vec2::X, Vec2::X, false).unwrap();
        sandbox
            .game
            .world_mut()
            .fixed_update_character(sandbox.player, input, Duration::from_secs_f32(1.0 / 60.0))
            .unwrap();
    }
    sandbox
        .update_player_animation(Duration::from_millis(100), false)
        .unwrap();
    assert_eq!(sandbox.animator().base().state(), "walk");
    assert_eq!(sandbox.animator().base().direction(), Direction::Right);

    sandbox
        .update_player_animation(Duration::from_millis(10), true)
        .unwrap();
    assert_eq!(sandbox.animator().base().state(), "wave");
    sandbox
        .update_player_animation(Duration::from_millis(10), false)
        .unwrap();
    assert_eq!(sandbox.animator().base().state(), "wave");
    // The finished wave hands over to idle, and the next update resumes walking.
    sandbox
        .update_player_animation(Duration::from_secs(1), false)
        .unwrap();
    sandbox
        .update_player_animation(Duration::from_millis(10), false)
        .unwrap();
    assert_eq!(sandbox.animator().base().state(), "walk");

    let hat = sandbox
        .player_world()
        .get::<rust_game_engine::AnimationLayers>(sandbox.player)
        .unwrap()
        .entities()[0];
    assert!(sandbox.player_world().world_visible(hat).unwrap());
    sandbox
        .animator_mut()
        .set_layer_enabled("hat", false)
        .unwrap();
    sandbox
        .update_player_animation(Duration::from_millis(10), false)
        .unwrap();
    assert!(!sandbox.player_world().world_visible(hat).unwrap());
}

#[test]
fn collision_demo_stops_the_player_at_the_wall_and_reports_the_trigger() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets");
    let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
    let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
    sandbox.collision_mode = true;
    sandbox.set_player_enabled(true).unwrap();
    let step = Duration::from_secs_f32(1.0 / 60.0);
    let drive = |sandbox: &mut Sandbox, direction: Vec2, stop_on_contact: bool| {
        let input = MovementInput::new(direction, direction, true).unwrap();
        for _ in 0..240 {
            sandbox
                .game
                .world_mut()
                .fixed_update_character_with_tiles(sandbox.player, input, step, &sandbox.tilemap)
                .unwrap();
            sandbox.refresh_collisions().unwrap();
            if stop_on_contact && sandbox.player_touching() {
                return;
            }
        }
    };
    // The wall's left face is at x = 32 and the collider is 10 wide.
    drive(&mut sandbox, Vec2::X, false);
    assert!((sandbox.character().position().x - 27.0).abs() < 0.01);
    assert!(!sandbox.player_touching());
    drive(&mut sandbox, -Vec2::X, true);
    assert!(
        sandbox.player_touching(),
        "walking left should enter the trigger zone"
    );
}

#[test]
fn scenes_swap_their_entities_while_the_player_persists() {
    let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets");
    let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
    let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
    let before = sandbox.player_world().entity_count();
    let current = |sandbox: &Sandbox| {
        sandbox
            .player_world()
            .resource::<SceneManager>()
            .unwrap()
            .current()
            .map(|id| id.as_str().to_owned())
    };
    assert_eq!(current(&sandbox).as_deref(), Some(MEADOW));

    sandbox
        .game
        .world_mut()
        .resource_scope::<SceneManager, _>(|world, scenes| scenes.switch_now(world, CAVE))
        .unwrap()
        .unwrap();
    assert_eq!(current(&sandbox).as_deref(), Some(CAVE));
    // The meadow has 4 entities (a cluster with 2 children, plus a flower);
    // the cave has 3 gems.
    assert_eq!(sandbox.player_world().entity_count(), before - 4 + 3);
    assert!(sandbox.player_world().is_alive(sandbox.player));
    assert!(sandbox.player_world().has::<Character>(sandbox.player));

    sandbox.switch_scene().unwrap();
    assert!(
        sandbox
            .player_world()
            .resource::<SceneManager>()
            .unwrap()
            .is_transitioning()
    );
}

#[test]
fn player_bindings_preserve_user_configuration() {
    let mut config = EngineConfig::default();
    install_player_bindings(&mut config);
    assert_eq!(
        config.input.contexts[PLAYER_CONTEXT].actions["up"],
        vec![KeyCode::KeyW]
    );
    config
        .input
        .contexts
        .get_mut(PLAYER_CONTEXT)
        .unwrap()
        .actions
        .insert("up".into(), vec![KeyCode::ArrowUp]);
    install_player_bindings(&mut config);
    assert_eq!(
        config.input.contexts[PLAYER_CONTEXT].actions["up"],
        vec![KeyCode::ArrowUp]
    );
    assert_eq!(
        config
            .input
            .active_contexts
            .iter()
            .filter(|name| *name == PLAYER_CONTEXT)
            .count(),
        1
    );
}
