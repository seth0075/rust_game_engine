use super::{PLAYER_CONTEXT, Sandbox, WaveRequested};
use rust_game_engine::{
    Application, ApplicationResult, Input, KeyCode, LoadedMap, MovementInput, RenderScene, Time,
    Transform2d, Ui, Vec2,
};

// The engine drives these callbacks; sandbox logic does not depend on winit.
impl Application for Sandbox {
    fn initialize(&mut self) -> ApplicationResult {
        log::info!("Sandbox initialized");
        Ok(())
    }

    fn update_with_input(&mut self, time: &mut Time, input: &mut Input) -> ApplicationResult {
        let delta = time.delta().as_secs_f32();
        if input.key_pressed(KeyCode::KeyC) {
            self.camera_mode = !self.camera_mode;
            log::info!("Camera mode: {}", self.camera_mode);
        }
        self.update_camera_render_mode(|key| input.key_pressed(key))?;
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
        if self.camera_mode && input.key_pressed(KeyCode::KeyO) {
            self.object_mode = !self.object_mode;
            log::info!("Object hierarchy demo: {}", self.object_mode);
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyB) {
            self.set_player_enabled(!self.player_enabled)?;
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyK) {
            self.collision_mode = !self.collision_mode;
            self.refresh_collisions()?;
            log::info!("Collision demo: {}", self.collision_mode);
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyL) {
            let visible = !self.tilemap.layer_visible(self.detail_layer)?;
            self.tilemap.set_layer_visible(self.detail_layer, visible)?;
            log::info!("Tilemap detail layer visible: {visible}");
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyY) {
            self.text_mode = !self.text_mode;
            log::info!("Text demo: {}", self.text_mode);
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyU) {
            self.ui_mode = !self.ui_mode;
            let panel = self.ui_panel;
            self.game
                .world()
                .resource_mut::<Ui>()?
                .set_visible(panel, self.ui_mode);
            log::info!("UI demo: {}", self.ui_mode);
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyE) {
            self.toggle_inventory()?;
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyV) {
            self.use_flower()?;
        }
        if self.camera_mode && input.key_pressed(KeyCode::KeyN) && self.player_enabled {
            self.switch_scene()?;
        }
        if self.camera_mode && self.player_enabled {
            if input.key_pressed(KeyCode::KeyH) {
                let enabled = !self.animator().layers()[0].enabled;
                self.animator_mut().set_layer_enabled("hat", enabled)?;
                log::info!("Hat layer: {enabled}");
            }
            if input.key_pressed(KeyCode::KeyF) {
                self.game.world().send_event(WaveRequested)?;
            }
        }
        self.ui_frame_ran = false;
        if self.run_ui_frame(time, input)? {
            self.ui_frame_ran = true;
        }
        let direction = |positive, negative| {
            f32::from(input.key_held(positive)) - f32::from(input.key_held(negative))
        };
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
        if !self.camera_mode || !self.player_enabled {
            self.rectangle.size[0] = (self.rectangle.size[0]
                + direction(KeyCode::KeyD, KeyCode::KeyA) * delta)
                .clamp(0.05, 2.0);
            self.rectangle.size[1] = (self.rectangle.size[1]
                + direction(KeyCode::KeyW, KeyCode::KeyS) * delta)
                .clamp(0.05, 2.0);
        }
        self.rectangle.rotation =
            (self.rectangle.rotation + delta).rem_euclid(std::f32::consts::TAU);
        if self.camera_mode && self.object_mode {
            let mut transform = *self
                .objects
                .get::<Transform2d>(self.object_root)
                .expect("demo parent has a transform");
            transform.rotation = (transform.rotation + delta).rem_euclid(std::f32::consts::TAU);
            self.objects.set_transform(self.object_root, transform)?;
        }
        Ok(())
    }

    fn fixed_update_with_input(&mut self, time: &Time, input: &mut Input) -> ApplicationResult {
        if !self.camera_mode || !self.player_enabled {
            return Ok(());
        }
        let movement = MovementInput::from_actions(input, PLAYER_CONTEXT)?;
        if self.collision_mode {
            self.game.world_mut().fixed_update_character_with_tiles(
                self.player,
                movement,
                time.fixed_delta(),
                &self.tilemap,
            )?;
            self.refresh_collisions()?;
        } else {
            self.game.world_mut().fixed_update_character(
                self.player,
                movement,
                time.fixed_delta(),
            )?;
        }
        Ok(())
    }

    fn render_scene(
        &mut self,
        time: &mut Time,
        input: &mut Input,
        _alpha: f64,
        scene: &mut RenderScene,
    ) -> ApplicationResult {
        // `update_with_input` does not run while the game is paused, but menus
        // must keep working then, so the UI frame runs here instead.
        if time.is_paused() && !self.ui_frame_ran {
            self.run_ui_frame(time, input)?;
        }
        // Update does not run on paused frames, so the flag must be cleared
        // here or it would stay set and block the next paused frame.
        self.ui_frame_ran = false;
        self.draw_scene(scene, time.elapsed())
    }

    fn shutdown(&mut self) -> ApplicationResult {
        log::info!("Sandbox shutting down");
        Ok(())
    }
}
