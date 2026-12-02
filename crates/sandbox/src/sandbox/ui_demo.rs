use super::Sandbox;
use rust_game_engine::{
    ApplicationError, ApplicationResult, HUD_SCREEN, Input, KeyCode, LOADING_SCREEN,
    MAIN_MENU_SCREEN, PAUSE_MENU_SCREEN, Screens, Time, Ui, UiAction, WidgetEvent, WidgetEventKind,
};

impl Sandbox {
    // Menu keys plus one engine frame. Returns whether the frame ran.
    pub(super) fn run_ui_frame(
        &mut self,
        time: &mut Time,
        input: &mut Input,
    ) -> Result<bool, ApplicationError> {
        if self.camera_mode && input.key_pressed(KeyCode::KeyJ) {
            self.toggle_menu_demo()?;
        }
        if self.camera_mode && self.menu_mode && input.key_pressed(KeyCode::KeyI) {
            let mut screens = self.game.world().resource_mut::<Screens>()?;
            screens.toggle(PAUSE_MENU_SCREEN)?;
        }
        if !(self.camera_mode && (self.player_enabled || self.ui_mode || self.menu_mode)) {
            return Ok(false);
        }
        // The interaction cursor is the mouse position in world space.
        let cursor = self
            .camera
            .mouse_world_position(input, input.window_size())
            .ok()
            .flatten();
        self.game
            .world()
            .resource_mut::<gameplay::InteractionCursor>()?
            .0 = cursor;
        if input.key_pressed(KeyCode::KeyQ) {
            self.toggle_interaction_mode()?;
        }
        // Lending the input too lets the UI system read the mouse.
        self.game.run_frame(time, input)?;
        self.handle_interactions()?;
        // Open the dialog when the demo button is pressed.
        let pressed: Vec<WidgetEvent> = self
            .game
            .world()
            .events::<WidgetEvent>()?
            .read(&mut self.widget_cursor)
            .cloned()
            .collect();
        let (button, dialog) = self.dialog_button;
        for event in pressed {
            log::info!("UI widget: {:?} {:?}", event.widget, event.kind);
            if event.widget == button && event.kind == WidgetEventKind::Pressed {
                self.game.world().resource_mut::<Ui>()?.open_dialog(dialog);
            }
        }
        self.handle_menu_actions()?;
        Ok(true)
    }

    // Turns the menu demo on (HUD plus main menu) or off (all screens closed).
    fn toggle_menu_demo(&mut self) -> ApplicationResult {
        self.menu_mode = !self.menu_mode;
        let mut screens = self.game.world().resource_mut::<Screens>()?;
        if self.menu_mode {
            screens.push(HUD_SCREEN)?;
            screens.push(MAIN_MENU_SCREEN)?;
        } else {
            screens.clear();
        }
        log::info!("Menu demo: {}", self.menu_mode);
        Ok(())
    }

    // The menus only announce what the player chose; the game decides what
    // that means. Here we just log and move between a few screens.
    fn handle_menu_actions(&mut self) -> ApplicationResult {
        let actions: Vec<UiAction> = self
            .game
            .world()
            .events::<UiAction>()?
            .read(&mut self.action_cursor)
            .cloned()
            .collect();
        for action in actions {
            let mut screens = self.game.world().resource_mut::<Screens>()?;
            match action.action.as_str() {
                "game.new" => {
                    log::info!("New game requested");
                    screens.replace(LOADING_SCREEN)?;
                }
                "game.loaded" => {
                    screens.close(LOADING_SCREEN);
                }
                "game.main_menu" => screens.replace(MAIN_MENU_SCREEN)?,
                "game.quit" => log::info!("Quit requested (the sandbox keeps running)"),
                other => log::debug!("UI action: {other}"),
            }
        }
        Ok(())
    }
}
