use std::time::Duration;

use rust_game_engine::{ResourceError, World};
use serde::{Deserialize, Serialize};

use super::SimulationError;

/// One named period in a calendar, such as a season or moon phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarPeriod {
    /// Display name.
    pub name: String,
    /// Days in this period.
    pub days: u32,
}

impl CalendarPeriod {
    /// Creates a calendar period with a positive number of days.
    pub fn new(name: &str, days: u32) -> Result<Self, SimulationError> {
        if name.trim().is_empty() || days == 0 {
            return Err(SimulationError::InvalidCalendar);
        }
        Ok(Self {
            name: name.to_owned(),
            days,
        })
    }
}

/// Calendar periods and starting date used by the game clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calendar {
    periods: Vec<CalendarPeriod>,
    first_day: u64,
}

impl Calendar {
    /// Creates a calendar from an ordered list of periods.
    pub fn new(periods: Vec<CalendarPeriod>) -> Result<Self, SimulationError> {
        if periods.is_empty()
            || periods
                .iter()
                .any(|period| period.name.trim().is_empty() || period.days == 0)
        {
            return Err(SimulationError::InvalidCalendar);
        }
        let total_days = periods.iter().try_fold(0_u64, |total, period| {
            total.checked_add(u64::from(period.days))
        });
        if total_days.is_none_or(|days| days == 0) {
            return Err(SimulationError::InvalidCalendar);
        }
        Ok(Self {
            periods,
            first_day: 1,
        })
    }

    /// A four-season calendar with 28 days per season.
    pub fn four_seasons() -> Self {
        Self::new(
            ["Spring", "Summer", "Autumn", "Winter"]
                .into_iter()
                .map(|name| CalendarPeriod {
                    name: name.to_owned(),
                    days: 28,
                })
                .collect(),
        )
        .expect("the built-in calendar is valid")
    }

    /// Sets the displayed first day number.
    pub fn starting_day(mut self, day: u64) -> Result<Self, SimulationError> {
        if day == 0 {
            return Err(SimulationError::InvalidCalendar);
        }
        self.first_day = day;
        Ok(self)
    }

    /// All configured periods in calendar order.
    pub fn periods(&self) -> &[CalendarPeriod] {
        &self.periods
    }

    /// Total days in the repeating calendar year.
    pub fn days_per_year(&self) -> u64 {
        self.periods
            .iter()
            .map(|period| u64::from(period.days))
            .sum()
    }

    /// Converts the number of elapsed days into year, period and day numbers.
    pub fn date(&self, elapsed_days: u64) -> GameDate {
        let offset = self.first_day - 1 + elapsed_days;
        let days_per_year = self.days_per_year();
        let year = offset / days_per_year + 1;
        let within_year = offset % days_per_year;
        let mut day_in_year = within_year;
        for (index, period) in self.periods.iter().enumerate() {
            if day_in_year < u64::from(period.days) {
                return GameDate {
                    year,
                    period_index: index,
                    period: period.name.clone(),
                    day_of_period: day_in_year + 1,
                    day_of_year: within_year + 1,
                };
            }
            day_in_year -= u64::from(period.days);
        }
        unreachable!("the calendar period lengths cover each day in a year")
    }
}

impl Default for Calendar {
    fn default() -> Self {
        Self::four_seasons()
    }
}

/// A date within the configured calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameDate {
    /// One-based year number.
    pub year: u64,
    /// Zero-based index into the configured period list.
    pub period_index: usize,
    /// Period name (season, chapter, moon, ...).
    pub period: String,
    /// One-based day within this period.
    pub day_of_period: u64,
    /// One-based day within this year.
    pub day_of_year: u64,
}

/// Configures the in-game starting time and progression rate.
#[derive(Debug, Clone)]
pub struct GameClockConfig {
    /// Real time required for one game-world minute.
    pub real_per_game_minute: Duration,
    /// Calendar used for dates and periods.
    pub calendar: Calendar,
    /// Starting hour in 24-hour time.
    pub start_hour: u8,
    /// Starting minute.
    pub start_minute: u8,
}

impl Default for GameClockConfig {
    fn default() -> Self {
        Self {
            real_per_game_minute: Duration::from_secs(1),
            calendar: Calendar::default(),
            start_hour: 6,
            start_minute: 0,
        }
    }
}

/// The game world's clock, independent from engine wall and simulation time.
#[derive(Debug, Clone)]
pub struct GameClock {
    config: GameClockConfig,
    day: u64,
    minute_of_day: u16,
    fractional_real_time: Duration,
    total_minutes: u64,
}

/// Persistent elapsed clock state; calendar and speed come from the game configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameClockSnapshot {
    /// Game-world minutes elapsed since the configured start time.
    pub total_minutes: u64,
    /// Real time accumulated toward the next game minute.
    pub fractional_real_time: Duration,
}

impl GameClock {
    /// Creates a clock, rejecting invalid time scales and clock values.
    pub fn new(config: GameClockConfig) -> Result<Self, SimulationError> {
        if config.real_per_game_minute.is_zero()
            || config.start_hour > 23
            || config.start_minute > 59
        {
            return Err(SimulationError::InvalidClockConfig);
        }
        let minute_of_day = u16::from(config.start_hour) * 60 + u16::from(config.start_minute);
        Ok(Self {
            config,
            day: 1,
            minute_of_day,
            fractional_real_time: Duration::ZERO,
            total_minutes: 0,
        })
    }

    /// The configured calendar.
    pub fn calendar(&self) -> &Calendar {
        &self.config.calendar
    }

    /// Current one-based day since the game began.
    pub fn day(&self) -> u64 {
        self.day
    }

    /// Current hour, in 24-hour time.
    pub fn hour(&self) -> u8 {
        (self.minute_of_day / 60) as u8
    }

    /// Current minute within the hour.
    pub fn minute(&self) -> u8 {
        (self.minute_of_day % 60) as u8
    }

    /// Date within the configured calendar.
    pub fn date(&self) -> GameDate {
        self.config.calendar.date(self.day - 1)
    }

    /// Total elapsed in-game minutes since the clock was created.
    pub fn total_minutes(&self) -> u64 {
        self.total_minutes
    }

    /// Captures the clock without serializing runtime event queues.
    pub fn snapshot(&self) -> GameClockSnapshot {
        GameClockSnapshot {
            total_minutes: self.total_minutes,
            fractional_real_time: self.fractional_real_time,
        }
    }

    /// Restores elapsed time against this clock's existing calendar and speed.
    pub fn restore(&mut self, snapshot: &GameClockSnapshot) -> Result<(), SimulationError> {
        if snapshot.fractional_real_time >= self.config.real_per_game_minute {
            return Err(SimulationError::InvalidClockConfig);
        }
        let start = u128::from(self.config.start_hour) * 60 + u128::from(self.config.start_minute);
        let absolute = start + u128::from(snapshot.total_minutes);
        let day = u64::try_from(absolute / 1440 + 1).map_err(|_| SimulationError::TimeOverflow)?;
        let offset = self
            .config
            .calendar
            .first_day
            .checked_sub(1)
            .and_then(|first| first.checked_add(day - 1))
            .ok_or(SimulationError::TimeOverflow)?;
        if offset / self.config.calendar.days_per_year() == u64::MAX {
            return Err(SimulationError::TimeOverflow);
        }
        self.day = day;
        self.minute_of_day = (absolute % 1440) as u16;
        self.total_minutes = snapshot.total_minutes;
        self.fractional_real_time = snapshot.fractional_real_time;
        Ok(())
    }

    /// Advances the clock using engine simulation time. Returns elapsed
    /// game-world time, which other systems can use for proportional growth.
    pub fn advance(&mut self, engine_delta: Duration) -> Result<ClockAdvance, SimulationError> {
        let available = self
            .fractional_real_time
            .checked_add(engine_delta)
            .ok_or(SimulationError::TimeOverflow)?;
        let period = self.config.real_per_game_minute.as_nanos();
        let elapsed_minutes = available.as_nanos() / period;
        let remainder = available.as_nanos() % period;
        self.fractional_real_time = Duration::new(
            (remainder / 1_000_000_000) as u64,
            (remainder % 1_000_000_000) as u32,
        );
        let elapsed_minutes =
            u64::try_from(elapsed_minutes).map_err(|_| SimulationError::TimeOverflow)?;
        self.advance_minutes(elapsed_minutes)
    }

    /// Advances by exact in-game minutes, useful for sleep, fast-forward and
    /// deterministic tests.
    pub fn advance_minutes(&mut self, minutes: u64) -> Result<ClockAdvance, SimulationError> {
        let end = self
            .total_minutes
            .checked_add(minutes)
            .ok_or(SimulationError::TimeOverflow)?;
        let mut events = Vec::new();
        while self.total_minutes < end {
            let before = self.date();
            let previous_day = self.day;
            let previous_hour = self.hour();
            self.total_minutes += 1;
            self.minute_of_day += 1;
            if self.minute_of_day == 24 * 60 {
                self.minute_of_day = 0;
                self.day = self
                    .day
                    .checked_add(1)
                    .ok_or(SimulationError::TimeOverflow)?;
            }
            events.push(GameTimeEvent::MinuteChanged {
                day: self.day,
                hour: self.hour(),
                minute: self.minute(),
                total_minutes: self.total_minutes,
            });
            if self.hour() != previous_hour || self.day != previous_day {
                events.push(GameTimeEvent::HourChanged {
                    day: self.day,
                    hour: self.hour(),
                });
            }
            if self.day != previous_day {
                events.push(GameTimeEvent::DayChanged {
                    day: self.day,
                    date: self.config.calendar.date(self.day - 1),
                });
                events.push(GameTimeEvent::DailyReset { day: self.day });
            }
            let after = self.date();
            if before.period_index != after.period_index || before.year != after.year {
                events.push(GameTimeEvent::PeriodChanged { date: after });
            }
        }
        let game_seconds = minutes
            .checked_mul(60)
            .ok_or(SimulationError::TimeOverflow)?;
        Ok(ClockAdvance {
            events,
            game_minutes: minutes,
            game_delta: Duration::from_secs(game_seconds),
        })
    }
}

/// Events emitted by advancing the game clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameTimeEvent {
    /// A game-world minute elapsed.
    MinuteChanged {
        /// Current day.
        day: u64,
        /// Current hour.
        hour: u8,
        /// Current minute.
        minute: u8,
        /// Absolute game minute.
        total_minutes: u64,
    },
    /// The game-world hour changed.
    HourChanged {
        /// Current day.
        day: u64,
        /// Current hour.
        hour: u8,
    },
    /// A new day began.
    DayChanged {
        /// New day.
        day: u64,
        /// Date of the new day.
        date: GameDate,
    },
    /// A daily reset boundary; systems can react to this event.
    DailyReset {
        /// New day.
        day: u64,
    },
    /// The calendar period or year changed.
    PeriodChanged {
        /// New calendar date.
        date: GameDate,
    },
}

/// The aggregate result of a clock advancement.
#[derive(Debug)]
pub struct ClockAdvance {
    /// Clock events in occurrence order.
    pub events: Vec<GameTimeEvent>,
    /// Number of game minutes elapsed.
    pub game_minutes: u64,
    /// Simulation duration corresponding to the elapsed game time.
    pub game_delta: Duration,
}

/// The amount of game-world time advanced during the latest clock update.
#[derive(Debug, Clone, Copy, Default)]
pub struct GameTimeDelta {
    /// Simulation duration advanced this frame.
    pub delta: Duration,
    pending: Duration,
}

impl GameTimeDelta {
    /// Whether the pending game-time delta can hold this additional duration.
    pub fn can_add_pending(&self, amount: Duration) -> bool {
        self.pending.checked_add(amount).is_some()
    }

    fn add_pending(&mut self, amount: Duration) -> Result<(), SimulationError> {
        self.pending = self
            .pending
            .checked_add(amount)
            .ok_or(SimulationError::TimeOverflow)?;
        Ok(())
    }
}

/// Advances the clock and sends its typed events.
pub fn tick_game_clock(
    world: &World,
    engine_delta: Duration,
) -> Result<ClockAdvance, SimulationError> {
    let advance = world.resource_mut::<GameClock>()?.advance(engine_delta)?;
    let mut time_delta = world.resource_mut::<GameTimeDelta>()?;
    time_delta.delta = advance
        .game_delta
        .checked_add(time_delta.pending)
        .ok_or(SimulationError::TimeOverflow)?;
    time_delta.pending = Duration::ZERO;
    drop(time_delta);
    for event in &advance.events {
        world.send_event(event.clone())?;
    }
    Ok(advance)
}

/// Advances game time by an exact number of minutes and sends all crossed
/// minute, hour, day and period events.
pub fn skip_game_time(world: &World, minutes: u64) -> Result<ClockAdvance, SimulationError> {
    let advance = world
        .resource_mut::<GameClock>()?
        .advance_minutes(minutes)?;
    {
        world
            .resource_mut::<GameTimeDelta>()?
            .add_pending(advance.game_delta)?;
    }
    for event in &advance.events {
        world.send_event(event.clone())?;
    }
    Ok(advance)
}

/// Reads the absolute game minute from the clock resource.
pub fn current_game_minute(world: &World) -> Result<u64, ResourceError> {
    Ok(world.resource::<GameClock>()?.total_minutes())
}
