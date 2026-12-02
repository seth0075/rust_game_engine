use std::time::{Duration, Instant};

use super::*;
use crate::{
    DefaultPlugins, EngineBuilder, EngineConfig, EventCursor, Fonts, Game, Input, InputContext,
    KeyCode, Theme, Time, Ui, UiContent, UiId, WidgetEvent, WidgetEventKind, World,
};

const FONT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../assets/fonts/PressStart2P-Regular.ttf"
);

// Drives a full game (all default plugins) one frame at a time.
struct Harness {
    game: Game,
    time: Time,
    input: Input,
    now: Instant,
    actions: EventCursor<UiAction>,
    screen_events: EventCursor<ScreenEvent>,
    setting_events: EventCursor<SettingsChanged>,
}

impl Harness {
    fn new() -> Self {
        let mut player = InputContext::default();
        player.actions.insert("jump".into(), vec![KeyCode::Space]);
        player.actions.insert("use".into(), vec![KeyCode::KeyE]);
        let mut config = EngineConfig::default();
        config.input.contexts.insert("player".into(), player);
        config.input.active_contexts = vec!["player".into()];

        let mut builder = EngineBuilder::new(config.clone());
        builder
            .add_plugin(DefaultPlugins {
                collision_cell_size: 16.0,
            })
            .unwrap();
        let game = builder.build();

        let mut fonts = Fonts::new();
        let font = fonts.load(FONT).unwrap();
        let mut theme = Theme::new(font);
        theme.crisp_text = true;
        {
            let mut ui = game.world().resource_mut::<Ui>().unwrap();
            ui.set_theme(theme);
            ui.set_screen([320, 240]);
        }
        let now = Instant::now();
        let mut input = Input::new(config.input).unwrap();
        input.set_focused(true);
        Self {
            game,
            time: Time::new(now),
            input,
            now,
            actions: EventCursor::default(),
            screen_events: EventCursor::default(),
            setting_events: EventCursor::default(),
        }
    }

    fn frame(&mut self) {
        self.frame_ms(16);
    }

    fn frame_ms(&mut self, ms: u64) {
        let delta = Duration::from_millis(ms);
        self.now += delta;
        self.time.begin_frame(self.now, delta).unwrap();
        self.input.begin_frame(self.time.is_paused());
        self.game
            .run_frame(&mut self.time, &mut self.input)
            .unwrap();
    }

    fn world(&self) -> &World {
        self.game.world()
    }

    fn screens<R>(&self, f: impl FnOnce(&mut Screens) -> R) -> R {
        f(&mut self.world().resource_mut::<Screens>().unwrap())
    }

    // Opens a screen and runs a frame so it exists.
    fn open(&mut self, id: &str) -> UiId {
        self.screens(|s| s.push(id)).unwrap();
        self.frame();
        self.screens(|s| s.root_of(id)).unwrap()
    }

    fn send(&self, widget: UiId, kind: WidgetEventKind) {
        self.world()
            .send_event(WidgetEvent { widget, kind })
            .unwrap();
    }

    // Finds a node under `root` that satisfies `test`, in tree order.
    fn find(&self, root: UiId, test: impl Fn(&Ui, UiId) -> bool) -> Option<UiId> {
        fn walk(ui: &Ui, id: UiId, test: &dyn Fn(&Ui, UiId) -> bool) -> Option<UiId> {
            if test(ui, id) {
                return Some(id);
            }
            ui.children(id).iter().find_map(|c| walk(ui, *c, test))
        }
        let ui = self.world().resource::<Ui>().unwrap();
        walk(&ui, root, &test)
    }

    fn with_text(&self, root: UiId, text: &str) -> UiId {
        self.find(root, |ui, id| {
            matches!(&ui.node(id).unwrap().content, UiContent::Text(t) if t.content == text)
        })
        .unwrap_or_else(|| panic!("no node with text {text:?}"))
    }

    fn text_of(&self, id: UiId) -> String {
        match &self
            .world()
            .resource::<Ui>()
            .unwrap()
            .node(id)
            .unwrap()
            .content
        {
            UiContent::Text(text) => text.content.clone(),
            _ => panic!("not a text node"),
        }
    }

    fn new_actions(&mut self) -> Vec<UiAction> {
        let events = self.game.world().events::<UiAction>().unwrap();
        events.read(&mut self.actions).cloned().collect()
    }

    fn new_screen_events(&mut self) -> Vec<ScreenEvent> {
        let events = self.game.world().events::<ScreenEvent>().unwrap();
        events.read(&mut self.screen_events).cloned().collect()
    }

    fn new_setting_events(&mut self) -> Vec<String> {
        let events = self.game.world().events::<SettingsChanged>().unwrap();
        events
            .read(&mut self.setting_events)
            .map(|e| e.setting.clone())
            .collect()
    }

    fn press_button(&mut self, root: UiId, label: &str) {
        let button = self.with_text(root, label);
        self.send(button, WidgetEventKind::Pressed);
        self.frame();
    }
}

fn ids(screens: &Screens) -> Vec<String> {
    screens.stack().map(|id| id.0.clone()).collect()
}

#[test]
fn screens_push_pop_replace_and_close() {
    let mut h = Harness::new();
    h.open(MAIN_MENU_SCREEN);
    h.open(SETTINGS_SCREEN);
    assert_eq!(h.screens(|s| ids(s)), ["main_menu", "settings"]);
    assert_eq!(h.screens(|s| s.top().cloned()), Some("settings".into()));

    // Opening an open screen again does nothing.
    h.open(SETTINGS_SCREEN);
    assert_eq!(h.screens(|s| s.len()), 2);

    h.screens(|s| s.pop());
    h.frame();
    assert_eq!(h.screens(|s| ids(s)), ["main_menu"]);

    h.screens(|s| s.replace(CONTROLS_SCREEN)).unwrap();
    h.frame();
    assert_eq!(h.screens(|s| ids(s)), ["controls"]);

    h.screens(|s| s.toggle(CONTROLS_SCREEN)).unwrap();
    h.frame();
    assert!(h.screens(|s| s.is_empty()));

    assert!(matches!(
        h.screens(|s| s.push("nope")),
        Err(MenuError::UnknownScreen(_))
    ));
    assert!(matches!(
        h.screens(|s| s.register(HUD_SCREEN, ScreenOptions::overlay(), |_| Ok(()))),
        Err(MenuError::DuplicateScreen(_))
    ));
}

#[test]
fn screen_events_report_opening_and_closing() {
    let mut h = Harness::new();
    h.open(SETTINGS_SCREEN);
    h.screens(|s| s.close(SETTINGS_SCREEN));
    h.frame();
    let kinds: Vec<_> = h
        .new_screen_events()
        .into_iter()
        .map(|e| (e.screen.0, e.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("settings".to_owned(), ScreenEventKind::Opened),
            ("settings".to_owned(), ScreenEventKind::Closed)
        ]
    );
}

#[test]
fn cancel_closes_only_closable_screens() {
    let mut h = Harness::new();
    let main = h.open(MAIN_MENU_SCREEN);
    let settings = h.open(SETTINGS_SCREEN);

    h.send(settings, WidgetEventKind::Cancelled);
    h.frame();
    assert_eq!(h.screens(|s| ids(s)), ["main_menu"]);

    // The main menu is not closable, so Escape leaves it open.
    h.send(main, WidgetEventKind::Cancelled);
    h.frame();
    assert_eq!(h.screens(|s| ids(s)), ["main_menu"]);
}

#[test]
fn modal_screens_trap_input_and_focus_their_first_widget() {
    let mut h = Harness::new();
    let hud = h.open(HUD_SCREEN);
    assert_eq!(
        h.world().resource::<Ui>().unwrap().node(hud).unwrap().input,
        crate::UiInputMode::Ignore
    );
    let menu = h.open(PAUSE_MENU_SCREEN);
    let resume = h.with_text(menu, "Resume");
    let ui = h.world().resource::<Ui>().unwrap();
    // Overlays let the pointer through; modal screens block it.
    assert_eq!(ui.node(menu).unwrap().input, crate::UiInputMode::Block);
    assert_eq!(ui.focused(), Some(resume));
}

#[test]
fn screens_fade_in_and_out_then_are_removed() {
    let mut h = Harness::new();
    h.screens(|s| s.push(SETTINGS_SCREEN)).unwrap();
    h.frame_ms(75);
    let root = h.screens(|s| s.root_of(SETTINGS_SCREEN)).unwrap();
    let opacity = |h: &Harness| {
        h.world()
            .resource::<Ui>()
            .unwrap()
            .node(root)
            .unwrap()
            .opacity
    };
    assert!((opacity(&h) - 0.5).abs() < 0.01);
    h.frame_ms(100);
    assert_eq!(opacity(&h), 1.0);

    h.screens(|s| s.close(SETTINGS_SCREEN));
    h.frame_ms(75);
    // Still fading out, no longer on the stack, and no longer catching input.
    assert!(h.screens(|s| s.is_empty()));
    {
        let ui = h.world().resource::<Ui>().unwrap();
        assert!(ui.contains(root));
        assert!(ui.node(root).unwrap().opacity < 1.0);
        assert_eq!(ui.node(root).unwrap().input, crate::UiInputMode::Ignore);
    }
    h.frame_ms(100);
    assert!(!h.world().resource::<Ui>().unwrap().contains(root));
}

#[test]
fn pausing_screens_pause_time_without_clobbering_a_game_pause() {
    let mut h = Harness::new();
    h.open(PAUSE_MENU_SCREEN);
    assert!(h.time.is_paused());
    h.screens(|s| s.clear());
    h.frame();
    assert!(!h.time.is_paused());

    // A HUD never pauses.
    h.open(HUD_SCREEN);
    assert!(!h.time.is_paused());

    // A pause the game asked for survives a screen opening and closing.
    h.time.set_paused(true);
    h.open(SETTINGS_SCREEN);
    h.screens(|s| s.close(SETTINGS_SCREEN));
    h.frame();
    assert!(h.time.is_paused());
}

#[test]
fn templates_build_ui_by_name() {
    let mut templates = Templates::with_builtins();
    let mut ui = Ui::new();
    ui.set_screen([100, 100]);
    let font = Fonts::new().load(FONT).unwrap();
    ui.set_theme(Theme::new(font));

    let args = TemplateArgs::new().with("title", "Hello");
    let panel = templates
        .instantiate("menu_panel", &mut ui, None, &args)
        .unwrap();
    // The title label is the panel's only child.
    assert_eq!(ui.children(panel).len(), 1);

    templates
        .register("spacer", |ui, parent, args| {
            let node = crate::UiNode::new().with_fixed_size(args.number("size", 4.0), 1.0);
            ui.add(parent, node)
        })
        .unwrap();
    let spacer = templates
        .instantiate(
            "spacer",
            &mut ui,
            Some(panel),
            &TemplateArgs::new().with("size", "9"),
        )
        .unwrap();
    assert_eq!(ui.node(spacer).unwrap().size[0], crate::Length::Fixed(9.0));

    assert!(matches!(
        templates.register("spacer", |ui, p, _| ui.add(p, crate::UiNode::new())),
        Err(MenuError::DuplicateTemplate(_))
    ));
    assert!(matches!(
        templates.instantiate("missing", &mut ui, None, &args),
        Err(MenuError::UnknownTemplate(_))
    ));
}

#[test]
fn bindings_touch_only_widgets_whose_value_changed() {
    let mut h = Harness::new();
    let hud = h.open(HUD_SCREEN);
    let bar = h
        .find(hud, |ui, id| ui.progress(id).is_some())
        .expect("health bar");
    h.frame();
    h.frame();
    let applied = |h: &Harness| h.world().resource::<Bindings>().unwrap().updates_applied();
    let steady = applied(&h);

    // Nothing changed, so nothing is written.
    h.frame();
    h.frame();
    assert_eq!(applied(&h), steady);

    h.world().resource_mut::<HudState>().unwrap().health = 0.25;
    h.frame();
    assert_eq!(
        h.world().resource::<Ui>().unwrap().progress(bar),
        Some(0.25)
    );
    assert_eq!(applied(&h), steady + 1);

    h.world().resource_mut::<HudState>().unwrap().gold = 12;
    h.frame();
    h.with_text(hud, "Gold: 12");
}

#[test]
fn bindings_are_dropped_when_their_widget_goes_away() {
    let mut h = Harness::new();
    h.open(HUD_SCREEN);
    assert!(!h.world().resource::<Bindings>().unwrap().is_empty());
    h.screens(|s| s.close(HUD_SCREEN));
    h.frame();
    assert!(h.world().resource::<Bindings>().unwrap().is_empty());
}

#[test]
fn the_fps_label_follows_the_show_fps_setting() {
    let mut h = Harness::new();
    let hud = h.open(HUD_SCREEN);
    let label = h
        .find(hud, |ui, id| {
            matches!(&ui.node(id).unwrap().content, UiContent::Text(t) if t.content.ends_with("FPS"))
        })
        .unwrap();
    let holder = h.world().resource::<Ui>().unwrap().parent(label).unwrap();
    let visible = |h: &Harness| {
        h.world()
            .resource::<Ui>()
            .unwrap()
            .node(holder)
            .unwrap()
            .visible
    };
    assert!(!visible(&h));
    h.world().resource_mut::<Settings>().unwrap().show_fps = true;
    h.frame();
    assert!(visible(&h));
}

#[test]
fn widget_input_becomes_ui_actions() {
    let mut h = Harness::new();
    let menu = h.open(MAIN_MENU_SCREEN);
    h.new_actions();
    h.press_button(menu, "New Game");
    let actions = h.new_actions();
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].action, "game.new");
    assert_eq!(actions[0].value, UiValue::None);
}

#[test]
fn menu_navigation_actions_open_and_close_screens() {
    let mut h = Harness::new();
    let menu = h.open(MAIN_MENU_SCREEN);
    h.press_button(menu, "Settings");
    assert_eq!(h.screens(|s| ids(s)), ["main_menu", "settings"]);
    let settings = h.screens(|s| s.root_of(SETTINGS_SCREEN)).unwrap();
    h.press_button(settings, "Back");
    assert_eq!(h.screens(|s| ids(s)), ["main_menu"]);

    let pause = h.open(PAUSE_MENU_SCREEN);
    h.press_button(pause, "Resume");
    assert_eq!(h.screens(|s| ids(s)), ["main_menu"]);
}

#[test]
fn settings_widgets_edit_settings_and_notify() {
    let mut h = Harness::new();
    let root = h.open(SETTINGS_SCREEN);
    h.new_setting_events();
    let slider = h
        .find(root, |ui, id| ui.slider_value(id).is_some())
        .unwrap();
    let checkbox = h.find(root, |ui, id| ui.checked(id).is_some()).unwrap();
    let dropdown = h
        .find(root, |ui, id| ui.selected_option(id).is_some())
        .unwrap();

    h.send(slider, WidgetEventKind::ValueChanged(0.3));
    h.send(checkbox, WidgetEventKind::Toggled(true));
    h.send(dropdown, WidgetEventKind::OptionSelected(2));
    h.frame();

    let settings = *h.world().resource::<Settings>().unwrap();
    assert_eq!(settings.master_volume, 0.3);
    assert!(settings.show_fps);
    assert_eq!(settings.ui_scale, 2);
    assert_eq!(settings.ui_scale_factor(), 2.0);
    assert_eq!(
        h.new_setting_events(),
        ["master_volume", "show_fps", "ui_scale"]
    );
}

#[test]
fn settings_changed_elsewhere_update_open_widgets() {
    let mut h = Harness::new();
    let root = h.open(SETTINGS_SCREEN);
    let slider = h
        .find(root, |ui, id| ui.slider_value(id).is_some())
        .unwrap();
    h.world().resource_mut::<Settings>().unwrap().master_volume = 0.5;
    h.frame();
    let ui = h.world().resource::<Ui>().unwrap();
    assert_eq!(ui.slider_value(slider), Some(0.5));
}

fn open_dialog_root(h: &Harness) -> Option<UiId> {
    let ui = h.world().resource::<Ui>().unwrap();
    ui.roots().iter().copied().find(|id| ui.is_dialog_open(*id))
}

#[test]
fn confirmation_dialogs_forward_only_confirmed_actions() {
    let mut h = Harness::new();
    let pause = h.open(PAUSE_MENU_SCREEN);
    h.new_actions();

    h.press_button(pause, "Quit");
    let dialog = open_dialog_root(&h).expect("confirmation dialog");
    h.send(dialog, WidgetEventKind::DialogClosed(Some(1)));
    h.frame();
    // Pressing "Quit" itself only asks; declining never forwards game.quit.
    assert!(h.new_actions().iter().all(|a| a.action != "game.quit"));
    assert!(!h.world().resource::<Ui>().unwrap().contains(dialog));

    h.press_button(pause, "Quit");
    let dialog = open_dialog_root(&h).expect("confirmation dialog");
    h.send(dialog, WidgetEventKind::DialogClosed(Some(0)));
    h.frame();
    let actions = h.new_actions();
    assert!(actions.iter().any(|a| a.action == "game.quit"));
    assert!(!h.world().resource::<Ui>().unwrap().contains(dialog));

    h.press_button(pause, "Main Menu");
    let dialog = open_dialog_root(&h).unwrap();
    h.send(dialog, WidgetEventKind::DialogClosed(Some(0)));
    h.frame();
    assert!(h.new_actions().iter().any(|a| a.action == "game.main_menu"));
}

fn bindings_of(h: &Harness, action: &str) -> Vec<KeyCode> {
    h.input.context_bindings("player").unwrap().actions[action].clone()
}

#[test]
fn rebinding_replaces_a_key_and_steals_it_from_conflicts() {
    let mut h = Harness::new();
    let root = h.open(CONTROLS_SCREEN);
    // Both actions are listed with their keys.
    let jump_button = h.with_text(root, "Space");
    h.with_text(root, "E");

    h.send(jump_button, WidgetEventKind::Pressed);
    h.frame();
    assert_eq!(h.text_of(jump_button), "Press a key...");

    h.input.key_event(KeyCode::KeyE, true, false);
    h.frame();
    assert_eq!(bindings_of(&h, "jump"), [KeyCode::KeyE]);
    // "use" lost E, so a key never triggers two actions.
    assert!(bindings_of(&h, "use").is_empty());
    assert_eq!(h.text_of(jump_button), "E");
    h.with_text(root, "Unbound");
}

#[test]
fn escape_cancels_rebinding() {
    let mut h = Harness::new();
    let root = h.open(CONTROLS_SCREEN);
    let jump_button = h.with_text(root, "Space");
    h.send(jump_button, WidgetEventKind::Pressed);
    h.frame();
    h.input.key_event(KeyCode::Escape, true, false);
    h.frame();
    assert_eq!(bindings_of(&h, "jump"), [KeyCode::Space]);
    assert_eq!(h.text_of(jump_button), "Space");
    // Rebinding is over: further keys change nothing.
    h.input.key_event(KeyCode::KeyQ, true, false);
    h.frame();
    assert_eq!(bindings_of(&h, "jump"), [KeyCode::Space]);
}

#[test]
fn the_loading_screen_reports_completion_once() {
    let mut h = Harness::new();
    let root = h.open(LOADING_SCREEN);
    h.frame();
    h.frame();
    let bar = h.find(root, |ui, id| ui.progress(id).is_some()).unwrap();
    // No assets are loading, so the bar is full.
    assert_eq!(h.world().resource::<Ui>().unwrap().progress(bar), Some(1.0));
    let loaded = h
        .new_actions()
        .into_iter()
        .filter(|a| a.action == "game.loaded")
        .count();
    assert_eq!(loaded, 1);
    h.frame();
    assert!(h.new_actions().iter().all(|a| a.action != "game.loaded"));
}
