//! The public engine API: plugins, the engine builder, and the built game.
//!
//! A game is assembled from [`Plugin`]s. Each plugin adds systems, resources,
//! events, and asset loaders to an [`EngineBuilder`], which then produces a
//! [`Game`] that can be run (or stepped by hand, as the tests do).

use std::collections::HashSet;

use crate::scene::{
    Prefab, PrefabRegistry, SceneChanged, SceneDef, SceneError, SceneManager, scene_system,
};
use crate::{
    Application, ApplicationResult, AssetEvent, AssetLoader, AssetManager, CollisionError,
    CollisionEvent, CollisionWorld, Engine, EngineConfig, EngineResult, EntityAnimationEvent,
    Fonts, Input, RenderScene, ResourceError, Schedule, ScheduleError, SystemConfig, Time, Ui,
    UiEvent, WidgetEvent, World, animation_system, asset_system, collision_system, font_system,
    movement_animation_system, ui_system,
};
use crate::{DataLoader, Stage};

/// Errors raised while assembling a game.
#[derive(Debug, thiserror::Error)]
pub enum BuildError {
    /// A plugin with this name was already added.
    #[error("plugin {0:?} was added twice")]
    DuplicatePlugin(String),
    /// A system could not be registered.
    #[error(transparent)]
    Schedule(#[from] ScheduleError),
    /// A resource a plugin depends on is missing (is an earlier plugin absent?).
    #[error("a required resource is missing: {0}")]
    Resource(#[from] ResourceError),
    /// A collision setting was invalid.
    #[error(transparent)]
    Collision(#[from] CollisionError),
    /// A scene or prefab setup step failed.
    #[error(transparent)]
    Scene(#[from] SceneError),
    /// A menu or screen setup step failed.
    #[error(transparent)]
    Menu(#[from] crate::MenuError),
    /// Audio output initialization failed.
    #[error(transparent)]
    Audio(#[from] crate::AudioError),
}

/// A reusable bundle of engine setup.
pub trait Plugin {
    /// A unique name; adding two plugins with the same name is an error.
    fn name(&self) -> &str;

    /// Registers this plugin's systems, resources, events, and loaders.
    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError>;
}

/// When a system runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Once, before the first frame.
    Startup,
    /// At the fixed simulation rate.
    Fixed,
    /// Once per rendered frame.
    Frame,
}

type RenderHook = Box<dyn FnMut(&World, &mut RenderScene) -> ApplicationResult>;
type DebugHook = Box<dyn FnMut(&mut World, &mut Time, &mut Input) -> ApplicationResult>;

/// Collects configuration, resources, and systems, then builds a [`Game`].
pub struct EngineBuilder {
    config: EngineConfig,
    world: World,
    startup: Schedule,
    fixed: Schedule,
    frame: Schedule,
    plugins: HashSet<String>,
    render: Vec<RenderHook>,
    debug: Vec<DebugHook>,
}

impl EngineBuilder {
    /// Starts a builder with no plugins at all.
    pub fn new(config: EngineConfig) -> Self {
        Self {
            config,
            world: World::new(),
            startup: Schedule::new(),
            fixed: Schedule::new(),
            // Events advance once per frame, so only this schedule does it.
            frame: Schedule::new().updates_events(true),
            plugins: HashSet::new(),
            render: Vec::new(),
            debug: Vec::new(),
        }
    }

    /// The configuration the game will start with.
    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Edits the configuration, for example to add input bindings.
    pub fn config_mut(&mut self) -> &mut EngineConfig {
        &mut self.config
    }

    /// The world being set up.
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// Runs a plugin's setup. Each plugin name may be added once.
    pub fn add_plugin(&mut self, plugin: impl Plugin) -> Result<&mut Self, BuildError> {
        if !self.plugins.insert(plugin.name().to_owned()) {
            return Err(BuildError::DuplicatePlugin(plugin.name().to_owned()));
        }
        plugin.build(self)?;
        Ok(self)
    }

    /// Whether a plugin of that name was added.
    pub fn has_plugin(&self, name: &str) -> bool {
        self.plugins.contains(name)
    }

    /// Registers a system in one of the schedules.
    pub fn add_system(
        &mut self,
        phase: Phase,
        config: SystemConfig,
    ) -> Result<&mut Self, BuildError> {
        let schedule = match phase {
            Phase::Startup => &mut self.startup,
            Phase::Fixed => &mut self.fixed,
            Phase::Frame => &mut self.frame,
        };
        schedule.add_system(config)?;
        Ok(self)
    }

    /// Adds a global resource.
    pub fn insert_resource<T: 'static>(&mut self, value: T) -> &mut Self {
        self.world.insert_resource(value);
        self
    }

    /// Creates the queue for events of type `E`.
    pub fn register_event<E: 'static>(&mut self) -> &mut Self {
        self.world.register_event::<E>();
        self
    }

    /// Registers an asset loader. Needs [`AssetPlugin`] to have been added first.
    pub fn register_loader<L: AssetLoader>(&mut self, loader: L) -> Result<&mut Self, BuildError> {
        self.world
            .resource_mut::<AssetManager>()?
            .register_loader(loader);
        Ok(self)
    }

    /// Adds a callback that draws extra things each frame, after the objects.
    pub fn add_render_hook(
        &mut self,
        hook: impl FnMut(&World, &mut RenderScene) -> ApplicationResult + 'static,
    ) -> &mut Self {
        self.render.push(Box::new(hook));
        self
    }

    /// Adds an opt-in developer callback that runs before rendering, even while
    /// simulation is paused. It can process debugger input and request a step.
    pub fn add_debug_hook(
        &mut self,
        hook: impl FnMut(&mut World, &mut Time, &mut Input) -> ApplicationResult + 'static,
    ) -> &mut Self {
        self.debug.push(Box::new(hook));
        self
    }

    /// Finishes setup.
    pub fn build(self) -> Game {
        Game {
            config: self.config,
            world: self.world,
            startup: self.startup,
            fixed: self.fixed,
            frame: self.frame,
            render: self.render,
            debug: self.debug,
            started: false,
        }
    }
}

/// A fully assembled game: a world plus the schedules that drive it.
pub struct Game {
    config: EngineConfig,
    world: World,
    startup: Schedule,
    fixed: Schedule,
    frame: Schedule,
    render: Vec<RenderHook>,
    debug: Vec<DebugHook>,
    started: bool,
}

impl Game {
    /// Enables CPU profiling for startup, fixed, and frame schedules.
    pub fn set_system_profiling(&mut self, enabled: bool) {
        self.startup.set_profiling(enabled);
        self.fixed.set_profiling(enabled);
        self.frame.set_profiling(enabled);
    }

    /// Most recent system timings for a selected schedule.
    pub fn system_timings(&self, phase: Phase) -> &[crate::SystemTiming] {
        match phase {
            Phase::Startup => self.startup.timings(),
            Phase::Fixed => self.fixed.timings(),
            Phase::Frame => self.frame.timings(),
        }
    }

    /// The configuration the game was built with.
    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// The game world.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The game world, mutably.
    pub fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    /// Runs the startup systems once. Later calls do nothing.
    pub fn start(&mut self) -> Result<(), ScheduleError> {
        if self.started {
            return Ok(());
        }
        self.started = true;
        self.startup.run(&mut self.world)
    }

    /// Runs the per-frame systems with `time` and `input` available as resources.
    pub fn run_frame(&mut self, time: &mut Time, input: &mut Input) -> Result<(), ScheduleError> {
        self.start()?;
        let frame = &mut self.frame;
        self.world.lend_resource(time, |world| {
            world.lend_resource(input, |world| frame.run(world))
        })
    }

    /// Runs the per-frame systems with only `time` lent as a resource.
    pub fn run_frame_with_time(&mut self, time: &mut Time) -> Result<(), ScheduleError> {
        self.start()?;
        let frame = &mut self.frame;
        self.world.lend_resource(time, |world| frame.run(world))
    }

    /// Runs the fixed-rate systems without lending `Time` or `Input`.
    pub fn run_fixed_bare(&mut self) -> Result<(), ScheduleError> {
        self.start()?;
        self.fixed.run(&mut self.world)
    }

    /// Runs the fixed-rate systems.
    pub fn run_fixed(&mut self, time: &Time, input: &mut Input) -> Result<(), ScheduleError> {
        self.start()?;
        // `lend_resource` needs a mutable value, so lend a copy of the time.
        let mut time = time.clone();
        let fixed = &mut self.fixed;
        self.world.lend_resource(&mut time, |world| {
            world.lend_resource(input, |world| fixed.run(world))
        })
    }

    /// Opens a window and runs the game until it closes.
    pub fn run(self) -> EngineResult<()> {
        Engine::new(self.config.clone())?.run_application(self)
    }
}

impl Application for Game {
    fn initialize(&mut self) -> ApplicationResult {
        Ok(self.start()?)
    }

    fn update_with_input(&mut self, time: &mut Time, input: &mut Input) -> ApplicationResult {
        Ok(self.run_frame(time, input)?)
    }

    fn fixed_update_with_input(&mut self, time: &Time, input: &mut Input) -> ApplicationResult {
        Ok(self.run_fixed(time, input)?)
    }

    fn render_scene(
        &mut self,
        time: &mut Time,
        input: &mut Input,
        _alpha: f64,
        scene: &mut RenderScene,
    ) -> ApplicationResult {
        for hook in &mut self.debug {
            hook(&mut self.world, time, input)?;
        }
        self.world.draw_sprites(scene)?;
        self.world.draw_text(scene)?;
        self.world.draw_ui(scene)?;
        for hook in &mut self.render {
            hook(&self.world, scene)?;
        }
        Ok(())
    }
}

/// Adds the [`AssetManager`] (rooted at the configured asset directory) and
/// runs it every frame.
pub struct AssetPlugin;

impl Plugin for AssetPlugin {
    fn name(&self) -> &str {
        "assets"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        let root = builder.config().asset_root.clone();
        builder
            .insert_resource(AssetManager::new(root))
            .register_event::<AssetEvent>()
            .add_system(
                Phase::Frame,
                SystemConfig::new("assets", asset_system).stage(Stage::First),
            )?;
        Ok(())
    }
}

/// Adds prefabs, scene files, and the [`SceneManager`]. Needs [`AssetPlugin`].
pub struct ScenePlugin;

impl Plugin for ScenePlugin {
    fn name(&self) -> &str {
        "scenes"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder
            .register_loader(DataLoader::<Prefab>::new())?
            .register_loader(DataLoader::<SceneDef>::new())?
            .insert_resource(PrefabRegistry::with_builtins())
            .insert_resource(SceneManager::new())
            .register_event::<SceneChanged>()
            .add_system(
                Phase::Frame,
                SystemConfig::new("scenes", scene_system)
                    .stage(Stage::First)
                    .after("assets"),
            )?;
        Ok(())
    }
}

/// Adds collision detection and collision events.
pub struct CollisionPlugin {
    /// Size of one spatial-hash cell, in world units.
    pub cell_size: f32,
}

impl Plugin for CollisionPlugin {
    fn name(&self) -> &str {
        "collision"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder
            .insert_resource(CollisionWorld::new(self.cell_size)?)
            .register_event::<CollisionEvent>()
            .add_system(
                Phase::Fixed,
                SystemConfig::new("collision", collision_system).stage(Stage::PostUpdate),
            )?;
        Ok(())
    }
}

/// Adds movement-driven animation and animation events.
pub struct AnimationPlugin;

impl Plugin for AnimationPlugin {
    fn name(&self) -> &str {
        "animation"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder
            .register_event::<EntityAnimationEvent>()
            .add_system(
                Phase::Frame,
                SystemConfig::new("movement_animation", movement_animation_system),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new("animate", animation_system).after("movement_animation"),
            )?;
        Ok(())
    }
}

/// Adds the [`Fonts`] resource (font collection and glyph atlas) and a system
/// that applies hot-reloaded font assets. [`Text`](crate::Text) components are drawn by
/// [`Game`] every frame.
pub struct TextPlugin;

impl Plugin for TextPlugin {
    fn name(&self) -> &str {
        "text"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder.insert_resource(Fonts::new()).add_system(
            Phase::Frame,
            SystemConfig::new("fonts", font_system).stage(Stage::First),
        )?;
        Ok(())
    }
}

/// Adds the [`Ui`] resource and a system that feeds it input every frame and
/// publishes [`UiEvent`]s. [`Game`] draws it after the world's sprites and text.
///
/// Add it after [`TextPlugin`] so the UI can measure text.
pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn name(&self) -> &str {
        "ui"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder
            .insert_resource(Ui::new())
            .register_event::<UiEvent>()
            .register_event::<WidgetEvent>()
            .add_system(
                Phase::Frame,
                SystemConfig::new("ui", ui_system)
                    .stage(Stage::First)
                    .after("assets"),
            )?;
        Ok(())
    }
}

/// The menu system: screens, the standard game screens, and UI data bindings.
///
/// Requires [`UiPlugin`]; add it after.
pub struct MenuPlugin;

impl Plugin for MenuPlugin {
    fn name(&self) -> &str {
        "menu"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        crate::menu::install(builder)
    }
}

/// Every engine plugin: assets, scenes, collision, animation, text, UI, and menus.
pub struct DefaultPlugins {
    /// Collision cell size, in world units.
    pub collision_cell_size: f32,
}

impl Plugin for DefaultPlugins {
    fn name(&self) -> &str {
        "default"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder
            .add_plugin(AssetPlugin)?
            .add_plugin(ScenePlugin)?
            .add_plugin(CollisionPlugin {
                cell_size: self.collision_cell_size,
            })?
            .add_plugin(AnimationPlugin)?
            .add_plugin(TextPlugin)?
            .add_plugin(UiPlugin)?
            .add_plugin(MenuPlugin)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
