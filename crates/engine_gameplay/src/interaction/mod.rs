//! World interaction: finding what a character can interact with, running
//! (possibly timed) interactions, and showing feedback for them.
//!
//! The flow each frame is:
//!
//! 1. Input turns the interact key (or a click, in cursor mode) into an
//!    [`InteractionRequest`].
//! 2. Targeting updates every [`Interactor`]'s [`InteractionTarget`].
//! 3. Execution validates requests, runs timed interactions and sends
//!    [`InteractionEvent`]s. Game code reacts to `Performed` events by action
//!    name, so this crate never needs to know what "open a chest" means.
//! 4. Feedback highlights the target and updates the prompt.

mod component;
mod execution;
mod feedback;
mod targeting;
#[cfg(test)]
mod tests;

use rust_game_engine::{
    BuildError, EcsError, EngineBuilder, EventCursor, Input, MouseButton, ObjectError, Phase,
    Plugin, ResourceError, Stage, SystemConfig, SystemResult, Time, UiError, World,
};

pub use component::{
    Interactable, InteractionConfig, InteractionCursor, InteractionOption, Interactor, Requirement,
    SightBlockers, TargetMode,
};
pub use execution::{
    InteractionAnimation, InteractionCancel, InteractionEvent, InteractionEventKind,
    InteractionRequest, InteractionSound, InterruptReason, cancel_interaction,
    interaction_progress, request_interaction,
};
pub use feedback::InteractionFeedback;
pub use targeting::{
    Availability, Denied, InteractionTarget, check_interaction, facing_direction, facing_tile,
    find_target,
};

/// Everything that can go wrong while interacting.
#[derive(Debug, thiserror::Error)]
pub enum InteractionError {
    /// An entity or component operation failed.
    #[error(transparent)]
    Ecs(#[from] EcsError),
    /// A required resource is missing or already borrowed.
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// An entity's transform could not be resolved.
    #[error(transparent)]
    Object(#[from] ObjectError),
    /// Building or changing a UI node failed.
    #[error(transparent)]
    Ui(#[from] UiError),
}

/// Adds interaction components, events and systems.
pub struct InteractionPlugin;

// Turns the interact key and clicks into requests.
fn input_system(world: &mut World) -> SystemResult {
    let Ok(input) = world.resource::<Input>() else {
        // No input resource (for example in a headless test): nothing to do.
        return Ok(());
    };
    let key = world
        .resource::<InteractionConfig>()
        .map_or(InteractionConfig::default().key, |config| config.key);
    let pressed = !input.keyboard_blocked() && input.key_pressed(key);
    let clicked = !input.pointer_blocked() && input.mouse_pressed(MouseButton::Left);
    drop(input);
    if !pressed && !clicked {
        return Ok(());
    }
    let mut requests = Vec::new();
    world.query::<&Interactor>(|actor, interactor| {
        let by_click = clicked && interactor.mode == TargetMode::Cursor;
        if pressed || by_click {
            requests.push(actor);
        }
    })?;
    for actor in requests {
        request_interaction(world, actor, None)?;
    }
    Ok(())
}

impl Plugin for InteractionPlugin {
    fn name(&self) -> &str {
        "interaction"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder
            .insert_resource(InteractionConfig::default())
            .insert_resource(InteractionCursor::default())
            .insert_resource(SightBlockers::new())
            .insert_resource(InteractionFeedback::new())
            .register_event::<InteractionRequest>()
            .register_event::<InteractionCancel>()
            .register_event::<InteractionEvent>()
            .register_event::<InteractionAnimation>()
            .register_event::<InteractionSound>();
        builder
            .add_system(
                Phase::Frame,
                SystemConfig::new("interaction_input", input_system).stage(Stage::PreUpdate),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new("interaction_targets", |world: &mut World| -> SystemResult {
                    Ok(targeting::update_targets(world)?)
                })
                .stage(Stage::Update),
            )?;
        // `move` hands the cursors to the closure, which keeps them between runs.
        let mut requests = EventCursor::<InteractionRequest>::new();
        let mut cancels = EventCursor::<InteractionCancel>::new();
        builder
            .add_system(
                Phase::Frame,
                SystemConfig::new(
                    "interaction_execute",
                    move |world: &mut World| -> SystemResult {
                        let asked: Vec<_> = world
                            .events::<InteractionRequest>()?
                            .read(&mut requests)
                            .copied()
                            .collect();
                        let stopped: Vec<_> = world
                            .events::<InteractionCancel>()?
                            .read(&mut cancels)
                            .copied()
                            .collect();
                        let delta = world
                            .resource::<Time>()
                            .map(|time| time.delta())
                            .unwrap_or_default();
                        Ok(execution::step(world, delta, &asked, &stopped)?)
                    },
                )
                .stage(Stage::Update)
                .after("interaction_targets"),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new(
                    "interaction_feedback",
                    |world: &mut World| -> SystemResult { Ok(feedback::feedback_system(world)?) },
                )
                .stage(Stage::PostUpdate),
            )?;
        Ok(())
    }
}
