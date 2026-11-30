//! The standard game screens and the system that drives them.

use std::collections::HashMap;

use crate::{
    Anchor, AssetManager, EventCursor, Input, KeyCode, Placement, SystemResult, Time, Ui, UiError,
    UiInputMode, UiLayout, UiScaling, WidgetEvent, WidgetEventKind, World,
};
use crate::{UiId, UiNode};

use super::MenuError;
use super::binding::{BindTarget, UiAction, UiValue};
use super::screen::{ScreenContext, ScreenOptions, Screens};
use super::template::TemplateArgs;

/// Screen id of the main menu.
pub const MAIN_MENU_SCREEN: &str = "main_menu";
/// Screen id of the pause menu.
pub const PAUSE_MENU_SCREEN: &str = "pause_menu";
/// Screen id of the settings menu.
pub const SETTINGS_SCREEN: &str = "settings";
/// Screen id of the controls configuration menu.
pub const CONTROLS_SCREEN: &str = "controls";
/// Screen id of the loading screen.
pub const LOADING_SCREEN: &str = "loading";
/// Screen id of the in-game HUD.
pub const HUD_SCREEN: &str = "hud";

/// The UI scale choices offered by the settings menu.
const UI_SCALES: [f32; 3] = [1.0, 1.5, 2.0];

/// Player-adjustable options edited by the settings menu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Settings {
    /// Master volume, 0 to 1.
    pub master_volume: f32,
    /// Music volume, 0 to 1.
    pub music_volume: f32,
    /// Whether the HUD shows frames per second.
    pub show_fps: bool,
    /// Index into the offered UI scales (100%, 150%, 200%).
    pub ui_scale: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            master_volume: 0.8,
            music_volume: 0.6,
            show_fps: false,
            ui_scale: 0,
        }
    }
}

impl Settings {
    /// The UI scale multiplier the current choice stands for.
    pub fn ui_scale_factor(&self) -> f32 {
        UI_SCALES[self.ui_scale.min(UI_SCALES.len() - 1)]
    }
}

/// Sent when the settings menu changes a [`Settings`] field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsChanged {
    /// The field name, such as `"master_volume"`.
    pub setting: String,
}

/// The numbers the standard HUD displays. The game updates these.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudState {
    /// Health from 0 to 1.
    pub health: f32,
    /// Energy from 0 to 1.
    pub energy: f32,
    /// Gold carried.
    pub gold: u32,
}

impl Default for HudState {
    fn default() -> Self {
        Self {
            health: 1.0,
            energy: 1.0,
            gold: 0,
        }
    }
}

/// Configures the standard screens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuConfig {
    /// The game's title, shown on the main menu.
    pub title: String,
    /// The input contexts listed on the controls screen. Empty means every
    /// active context.
    pub controls_contexts: Vec<String>,
}

impl Default for MenuConfig {
    fn default() -> Self {
        Self {
            title: "Main Menu".to_owned(),
            controls_contexts: Vec::new(),
        }
    }
}

struct Rebind {
    context: String,
    action: String,
    // The key press that started rebinding is still in this frame's input.
    fresh: bool,
}

/// Internal state of the menu system.
#[derive(Default)]
pub(super) struct MenuState {
    actions: EventCursor<UiAction>,
    widgets: EventCursor<WidgetEvent>,
    // Dialog root -> the action to send if the player confirms.
    confirms: HashMap<UiId, String>,
    rebind: Option<Rebind>,
    loading_active: bool,
    loading_total: usize,
    loading_pending: usize,
    loading_reported: bool,
}

// ----- Screen builders ---------------------------------------------------

fn panel(ctx: &mut ScreenContext<'_>, title: &str) -> Result<UiId, MenuError> {
    let args = TemplateArgs::new().with("title", title);
    ctx.templates
        .instantiate("menu_panel", ctx.ui, Some(ctx.root), &args)
}

fn row(ctx: &mut ScreenContext<'_>, panel: UiId, label: &str) -> Result<UiId, MenuError> {
    let args = TemplateArgs::new().with("label", label);
    ctx.templates
        .instantiate("labeled_row", ctx.ui, Some(panel), &args)
}

fn action_button(
    ctx: &mut ScreenContext<'_>,
    parent: UiId,
    label: &str,
    action: &str,
) -> Result<UiId, UiError> {
    let button = ctx.ui.add_button(Some(parent), label)?;
    ctx.bindings.on_action(button, action);
    Ok(button)
}

fn build_main_menu(ctx: &mut ScreenContext<'_>) -> Result<(), MenuError> {
    let title = ctx.world.resource::<MenuConfig>()?.title.clone();
    let panel = panel(ctx, &title)?;
    action_button(ctx, panel, "New Game", "game.new")?;
    action_button(ctx, panel, "Settings", "menu.settings")?;
    action_button(ctx, panel, "Controls", "menu.controls")?;
    action_button(ctx, panel, "Quit", "menu.ask_quit")?;
    Ok(())
}

fn build_pause_menu(ctx: &mut ScreenContext<'_>) -> Result<(), MenuError> {
    let panel = panel(ctx, "Paused")?;
    action_button(ctx, panel, "Resume", "game.resume")?;
    action_button(ctx, panel, "Settings", "menu.settings")?;
    action_button(ctx, panel, "Controls", "menu.controls")?;
    action_button(ctx, panel, "Main Menu", "menu.ask_main_menu")?;
    action_button(ctx, panel, "Quit", "menu.ask_quit")?;
    Ok(())
}

/// Reads a field of [`Settings`] for a binding.
fn setting(world: &World, read: impl Fn(&Settings) -> UiValue) -> Option<UiValue> {
    world.resource::<Settings>().ok().map(|s| read(&s))
}

fn build_settings(ctx: &mut ScreenContext<'_>) -> Result<(), MenuError> {
    // Widgets start with the real values so nothing flashes a wrong value.
    let current = *ctx.world.resource::<Settings>()?;
    let panel = panel(ctx, "Settings")?;

    let master_row = row(ctx, panel, "Master")?;
    let master = ctx.ui.add_slider(
        Some(master_row),
        [0.0, 1.0],
        0.05,
        current.master_volume,
        100.0,
    )?;
    ctx.bindings.on_action(master, "settings.master_volume");
    ctx.bindings.bind(master, BindTarget::Slider, |w| {
        setting(w, |s| UiValue::Number(s.master_volume))
    });

    let music_row = row(ctx, panel, "Music")?;
    let music = ctx.ui.add_slider(
        Some(music_row),
        [0.0, 1.0],
        0.05,
        current.music_volume,
        100.0,
    )?;
    ctx.bindings.on_action(music, "settings.music_volume");
    ctx.bindings.bind(music, BindTarget::Slider, |w| {
        setting(w, |s| UiValue::Number(s.music_volume))
    });

    let fps = ctx
        .ui
        .add_checkbox(Some(panel), "Show FPS", current.show_fps)?;
    ctx.bindings.on_action(fps, "settings.show_fps");
    ctx.bindings.bind(fps, BindTarget::Checked, |w| {
        setting(w, |s| UiValue::Bool(s.show_fps))
    });

    let scale_row = row(ctx, panel, "UI scale")?;
    let scale = ctx.ui.add_dropdown(
        Some(scale_row),
        &["100%", "150%", "200%"],
        current.ui_scale,
        80.0,
    )?;
    ctx.bindings.on_action(scale, "settings.ui_scale");
    ctx.bindings.bind(scale, BindTarget::Selected, |w| {
        setting(w, |s| UiValue::Index(s.ui_scale))
    });

    action_button(ctx, panel, "Back", "menu.back")?;
    Ok(())
}

/// "KeyW" -> "W", "Digit1" -> "1"; several keys are joined with " / ".
fn key_label(keys: &[KeyCode]) -> String {
    if keys.is_empty() {
        return "Unbound".to_owned();
    }
    keys.iter()
        .map(|key| {
            let name = format!("{key:?}");
            name.trim_start_matches("Key")
                .trim_start_matches("Digit")
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

fn build_controls(ctx: &mut ScreenContext<'_>) -> Result<(), MenuError> {
    let input = ctx.world.resource::<Input>()?;
    let mut contexts = ctx
        .world
        .resource::<MenuConfig>()?
        .controls_contexts
        .clone();
    if contexts.is_empty() {
        contexts = input.active_contexts().to_vec();
    }
    let panel = panel(ctx, "Controls")?;
    for context in contexts {
        let Some(definition) = input.context_bindings(&context) else {
            continue;
        };
        for (action, keys) in &definition.actions {
            let row = row(ctx, panel, action)?;
            let button = ctx.ui.add_button(Some(row), &key_label(keys))?;
            ctx.bindings
                .on_action(button, &format!("menu.rebind:{context}:{action}"));
            // The button always shows the live binding, or a prompt while
            // this action is being rebound.
            let (context, action) = (context.clone(), action.clone());
            ctx.bindings.bind(button, BindTarget::Text, move |w| {
                let waiting = w.resource::<MenuState>().ok().is_some_and(|state| {
                    state
                        .rebind
                        .as_ref()
                        .is_some_and(|r| r.context == context && r.action == action)
                });
                if waiting {
                    return Some(UiValue::Text("Press a key...".to_owned()));
                }
                let input = w.resource::<Input>().ok()?;
                let keys = input.context_bindings(&context)?.actions.get(&action)?;
                Some(UiValue::Text(key_label(keys)))
            });
        }
    }
    action_button(ctx, panel, "Back", "menu.back")?;
    Ok(())
}

fn build_loading(ctx: &mut ScreenContext<'_>) -> Result<(), MenuError> {
    let panel = panel(ctx, "Loading")?;
    let status = ctx.ui.add_label(Some(panel), "Loading...")?;
    ctx.bindings.bind(status, BindTarget::Text, |w| {
        let state = w.resource::<MenuState>().ok()?;
        let done = state.loading_total - state.loading_pending.min(state.loading_total);
        Some(UiValue::Text(format!(
            "{done} / {} assets",
            state.loading_total
        )))
    });
    let bar = ctx.ui.add_progress_bar(Some(panel), 0.0, 200.0)?;
    ctx.bindings.bind(bar, BindTarget::Progress, |w| {
        let state = w.resource::<MenuState>().ok()?;
        let fraction = if state.loading_total == 0 {
            1.0
        } else {
            1.0 - state.loading_pending as f32 / state.loading_total as f32
        };
        Some(UiValue::Number(fraction))
    });
    Ok(())
}

fn hud_value(world: &World, read: impl Fn(&HudState) -> UiValue) -> Option<UiValue> {
    world.resource::<HudState>().ok().map(|s| read(&s))
}

fn build_hud(ctx: &mut ScreenContext<'_>) -> Result<(), MenuError> {
    // The HUD lets the pointer through to the game world.
    let stats = ctx.ui.add_panel(Some(ctx.root), UiLayout::vertical(4.0))?;
    if let Some(node) = ctx.ui.node_mut(stats) {
        node.placement = Placement::anchored(Anchor::TOP_LEFT, Anchor::TOP_LEFT, [8.0, 8.0]);
        node.input = UiInputMode::Ignore;
    }
    let args = TemplateArgs::new().with("label_width", "40");

    let health_row = ctx.templates.instantiate(
        "labeled_row",
        ctx.ui,
        Some(stats),
        &args.clone().with("label", "HP"),
    )?;
    let health = ctx.ui.add_progress_bar(Some(health_row), 1.0, 90.0)?;
    ctx.bindings.bind(health, BindTarget::Progress, |w| {
        hud_value(w, |s| UiValue::Number(s.health))
    });

    let energy_row = ctx.templates.instantiate(
        "labeled_row",
        ctx.ui,
        Some(stats),
        &args.with("label", "EN"),
    )?;
    let energy = ctx.ui.add_progress_bar(Some(energy_row), 1.0, 90.0)?;
    ctx.bindings.bind(energy, BindTarget::Progress, |w| {
        hud_value(w, |s| UiValue::Number(s.energy))
    });

    let gold = ctx.ui.add_label(Some(stats), "Gold: 0")?;
    ctx.bindings.bind(gold, BindTarget::Text, |w| {
        hud_value(w, |s| UiValue::Text(format!("Gold: {}", s.gold)))
    });

    let fps = ctx.ui.add(
        Some(ctx.root),
        UiNode::new().with_input(UiInputMode::Ignore),
    )?;
    let fps_label = ctx.ui.add_label(Some(fps), "0 FPS")?;
    if let Some(node) = ctx.ui.node_mut(fps) {
        node.placement = Placement::anchored(Anchor::TOP_RIGHT, Anchor::TOP_RIGHT, [-8.0, 8.0]);
    }
    ctx.bindings.bind(fps_label, BindTarget::Text, |w| {
        let time = w.resource::<Time>().ok()?;
        Some(UiValue::Text(format!(
            "{:.0} FPS",
            time.frames_per_second()
        )))
    });
    ctx.bindings.bind(fps, BindTarget::Visible, |w| {
        setting(w, |s| UiValue::Bool(s.show_fps))
    });
    Ok(())
}

/// Registers the six standard screens.
pub(super) fn register_standard_screens(screens: &mut Screens) -> Result<(), MenuError> {
    // The main menu is the root of the game: Escape must not close it.
    screens.register(
        MAIN_MENU_SCREEN,
        ScreenOptions {
            closable: false,
            ..ScreenOptions::pausing()
        },
        build_main_menu,
    )?;
    screens.register(
        PAUSE_MENU_SCREEN,
        ScreenOptions::pausing(),
        build_pause_menu,
    )?;
    screens.register(SETTINGS_SCREEN, ScreenOptions::pausing(), build_settings)?;
    screens.register(CONTROLS_SCREEN, ScreenOptions::pausing(), build_controls)?;
    screens.register(
        LOADING_SCREEN,
        ScreenOptions {
            closable: false,
            ..ScreenOptions::pausing()
        },
        build_loading,
    )?;
    screens.register(HUD_SCREEN, ScreenOptions::overlay(), build_hud)?;
    Ok(())
}

// ----- The menu system ---------------------------------------------------

fn changed(world: &World, setting: &str) -> SystemResult {
    world.send_event(SettingsChanged {
        setting: setting.to_owned(),
    })?;
    Ok(())
}

fn ask_confirm(
    ui: &mut Ui,
    state: &mut MenuState,
    title: &str,
    message: &str,
    action: &str,
) -> Result<(), UiError> {
    let dialog = ui.add_dialog(title, message, &["Yes", "No"])?;
    ui.open_dialog(dialog.root);
    state.confirms.insert(dialog.root, action.to_owned());
    Ok(())
}

/// Replaces `action`'s keys with `key` and takes `key` away from the other
/// actions of the same context, so one key never triggers two actions.
fn rebind_key(input: &mut Input, context: &str, action: &str, key: KeyCode) {
    let Some(mut bindings) = input.context_bindings(context).cloned() else {
        return;
    };
    for (name, keys) in &mut bindings.actions {
        if name != action {
            keys.retain(|existing| *existing != key);
        }
    }
    bindings.actions.insert(action.to_owned(), vec![key]);
    input.set_context(context.to_owned(), bindings);
}

/// Carries out the menu's own actions, confirmation dialogs, key rebinding,
/// and loading progress. Game-facing actions are left for the game to read.
pub fn menu_system(world: &mut World) -> SystemResult {
    if !world.has_resource::<MenuState>()
        || !world.has_resource::<Screens>()
        || !world.has_resource::<Ui>()
        || !world.has_resource::<Settings>()
    {
        return Ok(());
    }
    let mut state = world.resource_mut::<MenuState>()?;
    let mut screens = world.resource_mut::<Screens>()?;
    let mut ui = world.resource_mut::<Ui>()?;
    let mut settings = world.resource_mut::<Settings>()?;

    let actions: Vec<UiAction> = {
        let events = world.events::<UiAction>()?;
        events.read(&mut state.actions).cloned().collect()
    };
    let widget_events: Vec<WidgetEvent> = {
        let events = world.events::<WidgetEvent>()?;
        events.read(&mut state.widgets).cloned().collect()
    };

    // A closed confirmation dialog is discarded; "Yes" (button 0) forwards
    // the stored action to the game.
    for event in widget_events {
        if let WidgetEventKind::DialogClosed(choice) = event.kind
            && let Some(action) = state.confirms.remove(&event.widget)
        {
            ui.remove(event.widget);
            if choice == Some(0) {
                world.send_event(UiAction {
                    source: event.widget,
                    action,
                    value: UiValue::None,
                })?;
            }
        }
    }

    for UiAction { action, value, .. } in &actions {
        match (action.as_str(), value) {
            ("menu.settings", _) => screens.push(SETTINGS_SCREEN)?,
            ("menu.controls", _) => screens.push(CONTROLS_SCREEN)?,
            ("menu.back", _) => screens.pop(),
            ("game.resume", _) => screens.close(PAUSE_MENU_SCREEN),
            ("menu.ask_quit", _) => {
                ask_confirm(&mut ui, &mut state, "Quit", "Quit the game?", "game.quit")?;
            }
            ("menu.ask_main_menu", _) => ask_confirm(
                &mut ui,
                &mut state,
                "Main Menu",
                "Return to the main menu? Unsaved progress is lost.",
                "game.main_menu",
            )?,
            ("settings.master_volume", UiValue::Number(v)) => {
                settings.master_volume = *v;
                changed(world, "master_volume")?;
            }
            ("settings.music_volume", UiValue::Number(v)) => {
                settings.music_volume = *v;
                changed(world, "music_volume")?;
            }
            ("settings.show_fps", UiValue::Bool(flag)) => {
                settings.show_fps = *flag;
                changed(world, "show_fps")?;
            }
            ("settings.ui_scale", UiValue::Index(index)) => {
                settings.ui_scale = (*index).min(UI_SCALES.len() - 1);
                ui.set_scaling(UiScaling::Fixed(settings.ui_scale_factor()));
                changed(world, "ui_scale")?;
            }
            (name, _) => {
                if let Some(target) = name.strip_prefix("menu.rebind:")
                    && let Some((context, action)) = target.split_once(':')
                {
                    state.rebind = Some(Rebind {
                        context: context.to_owned(),
                        action: action.to_owned(),
                        fresh: true,
                    });
                    // Stops the UI treating the next key as navigation.
                    ui.set_keyboard_capture(true);
                }
            }
        }
    }

    // While rebinding, the next newly pressed key becomes the binding.
    let mut finished = false;
    if let Some(rebind) = &mut state.rebind {
        if rebind.fresh {
            rebind.fresh = false;
        } else if let Ok(mut input) = world.resource_mut::<Input>() {
            // Copy the key out so the iterator's borrow of `input` ends
            // before `input` is modified.
            let pressed = input.pressed_keys().next();
            if let Some(key) = pressed {
                if key != KeyCode::Escape {
                    rebind_key(&mut input, &rebind.context, &rebind.action, key);
                }
                finished = true;
            }
        }
    }
    if finished {
        state.rebind = None;
        ui.set_keyboard_capture(false);
    }

    // Loading progress comes from the asset manager's in-flight count.
    let loading = screens.is_open(LOADING_SCREEN);
    if loading && !state.loading_active {
        state.loading_total = 0;
        state.loading_reported = false;
    }
    state.loading_active = loading;
    if loading {
        let pending = world
            .resource::<AssetManager>()
            .map(|assets| assets.pending())
            .unwrap_or(0);
        state.loading_pending = pending;
        state.loading_total = state.loading_total.max(pending);
        if pending == 0
            && !state.loading_reported
            && let Some(source) = screens.root_of(LOADING_SCREEN)
        {
            state.loading_reported = true;
            world.send_event(UiAction {
                source,
                action: "game.loaded".to_owned(),
                value: UiValue::None,
            })?;
        }
    }
    Ok(())
}
