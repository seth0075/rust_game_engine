use rust_game_engine::{Component, Entity, World};

use super::DailyResetCursor;
use super::SimulationError;
use super::clock::{GameClock, GameTimeDelta, GameTimeEvent};
use super::environment::WorldRng;
use crate::world_objects::{WorldObject, WorldObjectError, trigger_object};

/// A custom event emitted when a scheduled game-world event becomes due.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledWorldEvent {
    /// Application-defined identifier.
    pub id: String,
    /// Application-defined data.
    pub payload: String,
    /// Scheduled game minute that became due.
    pub due_minute: u64,
    /// Number of repeat intervals due in the same update.
    pub occurrences: u64,
}

#[derive(Debug, Clone)]
enum ScheduledAction {
    Emit(String),
    TransitionObject { entity: Entity, trigger: String },
}

#[derive(Debug, Clone)]
struct ScheduleEntry {
    id: String,
    due_minute: u64,
    repeat_minutes: Option<u64>,
    action: ScheduledAction,
}

/// Game-time events waiting to be dispatched.
#[derive(Debug, Default)]
pub struct WorldSchedule {
    entries: Vec<ScheduleEntry>,
}

impl WorldSchedule {
    /// Number of pending one-shot and repeating entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether there are no pending entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Schedules an application event after a number of in-game minutes.
pub fn schedule_event(
    world: &World,
    id: &str,
    payload: &str,
    after_minutes: u64,
    repeat_every: Option<u64>,
) -> Result<(), SimulationError> {
    if id.trim().is_empty()
        || after_minutes == 0
        || repeat_every.is_some_and(|minutes| minutes == 0)
    {
        return Err(SimulationError::InvalidSchedule);
    }
    let now = world.resource::<GameClock>()?.total_minutes();
    let due_minute = now
        .checked_add(after_minutes)
        .ok_or(SimulationError::TimeOverflow)?;
    world
        .resource_mut::<WorldSchedule>()?
        .entries
        .push(ScheduleEntry {
            id: id.to_owned(),
            due_minute,
            repeat_minutes: repeat_every,
            action: ScheduledAction::Emit(payload.to_owned()),
        });
    Ok(())
}

/// Schedules an object's interaction transition after a number of game
/// minutes.
pub fn schedule_object_transition(
    world: &World,
    entity: Entity,
    trigger: &str,
    after_minutes: u64,
) -> Result<(), SimulationError> {
    if trigger.trim().is_empty() || after_minutes == 0 {
        return Err(SimulationError::InvalidSchedule);
    }
    let object = world
        .get::<WorldObject>(entity)
        .ok_or(WorldObjectError::NotAnObject(entity))?;
    let _ = object;
    let due_minute = world
        .resource::<GameClock>()?
        .total_minutes()
        .checked_add(after_minutes)
        .ok_or(SimulationError::TimeOverflow)?;
    world
        .resource_mut::<WorldSchedule>()?
        .entries
        .push(ScheduleEntry {
            id: format!("object:{}", entity.index()),
            due_minute,
            repeat_minutes: None,
            action: ScheduledAction::TransitionObject {
                entity,
                trigger: trigger.to_owned(),
            },
        });
    Ok(())
}

/// Marks an object's state to restore at each new day.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyReset {
    /// State to restore.
    pub state: String,
}

impl Component for DailyReset {}

/// Sent after a daily-reset state has been restored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyResetApplied {
    /// Reset entity.
    pub entity: Entity,
    /// State now applied.
    pub state: String,
}

/// A resource generator that adds `quantity` of `item` to an entity inventory
/// every `interval_minutes` of game time.
#[derive(Debug, Clone)]
pub struct PeriodicResourceGenerator {
    /// Item definition id.
    pub item: String,
    /// Quantity produced each interval.
    pub quantity: u32,
    /// Game-world minutes between production.
    pub interval_minutes: u64,
    elapsed_minutes: u64,
    pending: u64,
}

impl Component for PeriodicResourceGenerator {}

impl PeriodicResourceGenerator {
    /// Creates a periodic generator, rejecting zero quantities or durations.
    pub fn new(item: &str, quantity: u32, interval_minutes: u64) -> Result<Self, SimulationError> {
        if item.trim().is_empty() || quantity == 0 || interval_minutes == 0 {
            return Err(SimulationError::InvalidSchedule);
        }
        Ok(Self {
            item: item.to_owned(),
            quantity,
            interval_minutes,
            elapsed_minutes: 0,
            pending: 0,
        })
    }

    /// Quantity that has accrued but could not yet fit into the inventory.
    pub fn pending(&self) -> u64 {
        self.pending
    }
}

/// Advances scheduled events, delayed object transitions, daily resets and
/// periodic resource generators.
pub fn advance_world_schedule(world: &mut World) -> Result<(), SimulationError> {
    let now = world.resource::<GameClock>()?.total_minutes();
    let due = {
        let mut schedule = world.resource_mut::<WorldSchedule>()?;
        let mut due = Vec::new();
        let mut future = Vec::new();
        for mut entry in std::mem::take(&mut schedule.entries) {
            if entry.due_minute > now {
                future.push(entry);
                continue;
            }
            if let Some(repeat) = entry.repeat_minutes {
                let occurrences = (now - entry.due_minute) / repeat + 1;
                due.push((entry.clone(), occurrences));
                entry.due_minute = entry
                    .due_minute
                    .checked_add(
                        repeat
                            .checked_mul(occurrences)
                            .ok_or(SimulationError::TimeOverflow)?,
                    )
                    .ok_or(SimulationError::TimeOverflow)?;
                future.push(entry);
            } else {
                due.push((entry, 1));
            }
        }
        schedule.entries = future;
        due
    };
    for (entry, occurrences) in due {
        match entry.action {
            ScheduledAction::Emit(payload) => {
                world.send_event(ScheduledWorldEvent {
                    id: entry.id,
                    payload,
                    due_minute: entry.due_minute,
                    occurrences,
                })?;
            }
            ScheduledAction::TransitionObject { entity, trigger } => {
                if world.is_alive(entity) {
                    let _ = trigger_object(world, entity, &trigger)?;
                }
            }
        }
    }
    apply_daily_resets(world)?;
    advance_generators(world)?;
    Ok(())
}

fn apply_daily_resets(world: &mut World) -> Result<(), SimulationError> {
    let mut cursor = world.resource_mut::<DailyResetCursor>()?;
    let days: Vec<_> = world
        .events::<GameTimeEvent>()?
        .read(&mut cursor.0)
        .filter_map(|event| match event {
            GameTimeEvent::DailyReset { day } => Some(*day),
            _ => None,
        })
        .collect();
    drop(cursor);
    if days.is_empty() {
        return Ok(());
    }
    let mut entities = Vec::new();
    world.query::<(&DailyReset, &WorldObject)>(|entity, (reset, _)| {
        entities.push((entity, reset.state.clone()));
    })?;
    for (entity, state) in entities {
        if let Some(object) = world.get_mut::<WorldObject>(entity)
            && object.state != state
        {
            object.state = state.clone();
            world.send_event(DailyResetApplied { entity, state })?;
        }
    }
    Ok(())
}

fn advance_generators(world: &mut World) -> Result<(), SimulationError> {
    let delta = world.resource::<GameTimeDelta>()?.delta;
    let elapsed = delta.as_secs() / 60;
    let mut entities = Vec::new();
    world.query::<&PeriodicResourceGenerator>(|entity, _| entities.push(entity))?;
    for entity in entities {
        let mut generator = world
            .get::<PeriodicResourceGenerator>(entity)
            .cloned()
            .ok_or(SimulationError::MissingComponent {
                entity,
                component: std::any::type_name::<PeriodicResourceGenerator>(),
            })?;
        generator.elapsed_minutes = generator
            .elapsed_minutes
            .checked_add(elapsed)
            .ok_or(SimulationError::TimeOverflow)?;
        let intervals = generator.elapsed_minutes / generator.interval_minutes;
        generator.elapsed_minutes %= generator.interval_minutes;
        let produced = intervals
            .checked_mul(u64::from(generator.quantity))
            .and_then(|amount| amount.checked_add(generator.pending))
            .ok_or(SimulationError::TimeOverflow)?;
        let mut pending = produced;
        if pending > 0 {
            let result = crate::inventory::with_registry(world, |world, items| {
                crate::inventory::with_inventory(
                    world,
                    crate::inventory::InventoryRef::backpack(entity),
                    |inventory| {
                        let definition = items.get(&generator.item).ok_or_else(|| {
                            crate::items::ItemError::UnknownItem(generator.item.clone())
                        })?;
                        let mut remaining = pending;
                        let mut accepted = 0_u64;
                        while remaining > 0 {
                            let quantity = remaining.min(u64::from(definition.max_stack)) as u32;
                            let stack = items.create_stack(&generator.item, quantity)?;
                            match inventory.add(items, stack)? {
                                Some(leftover) => {
                                    accepted += u64::from(quantity - leftover.quantity());
                                    break;
                                }
                                None => {
                                    accepted += u64::from(quantity);
                                    remaining -= u64::from(quantity);
                                }
                            }
                        }
                        Ok::<_, SimulationError>(accepted)
                    },
                )?
            })??;
            pending = pending.saturating_sub(result);
        }
        generator.pending = pending;
        *world.get_mut::<PeriodicResourceGenerator>(entity).ok_or(
            SimulationError::MissingComponent {
                entity,
                component: std::any::type_name::<PeriodicResourceGenerator>(),
            },
        )? = generator;
    }
    Ok(())
}

/// Elapsed in-game minutes since an area was last simulated.
pub fn unloaded_area_elapsed(last_simulated: u64, now: u64) -> u64 {
    now.saturating_sub(last_simulated)
}

/// Seeds the simulation RNG from the configured seed.
pub fn seed_world_rng(world: &World, seed: u64) -> Result<(), SimulationError> {
    world.resource_mut::<WorldRng>()?.reseed(seed);
    Ok(())
}
