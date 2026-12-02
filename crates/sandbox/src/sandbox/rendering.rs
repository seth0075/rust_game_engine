use super::Sandbox;
use rust_game_engine::{
    ApplicationResult, CollisionWorld, DrawOptions, Fonts, Rectangle, RenderScene, RenderSpace,
    SceneManager, TextAlign, TextLayoutOptions, TextStyle,
};
use std::time::Duration;

impl Sandbox {
    // Screen-space text samples: wrapping and alignment, shadow and outline,
    // rich-text tags, and the crisp (unsmoothed) option.
    fn draw_text_demo(&self, scene: &mut RenderScene) -> ApplicationResult {
        let hud = DrawOptions {
            space: RenderSpace::Screen,
            ..DrawOptions::default()
        };
        let mut fonts = self.game.world().resource_mut::<Fonts>()?;
        let wrapped = TextLayoutOptions {
            max_width: Some(120.0),
            align: TextAlign::Center,
        };
        let left = TextLayoutOptions {
            max_width: None,
            align: TextAlign::Left,
        };
        let style = TextStyle::new(self.font, 8.0).crisp();
        fonts.draw_text(
            scene,
            "Centered text that wraps at 120 pixels.",
            &style,
            &wrapped,
            [100.0, 60.0],
            hud,
        )?;
        let fancy = TextStyle::new(self.font, 8.0)
            .with_shadow([1.0, 1.0], [0.0, 0.0, 0.0, 0.8])
            .with_outline(1.0, [0.0, 0.0, 0.0, 1.0]);
        fonts.draw_rich_text(
            scene,
            "[color=#ffd23f]Gold[/color] and [color=red]red[/color] [size=16]big[/size]",
            &fancy,
            &left,
            [8.0, 100.0],
            hud,
        )?;
        // Latin text with an Arabic fallback font: shaped and reordered
        // right to left inside a left-to-right line.
        let mut mixed = TextStyle::new(self.font, 8.0).crisp();
        mixed.fonts.push(self.arabic_font);
        fonts.draw_text(
            scene,
            "Hi \u{645}\u{631}\u{62d}\u{628}\u{627} ok",
            &mixed,
            &left,
            [8.0, 130.0],
            hud,
        )?;
        Ok(())
    }

    pub(super) fn draw_scene(
        &mut self,
        scene: &mut RenderScene,
        elapsed: Duration,
    ) -> ApplicationResult {
        scene.draw_triangle();
        let mut rectangle = self.rectangle;
        if self.camera_mode {
            scene.set_camera(self.camera.clone());
            rectangle.position[0] *= 160.0;
            rectangle.position[1] *= 90.0;
            rectangle.size[0] *= 160.0;
            rectangle.size[1] *= 90.0;
        }
        scene.draw_rectangle(rectangle)?;
        for sprite in &self.sprites {
            let mut sprite = sprite.clone();
            if self.camera_mode {
                sprite.position[0] *= 160.0;
                sprite.position[1] *= 90.0;
                sprite.size[0] *= 160.0;
                sprite.size[1] *= 90.0;
            }
            scene.draw_sprite(sprite)?;
        }
        if self.camera_mode && self.tilemap_mode {
            self.tilemap.draw_visible(scene)?;
        }
        if self.camera_mode
            && self.loaded_map_mode
            && let Some(map) = &mut self.loaded_map
        {
            map.tiles.draw_visible(scene, elapsed)?;
        }
        if self.camera_mode && self.object_mode {
            self.objects.draw_sprites(scene)?;
        }
        if self.camera_mode && self.player_enabled {
            self.game.world().draw_sprites(scene)?;
            if self.collision_mode {
                let debug = DrawOptions {
                    layer: 100,
                    ..DrawOptions::default()
                };
                let bounds = self.tilemap.world_bounds()?;
                for coord in self.tilemap.solid_tiles_overlapping(&bounds) {
                    self.tilemap.tile_bounds(coord)?.draw_debug(
                        scene,
                        [1.0, 0.3, 0.3, 1.0],
                        debug,
                    )?;
                }
                self.game
                    .world()
                    .resource::<CollisionWorld>()?
                    .draw_debug(scene, debug)?;
            }
        }
        // A scene transition fades a full-screen rectangle in and out.
        if self.camera_mode
            && let Some(color) = self.game.world().resource::<SceneManager>()?.fade_color()
        {
            let overlay = DrawOptions {
                space: RenderSpace::Screen,
                layer: 1000,
                ..DrawOptions::default()
            };
            scene.draw_filled_rectangle(
                Rectangle {
                    position: [160.0, 90.0],
                    size: [320.0, 180.0],
                    rotation: 0.0,
                },
                color,
                overlay,
            )?;
        }
        if self.camera_mode {
            let hud = DrawOptions {
                space: RenderSpace::Screen,
                ..DrawOptions::default()
            };
            let bar = Rectangle {
                position: [36.0, 164.0],
                size: [56.0, 10.0],
                rotation: 0.0,
            };
            scene.draw_filled_rectangle(bar, [0.1, 0.2, 0.1, 0.8], hud)?;
            scene.draw_filled_rectangle(
                Rectangle {
                    position: [30.0, 164.0],
                    size: [42.0, 6.0],
                    rotation: 0.0,
                },
                [0.2, 0.9, 0.3, 1.0],
                hud,
            )?;
            scene.draw_rectangle_outline(bar, 1.0, [1.0; 4], hud)?;
            scene.draw_line([8.0, 151.0], [64.0, 151.0], 1.0, [1.0; 4], hud)?;
        }
        if self.camera_mode && self.text_mode {
            self.draw_text_demo(scene)?;
        }
        if self.camera_mode {
            self.game.world().draw_ui(scene)?;
        }
        Ok(())
    }
}
