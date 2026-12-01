use rust_game_engine::{
    Anchor, AnimationController, AnimationEvent, Application, ApplicationError, ApplicationResult,
    AssetEvent, AssetManager, Atlas, BodyKind, BuildError, Camera2d, CameraRenderMode, Character,
    Collider, CollisionEvent, CollisionEventKind, CollisionWorld, CompositeAnimator,
    DefaultPlugins, Direction, DrawOptions, Engine, EngineBuilder, EngineConfig, Entity,
    EntityAnimationEvent, EventCursor, FontId, Fonts, Game, Grid, GridCoord, HUD_SCREEN, Input,
    InputContext, KeyCode, LOADING_SCREEN, LoadedMap, MAIN_MENU_SCREEN, MenuConfig, MovementConfig,
    MovementInput, PAUSE_MENU_SCREEN, Phase, Placement, Plugin, Rectangle, RenderScene,
    RenderSpace, SceneDescriptor, SceneManager, Screens, Sprite, SpriteLayer, Stage, SystemConfig,
    SystemResult, TextAlign, TextLayoutOptions, TextStyle, TextureFilter, Theme, TileCollision,
    TileDefinition, TileId, TileProperties, Tilemap, Tileset, Time, Transform2d, Transition, Ui,
    UiAction, UiEdges, UiEvent, UiEventKind, UiId, UiInputMode, UiLayout, UiNode, UiText, Vec2,
    WidgetEvent, WidgetEventKind, World,
};
use std::error::Error;
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const PLAYER_CONTEXT: &str = "sandbox_player";
const MEADOW: &str = "meadow";
const CAVE: &str = "cave";

// A custom gameplay event: something asked the player to wave.
#[derive(Debug, Clone, Copy)]
struct WaveRequested;

struct Sandbox {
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

// Everything specific to this sandbox lives in a plugin, so the engine
// itself stays generic: it adds the wave event and system, the event logger,
// and the player's input bindings.
struct SandboxPlugin;

impl Plugin for SandboxPlugin {
    fn name(&self) -> &str {
        "sandbox"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        install_player_bindings(builder.config_mut());
        builder.register_event::<WaveRequested>();
        // `move` copies the cursor into the closure, which keeps it between
        // runs because the closure is FnMut.
        let mut wave_cursor = EventCursor::<WaveRequested>::new();
        builder.add_system(
            Phase::Frame,
            SystemConfig::new("wave", move |world: &mut World| -> SystemResult {
                let requested = world
                    .events::<WaveRequested>()?
                    .read(&mut wave_cursor)
                    .count()
                    > 0;
                if requested {
                    // No entity is captured: the system finds every character
                    // that has an animator.
                    let entities: Vec<Entity> = world.entities().collect();
                    for entity in entities {
                        let Some(character) = world.get::<Character>(entity) else {
                            continue;
                        };
                        let facing = character.facing();
                        if let Some(animator) = world.get_mut::<CompositeAnimator>(entity) {
                            animator.base_mut().play("wave", facing)?;
                        }
                    }
                }
                Ok(())
            })
            .stage(Stage::PreUpdate),
        )?;
        let mut collision_cursor = EventCursor::<CollisionEvent>::new();
        let mut animation_cursor = EventCursor::<EntityAnimationEvent>::new();
        let mut asset_cursor = EventCursor::<AssetEvent>::new();
        let mut ui_cursor = EventCursor::<UiEvent>::new();
        builder.add_system(
            Phase::Frame,
            SystemConfig::new("log_events", move |world: &mut World| -> SystemResult {
                for event in world.events::<UiEvent>()?.read(&mut ui_cursor) {
                    // Events go to every node on the propagation path;
                    // log only where they started.
                    if event.receiver == event.target
                        && let UiEventKind::Click(button) = event.kind
                    {
                        log::info!("UI click: {button:?} on {:?}", event.target);
                    }
                }
                for event in world
                    .events::<CollisionEvent>()?
                    .read(&mut collision_cursor)
                {
                    let verb = match event.kind {
                        CollisionEventKind::Enter => "entered",
                        CollisionEventKind::Exit => "left",
                    };
                    log::info!(
                        "Collision {verb}: {:?} and {:?} (trigger: {})",
                        event.a,
                        event.b,
                        event.trigger
                    );
                }
                for event in world.events::<AssetEvent>()?.read(&mut asset_cursor) {
                    log::info!("Asset {:?}: {}", event.kind, event.id);
                }
                for event in world
                    .events::<EntityAnimationEvent>()?
                    .read(&mut animation_cursor)
                {
                    match &event.event {
                        AnimationEvent::Frame { name, .. } => {
                            log::debug!("Animation event: {name}");
                        }
                        AnimationEvent::Finished => log::info!("Animation finished"),
                        AnimationEvent::Looped => {}
                    }
                }
                Ok(())
            })
            .stage(Stage::PostUpdate),
        )?;
        Ok(())
    }
}

impl Sandbox {
    fn new(atlas: &Atlas, asset_root: &Path) -> Result<Self, Box<dyn Error>> {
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
            scenes.register(MEADOW, SceneDescriptor::file("scenes/meadow.toml"))?;
            scenes.register(CAVE, SceneDescriptor::file("scenes/cave.toml"))?;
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
            example_map_path: asset_root.join("example-map.json"),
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

    // Gives the player a backpack, worn-item slots and a hotbar, spawns a
    // chest, and builds the (initially hidden) inventory panels.
    fn build_inventory_demo(
        game: &mut Game,
        player: Entity,
        font: FontId,
        asset_root: &Path,
    ) -> Result<Vec<gameplay::PanelId>, Box<dyn Error>> {
        let world = game.world_mut();
        let mut sprites = gameplay::ItemSprites::new();
        sprites.load(asset_root, "sprites.toml")?;
        world.insert_resource(sprites);
        world.insert(player, gameplay::Inventory::new(12))?;
        world.insert(player, gameplay::EquipmentInventory::new(&["neck"]))?;
        world.insert(player, gameplay::Hotbar::first(4))?;
        world.insert(player, gameplay::Wallet::new(100))?;
        world
            .resource_mut::<gameplay::RecipeUnlocks>()?
            .unlock("saw");
        let chest = gameplay::spawn_container(world, "Chest", 6)?;
        // Without this the chest would be destroyed on the next scene switch.
        world.mark_persistent(chest)?;
        let item_registry = world.resource::<gameplay::ItemRegistry>()?.clone();
        let mut processor = gameplay::ProcessingStation::new(4, 4, 8);
        processor.input_mut().try_add(
            &item_registry,
            item_registry.create_stack("resource.ore", 2)?,
        )?;
        world.insert(chest, processor)?;
        let mut merchant = gameplay::Merchant::new(8, 200);
        merchant.add_offer("resource.plank", 12, 6, 20, 5)?;
        merchant.add_offer("resource.gem", 30, 15, 10, 2)?;
        merchant.stock_mut().try_add(
            &item_registry,
            item_registry.create_stack("resource.plank", 10)?,
        )?;
        merchant.stock_mut().try_add(
            &item_registry,
            item_registry.create_stack("resource.gem", 5)?,
        )?;
        let merchant_entity = world.spawn_object(Transform2d {
            position: Vec2::new(80.0, 0.0),
            ..Transform2d::default()
        })?;
        world.insert(merchant_entity, merchant)?;
        world.mark_persistent(merchant_entity)?;
        let backpack = gameplay::InventoryRef::backpack(player);
        for (id, quantity) in [
            ("food.healing_flower", 3),
            ("tool.hoe", 1),
            ("resource.gem", 5),
            ("resource.wood", 6),
            ("resource.ore", 2),
        ] {
            gameplay::with_registry(world, |world, registry| {
                let stack = registry.create_stack(id, quantity)?;
                gameplay::with_inventory(world, backpack, |inventory| {
                    inventory.add(registry, stack)
                })??;
                Ok::<_, gameplay::InventoryError>(())
            })??;
        }
        let mut panels = gameplay::InventoryUi::new(gameplay::InventoryUiStyle::new(font));
        let ids = vec![
            panels.add_panel(
                world,
                gameplay::PanelSpec::new(backpack)
                    .hotbar()
                    .title("Hotbar")
                    .placement(Placement::anchored(
                        Anchor::BOTTOM,
                        Anchor::BOTTOM,
                        [0.0, -6.0],
                    )),
            )?,
            panels.add_panel(
                world,
                gameplay::PanelSpec::new(backpack)
                    .columns(4)
                    .title("Backpack")
                    .placement(Placement::anchored(Anchor::LEFT, Anchor::LEFT, [6.0, 0.0])),
            )?,
            panels.add_panel(
                world,
                gameplay::PanelSpec::new(gameplay::InventoryRef::equipment(player))
                    .title("Worn")
                    .placement(Placement::anchored(
                        Anchor::CENTER,
                        Anchor::CENTER,
                        [0.0, 0.0],
                    )),
            )?,
            panels.add_panel(
                world,
                gameplay::PanelSpec::new(gameplay::InventoryRef::backpack(chest))
                    .columns(3)
                    .title("Chest")
                    .placement(Placement::anchored(
                        Anchor::RIGHT,
                        Anchor::RIGHT,
                        [-6.0, 0.0],
                    )),
            )?,
        ];
        for id in &ids {
            panels.set_visible(world, *id, false)?;
        }
        world.insert_resource(panels);
        Ok(ids)
    }

    // Shows or hides every inventory panel.
    fn toggle_inventory(&mut self) -> ApplicationResult {
        self.inventory_mode = !self.inventory_mode;
        let world = self.game.world_mut();
        let visible = self.inventory_mode;
        let panels = world.resource::<gameplay::InventoryUi>()?;
        for id in &self.inventory_panels {
            panels.set_visible(world, *id, visible)?;
        }
        log::info!("Inventory panels: {visible}");
        Ok(())
    }

    // Puts three interactables near the player and a highlight/prompt
    // label on screen. They are persistent so scene switches keep them.
    fn build_interaction_demo(
        game: &mut Game,
        player: Entity,
        font: FontId,
        atlas: &Atlas,
    ) -> Result<(), Box<dyn Error>> {
        let world = game.world_mut();
        world.insert(player, gameplay::Interactor::new())?;
        world.insert(player, gameplay::Placer::default())?;
        world.insert(player, gameplay::Collector::new(14.0))?;
        gameplay::place_object(world, "rock", GridCoord::new(2, -5), 0)?;
        let things = [
            (
                "flower",
                Vec2::new(0.0, -42.0),
                gameplay::Interactable::new(Vec2::splat(12.0))
                    .cooldown(Duration::from_secs(3))
                    .option(gameplay::InteractionOption::new("pick", "Pick flower")),
            ),
            (
                "gem",
                Vec2::new(18.0, -30.0),
                gameplay::Interactable::new(Vec2::splat(12.0)).option(
                    gameplay::InteractionOption::new("open_chest", "Open chest")
                        .timed(Duration::from_millis(800))
                        .animation("wave")
                        .sound("chest_creak"),
                ),
            ),
            (
                "gem",
                Vec2::new(-18.0, -30.0),
                gameplay::Interactable::new(Vec2::splat(12.0))
                    .option(
                        gameplay::InteractionOption::new("dig", "Dig")
                            .requires(gameplay::Requirement::HeldItem("tool.hoe".into())),
                    )
                    .priority(1),
            ),
        ];
        for (region, position, interactable) in things {
            let entity = world.spawn_object(Transform2d {
                position,
                ..Transform2d::default()
            })?;
            let mut sprite = Sprite::new(atlas.texture().clone());
            sprite.region = atlas.region(region)?;
            sprite.size = [12.0, 12.0];
            world.set_sprite(entity, sprite)?;
            world.set_layer(entity, 3)?;
            world.insert(entity, interactable)?;
            world.mark_persistent(entity)?;
        }
        let feedback = gameplay::InteractionFeedback::new().with_prompt(world, font, 8.0)?;
        world.insert_resource(feedback);
        Ok(())
    }

    // Q switches between "the tile in front" and "what the mouse is over".
    fn toggle_interaction_mode(&mut self) -> ApplicationResult {
        let player = self.player;
        let world = self.game.world_mut();
        if let Some(interactor) = world.get_mut::<gameplay::Interactor>(player) {
            interactor.mode = match interactor.mode {
                gameplay::TargetMode::Facing => gameplay::TargetMode::Cursor,
                gameplay::TargetMode::Cursor => gameplay::TargetMode::Facing,
            };
            log::info!("Interaction targeting: {:?}", interactor.mode);
        }
        Ok(())
    }

    // Reacts to finished interactions by action name; the gameplay crate
    // only reports them.
    fn handle_interactions(&mut self) -> ApplicationResult {
        let events: Vec<gameplay::InteractionEvent> = self
            .game
            .world()
            .events::<gameplay::InteractionEvent>()?
            .read(&mut self.interaction_cursor)
            .cloned()
            .collect();
        for event in events {
            match event.kind {
                gameplay::InteractionEventKind::Performed => {
                    log::info!("Interaction performed: {}", event.action);
                    match event.action.as_str() {
                        "pick" => {
                            let backpack = gameplay::InventoryRef::backpack(self.player);
                            let world = self.game.world_mut();
                            gameplay::with_registry(world, |world, registry| {
                                let stack = registry.create_stack("food.healing_flower", 1)?;
                                gameplay::with_inventory(world, backpack, |inventory| {
                                    inventory.add(registry, stack)
                                })??;
                                Ok::<_, gameplay::InventoryError>(())
                            })??;
                        }
                        "open_chest" if !self.inventory_mode => self.toggle_inventory()?,
                        _ => {}
                    }
                }
                gameplay::InteractionEventKind::Denied(reason) => {
                    log::info!("Cannot interact: {}", reason.message());
                }
                other => log::info!("Interaction {}: {other:?}", event.action),
            }
        }
        Ok(())
    }

    // Uses the hotbar's active item and logs the effects it reported.
    fn use_flower(&mut self) -> ApplicationResult {
        let player = self.player;
        let world = self.game.world_mut();
        match gameplay::use_active_item(world, player, None) {
            Ok(_) => {
                let effects = world.events::<gameplay::ItemEffectApplied>()?;
                for applied in effects.read(&mut self.item_cursor) {
                    log::info!("Item effect: {:?}", applied.effect);
                }
            }
            Err(error) => log::info!("Cannot use the active item: {error}"),
        }
        Ok(())
    }

    // Turns the menu demo on (HUD plus main menu) or off (all screens closed).
    // Menu keys plus one engine frame. Returns whether the frame ran.
    fn run_ui_frame(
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

    fn draw_scene(&mut self, scene: &mut RenderScene, elapsed: Duration) -> ApplicationResult {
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

// The executable can return different error types in one Result. `()` is the
// success value, while Box<dyn Error> holds any compatible error on the heap.
fn run() -> Result<(), Box<dyn Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .try_init()?;

    // args_os preserves paths that are not valid Unicode; skip the program name.
    let mut args = std::env::args_os().skip(1);
    let config_path = args.next();
    if args.next().is_some() {
        return Err(
            io::Error::new(io::ErrorKind::InvalidInput, "usage: sandbox [config.toml]").into(),
        );
    }
    // An Option is either Some(value) or None; match handles both cases.
    // The ? operator propagates a loading error instead of using defaults.
    let mut config = match config_path {
        Some(path) => EngineConfig::from_file(path)?,
        None => EngineConfig::default(),
    };
    install_player_bindings(&mut config);
    log::info!("Engine configuration: {config:?}");
    let atlas = Atlas::load(config.asset_root.join("sprites.toml"))?;
    let sandbox = Sandbox::new(&atlas, &config.asset_root)?;
    Engine::new(config)?.run_application(sandbox)?;
    Ok(())
}

fn install_player_bindings(config: &mut EngineConfig) {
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

fn main() -> ExitCode {
    // Report errors once at the application boundary and return a failure code.
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    // Time::begin_frame never admits more than this much simulation time at once.
    const MAX_STEP: Duration = Duration::from_millis(250);

    impl Sandbox {
        // Runs the frame schedule for `delta` of simulation time, in chunks
        // because a single Time frame is clamped to MAX_STEP.
        fn update_player_animation(&mut self, delta: Duration, wave: bool) -> ApplicationResult {
            if wave {
                self.game.world().send_event(WaveRequested)?;
            }
            let mut remaining = delta;
            loop {
                let step = remaining.min(MAX_STEP);
                let mut time = Time::new(Instant::now());
                time.begin_frame(Instant::now(), step)?;
                self.game.run_frame_with_time(&mut time)?;
                remaining -= step;
                if remaining.is_zero() {
                    return Ok(());
                }
            }
        }

        fn player_touching(&self) -> bool {
            let collisions = self.player_world().resource::<CollisionWorld>().unwrap();
            !collisions.touching(self.player).is_empty()
        }
    }

    #[test]
    fn bundled_atlas_loads_for_the_sandbox() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let sandbox = Sandbox::new(&atlas, &assets).unwrap();
        assert_eq!(sandbox.sprites[0].region.width, 16);
        assert_eq!(sandbox.sprites[1].region.width, 12);
    }

    #[test]
    fn camera_mode_keeps_the_triangle_in_the_scene() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.camera_mode = true;
        let mut scene = RenderScene::default();
        sandbox.draw_scene(&mut scene, Duration::ZERO).unwrap();

        let mut expected = RenderScene::default();
        expected.set_camera(sandbox.camera.clone());
        expected
            .draw_rectangle(Rectangle {
                position: [80.0, 0.0],
                size: [
                    sandbox.rectangle.size[0] * 160.0,
                    sandbox.rectangle.size[1] * 90.0,
                ],
                rotation: 0.0,
            })
            .unwrap();
        for original in &sandbox.sprites {
            let mut sprite = original.clone();
            sprite.position = [original.position[0] * 160.0, original.position[1] * 90.0];
            sprite.size = [original.size[0] * 160.0, original.size[1] * 90.0];
            expected.draw_sprite(sprite).unwrap();
        }
        let hud = DrawOptions {
            space: RenderSpace::Screen,
            ..DrawOptions::default()
        };
        let bar = Rectangle {
            position: [36.0, 164.0],
            size: [56.0, 10.0],
            rotation: 0.0,
        };
        expected
            .draw_filled_rectangle(bar, [0.1, 0.2, 0.1, 0.8], hud)
            .unwrap();
        expected
            .draw_filled_rectangle(
                Rectangle {
                    position: [30.0, 164.0],
                    size: [42.0, 6.0],
                    rotation: 0.0,
                },
                [0.2, 0.9, 0.3, 1.0],
                hud,
            )
            .unwrap();
        expected
            .draw_rectangle_outline(bar, 1.0, [1.0; 4], hud)
            .unwrap();
        expected
            .draw_line([8.0, 151.0], [64.0, 151.0], 1.0, [1.0; 4], hud)
            .unwrap();
        assert_ne!(scene, expected);
        expected.draw_triangle();
        assert_eq!(scene, expected);
    }

    #[test]
    fn camera_render_mode_toggles_only_with_p() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox
            .update_camera_render_mode(|key| key == KeyCode::KeyG)
            .unwrap();
        assert_eq!(sandbox.camera.render_mode(), CameraRenderMode::PixelPerfect);

        sandbox.camera_mode = true;
        sandbox.set_player_enabled(true).unwrap();
        sandbox
            .update_camera_render_mode(|key| key == KeyCode::KeyG)
            .unwrap();
        assert_eq!(sandbox.camera.render_mode(), CameraRenderMode::PixelPerfect);
        assert!(sandbox.player_enabled);
        sandbox
            .update_camera_render_mode(|key| key == KeyCode::KeyP)
            .unwrap();
        assert_eq!(sandbox.camera.render_mode(), CameraRenderMode::Smooth);
        sandbox
            .update_camera_render_mode(|key| key == KeyCode::KeyP)
            .unwrap();
        assert_eq!(sandbox.camera.render_mode(), CameraRenderMode::PixelPerfect);
    }

    #[test]
    fn tilemap_demo_and_detail_visibility_change_the_scene() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.camera_mode = true;
        let mut original = RenderScene::default();
        sandbox.draw_scene(&mut original, Duration::ZERO).unwrap();
        sandbox.tilemap_mode = true;
        let mut with_tiles = RenderScene::default();
        sandbox.draw_scene(&mut with_tiles, Duration::ZERO).unwrap();
        assert_ne!(original, with_tiles);
        sandbox
            .tilemap
            .set_layer_visible(sandbox.detail_layer, false)
            .unwrap();
        let mut without_detail = RenderScene::default();
        sandbox
            .draw_scene(&mut without_detail, Duration::ZERO)
            .unwrap();
        assert_ne!(with_tiles, without_detail);
    }

    #[test]
    fn bundled_tiled_map_changes_the_scene() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.camera_mode = true;
        let mut original = RenderScene::default();
        sandbox.draw_scene(&mut original, Duration::ZERO).unwrap();
        sandbox.loaded_map = Some(LoadedMap::load_tiled(&sandbox.example_map_path).unwrap());
        sandbox.loaded_map_mode = true;
        let mut loaded = RenderScene::default();
        sandbox.draw_scene(&mut loaded, Duration::ZERO).unwrap();
        assert_ne!(original, loaded);
    }

    #[test]
    fn object_demo_changes_the_scene_and_tracks_its_parent() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.camera_mode = true;
        let mut original = RenderScene::default();
        sandbox.draw_scene(&mut original, Duration::ZERO).unwrap();
        sandbox.object_mode = true;
        let mut with_objects = RenderScene::default();
        sandbox
            .draw_scene(&mut with_objects, Duration::ZERO)
            .unwrap();
        assert_ne!(original, with_objects);
        let mut transform = *sandbox
            .objects
            .get::<Transform2d>(sandbox.object_root)
            .unwrap();
        transform.rotation = std::f32::consts::FRAC_PI_2;
        sandbox
            .objects
            .set_transform(sandbox.object_root, transform)
            .unwrap();
        let mut rotated = RenderScene::default();
        sandbox.draw_scene(&mut rotated, Duration::ZERO).unwrap();
        assert_ne!(with_objects, rotated);
    }

    #[test]
    fn player_moves_and_renders_without_changing_simulation_position() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.camera_mode = true;
        sandbox.set_player_enabled(true).unwrap();
        let input = MovementInput::new(Vec2::X, Vec2::X, false).unwrap();
        sandbox
            .game
            .world_mut()
            .fixed_update_character(sandbox.player, input, Duration::from_secs_f32(1.0 / 60.0))
            .unwrap();
        let before = sandbox
            .player_world()
            .get::<Transform2d>(sandbox.player)
            .unwrap()
            .position;
        assert!(before.x >= 0.49 && before.x <= 0.51);
        let mut moving_scene = RenderScene::default();
        sandbox
            .draw_scene(&mut moving_scene, Duration::ZERO)
            .unwrap();
        sandbox
            .game
            .world_mut()
            .fixed_update_character(
                sandbox.player,
                MovementInput::new(Vec2::ZERO, Vec2::ZERO, false).unwrap(),
                Duration::from_secs_f32(1.0 / 60.0),
            )
            .unwrap();
        let mut stopped_scene = RenderScene::default();
        sandbox
            .draw_scene(&mut stopped_scene, Duration::ZERO)
            .unwrap();
        assert_eq!(moving_scene, stopped_scene);
        assert_eq!(
            sandbox
                .player_world()
                .get::<Transform2d>(sandbox.player)
                .unwrap()
                .position,
            before
        );
        sandbox.set_player_enabled(false).unwrap();
        sandbox.set_player_enabled(true).unwrap();
        assert_eq!(sandbox.character().position(), before);
        assert_eq!(sandbox.character().velocity(), Vec2::ZERO);
    }

    #[test]
    fn player_animation_follows_movement_and_wave_overrides_walking() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.set_player_enabled(true).unwrap();
        assert_eq!(sandbox.animator().base().state(), "idle");
        for _ in 0..10 {
            let input = MovementInput::new(Vec2::X, Vec2::X, false).unwrap();
            sandbox
                .game
                .world_mut()
                .fixed_update_character(sandbox.player, input, Duration::from_secs_f32(1.0 / 60.0))
                .unwrap();
        }
        sandbox
            .update_player_animation(Duration::from_millis(100), false)
            .unwrap();
        assert_eq!(sandbox.animator().base().state(), "walk");
        assert_eq!(sandbox.animator().base().direction(), Direction::Right);

        sandbox
            .update_player_animation(Duration::from_millis(10), true)
            .unwrap();
        assert_eq!(sandbox.animator().base().state(), "wave");
        sandbox
            .update_player_animation(Duration::from_millis(10), false)
            .unwrap();
        assert_eq!(sandbox.animator().base().state(), "wave");
        // The finished wave hands over to idle, and the next update resumes walking.
        sandbox
            .update_player_animation(Duration::from_secs(1), false)
            .unwrap();
        sandbox
            .update_player_animation(Duration::from_millis(10), false)
            .unwrap();
        assert_eq!(sandbox.animator().base().state(), "walk");

        let hat = sandbox
            .player_world()
            .get::<rust_game_engine::AnimationLayers>(sandbox.player)
            .unwrap()
            .entities()[0];
        assert!(sandbox.player_world().world_visible(hat).unwrap());
        sandbox
            .animator_mut()
            .set_layer_enabled("hat", false)
            .unwrap();
        sandbox
            .update_player_animation(Duration::from_millis(10), false)
            .unwrap();
        assert!(!sandbox.player_world().world_visible(hat).unwrap());
    }

    #[test]
    fn collision_demo_stops_the_player_at_the_wall_and_reports_the_trigger() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        sandbox.collision_mode = true;
        sandbox.set_player_enabled(true).unwrap();
        let step = Duration::from_secs_f32(1.0 / 60.0);
        let drive = |sandbox: &mut Sandbox, direction: Vec2, stop_on_contact: bool| {
            let input = MovementInput::new(direction, direction, true).unwrap();
            for _ in 0..240 {
                sandbox
                    .game
                    .world_mut()
                    .fixed_update_character_with_tiles(
                        sandbox.player,
                        input,
                        step,
                        &sandbox.tilemap,
                    )
                    .unwrap();
                sandbox.refresh_collisions().unwrap();
                if stop_on_contact && sandbox.player_touching() {
                    return;
                }
            }
        };
        // The wall's left face is at x = 32 and the collider is 10 wide.
        drive(&mut sandbox, Vec2::X, false);
        assert!((sandbox.character().position().x - 27.0).abs() < 0.01);
        assert!(!sandbox.player_touching());
        drive(&mut sandbox, -Vec2::X, true);
        assert!(
            sandbox.player_touching(),
            "walking left should enter the trigger zone"
        );
    }

    #[test]
    fn scenes_swap_their_entities_while_the_player_persists() {
        let assets = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("assets");
        let atlas = Atlas::load(assets.join("sprites.toml")).unwrap();
        let mut sandbox = Sandbox::new(&atlas, &assets).unwrap();
        let before = sandbox.player_world().entity_count();
        let current = |sandbox: &Sandbox| {
            sandbox
                .player_world()
                .resource::<SceneManager>()
                .unwrap()
                .current()
                .map(|id| id.as_str().to_owned())
        };
        assert_eq!(current(&sandbox).as_deref(), Some(MEADOW));

        sandbox
            .game
            .world_mut()
            .resource_scope::<SceneManager, _>(|world, scenes| scenes.switch_now(world, CAVE))
            .unwrap()
            .unwrap();
        assert_eq!(current(&sandbox).as_deref(), Some(CAVE));
        // The meadow has 4 entities (a cluster with 2 children, plus a flower);
        // the cave has 3 gems.
        assert_eq!(sandbox.player_world().entity_count(), before - 4 + 3);
        assert!(sandbox.player_world().is_alive(sandbox.player));
        assert!(sandbox.player_world().has::<Character>(sandbox.player));

        sandbox.switch_scene().unwrap();
        assert!(
            sandbox
                .player_world()
                .resource::<SceneManager>()
                .unwrap()
                .is_transitioning()
        );
    }

    #[test]
    fn player_bindings_preserve_user_configuration() {
        let mut config = EngineConfig::default();
        install_player_bindings(&mut config);
        assert_eq!(
            config.input.contexts[PLAYER_CONTEXT].actions["up"],
            vec![KeyCode::KeyW]
        );
        config
            .input
            .contexts
            .get_mut(PLAYER_CONTEXT)
            .unwrap()
            .actions
            .insert("up".into(), vec![KeyCode::ArrowUp]);
        install_player_bindings(&mut config);
        assert_eq!(
            config.input.contexts[PLAYER_CONTEXT].actions["up"],
            vec![KeyCode::ArrowUp]
        );
        assert_eq!(
            config
                .input
                .active_contexts
                .iter()
                .filter(|name| *name == PLAYER_CONTEXT)
                .count(),
            1
        );
    }
}
