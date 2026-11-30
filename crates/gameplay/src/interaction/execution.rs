//! Interaction requests, validation, timed interactions and the events they
//! produce.

use std::time::Duration;

use rust_game_engine::{Component, CompositeAnimator, Entity, Vec2, World};

use super::InteractionError;
use super::component::{Interactable, InteractionConfig, InteractionOption};
use super::targeting::{InteractionTarget, check_interaction, facing_direction, position};

/// Asks for `actor` to interact. With no `target`, the actor's current
/// [`InteractionTarget`] is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractionRequest {
    /// Who wants to interact.
    pub actor: Entity,
    /// What to interact with, or `None` for the current target.
    pub target: Option<Entity>,
}

/// Asks for the actor's running timed interaction to stop. Ignored when the
/// interaction is not interruptible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InteractionCancel {
    /// Who is cancelling.
    pub actor: Entity,
}

/// Why a timed interaction stopped early.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterruptReason {
    /// The actor moved away from where it started.
    Moved,
    /// An [`InteractionCancel`] was received.
    Cancelled,
    /// The target no longer exists.
    TargetLost,
}

/// What happened in an [`InteractionEvent`].
#[derive(Debug, Clone, PartialEq)]
pub enum InteractionEventKind {
    /// A timed interaction began.
    Started,
    /// The interaction finished; gameplay code should apply its effect.
    Performed,
    /// A timed interaction stopped before finishing.
    Interrupted(InterruptReason),
    /// The request was refused.
    Denied(super::Denied),
}

/// The result of an interaction request. Match on `action` to react.
#[derive(Debug, Clone, PartialEq)]
pub struct InteractionEvent {
    /// Who interacted.
    pub actor: Entity,
    /// What they interacted with, if anything.
    pub target: Option<Entity>,
    /// The option's action name, or empty when none was chosen.
    pub action: String,
    /// What happened.
    pub kind: InteractionEventKind,
}

/// An interaction asked for an animation on the actor. The engine also tries
/// to play it on the actor's animator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractionAnimation {
    /// The animated actor.
    pub actor: Entity,
    /// The animation state name.
    pub name: String,
}

/// An interaction finished and wants a sound. The engine has no audio
/// backend yet, so a game plays the sound itself when it reads this event.
#[derive(Debug, Clone, PartialEq)]
pub struct InteractionSound {
    /// The sound name from the option.
    pub name: String,
    /// Where it happened, for positional audio.
    pub position: Vec2,
}

// How long an interactable stays unavailable. Counted down by `step`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Cooldown(pub(super) Duration);

impl Component for Cooldown {}

// A timed interaction in progress, stored on the actor.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ActiveInteraction {
    target: Entity,
    option: InteractionOption,
    elapsed: Duration,
    // Where the actor stood when it began, to notice it walking away.
    origin: Vec2,
}

impl Component for ActiveInteraction {}

/// Sends an [`InteractionRequest`].
pub fn request_interaction(
    world: &World,
    actor: Entity,
    target: Option<Entity>,
) -> Result<(), InteractionError> {
    world.send_event(InteractionRequest { actor, target })?;
    Ok(())
}

/// Sends an [`InteractionCancel`].
pub fn cancel_interaction(world: &World, actor: Entity) -> Result<(), InteractionError> {
    world.send_event(InteractionCancel { actor })?;
    Ok(())
}

/// How far (0 to 1) the actor's timed interaction has progressed, or `None`
/// when it is not in one.
pub fn interaction_progress(world: &World, actor: Entity) -> Option<f32> {
    let active = world.get::<ActiveInteraction>(actor)?;
    let total = active.option.duration.as_secs_f32();
    Some((active.elapsed.as_secs_f32() / total).clamp(0.0, 1.0))
}

/// The prompt text and fraction done for an actor's running interaction.
pub(super) fn active_summary(world: &World, actor: Entity) -> Option<(Entity, String, f32)> {
    let active = world.get::<ActiveInteraction>(actor)?;
    let progress = interaction_progress(world, actor)?;
    Some((active.target, active.option.prompt.clone(), progress))
}

fn send_denied(
    world: &World,
    actor: Entity,
    target: Option<Entity>,
    reason: super::Denied,
) -> Result<(), InteractionError> {
    // Name the action that would have run, to help gameplay code react.
    let action = target
        .and_then(|target| world.get::<Interactable>(target))
        .and_then(|interactable| interactable.options.first())
        .map(|option| option.action.clone())
        .unwrap_or_default();
    world.send_event(InteractionEvent {
        actor,
        target,
        action,
        kind: InteractionEventKind::Denied(reason),
    })?;
    Ok(())
}

fn play_animation(world: &mut World, actor: Entity, name: &str) -> Result<(), InteractionError> {
    world.send_event(InteractionAnimation {
        actor,
        name: name.to_owned(),
    })?;
    let facing = facing_direction(world, actor);
    if let Some(animator) = world.get_mut::<CompositeAnimator>(actor) {
        // An animator without this state just keeps what it is playing.
        let _ = animator.base_mut().play(name, facing);
    }
    Ok(())
}

fn perform(
    world: &mut World,
    actor: Entity,
    target: Entity,
    option: &InteractionOption,
) -> Result<(), InteractionError> {
    world.send_event(InteractionEvent {
        actor,
        target: Some(target),
        action: option.action.clone(),
        kind: InteractionEventKind::Performed,
    })?;
    if let Some(name) = &option.sound {
        let at = position(world, target).or_else(|_| position(world, actor))?;
        world.send_event(InteractionSound {
            name: name.clone(),
            position: at,
        })?;
    }
    let cooldown = world
        .get::<Interactable>(target)
        .map_or(Duration::ZERO, |interactable| interactable.cooldown);
    if !cooldown.is_zero() {
        world.insert(target, Cooldown(cooldown))?;
    }
    Ok(())
}

fn interrupt(
    world: &mut World,
    actor: Entity,
    active: &ActiveInteraction,
    reason: InterruptReason,
) -> Result<(), InteractionError> {
    world.remove::<ActiveInteraction>(actor)?;
    world.send_event(InteractionEvent {
        actor,
        target: Some(active.target),
        action: active.option.action.clone(),
        kind: InteractionEventKind::Interrupted(reason),
    })?;
    Ok(())
}

fn begin(
    world: &mut World,
    actor: Entity,
    target: Entity,
    index: usize,
) -> Result<(), InteractionError> {
    let Some(option) = world
        .get::<Interactable>(target)
        .and_then(|interactable| interactable.options.get(index))
        .cloned()
    else {
        return Ok(());
    };
    if let Some(name) = &option.animation {
        play_animation(world, actor, name)?;
    }
    if option.duration.is_zero() {
        return perform(world, actor, target, &option);
    }
    let origin = position(world, actor)?;
    world.send_event(InteractionEvent {
        actor,
        target: Some(target),
        action: option.action.clone(),
        kind: InteractionEventKind::Started,
    })?;
    world.insert(
        actor,
        ActiveInteraction {
            target,
            option,
            elapsed: Duration::ZERO,
            origin,
        },
    )?;
    Ok(())
}

/// Advances cooldowns and timed interactions by `delta`, then handles this
/// frame's cancels and requests.
pub(super) fn step(
    world: &mut World,
    delta: Duration,
    requests: &[InteractionRequest],
    cancels: &[InteractionCancel],
) -> Result<(), InteractionError> {
    let mut expired = Vec::new();
    world.query_mut::<&mut Cooldown>(|entity, cooldown| {
        cooldown.0 = cooldown.0.saturating_sub(delta);
        if cooldown.0.is_zero() {
            expired.push(entity);
        }
    })?;
    for entity in expired {
        world.remove::<Cooldown>(entity)?;
    }

    for cancel in cancels {
        if let Some(active) = world.get::<ActiveInteraction>(cancel.actor).cloned()
            && active.option.interruptible
        {
            interrupt(world, cancel.actor, &active, InterruptReason::Cancelled)?;
        }
    }

    let interrupt_distance = world
        .resource::<InteractionConfig>()
        .map_or(InteractionConfig::default().interrupt_distance, |config| {
            config.interrupt_distance
        });
    let mut running = Vec::new();
    world.query::<&ActiveInteraction>(|actor, _| running.push(actor))?;
    for actor in running {
        let Some(mut active) = world.get::<ActiveInteraction>(actor).cloned() else {
            continue;
        };
        if !world.is_alive(active.target) {
            interrupt(world, actor, &active, InterruptReason::TargetLost)?;
            continue;
        }
        if active.option.interruptible
            && position(world, actor)?.distance(active.origin) > interrupt_distance
        {
            interrupt(world, actor, &active, InterruptReason::Moved)?;
            continue;
        }
        active.elapsed += delta;
        if active.elapsed >= active.option.duration {
            world.remove::<ActiveInteraction>(actor)?;
            perform(world, actor, active.target, &active.option)?;
        } else {
            world.insert(actor, active)?;
        }
    }

    for request in requests {
        if !world.is_alive(request.actor) {
            continue;
        }
        let target = request.target.or_else(|| {
            world
                .get::<InteractionTarget>(request.actor)
                .and_then(InteractionTarget::entity)
        });
        let Some(target) = target else {
            send_denied(world, request.actor, None, super::Denied::NoTarget)?;
            continue;
        };
        match check_interaction(world, request.actor, target) {
            Ok(index) => begin(world, request.actor, target, index)?,
            Err(reason) => send_denied(world, request.actor, Some(target), reason)?,
        }
    }
    Ok(())
}
