use std::collections::{BTreeMap, BTreeSet};

use rust_game_engine::{EventCursor, World};

use super::SimulationError;
use super::clock::GameTimeEvent;

/// Broad weather conditions that games can build on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum Weather {
    /// Clear conditions.
    #[default]
    Clear,
    /// Rain or other liquid precipitation.
    Rain,
    /// Snow or frozen precipitation.
    Snow,
    /// Windy conditions.
    Wind,
    /// Storm conditions.
    Storm,
}

/// Global environmental state for the current game time.
#[derive(Debug, Clone)]
pub struct WorldConditions {
    /// Current global weather.
    pub weather: Weather,
    /// Temperature in degrees Celsius.
    pub temperature_c: f32,
    /// Multiplier applied to lifecycle growth.
    pub growth_multiplier: f32,
    /// Multiplier contributed by current global weather.
    pub weather_growth_multiplier: f32,
    /// Global boolean condition labels, for example `"festival"` or `"indoors"`.
    pub tags: BTreeSet<String>,
}

impl Default for WorldConditions {
    fn default() -> Self {
        Self {
            weather: Weather::Clear,
            temperature_c: 20.0,
            growth_multiplier: 1.0,
            weather_growth_multiplier: 1.0,
            tags: BTreeSet::new(),
        }
    }
}

/// Environmental state scoped to a map or area id.
#[derive(Debug, Clone, Default)]
pub struct MapConditions {
    maps: BTreeMap<String, AreaConditions>,
}

impl MapConditions {
    /// Sets conditions for a named area.
    pub fn set(&mut self, map: &str, conditions: AreaConditions) {
        self.maps.insert(map.to_owned(), conditions);
    }

    /// Gets conditions for a named area.
    pub fn get(&self, map: &str) -> Option<&AreaConditions> {
        self.maps.get(map)
    }

    /// Mutable conditions for a named area, creating defaults if necessary.
    pub fn get_mut(&mut self, map: &str) -> &mut AreaConditions {
        self.maps.entry(map.to_owned()).or_default()
    }
}

/// Weather and gameplay flags for one named area.
#[derive(Debug, Clone)]
pub struct AreaConditions {
    /// Local weather override, if any.
    pub weather: Option<Weather>,
    /// Multiplier applied to lifecycle growth in this area.
    pub growth_multiplier: f32,
    /// Area-specific condition flags.
    pub tags: BTreeSet<String>,
}

impl Default for AreaConditions {
    fn default() -> Self {
        Self {
            weather: None,
            growth_multiplier: 1.0,
            tags: BTreeSet::new(),
        }
    }
}

/// Weighted weather possibilities for a calendar period.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeatherOption {
    /// Weather result.
    pub weather: Weather,
    /// Relative chance; all weights are normalized automatically.
    pub weight: u32,
}

/// Rules selecting each day's weather by calendar period.
#[derive(Debug, Clone, Default)]
pub struct WeatherTable {
    by_period: BTreeMap<String, Vec<WeatherOption>>,
    growth_modifiers: BTreeMap<Weather, f32>,
}

impl WeatherTable {
    /// Sets weighted possibilities for a period name.
    pub fn set(
        &mut self,
        period: &str,
        options: Vec<WeatherOption>,
    ) -> Result<(), SimulationError> {
        if period.trim().is_empty()
            || options.is_empty()
            || options.iter().any(|option| option.weight == 0)
        {
            return Err(SimulationError::InvalidWeatherTable);
        }
        let total = options.iter().try_fold(0_u64, |total, option| {
            total.checked_add(u64::from(option.weight))
        });
        if total.is_none_or(|total| total == 0) {
            return Err(SimulationError::InvalidWeatherTable);
        }
        self.by_period.insert(period.to_owned(), options);
        Ok(())
    }

    /// Weighted possibilities for a period.
    pub fn get(&self, period: &str) -> Option<&[WeatherOption]> {
        self.by_period.get(period).map(Vec::as_slice)
    }

    /// Sets the lifecycle growth multiplier contributed by a weather type.
    pub fn set_growth_modifier(
        &mut self,
        weather: Weather,
        multiplier: f32,
    ) -> Result<(), SimulationError> {
        if !multiplier.is_finite() || multiplier < 0.0 {
            return Err(SimulationError::InvalidGrowthMultiplier);
        }
        self.growth_modifiers.insert(weather, multiplier);
        Ok(())
    }

    fn growth_modifier(&self, weather: Weather) -> f32 {
        self.growth_modifiers.get(&weather).copied().unwrap_or(1.0)
    }
}

/// Seeded deterministic pseudo-random generator for simulation outcomes.
#[derive(Debug, Clone)]
pub struct WorldRng {
    state: u64,
}

impl WorldRng {
    /// Creates a deterministic random source from `seed`.
    pub fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 {
                0x9E37_79B9_7F4A_7C15
            } else {
                seed
            },
        }
    }

    /// Resets the sequence to a given seed.
    pub fn reseed(&mut self, seed: u64) {
        self.state = if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        };
    }

    /// Returns the next deterministic 64-bit value.
    pub fn next_u64(&mut self) -> u64 {
        // Xorshift64* is small, deterministic, and sufficient for game
        // variation; it is not intended for cryptography.
        let mut value = self.state;
        value ^= value >> 12;
        value ^= value << 25;
        value ^= value >> 27;
        self.state = value;
        value.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Returns an integer in `0..upper`, or zero when `upper` is zero.
    pub fn below(&mut self, upper: u64) -> u64 {
        if upper == 0 {
            0
        } else {
            self.next_u64() % upper
        }
    }
}

/// Event sent when a global weather state changes.
#[derive(Debug, Clone, PartialEq)]
pub struct WeatherChanged {
    /// Previous weather.
    pub from: Weather,
    /// New weather.
    pub to: Weather,
    /// The day this weather is active.
    pub day: u64,
    /// Calendar period name.
    pub period: String,
}

/// Evaluates whether a global or area condition flag is active.
pub fn has_condition(world: &World, map: Option<&str>, tag: &str) -> bool {
    if world
        .resource::<WorldConditions>()
        .is_ok_and(|conditions| conditions.tags.contains(tag))
    {
        return true;
    }
    map.is_some_and(|map| {
        world.resource::<MapConditions>().is_ok_and(|conditions| {
            conditions
                .get(map)
                .is_some_and(|area| area.tags.contains(tag))
        })
    })
}

/// Weather effective in one area, using its local override when present.
pub fn weather_for(world: &World, map: Option<&str>) -> Result<Weather, SimulationError> {
    if let Some(map) = map {
        let areas = world.resource::<MapConditions>()?;
        if let Some(weather) = areas.get(map).and_then(|area| area.weather) {
            return Ok(weather);
        }
    }
    Ok(world.resource::<WorldConditions>()?.weather)
}

/// Combined global and area growth multiplier.
pub fn growth_multiplier(world: &World, map: Option<&str>) -> Result<f32, SimulationError> {
    let conditions = world.resource::<WorldConditions>()?;
    let global = conditions.growth_multiplier * conditions.weather_growth_multiplier;
    let local = map
        .and_then(|map| {
            world
                .resource::<MapConditions>()
                .ok()
                .and_then(|areas| areas.get(map).map(|area| area.growth_multiplier))
        })
        .unwrap_or(1.0);
    let multiplier = global * local;
    if !multiplier.is_finite() || multiplier < 0.0 {
        return Err(SimulationError::InvalidGrowthMultiplier);
    }
    Ok(multiplier)
}

/// Chooses and applies weather on each new day using the world's seeded RNG.
pub fn advance_weather(world: &World) -> Result<(), SimulationError> {
    let mut cursor = world.resource_mut::<WeatherCursor>()?;
    let days: Vec<_> = world
        .events::<GameTimeEvent>()?
        .read(&mut cursor.0)
        .filter_map(|event| match event {
            GameTimeEvent::DayChanged { day, date } => Some((*day, date.period.clone())),
            _ => None,
        })
        .collect();
    drop(cursor);
    for (day, period) in days {
        let options = world
            .resource::<WeatherTable>()?
            .get(&period)
            .map(<[_]>::to_vec)
            .unwrap_or_else(|| {
                vec![
                    WeatherOption {
                        weather: Weather::Clear,
                        weight: 5,
                    },
                    WeatherOption {
                        weather: Weather::Rain,
                        weight: 2,
                    },
                    WeatherOption {
                        weather: Weather::Wind,
                        weight: 1,
                    },
                ]
            });
        let total_weight: u64 = options.iter().map(|option| u64::from(option.weight)).sum();
        let mut roll = world.resource_mut::<WorldRng>()?.below(total_weight);
        let mut selected = Weather::Clear;
        for option in options {
            if roll < u64::from(option.weight) {
                selected = option.weather;
                break;
            }
            roll -= u64::from(option.weight);
        }
        let previous = world.resource::<WorldConditions>()?.weather;
        let growth_modifier = world.resource::<WeatherTable>()?.growth_modifier(selected);
        {
            let mut conditions = world.resource_mut::<WorldConditions>()?;
            conditions.weather = selected;
            conditions.weather_growth_multiplier = growth_modifier;
        }
        if previous != selected {
            world.send_event(WeatherChanged {
                from: previous,
                to: selected,
                day,
                period,
            })?;
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
pub(super) struct WeatherCursor(EventCursor<GameTimeEvent>);
