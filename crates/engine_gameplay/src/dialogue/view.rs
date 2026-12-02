use rust_game_engine::{Ui, UiId, UiImage, UiLayout, WidgetEvent, WidgetEventKind};

use super::{DialogueEnvironment, DialogueError, DialogueSession, GameState};

/// A button action returned by a dialogue view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogueInput {
    /// Reveal or advance the current line.
    Advance,
    /// Select a choice's original node index.
    Choice(usize),
}

/// A basic dialogue panel. The host resolves portrait identifiers into images
/// and forwards button actions to the session.
pub struct DialogueView {
    root: UiId,
    speaker: UiId,
    text: UiId,
    advance: UiId,
    buttons: Vec<(usize, UiId)>,
    choices: Vec<(usize, String)>,
    portrait: Option<UiId>,
}

impl DialogueView {
    /// Builds a panel under an existing screen or other parent.
    pub fn new(ui: &mut Ui, parent: Option<UiId>) -> Result<Self, DialogueError> {
        let root = ui.add_panel(parent, UiLayout::vertical(4.0))?;
        let built = (|| {
            let speaker = ui.add_label(Some(root), "")?;
            let text = ui.add_label(Some(root), "")?;
            let advance = ui.add_button(Some(root), "Continue")?;
            Ok::<_, rust_game_engine::UiError>((speaker, text, advance))
        })();
        let (speaker, text, advance) = match built {
            Ok(built) => built,
            Err(error) => {
                ui.remove(root);
                return Err(error.into());
            }
        };
        Ok(Self {
            root,
            speaker,
            text,
            advance,
            buttons: Vec::new(),
            choices: Vec::new(),
            portrait: None,
        })
    }

    /// Root panel, for placement or removal.
    pub fn root(&self) -> UiId {
        self.root
    }

    /// Sets or clears the portrait resolved by the host.
    pub fn set_portrait(
        &mut self,
        ui: &mut Ui,
        image: Option<UiImage>,
        size: [f32; 2],
    ) -> Result<(), DialogueError> {
        if ui.node(self.root).is_none() {
            return Err(rust_game_engine::UiError::UnknownNode(self.root).into());
        }
        if let Some(old) = self.portrait.take() {
            ui.remove(old);
        }
        if let Some(image) = image {
            self.portrait = Some(ui.add_image(Some(self.root), image, size)?);
        }
        Ok(())
    }

    /// Refreshes the line and eligible choice buttons.
    pub fn sync(
        &mut self,
        ui: &mut Ui,
        session: &DialogueSession,
        env: &DialogueEnvironment<'_>,
        state: &GameState,
    ) -> Result<(), DialogueError> {
        if ui.node(self.root).is_none() {
            return Err(rust_game_engine::UiError::UnknownNode(self.root).into());
        }
        let Some(node) = session.node() else {
            ui.set_visible(self.root, false);
            return Ok(());
        };
        let choices: Vec<_> = session
            .choices(env, state)?
            .into_iter()
            .map(|(index, choice)| (index, choice.text.clone()))
            .collect();
        ui.set_visible(self.root, true);
        ui.set_label_text(self.speaker, node.speaker.as_deref().unwrap_or(""))?;
        ui.set_label_text(self.text, session.visible_text())?;
        if choices != self.choices {
            for (_, button) in self.buttons.drain(..) {
                ui.remove(button);
            }
            self.choices.clear();
            for (index, label) in &choices {
                self.buttons
                    .push((*index, ui.add_button(Some(self.root), label)?));
            }
            self.choices = choices;
        }
        ui.set_visible(self.advance, self.choices.is_empty());
        Ok(())
    }

    /// Maps UI button presses to dialogue inputs.
    pub fn handle_events(&self, events: &[WidgetEvent]) -> Vec<DialogueInput> {
        events
            .iter()
            .filter(|event| event.kind == WidgetEventKind::Pressed)
            .filter_map(|event| {
                if event.widget == self.advance && self.choices.is_empty() {
                    Some(DialogueInput::Advance)
                } else {
                    self.buttons
                        .iter()
                        .find(|(_, id)| *id == event.widget)
                        .map(|(index, _)| DialogueInput::Choice(*index))
                }
            })
            .collect()
    }
}
