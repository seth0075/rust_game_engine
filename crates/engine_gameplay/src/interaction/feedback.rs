//! Showing what can be interacted with: a highlight on the target and a
//! prompt on screen.

use rust_game_engine::{
    Anchor, Entity, FontId, Placement, Sprite, TextStyle, Ui, UiContent, UiEdges, UiId,
    UiInputMode, UiNode, UiText, World,
};

use super::InteractionError;
use super::component::{Interactable, InteractionConfig, Interactor};
use super::execution::active_summary;
use super::targeting::{Availability, InteractionTarget};

// What the feedback should currently show.
struct Wanted {
    entity: Option<Entity>,
    tint: [f32; 3],
    text: String,
}

// A tint applied to a sprite, remembered so it can be undone.
#[derive(Clone, Copy)]
struct Highlighted {
    entity: Entity,
    original: [f32; 3],
    applied: [f32; 3],
}

struct Prompt {
    node: UiId,
    shown: String,
}

/// Highlights the interaction target and shows a prompt for it.
///
/// Insert one as a world resource (the plugin adds a highlight-only one). It
/// follows the first [`Interactor`] in the world. Highlights tint the target's
/// sprite; a sprite tint can only darken, so the default colors are a warm
/// yellow for "ready" and a dim red for "unavailable".
pub struct InteractionFeedback {
    /// Sprite tint for a target that can be used.
    pub ready_tint: [f32; 3],
    /// Sprite tint for a target that cannot be used right now.
    pub denied_tint: [f32; 3],
    prompt: Option<Prompt>,
    highlighted: Option<Highlighted>,
}

impl Default for InteractionFeedback {
    fn default() -> Self {
        Self::new()
    }
}

impl InteractionFeedback {
    /// Highlights only; call [`with_prompt`](Self::with_prompt) to add text.
    pub fn new() -> Self {
        Self {
            ready_tint: [1.0, 0.95, 0.5],
            denied_tint: [1.0, 0.45, 0.45],
            prompt: None,
            highlighted: None,
        }
    }

    /// Creates the prompt label in the world's [`Ui`], hidden until needed.
    pub fn with_prompt(
        mut self,
        world: &World,
        font: FontId,
        font_size: f32,
    ) -> Result<Self, InteractionError> {
        let mut ui = world.resource_mut::<Ui>()?;
        let node = ui.add(
            None,
            UiNode::new()
                .with_placement(Placement::anchored(
                    Anchor::BOTTOM,
                    Anchor::BOTTOM,
                    [0.0, -40.0],
                ))
                .with_padding(UiEdges::all(3.0))
                .with_background([0.05, 0.05, 0.12, 0.85])
                .with_input(UiInputMode::Ignore)
                .with_text(UiText::new("", TextStyle::new(font, font_size).crisp()))
                .hidden(),
        )?;
        self.prompt = Some(Prompt {
            node,
            shown: String::new(),
        });
        Ok(self)
    }

    /// The prompt text currently shown (empty when hidden or when there is
    /// no prompt label).
    pub fn prompt_text(&self) -> &str {
        self.prompt.as_ref().map_or("", |prompt| &prompt.shown)
    }

    /// The entity whose sprite is currently tinted.
    pub fn highlighted(&self) -> Option<Entity> {
        self.highlighted.map(|highlight| highlight.entity)
    }

    fn apply(&mut self, world: &mut World, wanted: &Wanted) -> Result<(), InteractionError> {
        // Undo the old highlight when the target changed.
        if let Some(highlight) = self.highlighted
            && Some(highlight.entity) != wanted.entity
        {
            if let Some(sprite) = world.get_mut::<Sprite>(highlight.entity) {
                sprite.tint = highlight.original;
            }
            self.highlighted = None;
        }
        if let Some(entity) = wanted.entity {
            match &mut self.highlighted {
                Some(highlight) => {
                    if highlight.applied != wanted.tint
                        && let Some(sprite) = world.get_mut::<Sprite>(entity)
                    {
                        sprite.tint = wanted.tint;
                        highlight.applied = wanted.tint;
                    }
                }
                None => {
                    if let Some(sprite) = world.get_mut::<Sprite>(entity) {
                        self.highlighted = Some(Highlighted {
                            entity,
                            original: sprite.tint,
                            applied: wanted.tint,
                        });
                        sprite.tint = wanted.tint;
                    }
                }
            }
        }

        // Only touch the UI node when the text changed.
        if let Some(prompt) = &mut self.prompt
            && prompt.shown != wanted.text
        {
            let mut ui = world.resource_mut::<Ui>()?;
            if let Some(node) = ui.node_mut(prompt.node)
                && let UiContent::Text(text) = &mut node.content
            {
                text.content = wanted.text.clone();
            }
            ui.set_visible(prompt.node, !wanted.text.is_empty());
            prompt.shown = wanted.text.clone();
        }
        Ok(())
    }
}

// A readable name for a key: `KeyR` becomes `R`.
fn key_label(config: &InteractionConfig) -> String {
    let name = format!("{:?}", config.key);
    name.strip_prefix("Key")
        .or_else(|| name.strip_prefix("Digit"))
        .unwrap_or(&name)
        .to_owned()
}

fn describe(world: &World, actor: Entity, feedback: &InteractionFeedback) -> Wanted {
    if let Some((target, prompt, progress)) = active_summary(world, actor) {
        return Wanted {
            entity: Some(target),
            tint: feedback.ready_tint,
            text: format!("{prompt}... {}%", (progress * 100.0) as u32),
        };
    }
    let current = world
        .get::<InteractionTarget>(actor)
        .and_then(|target| target.current.clone());
    match current {
        Some((entity, Availability::Ready(index))) => {
            let config = world
                .resource::<InteractionConfig>()
                .map(|config| InteractionConfig::clone(&config))
                .unwrap_or_default();
            let prompt = world
                .get::<Interactable>(entity)
                .and_then(|interactable| interactable.options.get(index))
                .map_or("Interact", |option| option.prompt.as_str());
            Wanted {
                entity: Some(entity),
                tint: feedback.ready_tint,
                text: format!("[{}] {prompt}", key_label(&config)),
            }
        }
        Some((entity, Availability::Denied(reason))) => Wanted {
            entity: Some(entity),
            tint: feedback.denied_tint,
            text: reason.message(),
        },
        None => Wanted {
            entity: None,
            tint: feedback.ready_tint,
            text: String::new(),
        },
    }
}

/// Updates the highlight and prompt for the first interactor.
pub(super) fn feedback_system(world: &mut World) -> Result<(), InteractionError> {
    if !world.has_resource::<InteractionFeedback>() {
        return Ok(());
    }
    let mut viewer: Option<Entity> = None;
    world.query::<&Interactor>(|entity, _| {
        if viewer.is_none_or(|current| entity < current) {
            viewer = Some(entity);
        }
    })?;
    world.resource_scope::<InteractionFeedback, _>(|world, feedback| {
        let wanted = match viewer {
            Some(actor) => describe(world, actor, feedback),
            None => Wanted {
                entity: None,
                tint: feedback.ready_tint,
                text: String::new(),
            },
        };
        feedback.apply(world, &wanted)
    })??;
    Ok(())
}
