use super::{AiContext, Behavior, BehaviorCondition, NpcError};

/// One daily schedule entry. The entry remains active until a later eligible
/// entry, including across midnight.
#[derive(Debug, Clone)]
pub struct NpcScheduleEntry {
    /// Start minute in the day (0..1440).
    pub start_minute: u16,
    /// Behavior and destination for this activity.
    pub behavior: Behavior,
    /// Additional weather, event, or game-specific conditions.
    pub condition: BehaviorCondition,
    /// Higher priority overrides lower priority entries regardless of time.
    pub priority: i32,
}

/// A reusable daily schedule.
#[derive(Debug, Clone, Default)]
pub struct NpcSchedule {
    entries: Vec<NpcScheduleEntry>,
}

impl NpcSchedule {
    /// Adds a validated entry.
    pub fn add(&mut self, entry: NpcScheduleEntry) -> Result<(), NpcError> {
        if entry.start_minute >= 1440 {
            return Err(NpcError::Invalid("schedule minute"));
        }
        entry.behavior.validate()?;
        self.entries.push(entry);
        Ok(())
    }

    pub(super) fn validate(&self) -> Result<(), NpcError> {
        for entry in &self.entries {
            if entry.start_minute >= 1440 {
                return Err(NpcError::Invalid("schedule minute"));
            }
            entry.behavior.validate()?;
        }
        Ok(())
    }

    /// Selects the highest-priority eligible entry, then the most recent
    /// start time on the repeating daily clock. Equal ties keep insertion order.
    pub fn select(&self, context: &AiContext) -> Result<Option<&NpcScheduleEntry>, NpcError> {
        if context.minute_of_day >= 1440 {
            return Err(NpcError::Invalid("context minute"));
        }
        let mut best: Option<&NpcScheduleEntry> = None;
        for entry in self
            .entries
            .iter()
            .filter(|entry| entry.condition.matches(context))
        {
            let key = |entry: &NpcScheduleEntry| {
                (
                    entry.priority,
                    std::cmp::Reverse((context.minute_of_day + 1440 - entry.start_minute) % 1440),
                )
            };
            if best.is_none_or(|current| key(entry) > key(current)) {
                best = Some(entry);
            }
        }
        Ok(best)
    }
}
