use super::{WaveRequested, install_player_bindings};
use rust_game_engine::{
    AnimationEvent, AssetEvent, BuildError, Character, CollisionEvent, CollisionEventKind,
    CompositeAnimator, EngineBuilder, Entity, EntityAnimationEvent, EventCursor, Phase, Plugin,
    Stage, SystemConfig, SystemResult, UiEvent, UiEventKind, World,
};

// Everything specific to this sandbox lives in a plugin, so the engine
// itself stays generic: it adds the wave event and system, the event logger,
// and the player's input bindings.
pub(super) struct SandboxPlugin;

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
