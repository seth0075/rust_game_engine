use std::collections::BTreeMap;

use rust_game_engine::{Ui, UiId, UiLayout, WidgetEvent, WidgetEventKind};

use super::{SaveError, SaveSlot, SaveStore};

/// User intent emitted by the reusable save selection interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveMenuAction {
    /// Begin a new game; the host decides how to initialize it.
    NewGame,
    /// Load this slot.
    Load(SaveSlot),
    /// Ask the host to confirm overwriting this slot.
    ConfirmSave(SaveSlot),
    /// Ask the host to confirm deleting this slot.
    ConfirmDelete(SaveSlot),
    /// Confirm the pending operation.
    Confirm,
    /// Cancel the pending operation.
    Cancel,
}

/// Widget IDs and actions for a save selection menu.
pub struct SaveMenu {
    root: UiId,
    actions: BTreeMap<UiId, SaveMenuAction>,
}

impl SaveMenu {
    /// Root panel, for placement or removal.
    pub fn root(&self) -> UiId {
        self.root
    }

    /// Translates UI button presses to game-owned actions.
    pub fn handle_events(&self, events: &[WidgetEvent]) -> Vec<SaveMenuAction> {
        events
            .iter()
            .filter(|event| event.kind == WidgetEventKind::Pressed)
            .filter_map(|event| self.actions.get(&event.widget).cloned())
            .collect()
    }
}

/// Builds a save selection panel, including metadata, progress text, and an
/// optional confirmation prompt. The host performs actions after confirmation.
pub fn build_save_menu(
    ui: &mut Ui,
    store: &SaveStore,
    slots: &[SaveSlot],
    progress: &str,
    confirmation: Option<&str>,
) -> Result<SaveMenu, SaveError> {
    let root = ui.add_panel(None, UiLayout::vertical(4.0))?;
    let mut actions = BTreeMap::new();
    ui.add_label(Some(root), "Saved games")?;
    ui.add_label(Some(root), progress)?;
    if let Some(prompt) = confirmation {
        ui.add_label(Some(root), prompt)?;
        actions.insert(
            ui.add_button(Some(root), "Confirm")?,
            SaveMenuAction::Confirm,
        );
        actions.insert(ui.add_button(Some(root), "Cancel")?, SaveMenuAction::Cancel);
        return Ok(SaveMenu { root, actions });
    }
    actions.insert(
        ui.add_button(Some(root), "New game")?,
        SaveMenuAction::NewGame,
    );
    let existing = store.slots()?;
    for slot in slots {
        let row = ui.add_panel(Some(root), UiLayout::horizontal(6.0))?;
        if existing.contains(slot) {
            match store.metadata(slot) {
                Ok(metadata) => {
                    ui.add_label(
                        Some(row),
                        &format!(
                            "{}: {} | {} | {}s | saved {}",
                            slot.as_str(),
                            metadata.name,
                            metadata.location,
                            metadata.play_seconds,
                            metadata.saved_at_unix
                        ),
                    )?;
                    actions.insert(
                        ui.add_button(Some(row), "Load")?,
                        SaveMenuAction::Load(slot.clone()),
                    );
                }
                Err(error) => {
                    ui.add_label(Some(row), &format!("{}: {error}", slot.as_str()))?;
                }
            }
            actions.insert(
                ui.add_button(Some(row), "Delete")?,
                SaveMenuAction::ConfirmDelete(slot.clone()),
            );
        } else {
            ui.add_label(Some(row), &format!("{}: empty", slot.as_str()))?;
        }
        actions.insert(
            ui.add_button(Some(row), "Save")?,
            SaveMenuAction::ConfirmSave(slot.clone()),
        );
    }
    Ok(SaveMenu { root, actions })
}
