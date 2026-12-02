mod application;
mod gameplay_demo;
mod plugin;
mod rendering;
#[cfg(test)]
mod tests;
mod ui_demo;

use plugin::SandboxPlugin;

use rust_game_engine::{
    Anchor, AnimationController, ApplicationResult, AssetManager, Atlas, BodyKind, Camera2d,
    CameraRenderMode, Character, Collider, CompositeAnimator, DataFile, DataLoader, DefaultPlugins,
    Direction, EngineBuilder, EngineConfig, Entity, EventCursor, FontId, Fonts, Game, Grid,
    GridCoord, InputContext, KeyCode, LoadedMap, MenuConfig, MovementConfig, Placement, Prefab,
    PrefabRegistry, Rectangle, SceneDef, SceneDescriptor, SceneManager, Sprite, SpriteLayer,
    TextStyle, TextureFilter, Theme, TileCollision, TileDefinition, TileId, TileProperties,
    Tilemap, Tileset, Transform2d, Transition, Ui, UiAction, UiEdges, UiId, UiInputMode, UiLayout,
    UiNode, UiText, Vec2, WidgetEvent, World,
};
use std::error::Error;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PLAYER_CONTEXT: &str = "sandbox_player";
const MEADOW: &str = "meadow";
const CAVE: &str = "cave";
const MEADOW_FILE: &str = "scenes/meadow.toml";
const CAVE_FILE: &str = "scenes/cave.toml";
const EXAMPLE_MAP_FILE: &str = "example-map.json";

/// Checks assets that are loaded lazily after the sandbox starts.
pub(super) fn validate_assets(root: &Path) -> Result<(), Box<dyn Error>> {
    let mut items = gameplay::ItemRegistry::new();
    items.load_file(root.join("items.toml"))?;
    let mut recipes = gameplay::RecipeRegistry::new();
    recipes.load_file(root.join("recipes.toml"))?;
    recipes.validate_items(&items)?;
    let mut processing = gameplay::ProcessingRegistry::new();
    processing.load_file(root.join("processing.toml"))?;
    processing.validate_items(&items)?;
    gameplay::DialogueRegistry::new().load_file(root.join("dialogue.toml"))?;

    let mut assets = AssetManager::new(root);
    assets.register_loader(DataLoader::<Prefab>::new());
    assets.register_loader(DataLoader::<SceneDef>::new());
    let registry = PrefabRegistry::with_builtins();
    for item in items.iter() {
        if let Some(sprite) = &item.sprite {
            Atlas::load(root.join(&sprite.atlas))?.region(&sprite.region)?;
        }
        if let Some(gameplay::ItemAction::Place { prefab }) = &item.action {
            registry.validate(&mut assets, &Prefab::from_path(prefab))?;
        }
    }
    for path in [MEADOW_FILE, CAVE_FILE] {
        let handle = assets.load::<DataFile<SceneDef>>(path)?;
        let scene = assets.shared(&handle).ok_or_else(|| {
            std::io::Error::other(format!("scene {path} was not available after loading"))
        })?;
        for prefab in &scene.0.entities {
            registry.validate(&mut assets, prefab)?;
        }
    }
    LoadedMap::load_tiled(root.join(EXAMPLE_MAP_FILE))?;
    Ok(())
}

// A custom gameplay event: something asked the player to wave.
#[derive(Debug, Clone, Copy)]
struct WaveRequested;

pub(super) struct Sandbox {
    rectangle: Rectangle,
    sprites: [Sprite; 2],
    camera: Camera2d,
    camera_mode: bool,
    tilemap: Tilemap,
    tilemap_mode: bool,
    detail_layer: usize,
    example_map_path: PathBuf,
    loaded_map: Option<LoadedMap>,
    loaded_map_mode: bool,
    objects: World,
    object_root: Entity,
    object_mode: bool,
    // The assembled engine: its world holds the player and the current scene's
    // entities, plus the asset manager, collision world, and event queues.
    game: Game,
    player: Entity,
    player_enabled: bool,
    collision_mode: bool,
    text_mode: bool,
    font: FontId,
    arabic_font: FontId,
    ui_panel: UiId,
    ui_mode: bool,
    dialog_button: (UiId, UiId),
    widget_cursor: EventCursor<WidgetEvent>,
    // Menu demo: J toggles it, and I opens the pause menu while it is on.
    menu_mode: bool,
    action_cursor: EventCursor<UiAction>,
    // Set when update already ran the UI frame, so render does not repeat it.
    ui_frame_ran: bool,
    // Items demo: V eats one healing flower from this stack.
    inventory_panels: Vec<gameplay::PanelId>,
    inventory_mode: bool,
    item_cursor: EventCursor<gameplay::ItemEffectApplied>,
    // Interaction demo: R interacts, Q switches facing/cursor targeting.
    interaction_cursor: EventCursor<gameplay::InteractionEvent>,
}

impl Sandbox {
    pub(super) fn new(atlas: &Atlas, asset_root: &Path) -> Result<Self, Box<dyn Error>> {
        let config = EngineConfig {
            asset_root: asset_root.to_owned(),
            ..EngineConfig::default()
        };
        Self::with_config(atlas, config)
    }

    fn with_config(atlas: &Atlas, config: EngineConfig) -> Result<Self, Box<dyn Error>> {
        let asset_root = config.asset_root.clone();
        let asset_root = asset_root.as_path();

        let mut flower = Sprite::new(atlas.texture().clone());
        flower.region = atlas.region("flower")?;
        flower.position = [-0.5, -0.7];
        flower.size = [0.3, 0.4];
        let mut gem = Sprite::new(atlas.texture().clone());
        gem.region = atlas.region("gem")?;
        gem.position = [0.5, -0.7];
        gem.size = [0.3, 0.4];
        gem.flip_x = true;
        gem.opacity = 0.8;
        let mut tileset = Tileset::default();
        for (id, name, collision) in [
            (TileId(1), "flower", TileCollision::None),
            (TileId(2), "gem", TileCollision::None),
            (TileId(3), "gem", TileCollision::Solid),
        ] {
            tileset.register(
                id,
                TileDefinition {
                    texture: atlas.texture().clone(),
                    region: atlas.region(name)?,
                    filter: TextureFilter::Nearest,
                    properties: TileProperties {
                        collision,
                        ..TileProperties::default()
                    },
                },
            )?;
        }
        let grid = Grid::new(GridCoord::new(-8, -4), 16, 8, Vec2::splat(16.0))?;
        let mut tilemap = Tilemap::new(grid, tileset);
        let ground = tilemap.add_layer(1)?;
        let detail_layer = tilemap.add_layer(2)?;
        for y in -4..4 {
            for x in -8..8 {
                if (x + y) % 2 == 0 {
                    tilemap.set_tile(ground, GridCoord::new(x, y), TileId(1))?;
                }
                if x % 4 == 0 && y % 3 == 0 {
                    tilemap.set_tile(detail_layer, GridCoord::new(x, y), TileId(2))?;
                }
            }
        }
        // A vertical wall and a short bar above the player's start for the collision demo.
        let walls = tilemap.add_layer(2)?;
        for y in -3..=0 {
            tilemap.set_tile(walls, GridCoord::new(2, y), TileId(3))?;
        }
        for x in -4..=-2 {
            tilemap.set_tile(walls, GridCoord::new(x, -1), TileId(3))?;
        }
        let mut objects = World::new();
        let object_root = objects.spawn_object(Transform2d {
            position: Vec2::new(-70.0, 25.0),
            ..Transform2d::default()
        })?;
        for (original, x) in [(&flower, -20.0), (&gem, 20.0)] {
            let child = objects.spawn_object(Transform2d {
                position: Vec2::new(x, 0.0),
                ..Transform2d::default()
            })?;
            let mut sprite = original.clone();
            sprite.position = [0.0, 0.0];
            sprite.size = [20.0, 20.0];
            objects.set_sprite(child, sprite)?;
            objects.set_layer(child, 3)?;
            objects.set_parent(child, Some(object_root))?;
        }
        // The player is one entity whose behavior comes entirely from its components.
        // The engine is assembled from plugins; the sandbox's own wiring is one of them.
        let mut builder = EngineBuilder::new(config);
        builder.add_plugin(DefaultPlugins {
            collision_cell_size: 16.0,
        })?;
        builder.add_plugin(SandboxPlugin)?;
        let mut items = gameplay::ItemRegistry::new();
        items.load_file(asset_root.join("items.toml"))?;
        builder.add_plugin(gameplay::ItemsPlugin::new(items))?;
        builder.add_plugin(gameplay::InventoryPlugin)?;
        let simulation = gameplay::WorldSimulationPlugin::new(
            gameplay::GameClockConfig::default(),
            {
                let mut lifecycles = gameplay::LifecycleRegistry::new();
                lifecycles.register(gameplay::LifecycleDefinition::new(
                    "demo.crystal",
                    [
                        gameplay::LifecycleStageDefinition::new("forming", 60)
                            .sprite("sprites.toml", "flower"),
                        gameplay::LifecycleStageDefinition::new("grown", 120)
                            .sprite("sprites.toml", "gem"),
                    ],
                ))?;
                lifecycles
            },
            {
                let mut weather = gameplay::WeatherTable::default();
                weather.set_growth_modifier(gameplay::Weather::Rain, 0.8)?;
                weather.set_growth_modifier(gameplay::Weather::Storm, 0.5)?;
                for period in ["Spring", "Summer", "Autumn", "Winter"] {
                    weather.set(
                        period,
                        vec![
                            gameplay::WeatherOption {
                                weather: gameplay::Weather::Clear,
                                weight: 5,
                            },
                            gameplay::WeatherOption {
                                weather: gameplay::Weather::Rain,
                                weight: 2,
                            },
                            gameplay::WeatherOption {
                                weather: gameplay::Weather::Storm,
                                weight: 1,
                            },
                        ],
                    )?;
                }
                weather
            },
            27,
        )?;
        builder.add_plugin(simulation)?;
        let mut recipes = gameplay::RecipeRegistry::new();
        recipes.load_file(asset_root.join("recipes.toml"))?;
        let mut processing = gameplay::ProcessingRegistry::new();
        processing.load_file(asset_root.join("processing.toml"))?;
        builder.add_plugin(gameplay::EconomyPlugin::new(recipes, processing))?;
        builder.add_plugin(gameplay::InteractionPlugin)?;
        let mut object_defs = gameplay::ObjectRegistry::new();
        // Placed with left click from the hotbar (the flower pot item).
        object_defs.register(
            gameplay::ObjectDefinition::new("flower_pot", "Flower pot")
                .item("furniture.flower_pot")
                .sprite("sprites.toml", "flower")
                .solid()
                .rotatable()
                .health(2)
                .persistent(),
        )?;
        // Hit it (Interact) three times to break it; it drops a gem.
        object_defs.register(
            gameplay::ObjectDefinition::new("rock", "Rock")
                .sprite("sprites.toml", "gem")
                .solid()
                .health(3)
                .drop(gameplay::ObjectDrop::new("resource.gem", 1, 2))
                .interaction(gameplay::InteractionOption::new("hit", "Smash"))
                .persistent(),
        )?;
        builder.add_plugin(gameplay::WorldObjectsPlugin::new(object_defs))?;
        let mut game = builder.build();
        // The controls screen should list only the player's bindings.
        game.world().resource_mut::<MenuConfig>()?.controls_contexts = vec![PLAYER_CONTEXT.into()];
        {
            let world = game.world_mut();
            let mut assets = world.resource_mut::<AssetManager>()?;
            // Edit an asset file while the sandbox runs and it reloads itself.
            assets.set_hot_reload(Some(Duration::from_millis(500)));
            let mut scenes = world.resource_mut::<SceneManager>()?;
            scenes.register(MEADOW, SceneDescriptor::file(MEADOW_FILE))?;
            scenes.register(CAVE, SceneDescriptor::file(CAVE_FILE))?;
        }
        // The player is one entity whose behavior comes entirely from its components.
        let player_world = game.world_mut();
        let player = player_world.spawn_object(Transform2d {
            position: Vec2::new(0.0, -30.0),
            ..Transform2d::default()
        })?;
        // Animations are described by TOML files; the hat is a synchronized overlay layer.
        let (player_set, hat_set) = {
            let mut assets = player_world.resource_mut::<AssetManager>()?;
            (
                assets.animation_set("player.toml")?,
                assets.animation_set("hat.toml")?,
            )
        };
        let controller = AnimationController::new(player_set, "idle", Direction::Down)?;
        let mut animator = CompositeAnimator::new(controller);
        animator.add_layer(SpriteLayer::new("hat", hat_set, 4))?;
        let mut player_sprite = Sprite::new(animator.base().set().texture().clone());
        animator.base().apply_to_sprite(&mut player_sprite);
        player_sprite.position = [0.0, 0.0];
        player_sprite.size = [16.0, 16.0];
        player_world.set_sprite(player, player_sprite.clone())?;
        player_world.set_layer(player, 4)?;
        // The collider covers the character's feet, so its head can overlap walls.
        player_world.set_collider(
            player,
            Collider::new(Vec2::new(0.0, -4.0), Vec2::new(10.0, 6.0))?,
        )?;
        player_world.insert(player, animator)?;
        player_world.spawn_animation_layers(player, &player_sprite)?;
        player_world.add_character(
            player,
            MovementConfig {
                acceleration: 1800.0,
                ..MovementConfig::default()
            },
        )?;
        let zone = player_world.spawn_object(Transform2d {
            position: Vec2::new(-40.0, -30.0),
            ..Transform2d::default()
        })?;
        player_world.set_collider(
            zone,
            Collider {
                body: BodyKind::Static,
                layers: 0b10,
                trigger: true,
                ..Collider::new(Vec2::ZERO, Vec2::splat(20.0))?
            },
        )?;
        // Persistent entities survive scene switches; everything else is scene-owned.
        player_world.mark_persistent(player)?;
        player_world.mark_persistent(zone)?;
        let layer_entities: Vec<Entity> = player_world.children(player).to_vec();
        for layer in layer_entities {
            player_world.mark_persistent(layer)?;
        }
        game.world_mut()
            .resource_scope::<SceneManager, _>(|world, scenes| {
                scenes.switch_now(world, MEADOW)
            })??;
        let (font, arabic_font) = {
            let world = game.world();
            let mut assets = world.resource_mut::<AssetManager>()?;
            let mut fonts = world.resource_mut::<Fonts>()?;
            (
                fonts.load_asset(&mut assets, "fonts/PressStart2P-Regular.ttf")?,
                fonts.load_asset(&mut assets, "fonts/NotoSansArabic.ttf")?,
            )
        };
        let (ui_panel, dialog_button) = {
            let mut ui = game.world().resource_mut::<Ui>()?;
            let mut theme = Theme::new(font);
            theme.font_size = 8.0;
            theme.crisp_text = true;
            ui.set_theme(theme);
            let panel = ui.add(
                None,
                UiNode::new()
                    .with_placement(Placement::anchored(
                        Anchor::TOP_RIGHT,
                        Anchor::TOP_RIGHT,
                        [-6.0, 6.0],
                    ))
                    .with_layout(UiLayout::vertical(4.0))
                    .with_padding(UiEdges::all(4.0))
                    .with_background([0.05, 0.05, 0.12, 0.85])
                    .with_border(1.0, [1.0; 4])
                    .with_input(UiInputMode::Block)
                    .hidden(),
            )?;
            ui.add(
                Some(panel),
                UiNode::new().with_text(UiText::new("UI panel", TextStyle::new(font, 8.0).crisp())),
            )?;
            // Widgets take their look from the theme set above.
            let button = ui.add_button(Some(panel), "Click")?;
            ui.set_tooltip(button, Some("Opens a dialog"));
            ui.add_checkbox(Some(panel), "Sound", true)?;
            ui.add_slider(Some(panel), [0.0, 10.0], 1.0, 5.0, 100.0)?;
            ui.add_progress_bar(Some(panel), 0.6, 100.0)?;
            ui.add_text_input(Some(panel), "name", 100.0, Some(12))?;
            ui.add_dropdown(Some(panel), &["Low", "Medium", "High"], 1, 100.0)?;
            let item = ui.add_label(Some(panel), "Drag me")?;
            ui.make_draggable(item, 1, 0)?;
            let slot = ui.add_label(Some(panel), "Drop here")?;
            ui.make_drop_target(slot, &[1])?;
            let dialog = ui.add_dialog("Dialog", "A modal dialog.", &["OK", "Cancel"])?;
            (panel, (button, dialog.root))
        };
        let inventory_panels = Self::build_inventory_demo(&mut game, player, font, asset_root)?;
        Self::build_interaction_demo(&mut game, player, font, atlas)?;
        Ok(Self {
            rectangle: Rectangle {
                position: [0.5, 0.0],
                size: [0.55, 0.65],
                rotation: 0.0,
            },
            sprites: [flower, gem],
            camera: Camera2d::new([320, 180])?,
            camera_mode: false,
            tilemap,
            tilemap_mode: false,
            detail_layer,
            example_map_path: asset_root.join(EXAMPLE_MAP_FILE),
            loaded_map: None,
            loaded_map_mode: false,
            objects,
            object_root,
            object_mode: false,
            game,
            player,
            player_enabled: false,
            text_mode: false,
            font,
            arabic_font,
            ui_panel,
            ui_mode: false,
            dialog_button,
            widget_cursor: EventCursor::new(),
            menu_mode: false,
            action_cursor: EventCursor::new(),
            ui_frame_ran: false,
            inventory_panels,
            inventory_mode: false,
            item_cursor: EventCursor::new(),
            interaction_cursor: EventCursor::new(),
            collision_mode: false,
        })
    }

    fn player_world(&self) -> &World {
        self.game.world()
    }

    fn character(&self) -> &Character {
        self.player_world()
            .get::<Character>(self.player)
            .expect("player has a Character component")
    }

    fn animator(&self) -> &CompositeAnimator {
        self.player_world()
            .get::<CompositeAnimator>(self.player)
            .expect("player has a CompositeAnimator component")
    }

    fn animator_mut(&mut self) -> &mut CompositeAnimator {
        self.game
            .world_mut()
            .get_mut::<CompositeAnimator>(self.player)
            .expect("player has a CompositeAnimator component")
    }

    // Re-adding the Character component resets its velocity and state while
    // keeping the entity where it is.
    fn set_player_enabled(&mut self, enabled: bool) -> ApplicationResult {
        let config = self.character().config();
        self.game.world_mut().add_character(self.player, config)?;
        self.player_enabled = enabled;
        log::info!("Player enabled: {enabled}");
        Ok(())
    }

    // Runs the collision system; it sends enter/exit events that the frame
    // schedule's logger reads.
    fn refresh_collisions(&mut self) -> ApplicationResult {
        self.game.run_fixed_bare()?;
        Ok(())
    }

    // Fades between the two scenes. The player persists across the switch.
    fn switch_scene(&mut self) -> ApplicationResult {
        let world = self.game.world();
        let mut scenes = world.resource_mut::<SceneManager>()?;
        let target = if scenes.current().is_some_and(|id| id.as_str() == MEADOW) {
            CAVE
        } else {
            MEADOW
        };
        scenes.request(
            target,
            Transition::Fade {
                out: Duration::from_millis(400),
                into: Duration::from_millis(400),
                color: [0.0, 0.0, 0.0],
            },
        )?;
        log::info!("Switching to scene {target}");
        Ok(())
    }

    fn update_camera_render_mode(
        &mut self,
        key_pressed: impl Fn(KeyCode) -> bool,
    ) -> ApplicationResult {
        if self.camera_mode && key_pressed(KeyCode::KeyP) {
            let mode = match self.camera.render_mode() {
                CameraRenderMode::PixelPerfect => CameraRenderMode::Smooth,
                CameraRenderMode::Smooth => CameraRenderMode::PixelPerfect,
            };
            self.camera.set_render_mode(mode)?;
            log::info!("Camera rendering mode: {mode:?}");
        }
        Ok(())
    }
}

pub(super) fn install_player_bindings(config: &mut EngineConfig) {
    config
        .input
        .contexts
        .entry(PLAYER_CONTEXT.into())
        .or_insert_with(|| InputContext {
            actions: [
                ("up", vec![KeyCode::KeyW]),
                ("down", vec![KeyCode::KeyS]),
                ("left", vec![KeyCode::KeyA]),
                ("right", vec![KeyCode::KeyD]),
                ("run", vec![KeyCode::ShiftLeft, KeyCode::ShiftRight]),
            ]
            .into_iter()
            .map(|(name, keys)| (name.into(), keys))
            .collect(),
            ..InputContext::default()
        });
    if !config
        .input
        .active_contexts
        .iter()
        .any(|context| context == PLAYER_CONTEXT)
    {
        config.input.active_contexts.push(PLAYER_CONTEXT.into());
    }
}
