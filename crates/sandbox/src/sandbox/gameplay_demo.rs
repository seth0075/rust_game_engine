use super::Sandbox;
use rust_game_engine::{
    Anchor, ApplicationResult, Atlas, Entity, FontId, Game, GridCoord, Placement, Sprite,
    Transform2d, Vec2,
};
use std::{error::Error, path::Path, time::Duration};

impl Sandbox {
    // Gives the player a backpack, worn-item slots and a hotbar, spawns a
    // chest, and builds the (initially hidden) inventory panels.
    pub(super) fn build_inventory_demo(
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
    pub(super) fn toggle_inventory(&mut self) -> ApplicationResult {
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
    pub(super) fn build_interaction_demo(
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
        let crystal = world.spawn_object(Transform2d {
            position: Vec2::new(40.0, -32.0),
            ..Transform2d::default()
        })?;
        let mut sprite = Sprite::new(atlas.texture().clone());
        sprite.region = atlas.region("flower")?;
        sprite.size = [16.0, 16.0];
        world.set_sprite(crystal, sprite)?;
        world.set_layer(crystal, 3)?;
        world.insert(
            crystal,
            gameplay::Lifecycle::new("demo.crystal").on_map("meadow"),
        )?;
        world.mark_persistent(crystal)?;
        let feedback = gameplay::InteractionFeedback::new().with_prompt(world, font, 8.0)?;
        world.insert_resource(feedback);
        Ok(())
    }

    // Q switches between "the tile in front" and "what the mouse is over".
    pub(super) fn toggle_interaction_mode(&mut self) -> ApplicationResult {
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
    pub(super) fn handle_interactions(&mut self) -> ApplicationResult {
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
    pub(super) fn use_flower(&mut self) -> ApplicationResult {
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
}
