//! Opt-in NPC definitions, decision making, and game-time schedules.

mod behavior;
mod definition;
mod runtime;
mod schedule;
#[cfg(test)]
mod tests;

pub use behavior::{
    AiContext, Behavior, BehaviorCondition, BehaviorNode, BehaviorTransition, NpcTarget,
    TreeOutcome, choose_target, evaluate_tree,
};
pub use definition::{
    AiParameters, Npc, NpcDefinition, NpcRegistry, NpcSave, restore_npc, save_npc, spawn_npc,
};
pub use runtime::{NpcBrain, NpcTick, NpcUpdate, update_npc};
pub use schedule::{NpcSchedule, NpcScheduleEntry};

/// Errors creating or updating NPCs.
#[derive(Debug, thiserror::Error)]
pub enum NpcError {
    /// Definition, schedule, or parameters are invalid.
    #[error("invalid NPC configuration: {0}")]
    Invalid(&'static str),
    /// A named NPC definition was not registered.
    #[error("unknown NPC definition {0:?}")]
    Unknown(String),
    /// A definition has already been registered.
    #[error("NPC definition {0:?} already exists")]
    Duplicate(String),
    /// The stable character id is already present in this world.
    #[error("NPC {0:?} is already spawned in this world")]
    AlreadySpawned(String),
    /// A required component is absent.
    #[error("NPC entity {entity:?} is missing {component}")]
    Missing {
        entity: rust_game_engine::Entity,
        component: &'static str,
    },
    /// An entity operation failed.
    #[error(transparent)]
    Ecs(#[from] rust_game_engine::EcsError),
    /// An object or sprite operation failed.
    #[error(transparent)]
    Object(#[from] rust_game_engine::ObjectError),
    /// Movement failed.
    #[error(transparent)]
    Movement(#[from] rust_game_engine::MovementError),
    /// Animation failed.
    #[error(transparent)]
    Animation(#[from] rust_game_engine::AnimationError),
    /// Navigation failed.
    #[error(transparent)]
    Navigation(#[from] crate::NavError),
    /// Interaction request failed.
    #[error(transparent)]
    Interaction(#[from] crate::InteractionError),
    /// A world simulation resource or operation failed.
    #[error(transparent)]
    Simulation(#[from] crate::SimulationError),
    /// An ECS resource is absent or already borrowed.
    #[error(transparent)]
    Resource(#[from] rust_game_engine::ResourceError),
}
