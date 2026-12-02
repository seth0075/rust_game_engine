use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use super::*;
use crate::{Asset, AssetError, LoadContext};

fn builder() -> EngineBuilder {
    EngineBuilder::new(EngineConfig::default())
}

struct Counter(u32);

struct CountingPlugin;

impl Plugin for CountingPlugin {
    fn name(&self) -> &str {
        "counting"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder
            .insert_resource(Counter(0))
            .add_system(
                Phase::Frame,
                SystemConfig::new("count", |world: &mut World| {
                    world.resource_mut::<Counter>()?.0 += 1;
                    Ok(())
                }),
            )?
            .add_system(
                Phase::Fixed,
                SystemConfig::new("fixed_count", |world: &mut World| {
                    world.resource_mut::<Counter>()?.0 += 100;
                    Ok(())
                }),
            )?;
        Ok(())
    }
}

#[test]
fn duplicate_plugins_are_rejected() {
    let mut builder = builder();
    builder.add_plugin(CountingPlugin).unwrap();
    assert!(matches!(
        builder.add_plugin(CountingPlugin),
        Err(BuildError::DuplicatePlugin(_))
    ));
    assert!(builder.has_plugin("counting"));
}

#[test]
fn debug_hook_can_step_a_paused_clock_during_render() {
    let mut builder = builder();
    builder.add_debug_hook(|world, time, _| {
        let mut console = crate::Console::new();
        console.register_engine_commands()?;
        world.lend_resource(time, |world| console.execute(world, "step"))?;
        Ok(())
    });
    let mut game = builder.build();
    let start = Instant::now();
    let mut time = Time::new(start);
    time.set_paused(true);
    let mut input = Input::new(EngineConfig::default().input).unwrap();
    game.render_scene(&mut time, &mut input, 0.0, &mut RenderScene::default())
        .unwrap();
    time.begin_frame(start + Duration::from_millis(16), Duration::from_millis(16))
        .unwrap();
    assert_eq!(time.delta(), crate::FIXED_DELTA);
    assert!(time.is_paused());
}

#[test]
fn plugin_systems_and_resources_run_through_the_game() {
    let mut builder = builder();
    builder.add_plugin(CountingPlugin).unwrap();
    let started = Rc::new(Cell::new(0));
    let seen = Rc::clone(&started);
    builder
        .add_system(
            Phase::Startup,
            SystemConfig::new("startup", move |_: &mut World| {
                seen.set(seen.get() + 1);
                Ok(())
            }),
        )
        .unwrap();
    let mut game = builder.build();

    let start = Instant::now();
    let mut time = Time::new(start);
    let mut input = Input::new(EngineConfig::default().input).unwrap();
    time.begin_frame(start + Duration::from_millis(16), Duration::from_millis(16))
        .unwrap();
    game.run_frame(&mut time, &mut input).unwrap();
    game.run_frame(&mut time, &mut input).unwrap();
    game.run_fixed(&time, &mut input).unwrap();
    assert_eq!(game.world().resource::<Counter>().unwrap().0, 102);
    // Startup systems run once, however many frames follow.
    assert_eq!(started.get(), 1);
    // Lent resources are removed again afterwards.
    assert!(!game.world().has_resource::<Time>());
}

struct Note(String);

impl Asset for Note {}

struct NoteLoader;

impl AssetLoader for NoteLoader {
    type Asset = Note;

    fn load(&self, ctx: &mut LoadContext) -> Result<Note, AssetError> {
        let path = ctx.path();
        Ok(Note(ctx.read_to_string(&path)?))
    }
}

#[test]
fn plugins_can_register_asset_loaders() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("hello.note"), "hi").unwrap();
    let config = EngineConfig {
        asset_root: dir.path().to_owned(),
        ..EngineConfig::default()
    };
    let mut builder = EngineBuilder::new(config);
    // Loaders need the asset manager, so this fails before AssetPlugin ...
    assert!(matches!(
        builder.register_loader(NoteLoader),
        Err(BuildError::Resource(_))
    ));
    // ... and works after it.
    builder.add_plugin(AssetPlugin).unwrap();
    builder.register_loader(NoteLoader).unwrap();
    let mut game = builder.build();
    let mut assets = game.world_mut().resource_mut::<AssetManager>().unwrap();
    let handle = assets.load::<Note>("hello.note").unwrap();
    assert_eq!(assets.shared(&handle).unwrap().0, "hi");
}

#[test]
fn default_plugins_assemble_every_subsystem() {
    let config = EngineConfig {
        asset_root: tempfile::tempdir().unwrap().keep(),
        ..EngineConfig::default()
    };
    let mut builder = EngineBuilder::new(config);
    builder
        .add_plugin(DefaultPlugins {
            collision_cell_size: 16.0,
        })
        .unwrap();
    let mut game = builder.build();
    let world = game.world();
    assert!(world.has_resource::<AssetManager>());
    assert!(world.has_resource::<SceneManager>());
    assert!(world.has_resource::<crate::CollisionWorld>());

    let start = Instant::now();
    let mut time = Time::new(start);
    let mut input = Input::new(EngineConfig::default().input).unwrap();
    time.begin_frame(start + Duration::from_millis(16), Duration::from_millis(16))
        .unwrap();
    game.run_frame(&mut time, &mut input).unwrap();
    game.run_fixed(&time, &mut input).unwrap();
}
