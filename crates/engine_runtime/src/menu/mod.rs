//! Game menus and UI state: a screen stack, the standard game screens, and
//! data bindings between widgets and game state.
//!
//! - [`Screens`] holds named screens and a stack of the open ones, with modal
//!   input, fade transitions and optional simulation pausing.
//! - The standard screens (main menu, pause menu, settings, controls,
//!   loading, HUD) are registered by [`MenuPlugin`](crate::MenuPlugin).
//! - [`Bindings`] keep widgets equal to game state, touching a widget only
//!   when its value changed, and turn widget input into [`UiAction`] events.
//! - [`Templates`] build reusable pieces of UI by name.

mod binding;
mod screen;
mod standard;
mod template;

#[cfg(test)]
mod tests;

pub use binding::{BindTarget, Bindings, UiAction, UiValue, binding_sync_system, ui_action_system};
pub use screen::{
    PausePolicy, ScreenContext, ScreenEvent, ScreenEventKind, ScreenId, ScreenOptions,
    ScreenTransition, Screens, screens_system,
};
pub use standard::{
    CONTROLS_SCREEN, HUD_SCREEN, HudState, LOADING_SCREEN, MAIN_MENU_SCREEN, MenuConfig,
    PAUSE_MENU_SCREEN, SETTINGS_SCREEN, Settings, SettingsChanged, menu_system,
};
pub use template::{TemplateArgs, Templates};

use crate::{BuildError, EngineBuilder, Phase, ResourceError, Stage, SystemConfig, UiError};

/// Errors from the menu system.
#[derive(Debug, thiserror::Error)]
pub enum MenuError {
    /// No screen was registered under this id.
    #[error("unknown screen {0}")]
    UnknownScreen(ScreenId),
    /// A screen with this id is already registered.
    #[error("screen {0} is already registered")]
    DuplicateScreen(ScreenId),
    /// No template has this name.
    #[error("unknown UI template {0:?}")]
    UnknownTemplate(String),
    /// A template with this name is already registered.
    #[error("UI template {0:?} is already registered")]
    DuplicateTemplate(String),
    /// Building widgets failed.
    #[error(transparent)]
    Ui(#[from] UiError),
    /// A resource a screen needs is missing or borrowed.
    #[error(transparent)]
    Resource(#[from] ResourceError),
}

/// Registers the menu resources, events, standard screens and systems.
pub(crate) fn install(builder: &mut EngineBuilder) -> Result<(), BuildError> {
    let mut screens = Screens::new();
    standard::register_standard_screens(&mut screens)?;
    builder
        .insert_resource(screens)
        .insert_resource(Bindings::new())
        .insert_resource(Templates::with_builtins())
        .insert_resource(Settings::default())
        .insert_resource(HudState::default())
        .insert_resource(MenuConfig::default())
        .insert_resource(standard::MenuState::default())
        .register_event::<UiAction>()
        .register_event::<ScreenEvent>()
        .register_event::<SettingsChanged>()
        // Order matters: widget events first, then the actions they cause,
        // then screen changes, then pushing changed values into widgets.
        .add_system(
            Phase::Frame,
            SystemConfig::new("ui_actions", ui_action_system)
                .stage(Stage::First)
                .after("ui"),
        )?
        .add_system(
            Phase::Frame,
            SystemConfig::new("menu", menu_system)
                .stage(Stage::First)
                .after("ui_actions"),
        )?
        .add_system(
            Phase::Frame,
            SystemConfig::new("screens", screens_system)
                .stage(Stage::First)
                .after("menu"),
        )?
        .add_system(
            Phase::Frame,
            SystemConfig::new("binding_sync", binding_sync_system)
                .stage(Stage::First)
                .after("screens"),
        )?;
    Ok(())
}
