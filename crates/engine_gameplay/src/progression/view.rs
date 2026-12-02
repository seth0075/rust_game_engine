use rust_game_engine::{Ui, UiId, UiLayout};

use super::{CollectionBook, Objective, ProgressError, QuestJournal, QuestState};

/// Builds a snapshot of the quest journal. The host displays and refreshes it.
pub fn build_quest_view(ui: &mut Ui, journal: &QuestJournal) -> Result<UiId, ProgressError> {
    let root = ui.add_panel(None, UiLayout::vertical(4.0))?;
    ui.add_label(Some(root), "Quest journal")?;
    for (definition, state, progress) in journal.iter() {
        if state == QuestState::Inactive {
            continue;
        }
        ui.add_label(Some(root), &format!("{} - {state:?}", definition.title))?;
        for (objective, value) in definition.objectives.iter().zip(progress) {
            let description = match objective {
                Objective::Collect { item, .. } => format!("Collect {item}"),
                Objective::Interact { action, .. } => format!("Interact: {action}"),
                Objective::Location { map, location } => format!("Visit {map}: {location}"),
                Objective::Custom { event, .. } => event.clone(),
            };
            ui.add_label(
                Some(root),
                &format!("{description}: {value}/{}", objective.goal()),
            )?;
        }
    }
    Ok(root)
}

/// Builds a snapshot of collection progress. The host displays and refreshes it.
pub fn build_collection_view(ui: &mut Ui, book: &CollectionBook) -> Result<UiId, ProgressError> {
    let root = ui.add_panel(None, UiLayout::vertical(4.0))?;
    ui.add_label(Some(root), "Collections")?;
    for (definition, discovered, claimed) in book.iter() {
        ui.add_label(
            Some(root),
            &format!(
                "{}: {}/{}{}",
                definition.title,
                discovered.len(),
                definition.entries.len(),
                if claimed { " (reward claimed)" } else { "" }
            ),
        )?;
        for entry in &definition.entries {
            ui.add_label(
                Some(root),
                &format!(
                    "{}: {}",
                    entry,
                    if discovered.contains(entry) {
                        "Discovered"
                    } else {
                        "Undiscovered"
                    }
                ),
            )?;
        }
    }
    Ok(root)
}
