use std::time::Duration;

use rust_game_engine::{ScreenOptions, ScreenTransition, Screens, World};

use super::{
    DialogueAction, DialogueChoice, DialogueContext, DialogueError, DialogueGraph, DialogueNode,
    GameState,
};
use crate::Inventory;

/// Read-only game data used during a dialogue step.
pub struct DialogueEnvironment<'a> {
    /// World containing clock, environmental conditions and NPCs.
    pub world: &'a World,
    /// Inventory used by conditions.
    pub inventory: Option<&'a Inventory>,
    /// Map used by world conditions.
    pub map: Option<&'a str>,
}

/// What happened when dialogue advanced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogueStep {
    /// The current line was immediately revealed.
    Revealed,
    /// A new node was entered.
    Advanced,
    /// The dialogue ended.
    Ended,
}

/// An active dialogue with typewriter state and optional modal screen.
#[derive(Debug)]
pub struct DialogueSession {
    graph: DialogueGraph,
    node: Option<String>,
    speed: f64,
    revealed: f64,
    emitted: Vec<String>,
    modal: Option<String>,
}

/// Registers an empty, modal dialogue screen. Build a [`super::DialogueView`]
/// beneath its root after the screens system has opened it.
pub fn register_dialogue_screen(screens: &mut Screens, id: &str) -> Result<(), DialogueError> {
    super::conditions::require_name(id)?;
    screens.register(
        id,
        ScreenOptions {
            modal: true,
            closable: false,
            transition: ScreenTransition::None,
            ..ScreenOptions::default()
        },
        |_| Ok(()),
    )?;
    Ok(())
}

impl DialogueSession {
    /// Starts a graph and optionally opens an already-registered modal screen.
    /// The screen must not already be open; the caller owns its UI contents.
    pub fn start(
        graph: &DialogueGraph,
        state: &mut GameState,
        screens: &mut Screens,
        modal: Option<&str>,
        characters_per_second: f64,
    ) -> Result<Self, DialogueError> {
        graph.validate()?;
        if !characters_per_second.is_finite() || characters_per_second <= 0.0 {
            return Err(DialogueError::Invalid(
                "typewriter speed must be finite and positive".into(),
            ));
        }
        let start = graph.node(&graph.start).expect("validated start node");
        let mut staged = state.clone();
        let mut emitted = Vec::new();
        apply_actions(&mut staged, &mut emitted, &start.actions)?;
        if let Some(id) = modal {
            if screens.is_open(id) {
                return Err(DialogueError::Invalid(
                    "dialogue screen is already open".into(),
                ));
            }
            screens.push(id)?;
        }
        *state = staged;
        Ok(Self {
            graph: graph.clone(),
            node: Some(graph.start.clone()),
            speed: characters_per_second,
            revealed: 0.0,
            emitted,
            modal: modal.map(str::to_owned),
        })
    }

    /// Current node, or `None` after ending.
    pub fn node(&self) -> Option<&DialogueNode> {
        self.node.as_ref().and_then(|id| self.graph.node(id))
    }

    /// Whether the dialogue has ended.
    pub fn is_finished(&self) -> bool {
        self.node.is_none()
    }

    /// Advances the typewriter using real or game time chosen by the caller.
    pub fn tick(&mut self, elapsed: Duration) {
        if let Some(node) = self.node() {
            let count = node.text.chars().count() as f64;
            self.revealed = (self.revealed + self.speed * elapsed.as_secs_f64()).min(count);
        }
    }

    /// Current visible prefix, cut only at UTF-8 character boundaries.
    pub fn visible_text(&self) -> &str {
        let Some(node) = self.node() else {
            return "";
        };
        let index = self.revealed as usize;
        let end = node
            .text
            .char_indices()
            .nth(index)
            .map_or(node.text.len(), |(offset, _)| offset);
        &node.text[..end]
    }

    /// Whether the current line has fully appeared.
    pub fn fully_revealed(&self) -> bool {
        self.node()
            .is_some_and(|node| self.revealed >= node.text.chars().count() as f64)
    }

    /// Eligible choices, including their original indices. Choices are only
    /// offered after the typewriter has revealed the complete line.
    pub fn choices<'a>(
        &'a self,
        env: &DialogueEnvironment<'_>,
        state: &GameState,
    ) -> Result<Vec<(usize, &'a DialogueChoice)>, DialogueError> {
        let Some(node) = self.node() else {
            return Ok(Vec::new());
        };
        if !self.fully_revealed() {
            return Ok(Vec::new());
        }
        let context = DialogueContext {
            world: env.world,
            state,
            inventory: env.inventory,
            map: env.map,
        };
        let mut available = Vec::new();
        for (index, choice) in node.choices.iter().enumerate() {
            if choice.condition.evaluate(&context)? {
                available.push((index, choice));
            }
        }
        Ok(available)
    }

    /// Reveals the current line or follows the first matching transition.
    pub fn advance(
        &mut self,
        env: &DialogueEnvironment<'_>,
        state: &mut GameState,
        screens: &mut Screens,
    ) -> Result<DialogueStep, DialogueError> {
        let node = self
            .node()
            .ok_or_else(|| DialogueError::Invalid("dialogue has ended".into()))?;
        if !self.fully_revealed() {
            self.revealed = node.text.chars().count() as f64;
            return Ok(DialogueStep::Revealed);
        }
        if !self.choices(env, state)?.is_empty() {
            return Err(DialogueError::Invalid(
                "a dialogue choice is required".into(),
            ));
        }
        let context = DialogueContext {
            world: env.world,
            state,
            inventory: env.inventory,
            map: env.map,
        };
        let mut target = None;
        for transition in &node.transitions {
            if transition.condition.evaluate(&context)? {
                target = transition.target.clone();
                break;
            }
        }
        self.enter(target, &[], state, screens)
    }

    /// Selects an eligible original choice index.
    pub fn choose(
        &mut self,
        index: usize,
        env: &DialogueEnvironment<'_>,
        state: &mut GameState,
        screens: &mut Screens,
    ) -> Result<DialogueStep, DialogueError> {
        let choice = self
            .choices(env, state)?
            .into_iter()
            .find(|(i, _)| *i == index)
            .map(|(_, choice)| choice.clone())
            .ok_or_else(|| DialogueError::Invalid("choice is unavailable".into()))?;
        self.enter(choice.target, &choice.actions, state, screens)
    }

    fn enter(
        &mut self,
        target: Option<String>,
        actions: &[DialogueAction],
        state: &mut GameState,
        screens: &mut Screens,
    ) -> Result<DialogueStep, DialogueError> {
        let mut staged = state.clone();
        let mut emitted = Vec::new();
        apply_actions(&mut staged, &mut emitted, actions)?;
        if let Some(id) = &target {
            let node = self
                .graph
                .node(id)
                .ok_or_else(|| DialogueError::Invalid(format!("unknown dialogue node {id:?}")))?;
            apply_actions(&mut staged, &mut emitted, &node.actions)?;
        }
        *state = staged;
        self.emitted.extend(emitted);
        self.node = target;
        self.revealed = 0.0;
        if self.node.is_none() {
            self.close_screen(screens);
            Ok(DialogueStep::Ended)
        } else {
            Ok(DialogueStep::Advanced)
        }
    }

    /// Ends early and releases the dialogue screen.
    pub fn cancel(&mut self, screens: &mut Screens) {
        self.node = None;
        self.close_screen(screens);
    }

    fn close_screen(&mut self, screens: &mut Screens) {
        if let Some(id) = self.modal.take() {
            screens.close(id.as_str());
        }
    }

    /// Takes game-defined actions emitted since the last call.
    pub fn take_actions(&mut self) -> Vec<String> {
        std::mem::take(&mut self.emitted)
    }
}

fn apply_actions(
    state: &mut GameState,
    emitted: &mut Vec<String>,
    actions: &[DialogueAction],
) -> Result<(), DialogueError> {
    for action in actions {
        match action {
            DialogueAction::SetFlag { name, value } => state.set_flag(name, *value)?,
            DialogueAction::SetVariable { name, value } => state.set_variable(name, *value)?,
            DialogueAction::AddVariable { name, value } => {
                let result = state
                    .variable(name)
                    .checked_add(*value)
                    .ok_or(DialogueError::Overflow)?;
                state.set_variable(name, result)?;
            }
            DialogueAction::Emit { name } => emitted.push(name.clone()),
        }
    }
    Ok(())
}
