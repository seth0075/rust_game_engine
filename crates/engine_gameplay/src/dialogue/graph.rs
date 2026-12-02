use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::conditions::require_name;
use super::{DialogueCondition, DialogueError};

/// A persistent-state change or game-defined action emitted by dialogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum DialogueAction {
    /// Set a boolean story flag.
    SetFlag { name: String, value: bool },
    /// Set a numeric story variable.
    SetVariable { name: String, value: i64 },
    /// Add to a numeric variable, checking for overflow.
    AddVariable { name: String, value: i64 },
    /// Emit a named action for the host to handle.
    Emit { name: String },
}

impl DialogueAction {
    pub(super) fn validate(&self) -> Result<(), DialogueError> {
        match self {
            Self::SetFlag { name, .. }
            | Self::SetVariable { name, .. }
            | Self::AddVariable { name, .. }
            | Self::Emit { name } => require_name(name),
        }
    }
}

/// A conditional automatic transition. No target ends the dialogue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DialogueTransition {
    /// Condition required to follow this transition.
    pub condition: DialogueCondition,
    /// Destination node, or `None` to end.
    pub target: Option<String>,
}

/// A player choice, displayed only when its condition matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DialogueChoice {
    /// Button text.
    pub text: String,
    /// Condition required for this choice.
    pub condition: DialogueCondition,
    /// Destination node, or `None` to end.
    pub target: Option<String>,
    /// Actions applied when selected.
    #[serde(default)]
    pub actions: Vec<DialogueAction>,
}

/// One line of dialogue and its outgoing choices or transitions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DialogueNode {
    /// Unique node identifier within the graph.
    pub id: String,
    /// Speaker display name, if any.
    pub speaker: Option<String>,
    /// Host-defined portrait identifier, if any.
    pub portrait: Option<String>,
    /// Text shown to the player.
    pub text: String,
    /// Actions applied once when this node is entered.
    #[serde(default)]
    pub actions: Vec<DialogueAction>,
    /// Available choices; filtered by condition at selection time.
    #[serde(default)]
    pub choices: Vec<DialogueChoice>,
    /// First matching transition, used when no choices are available.
    #[serde(default)]
    pub transitions: Vec<DialogueTransition>,
}

/// A named dialogue graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DialogueGraph {
    /// Stable dialogue identifier.
    pub id: String,
    /// Starting node identifier.
    pub start: String,
    /// Nodes in this graph.
    pub nodes: Vec<DialogueNode>,
}

impl DialogueGraph {
    /// Checks identifiers, actions, conditions and all transition targets.
    pub fn validate(&self) -> Result<(), DialogueError> {
        require_name(&self.id)?;
        require_name(&self.start)?;
        let mut ids = BTreeSet::new();
        for node in &self.nodes {
            require_name(&node.id)?;
            if !ids.insert(node.id.as_str()) {
                return Err(DialogueError::Invalid(format!(
                    "duplicate node {:?}",
                    node.id
                )));
            }
            if let Some(speaker) = &node.speaker {
                require_name(speaker)?;
            }
            if let Some(portrait) = &node.portrait {
                require_name(portrait)?;
            }
            for action in &node.actions {
                action.validate()?;
            }
            for choice in &node.choices {
                require_name(&choice.text)?;
                choice.condition.validate()?;
                for action in &choice.actions {
                    action.validate()?;
                }
            }
            for transition in &node.transitions {
                transition.condition.validate()?;
            }
        }
        if !ids.contains(self.start.as_str()) {
            return Err(DialogueError::Invalid(format!(
                "missing start node {:?}",
                self.start
            )));
        }
        for node in &self.nodes {
            for target in node
                .choices
                .iter()
                .filter_map(|choice| choice.target.as_deref())
                .chain(
                    node.transitions
                        .iter()
                        .filter_map(|transition| transition.target.as_deref()),
                )
            {
                if !ids.contains(target) {
                    return Err(DialogueError::Invalid(format!(
                        "unknown dialogue node {target:?}"
                    )));
                }
            }
        }
        Ok(())
    }

    pub(super) fn node(&self, id: &str) -> Option<&DialogueNode> {
        self.nodes.iter().find(|node| node.id == id)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DialogueFile {
    dialogues: Vec<DialogueGraph>,
}

/// Validated dialogue graphs.
#[derive(Debug, Clone, Default)]
pub struct DialogueRegistry(BTreeMap<String, DialogueGraph>);

impl DialogueRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }
    /// Registers a graph.
    pub fn register(&mut self, graph: DialogueGraph) -> Result<(), DialogueError> {
        graph.validate()?;
        if self.0.contains_key(&graph.id) {
            return Err(DialogueError::Duplicate(graph.id));
        }
        self.0.insert(graph.id.clone(), graph);
        Ok(())
    }
    /// Validates and replaces an existing dialogue graph.
    pub fn replace(&mut self, graph: DialogueGraph) -> Result<(), DialogueError> {
        graph.validate()?;
        if !self.0.contains_key(&graph.id) {
            return Err(DialogueError::Invalid(format!(
                "unknown dialogue {:?}",
                graph.id
            )));
        }
        self.0.insert(graph.id.clone(), graph);
        Ok(())
    }
    /// Retrieves a graph.
    pub fn get(&self, id: &str) -> Option<&DialogueGraph> {
        self.0.get(id)
    }
    /// Iterates over graphs in identifier order.
    pub fn iter(&self) -> impl Iterator<Item = &DialogueGraph> {
        self.0.values()
    }
    /// Parses and registers a TOML file atomically.
    pub fn load_toml_str(&mut self, text: &str, source: &str) -> Result<usize, DialogueError> {
        let file: DialogueFile = toml::from_str(text).map_err(|error| DialogueError::Parse {
            source_name: source.to_owned(),
            source: Box::new(error),
        })?;
        let mut staged = self.clone();
        let count = file.dialogues.len();
        for graph in file.dialogues {
            staged.register(graph)?;
        }
        *self = staged;
        Ok(count)
    }
    /// Loads a UTF-8 TOML file.
    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<usize, DialogueError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| DialogueError::Read {
            path: path.display().to_string(),
            source,
        })?;
        self.load_toml_str(&text, &path.display().to_string())
    }
}
