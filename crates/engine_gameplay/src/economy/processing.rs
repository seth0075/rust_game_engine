use std::collections::{BTreeMap, VecDeque};
use std::path::Path;
use std::time::Duration;

use rust_game_engine::{Component, Entity, World};
use serde::{Deserialize, Serialize};

use crate::inventory::Inventory;
use crate::items::{ItemError, ItemRegistry};

use super::EconomyError;
use super::recipe::{Ingredient, RecipeOutput, apply_outputs};

/// One item conversion performed by a processing station.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessingRecipe {
    /// Stable recipe id.
    pub id: String,
    /// Items consumed when the job starts.
    pub input: Ingredient,
    /// Items produced when the job completes.
    pub output: RecipeOutput,
    /// Required work time in milliseconds.
    pub duration_ms: u64,
}

impl ProcessingRecipe {
    /// Creates a processing recipe.
    pub fn new(id: &str, input: Ingredient, output: RecipeOutput, duration: Duration) -> Self {
        Self {
            id: id.to_owned(),
            input,
            output,
            duration_ms: duration.as_millis().min(u64::MAX as u128) as u64,
        }
    }

    /// The required work time.
    pub fn duration(&self) -> Duration {
        Duration::from_millis(self.duration_ms)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProcessingFile {
    #[serde(default)]
    recipes: Vec<ProcessingRecipe>,
}

/// Processing recipe definitions loaded from TOML or game code.
#[derive(Debug, Clone, Default)]
pub struct ProcessingRegistry {
    recipes: BTreeMap<String, ProcessingRecipe>,
}

impl ProcessingRegistry {
    /// Creates an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Validates and registers one processing recipe.
    pub fn register(&mut self, recipe: ProcessingRecipe) -> Result<(), EconomyError> {
        validate_processing_recipe(&recipe)?;
        if self.recipes.contains_key(&recipe.id) {
            return Err(EconomyError::DuplicateDefinition(recipe.id));
        }
        self.recipes.insert(recipe.id.clone(), recipe);
        Ok(())
    }

    /// Finds a processing recipe.
    pub fn get(&self, id: &str) -> Option<&ProcessingRecipe> {
        self.recipes.get(id)
    }

    /// Iterates over registered processing recipes.
    pub fn iter(&self) -> impl Iterator<Item = &ProcessingRecipe> {
        self.recipes.values()
    }

    /// Checks that every recipe input and output refers to a known item.
    pub fn validate_items(&self, items: &ItemRegistry) -> Result<(), EconomyError> {
        for recipe in self.recipes.values() {
            for item in [&recipe.input.item, &recipe.output.item] {
                if !items.contains(item) {
                    return Err(ItemError::UnknownItem(item.clone()).into());
                }
            }
        }
        Ok(())
    }

    /// Parses and registers a TOML file atomically.
    pub fn load_toml_str(&mut self, text: &str, source: &str) -> Result<usize, EconomyError> {
        let file: ProcessingFile = toml::from_str(text).map_err(|error| EconomyError::Parse {
            source_name: source.to_owned(),
            source: Box::new(error),
        })?;
        let mut staged = self.clone();
        for recipe in file.recipes {
            staged.register(recipe)?;
        }
        let added = staged.recipes.len() - self.recipes.len();
        *self = staged;
        Ok(added)
    }

    /// Reads and registers a TOML processing recipe file atomically.
    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<usize, EconomyError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|source| EconomyError::Read {
            path: path.display().to_string(),
            source,
        })?;
        self.load_toml_str(&text, &path.display().to_string())
    }
}

fn validate_processing_recipe(recipe: &ProcessingRecipe) -> Result<(), EconomyError> {
    if recipe.id.is_empty()
        || !recipe
            .id
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || "._-".contains(ch))
        || recipe.input.item.is_empty()
        || recipe.output.item.is_empty()
        || recipe.input.quantity == 0
        || recipe.output.quantity == 0
        || recipe.duration_ms == 0
    {
        return Err(EconomyError::InvalidDefinition {
            id: recipe.id.clone(),
            reason: "processing recipes need valid ids, positive quantities and a nonzero duration"
                .into(),
        });
    }
    Ok(())
}

/// A queued or active processing job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessingJob {
    recipe: String,
    elapsed: Duration,
    #[serde(skip)]
    blocked_reported: bool,
}

impl ProcessingJob {
    /// Recipe id being processed.
    pub fn recipe(&self) -> &str {
        &self.recipe
    }

    /// Time spent on this job.
    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }
}

/// Input/output inventories and a bounded queue for a processing station.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProcessingStation {
    input: Inventory,
    output: Inventory,
    queue: VecDeque<String>,
    active: Option<ProcessingJob>,
    queue_capacity: usize,
}

impl Component for ProcessingStation {}

impl ProcessingStation {
    /// Checks the invariants needed to restore a saved station.
    pub fn valid_snapshot(&self) -> bool {
        self.queue
            .len()
            .checked_add(usize::from(self.active.is_some()))
            .is_some_and(|count| count <= self.queue_capacity)
            && self.queue.iter().all(|id| !id.trim().is_empty())
            && self
                .active
                .as_ref()
                .is_none_or(|job| !job.recipe.trim().is_empty())
    }
    /// Creates a station with the requested input/output slots and queue size.
    pub fn new(input_slots: usize, output_slots: usize, queue_capacity: usize) -> Self {
        Self {
            input: Inventory::new(input_slots),
            output: Inventory::new(output_slots),
            queue: VecDeque::new(),
            active: None,
            queue_capacity,
        }
    }

    /// Input inventory, for loading ingredients.
    pub fn input(&self) -> &Inventory {
        &self.input
    }

    /// Mutable input inventory, for loading ingredients.
    pub fn input_mut(&mut self) -> &mut Inventory {
        &mut self.input
    }

    /// Output inventory, for collecting completed items.
    pub fn output(&self) -> &Inventory {
        &self.output
    }

    /// Mutable output inventory, for collecting completed items.
    pub fn output_mut(&mut self) -> &mut Inventory {
        &mut self.output
    }

    /// Active job, if any.
    pub fn active(&self) -> Option<&ProcessingJob> {
        self.active.as_ref()
    }

    /// Number of jobs waiting behind the active one.
    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    /// Definition IDs of jobs waiting behind the active job.
    pub fn queued_recipes(&self) -> impl Iterator<Item = &str> {
        self.queue.iter().map(String::as_str)
    }

    /// Maximum number of active and waiting jobs.
    pub fn queue_capacity(&self) -> usize {
        self.queue_capacity
    }

    /// Active job's progress in the range 0.0..=1.0.
    pub fn progress(&self, recipes: &ProcessingRegistry) -> f32 {
        self.active.as_ref().map_or(0.0, |job| {
            let duration = recipes
                .get(&job.recipe)
                .map_or(Duration::ZERO, ProcessingRecipe::duration);
            if duration.is_zero() {
                0.0
            } else {
                (job.elapsed.as_secs_f64() / duration.as_secs_f64()).clamp(0.0, 1.0) as f32
            }
        })
    }
}

/// Enqueues a processing recipe on a station.
pub fn queue_processing(
    world: &mut World,
    station: Entity,
    recipe: &str,
) -> Result<(), EconomyError> {
    if world
        .resource::<ProcessingRegistry>()?
        .get(recipe)
        .is_none()
    {
        return Err(EconomyError::UnknownDefinition(recipe.to_owned()));
    }
    let station =
        world
            .get_mut::<ProcessingStation>(station)
            .ok_or(EconomyError::MissingComponent {
                entity: station,
                component: std::any::type_name::<ProcessingStation>(),
            })?;
    if station.queue.len() + usize::from(station.active.is_some()) >= station.queue_capacity {
        return Err(EconomyError::QueueFull);
    }
    station.queue.push_back(recipe.to_owned());
    Ok(())
}

/// Sent when a queued job begins processing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessingStarted {
    /// Station entity.
    pub station: Entity,
    /// Recipe id.
    pub recipe: String,
}

/// Sent when a processing job completes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessingCompleted {
    /// Station entity.
    pub station: Entity,
    /// Recipe id.
    pub recipe: String,
}

/// Sent once when a completed job cannot fit its output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessingBlocked {
    /// Station entity.
    pub station: Entity,
    /// Recipe id.
    pub recipe: String,
}

#[derive(Default)]
struct ProcessingEvents {
    started: Vec<String>,
    completed: Vec<String>,
    blocked: Vec<String>,
}

/// Advances processing jobs. A blocked job retains its output and retries
/// after the player makes room in the station's output inventory.
pub fn advance_processing(world: &mut World, delta: Duration) -> Result<(), EconomyError> {
    let recipes = world.resource::<ProcessingRegistry>()?.clone();
    let mut stations = Vec::new();
    world.query::<&ProcessingStation>(|entity, _| stations.push(entity))?;
    for entity in stations {
        let events = with_items_and_station(world, entity, &recipes, delta)?;
        for recipe in events.started {
            world.send_event(ProcessingStarted {
                station: entity,
                recipe,
            })?;
        }
        for recipe in events.completed {
            world.send_event(ProcessingCompleted {
                station: entity,
                recipe,
            })?;
        }
        for recipe in events.blocked {
            world.send_event(ProcessingBlocked {
                station: entity,
                recipe,
            })?;
        }
    }
    Ok(())
}

fn with_items_and_station(
    world: &mut World,
    entity: Entity,
    recipes: &ProcessingRegistry,
    delta: Duration,
) -> Result<ProcessingEvents, EconomyError> {
    crate::inventory::with_registry(world, |world, items| {
        let station =
            world
                .get_mut::<ProcessingStation>(entity)
                .ok_or(EconomyError::MissingComponent {
                    entity,
                    component: std::any::type_name::<ProcessingStation>(),
                })?;
        let mut updated = station.clone();
        let events = advance_station(&mut updated, items, recipes, delta)?;
        *station = updated;
        Ok::<_, EconomyError>(events)
    })?
}

fn advance_station(
    station: &mut ProcessingStation,
    items: &crate::items::ItemRegistry,
    recipes: &ProcessingRegistry,
    mut remaining: Duration,
) -> Result<ProcessingEvents, EconomyError> {
    let mut events = ProcessingEvents::default();
    loop {
        if station.active.is_none() {
            let Some(id) = station.queue.front() else {
                break;
            };
            let recipe = recipes
                .get(id)
                .ok_or_else(|| EconomyError::UnknownDefinition(id.clone()))?;
            if !station
                .input
                .contains(&recipe.input.item, recipe.input.quantity)
            {
                break;
            }
            let mut input = station.input.clone();
            input.remove_item(&recipe.input.item, recipe.input.quantity)?;
            station.input = input;
            let id = station.queue.pop_front().expect("front was checked");
            station.active = Some(ProcessingJob {
                recipe: id.clone(),
                elapsed: Duration::ZERO,
                blocked_reported: false,
            });
            events.started.push(id);
        }

        let job = station.active.as_mut().expect("job was started");
        let recipe = recipes
            .get(&job.recipe)
            .ok_or_else(|| EconomyError::UnknownDefinition(job.recipe.clone()))?;
        let needed = recipe.duration().saturating_sub(job.elapsed);
        let step = needed.min(remaining);
        job.elapsed += step;
        remaining = remaining.saturating_sub(step);
        if job.elapsed < recipe.duration() {
            break;
        }

        let mut output = station.output.clone();
        match apply_outputs(&mut output, items, std::slice::from_ref(&recipe.output)) {
            Ok(_) => {
                let id = job.recipe.clone();
                station.output = output;
                station.active = None;
                events.completed.push(id);
                if remaining.is_zero() {
                    break;
                }
            }
            Err(EconomyError::Inventory(_)) => {
                if !job.blocked_reported {
                    events.blocked.push(job.recipe.clone());
                    job.blocked_reported = true;
                }
                break;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(events)
}
