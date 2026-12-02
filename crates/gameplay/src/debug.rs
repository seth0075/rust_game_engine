//! Optional gameplay-specific developer console commands.

use rust_game_engine::{
    Console, ConsoleError, DebugDraw, DebugDrawError, Grid, RenderScene, Vec2, World,
};

use crate::{
    GameClock, GameState, GameTimeDelta, GameTimeEvent, Interactable, Inventory, NavPath,
    PersistentId, persistent_entities, skip_game_time, with_registry,
};

/// Draws a navigation path through tile centers.
pub fn draw_debug_path(
    draw: DebugDraw,
    scene: &mut RenderScene,
    grid: &Grid,
    path: &NavPath,
    color: [f32; 4],
) -> Result<(), DebugDrawError> {
    let points = path
        .tiles
        .iter()
        .map(|coord| Ok(grid.grid_to_world(*coord)? + grid.tile_size() * 0.5))
        .collect::<Result<Vec<Vec2>, DebugDrawError>>()?;
    draw.path(scene, &points, color)
}

/// Draws the interaction box and its rounded range boundary.
pub fn draw_debug_interactions(
    draw: DebugDraw,
    scene: &mut RenderScene,
    world: &World,
    color: [f32; 4],
) -> Result<(), DebugDrawError> {
    for entity in world.entities() {
        let Some(interactable) = world.get::<Interactable>(entity) else {
            continue;
        };
        let center =
            world.world_transform(entity)?.w_axis.truncate().truncate() + interactable.offset;
        if !center.is_finite()
            || !interactable.size.is_finite()
            || interactable.size.min_element() <= 0.0
            || !interactable.range.is_finite()
            || interactable.range < 0.0
        {
            return Err(DebugDrawError::Invalid("interaction range"));
        }
        let half = interactable.size * 0.5;
        draw.bounds(scene, center - half, center + half, color)?;
        if interactable.range == 0.0 {
            continue;
        }
        let mut points = Vec::with_capacity(37);
        for (corner, base) in [
            (Vec2::new(half.x, half.y), 0.0_f32),
            (Vec2::new(-half.x, half.y), 90.0),
            (Vec2::new(-half.x, -half.y), 180.0),
            (Vec2::new(half.x, -half.y), 270.0),
        ] {
            for step in 0..=8 {
                let angle = (base + step as f32 * 90.0 / 8.0).to_radians();
                points.push(
                    center + corner + Vec2::new(angle.cos(), angle.sin()) * interactable.range,
                );
            }
        }
        points.push(points[0]);
        draw.path(scene, &points, color)?;
    }
    Ok(())
}

/// Registers `grant`, `time_skip`, and `flag` commands. Entities are selected
/// by their game-assigned `PersistentId`; the game must install the relevant resources.
pub fn register_gameplay_debug_commands(console: &mut Console) -> Result<(), ConsoleError> {
    for name in ["grant", "time_skip", "flag"] {
        if console.autocomplete(name).contains(&name) {
            return Err(ConsoleError::Invalid(format!(
                "command {name:?} already exists"
            )));
        }
    }
    console.register("grant", |world, args| {
        if args.len() != 3 {
            return Err("usage: grant <persistent_id> <item_id> <quantity>".into());
        }
        let id = PersistentId::new(&args[0]).map_err(|e| e.to_string())?;
        let entity = *persistent_entities(world)
            .map_err(|e| e.to_string())?
            .get(&id)
            .ok_or_else(|| format!("entity {:?} not found", args[0]))?;
        let quantity = args[2].parse::<u32>().map_err(|_| "invalid quantity")?;
        with_registry(world, |world, registry| {
            let inventory = world
                .get::<Inventory>(entity)
                .ok_or("entity has no inventory")?;
            let mut staged = inventory.clone();
            let stack = registry
                .create_stack(&args[1], quantity)
                .map_err(|e| e.to_string())?;
            if staged
                .add(registry, stack)
                .map_err(|e| e.to_string())?
                .is_some()
            {
                return Err("inventory has insufficient space".to_owned());
            }
            *world
                .get_mut::<Inventory>(entity)
                .ok_or("entity has no inventory")? = staged;
            Ok(format!("granted {quantity} {}", args[1]))
        })
        .map_err(|e| e.to_string())?
    })?;
    console.register("time_skip", |world, args| {
        if args.len() != 1 {
            return Err("usage: time_skip <minutes>".into());
        }
        let minutes = args[0].parse::<u64>().map_err(|_| "invalid minute count")?;
        // Avoid unbounded work: clock advancement emits an event for each minute.
        if minutes > 1440 {
            return Err("at most 1440 minutes per command".into());
        }
        // Check all required resources and arithmetic before changing the real clock.
        let mut clock = world
            .resource_mut::<GameClock>()
            .map_err(|e| e.to_string())?
            .clone();
        let advance = clock.advance_minutes(minutes).map_err(|e| e.to_string())?;
        if !world
            .resource_mut::<GameTimeDelta>()
            .map_err(|e| e.to_string())?
            .can_add_pending(advance.game_delta)
        {
            return Err("game time delta overflow".into());
        }
        drop(
            world
                .resource_mut::<rust_game_engine::Events<GameTimeEvent>>()
                .map_err(|e| e.to_string())?,
        );
        skip_game_time(world, minutes).map_err(|e| e.to_string())?;
        Ok(format!("advanced {minutes} minutes"))
    })?;
    console.register("flag", |world: &mut World, args| {
        if args.len() != 1 {
            return Err("usage: flag <name>".into());
        }
        let state = world.resource::<GameState>().map_err(|e| e.to_string())?;
        Ok(format!("{} = {}", args[0], state.flag(&args[0])))
    })?;
    Ok(())
}
