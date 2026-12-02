//! In-game clock, calendar, scheduled simulation, environment and generic
//! entity lifecycles.

mod clock;
mod environment;
mod lifecycle;
mod schedule;
#[cfg(test)]
mod tests;

use rust_game_engine::{
    BuildError, EngineBuilder, EventCursor, Phase, Plugin, ResourceError, Stage, SystemConfig,
    SystemResult, Time, World,
};

pub use clock::{
    Calendar, CalendarPeriod, ClockAdvance, GameClock, GameClockConfig, GameClockSnapshot,
    GameDate, GameTimeDelta, GameTimeEvent, current_game_minute, skip_game_time, tick_game_clock,
};
pub use environment::{
    AreaConditions, MapConditions, Weather, WeatherChanged, WeatherOption, WeatherTable,
    WorldConditions, WorldRng, advance_weather, growth_multiplier, has_condition, weather_for,
};
pub use lifecycle::{
    Lifecycle, LifecycleDefinition, LifecycleRegistry, LifecycleStageChanged,
    LifecycleStageDefinition, advance_lifecycles,
};
pub use schedule::{
    DailyReset, DailyResetApplied, PeriodicResourceGenerator, ScheduledWorldEvent, WorldSchedule,
    advance_world_schedule, schedule_event, schedule_object_transition, seed_world_rng,
    unloaded_area_elapsed,
};

#[derive(Debug, Default)]
struct DailyResetCursor(EventCursor<GameTimeEvent>);

/// Errors while configuring or advancing world simulation.
#[derive(Debug, thiserror::Error)]
pub enum SimulationError {
    /// Invalid clock configuration.
    #[error("invalid game clock configuration")]
    InvalidClockConfig,
    /// Calendar periods must be named and have positive lengths.
    #[error("calendar needs named periods with positive day counts")]
    InvalidCalendar,
    /// Invalid scheduled event data.
    #[error("scheduled events need a non-empty id and positive delay/repeat interval")]
    InvalidSchedule,
    /// Invalid weighted weather choices.
    #[error("weather choices need a period, at least one option and positive weights")]
    InvalidWeatherTable,
    /// Growth multipliers cannot be negative or non-finite.
    #[error("growth multipliers must be finite and nonnegative")]
    InvalidGrowthMultiplier,
    /// Lifecycle id or stage definitions failed validation.
    #[error("invalid lifecycle definition {0:?}")]
    InvalidLifecycle(String),
    /// A lifecycle delta was negative or non-finite.
    #[error("lifecycle delta must be finite and nonnegative")]
    InvalidLifecycleDelta,
    /// A definition is unknown.
    #[error("unknown simulation definition {0:?}")]
    UnknownDefinition(String),
    /// A definition id was already registered.
    #[error("simulation definition {0:?} already exists")]
    DuplicateDefinition(String),
    /// A sprite region could not be resolved.
    #[error("unknown lifecycle sprite {}:{}", .0.atlas, .0.region)]
    UnknownSprite(crate::SpriteRef),
    /// A required component is absent.
    #[error("entity {entity:?} is missing component {component}")]
    MissingComponent {
        /// Entity being accessed.
        entity: rust_game_engine::Entity,
        /// Missing component name.
        component: &'static str,
    },
    /// A clock or generation accumulator exceeded its range.
    #[error("world simulation time overflowed")]
    TimeOverflow,
    /// An inventory operation failed.
    #[error(transparent)]
    Inventory(Box<crate::InventoryError>),
    /// An item definition or stack operation failed.
    #[error(transparent)]
    Item(#[from] crate::ItemError),
    /// A world-object state transition failed.
    #[error(transparent)]
    Object(#[from] crate::WorldObjectError),
    /// An ECS operation failed.
    #[error(transparent)]
    Ecs(#[from] rust_game_engine::EcsError),
    /// An entity object or transform operation failed.
    #[error(transparent)]
    EngineObject(#[from] rust_game_engine::ObjectError),
    /// A resource was missing or borrowed elsewhere.
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// A sprite operation failed.
    #[error(transparent)]
    Sprite(#[from] rust_game_engine::SpriteError),
}

impl From<crate::InventoryError> for SimulationError {
    fn from(error: crate::InventoryError) -> Self {
        Self::Inventory(Box::new(error))
    }
}

/// Installs the game clock, calendar, schedule, environment and lifecycle
/// resources and systems.
pub struct WorldSimulationPlugin {
    clock: GameClock,
    lifecycles: LifecycleRegistry,
    weather: WeatherTable,
    seed: u64,
}

impl WorldSimulationPlugin {
    /// Creates simulation support with an in-game clock, lifecycle
    /// definitions, weighted weather and deterministic random seed.
    pub fn new(
        clock: GameClockConfig,
        lifecycles: LifecycleRegistry,
        weather: WeatherTable,
        seed: u64,
    ) -> Result<Self, SimulationError> {
        Ok(Self {
            clock: GameClock::new(clock)?,
            lifecycles,
            weather,
            seed,
        })
    }
}

impl Plugin for WorldSimulationPlugin {
    fn name(&self) -> &str {
        "world_simulation"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        builder
            .insert_resource(self.clock.clone())
            .insert_resource(GameTimeDelta::default())
            .insert_resource(WorldSchedule::default())
            .insert_resource(WorldConditions::default())
            .insert_resource(MapConditions::default())
            .insert_resource(self.weather.clone())
            .insert_resource(WorldRng::new(self.seed))
            .insert_resource(self.lifecycles.clone())
            .insert_resource(DailyResetCursor::default())
            .insert_resource(environment::WeatherCursor::default())
            .register_event::<GameTimeEvent>()
            .register_event::<ScheduledWorldEvent>()
            .register_event::<DailyResetApplied>()
            .register_event::<WeatherChanged>()
            .register_event::<LifecycleStageChanged>()
            .add_system(
                Phase::Frame,
                SystemConfig::new("game_clock", |world: &mut World| -> SystemResult {
                    let delta = world
                        .resource::<Time>()
                        .map_or(std::time::Duration::ZERO, |time| time.delta());
                    tick_game_clock(world, delta)?;
                    Ok(())
                })
                .stage(Stage::Update),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new("world_weather", |world: &mut World| -> SystemResult {
                    Ok(advance_weather(world)?)
                })
                .stage(Stage::Update)
                .after("game_clock"),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new("world_schedule", |world: &mut World| -> SystemResult {
                    Ok(advance_world_schedule(world)?)
                })
                .stage(Stage::Update)
                .after("game_clock"),
            )?
            .add_system(
                Phase::Frame,
                SystemConfig::new("world_lifecycles", |world: &mut World| -> SystemResult {
                    let minutes = world
                        .resource::<GameTimeDelta>()
                        .map_or(0.0, |delta| delta.delta.as_secs_f64() / 60.0);
                    Ok(advance_lifecycles(world, minutes)?)
                })
                .stage(Stage::Update)
                .after("world_weather"),
            )?;
        Ok(())
    }
}
