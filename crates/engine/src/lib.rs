//! A starting point for the game engine.
//!
//! # Public and internal modules
//!
//! Every module is private. Only the items re-exported from this file with
//! `pub use`, plus the [`prelude`], are public API; everything else is an
//! implementation detail that may change. The `unreachable_pub` lint below
//! enforces this: a `pub` item that cannot be reached from outside is an error.
#![deny(unreachable_pub)]

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

mod animation;
mod app;
mod application;
mod assets;
mod audio;
mod camera;
mod collision;
mod debug;
mod ecs;
mod effects;
mod graphics;
mod grid;
mod input;
mod lighting;
mod map;
mod menu;
mod movement;
mod object;
mod scene;
mod sprite;
mod system;
mod text;
mod tilemap;
mod time;
mod ui;
mod window;
pub use animation::{
    AnimationClip, AnimationController, AnimationError, AnimationEvent, AnimationFrame,
    AnimationLayers, AnimationSet, AnimationState, Animator, CompositeAnimator, LayerFrame,
    SpriteLayer,
};
pub use app::{
    AnimationPlugin, AssetPlugin, BuildError, CollisionPlugin, DefaultPlugins, EngineBuilder, Game,
    MenuPlugin, Phase, Plugin, ScenePlugin, TextPlugin, UiPlugin,
};
pub use application::{Application, ApplicationError, ApplicationResult};
pub use assets::{
    AnimationLoader, Asset, AssetError, AssetEvent, AssetEventKind, AssetId, AssetLoader,
    AssetManager, AssetStatus, AtlasLoader, DataFile, DataLoader, FontLoader, Handle, LoadContext,
    MapLoader, TextureLoader,
};
pub use audio::{
    Audio, AudioChannel, AudioError, AudioOptions, AudioPlugin, AudioPosition, FootstepSurface,
    PlaybackId, Sound, SoundCue, SoundCues, SoundEvent, SoundLoader, Soundtrack, SoundtrackRule,
    terrain_footstep, update_footstep_surface,
};
pub use camera::{Bounds2, Camera2d, CameraError, CameraRenderMode, Viewport};
pub use collision::{
    Aabb, Axis, AxisSweep, BodyKind, Collider, CollisionError, CollisionEvent, CollisionEventKind,
    CollisionWorld, RayCell, RayHit, SpatialHash, TileMove, TileRayHit, grid_ray_cells,
};
pub use debug::{
    Console, ConsoleError, ConsoleView, DebugDraw, DebugDrawError, DebugMetrics, Inspector,
    InspectorAction, InspectorError, InspectorView, parse_command,
};
pub use ecs::{
    Access, Binder, BoxedError, CommandBuffer, CommandError, Component, ComponentRegistry, Driver,
    EcsError, Entities, Entity, EntityCommands, ErasedStorage, EventCursor, Events, Query,
    ReadOnlyQuery, ResourceError, Resources, SparseSet, With, Without, World,
};
pub use effects::{
    CameraShake, Easing, EffectsError, EmitterDefinition, EmitterLoader, EnvironmentalMotion,
    FloatingText, Particle, ParticleEmitter, PostProcess, ScreenOverlay, SpriteFlash, Tween,
};
pub use glam::{Mat4, Vec2};
pub use graphics::{
    DrawOptions, GraphicsError, OffscreenRenderer, Rectangle, RenderScene, RenderSpace,
    RenderStats, SpriteDrawCommand,
};
pub use grid::{Grid, GridCoord, GridError};
pub use input::{
    ActionState, AxisBinding, GamepadAxis, GamepadButton, GamepadError, Input, InputButton,
    InputConfig, InputContext, InputError, KeyCode, MouseButton,
};
pub use lighting::{
    AmbientKey, DayNightLighting, LightFlicker, LightOccluder, LightSource, Lighting,
    LightingError, MAX_LIGHT_OCCLUDERS, MAX_POINT_LIGHTS, PointLight,
};
pub use map::{
    LoadedMap, MapLayer, MapLayerKind, MapLoadError, MapObject, MapObjectShape, MapProperties,
    MapProperty,
};
pub use menu::{
    BindTarget, Bindings, CONTROLS_SCREEN, HUD_SCREEN, HudState, LOADING_SCREEN, MAIN_MENU_SCREEN,
    MenuConfig, MenuError, PAUSE_MENU_SCREEN, PausePolicy, SETTINGS_SCREEN, ScreenContext,
    ScreenEvent, ScreenEventKind, ScreenId, ScreenOptions, ScreenTransition, Screens, Settings,
    SettingsChanged, TemplateArgs, Templates, UiAction, UiValue, binding_sync_system, menu_system,
    screens_system, ui_action_system,
};
pub use movement::{
    Character, Direction, MovementConfig, MovementError, MovementInput, MovementState,
};
pub use object::{Children, ObjectError, Parent, RenderLayer, Transform2d, Visibility};
pub use scene::{
    Persistent, Prefab, PrefabRegistry, Scene, SceneChanged, SceneContext, SceneDef,
    SceneDescriptor, SceneError, SceneId, SceneManager, Transition, WorldEntity, WorldId, Worlds,
    scene_system,
};
pub use sprite::{Atlas, Sprite, SpriteError, Texture, TextureFilter, TextureRegion, WaterEffect};
pub use system::{
    EntityAnimationEvent, Schedule, ScheduleError, Stage, System, SystemConfig, SystemError,
    SystemResult, SystemTiming, animation_system, asset_system, collision_system,
    movement_animation_system, resource_exists,
};
pub use text::{
    Font, FontId, Fonts, GlyphMetrics, LineMetrics, PositionedGlyph, RasterGlyph, StyledChar, Text,
    TextAlign, TextError, TextLayout, TextLayoutOptions, TextLine, TextOutline, TextShadow,
    TextStyle, font_system,
};
pub use tilemap::{
    CHUNK_SIZE, ChunkCoord, ChunkMapError, ChunkTile, ChunkedTilemap, TileCollision,
    TileDefinition, TileFrame, TileId, TileProperties, Tilemap, TilemapError, Tileset,
};
pub use time::{
    Cooldown, FIXED_DELTA, MAX_FIXED_UPDATES, MAX_FRAME_DELTA, Time, TimeError, Timer, interpolate,
};
pub use ui::{
    Anchor, CrossAlign, Length, NineSlice, Placement, StateStyle, StyleRole, Theme, Ui, UiContent,
    UiDialog, UiEdges, UiError, UiEvent, UiEventKind, UiId, UiImage, UiInput, UiInputMode,
    UiLayout, UiNav, UiNode, UiOutput, UiRect, UiScaling, UiScrollView, UiTabs, UiText,
    WidgetEvent, WidgetEventKind, WidgetState, WidgetStyle, ui_system,
};
pub use window::{Engine, WindowHandle, WindowState, run};

/// The items most games need, for a single `use rust_game_engine::prelude::*;`.
pub mod prelude {
    pub use crate::{
        Application, ApplicationResult, Character, Collider, Component, DefaultPlugins,
        EngineBuilder, EngineConfig, Entity, Game, Input, Persistent, Phase, Plugin, Prefab,
        PrefabRegistry, Query, Scene, SceneContext, SceneDescriptor, SceneManager, Schedule,
        Sprite, Stage, SystemConfig, SystemResult, Time, Transform2d, Transition, Vec2, World,
    };
}

/// Errors produced by the engine.
///
/// Each enum variant represents a different failure and retains its original
/// error as a source, so callers can inspect the cause.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// The configuration file could not be read.
    #[error("failed to read configuration file {path:?}: {source}")]
    ConfigRead {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The configuration file is not valid engine configuration.
    #[error("failed to parse configuration file {path:?}: {source}")]
    ConfigParse {
        path: PathBuf,
        #[source]
        // Box keeps this larger error on the heap, making EngineError smaller.
        source: Box<toml::de::Error>,
    },
    /// The operating system could not create or run the event loop.
    #[error("event loop failed: {0}")]
    EventLoop(#[from] winit::error::EventLoopError),
    /// The operating system could not create the window.
    #[error("failed to create window: {0}")]
    WindowCreation(#[from] winit::error::OsError),
    /// A window command was sent after the event loop had closed.
    #[error("cannot send a window command: the event loop is closed")]
    EventLoopClosed,
    /// A thread panicked while updating the shared window state.
    #[error("window state is unavailable because its lock was poisoned")]
    WindowStatePoisoned,
    /// Input configuration or context handling failed.
    #[error("input error: {0}")]
    Input(#[from] InputError),
    /// The controller subsystem could not be initialized.
    #[error("failed to initialize controller support: {0}")]
    Gamepad(#[from] GamepadError),
    /// Graphics initialization or presentation failed.
    #[error("graphics error: {0}")]
    Graphics(#[from] GraphicsError),
    /// A timing value could not be represented.
    #[error("timing error: {0}")]
    Time(#[from] TimeError),
    /// An application lifecycle callback returned an error.
    #[error("application {phase} callback failed: {source}")]
    Application {
        phase: &'static str,
        #[source]
        source: ApplicationError,
    },
    /// An additional failure occurred while cleaning up after an earlier error.
    #[error("{primary}; additionally: {secondary}")]
    Multiple {
        #[source]
        primary: Box<EngineError>,
        secondary: Box<EngineError>,
    },
}

/// Result type for fallible engine operations.
pub type EngineResult<T> = Result<T, EngineError>;

/// Settings for the engine.
///
/// Deserialize allows Serde to construct this type from the TOML file.
/// Missing fields use Default; unknown fields are rejected.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EngineConfig {
    /// Asset directory, relative to the process's working directory if not absolute.
    pub asset_root: PathBuf,
    /// Title and initial logical size of the application window.
    pub window: WindowConfig,
    /// Input contexts and physical-key bindings.
    pub input: InputConfig,
}

/// Settings used when creating the application window.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WindowConfig {
    /// Text displayed in the window's title bar.
    pub title: String,
    /// Initial width in logical pixels.
    pub width: u32,
    /// Initial height in logical pixels.
    pub height: u32,
    /// Initial presentation mode.
    pub mode: WindowMode,
}

/// How the application window is presented.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowMode {
    /// A normal window with a title bar and borders.
    #[default]
    Windowed,
    /// A monitor-sized window without changing the display's video mode.
    Fullscreen,
    /// An undecorated window which does not automatically fill the monitor.
    BorderlessWindowed,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: "Rust Game Engine".to_owned(),
            width: 1280,
            height: 720,
            mode: WindowMode::default(),
        }
    }
}

impl EngineConfig {
    /// Loads a TOML configuration file. Missing fields use their default values.
    ///
    /// `impl AsRef<Path>` accepts paths in several forms, including `&str` and
    /// `PathBuf`, without requiring the caller to convert them first.
    pub fn from_file(path: impl AsRef<Path>) -> EngineResult<Self> {
        let path = path.as_ref();
        // map_err adds the path to the original error; ? returns it to the caller.
        let contents = fs::read_to_string(path).map_err(|source| EngineError::ConfigRead {
            path: path.to_owned(),
            source,
        })?;
        let config = toml::from_str(&contents).map_err(|source| EngineError::ConfigParse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        log::info!("Loaded engine configuration from {}", path.display());
        Ok(config)
    }
}

// Implementing Default makes EngineConfig::default() and Serde's defaults agree.
impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            asset_root: PathBuf::from("assets"),
            window: WindowConfig::default(),
            input: InputConfig::default(),
        }
    }
}

// This module is compiled only when running tests.
#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;
    use std::fs;
    use std::path::Path;

    #[test]
    fn default_config_uses_workspace_assets_directory() {
        assert_eq!(EngineConfig::default().asset_root, Path::new("assets"));
    }

    #[test]
    fn loads_config_and_defaults_missing_fields() {
        // tempdir removes its files automatically when it goes out of scope.
        // unwrap is appropriate in tests: setup failures should fail the test.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("engine.toml");
        fs::write(&path, "asset_root = 'custom-assets'").unwrap();
        assert_eq!(
            EngineConfig::from_file(&path).unwrap().asset_root,
            Path::new("custom-assets")
        );

        fs::write(&path, "").unwrap();
        assert_eq!(
            EngineConfig::from_file(&path).unwrap(),
            EngineConfig::default()
        );
    }

    #[test]
    fn reports_missing_file_with_path_and_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("missing.toml");
        let error = EngineConfig::from_file(&path).unwrap_err();
        // matches! checks both the error variant and its stored path.
        assert!(
            matches!(&error, EngineError::ConfigRead { path: error_path, .. } if error_path == &path)
        );
        assert!(error.source().is_some());
    }

    #[test]
    fn rejects_invalid_and_unknown_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("engine.toml");
        for contents in ["asset_root = 42", "unknown_option = true", "asset_root = ["] {
            fs::write(&path, contents).unwrap();
            let error = EngineConfig::from_file(&path).unwrap_err();
            assert!(
                matches!(&error, EngineError::ConfigParse { path: error_path, .. } if error_path == &path)
            );
            assert!(error.source().is_some());
        }
    }

    #[test]
    fn loads_window_settings_and_defaults_missing_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("engine.toml");
        fs::write(
            &path,
            "[window]\ntitle = 'Sandbox Test'\nwidth = 800\nheight = 600",
        )
        .unwrap();
        let config = EngineConfig::from_file(&path).unwrap();
        assert_eq!(config.window.title, "Sandbox Test");
        assert_eq!((config.window.width, config.window.height), (800, 600));

        fs::write(&path, "[window]\ntitle = 'Partial'").unwrap();
        let config = EngineConfig::from_file(&path).unwrap();
        assert_eq!(config.window.title, "Partial");
        assert_eq!(config.window.width, WindowConfig::default().width);
        assert_eq!(config.window.height, WindowConfig::default().height);

        fs::write(&path, "[window]\nwidth = 'wide'").unwrap();
        assert!(matches!(
            EngineConfig::from_file(&path),
            Err(EngineError::ConfigParse { .. })
        ));
        fs::write(&path, "[window]\nwidht = 800").unwrap();
        assert!(matches!(
            EngineConfig::from_file(&path),
            Err(EngineError::ConfigParse { .. })
        ));
    }

    #[test]
    fn loads_window_modes_and_rejects_unknown_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("engine.toml");
        for (value, expected) in [
            ("windowed", WindowMode::Windowed),
            ("fullscreen", WindowMode::Fullscreen),
            ("borderless_windowed", WindowMode::BorderlessWindowed),
        ] {
            fs::write(&path, format!("[window]\nmode = '{value}'")).unwrap();
            assert_eq!(
                EngineConfig::from_file(&path).unwrap().window.mode,
                expected
            );
        }
        fs::write(&path, "[window]\nmode = 'unknown'").unwrap();
        assert!(matches!(
            EngineConfig::from_file(&path),
            Err(EngineError::ConfigParse { .. })
        ));
    }
}
