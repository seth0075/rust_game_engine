//! Dialogue graphs, persistent story state, and host-driven scripted sequences.

mod conditions;
mod cutscene;
mod graph;
mod session;
#[cfg(test)]
mod tests;
mod view;

pub use conditions::{Comparison, DialogueCondition, DialogueContext, GameState};
pub use cutscene::{Cutscene, CutsceneCommand, CutsceneHost, CutsceneProgress, CutsceneStatus};
pub use graph::{
    DialogueAction, DialogueChoice, DialogueGraph, DialogueNode, DialogueRegistry,
    DialogueTransition,
};
pub use session::{DialogueEnvironment, DialogueSession, DialogueStep, register_dialogue_screen};
pub use view::{DialogueInput, DialogueView};

/// Errors loading or running dialogue and scripted sequences.
#[derive(Debug, thiserror::Error)]
pub enum DialogueError {
    /// Invalid graph, condition, command, or input.
    #[error("invalid dialogue or cutscene: {0}")]
    Invalid(String),
    /// A named graph was not found.
    #[error("unknown dialogue {0:?}")]
    Unknown(String),
    /// A graph identifier is already registered.
    #[error("dialogue {0:?} already exists")]
    Duplicate(String),
    /// A named character was not found.
    #[error("character {0:?} is not present")]
    CharacterMissing(String),
    /// Dialogue expected an inventory, but none was supplied.
    #[error("dialogue condition needs an inventory")]
    MissingInventory,
    /// Numeric state arithmetic overflowed.
    #[error("game variable overflow")]
    Overflow,
    /// File reading failed.
    #[error("failed to read {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: std::io::Error,
    },
    /// TOML parsing failed.
    #[error("failed to parse {source_name}: {source}")]
    Parse {
        source_name: String,
        #[source]
        source: Box<toml::de::Error>,
    },
    /// A required world resource was not available.
    #[error(transparent)]
    Resource(#[from] rust_game_engine::ResourceError),
    /// The screen could not be opened.
    #[error(transparent)]
    Menu(#[from] rust_game_engine::MenuError),
    /// Building or updating the dialogue UI failed.
    #[error(transparent)]
    Ui(#[from] rust_game_engine::UiError),
    /// World conditions could not be queried.
    #[error(transparent)]
    Simulation(#[from] crate::SimulationError),
    /// A cutscene host reported failure.
    #[error("cutscene host failed: {0}")]
    Host(String),
}
