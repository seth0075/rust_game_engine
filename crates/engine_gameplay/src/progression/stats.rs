use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Duration;

use super::{ProgressError, valid_id};

/// Additive and multiplicative changes to a statistic. Additions are applied
/// first, then multipliers; `None` means the modifier does not expire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatModifier {
    /// Unique source identifier within this statistic.
    pub id: String,
    /// Amount added to the current value.
    pub additive: f64,
    /// Multiplier applied after additions; must be nonnegative.
    pub multiplier: f64,
    /// Remaining duration, or permanent.
    pub remaining: Option<Duration>,
}

/// Base, current, and clamped effective value of one statistic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stat {
    base: f64,
    current: f64,
    min: f64,
    max: f64,
    modifiers: BTreeMap<String, StatModifier>,
}

impl Stat {
    /// Creates a statistic with the current value initially equal to its base.
    pub fn new(base: f64, min: f64, max: f64) -> Result<Self, ProgressError> {
        if !base.is_finite()
            || !min.is_finite()
            || !max.is_finite()
            || min > max
            || !(min..=max).contains(&base)
        {
            return Err(ProgressError::Invalid("statistic bounds or base".into()));
        }
        Ok(Self {
            base,
            current: base,
            min,
            max,
            modifiers: BTreeMap::new(),
        })
    }
    /// Base value used when resetting.
    pub fn base(&self) -> f64 {
        self.base
    }
    /// Current unmodified value, used when paying action costs.
    pub fn current(&self) -> f64 {
        self.current
    }
    /// Minimum and maximum.
    pub fn bounds(&self) -> (f64, f64) {
        (self.min, self.max)
    }
    /// Effective value after modifiers and clamping.
    pub fn value(&self) -> f64 {
        // All mutations check this computation before committing.
        self.calculate()
            .expect("statistic mutations preserve finite effective values")
    }
    fn calculate(&self) -> Result<f64, ProgressError> {
        let mut additive = 0.0;
        let mut multiplier = 1.0;
        for modifier in self.modifiers.values() {
            additive += modifier.additive;
            multiplier *= modifier.multiplier;
            if !additive.is_finite() || !multiplier.is_finite() {
                return Err(ProgressError::Overflow);
            }
        }
        let value = (self.current + additive) * multiplier;
        if !value.is_finite() {
            return Err(ProgressError::Overflow);
        }
        Ok(value.clamp(self.min, self.max))
    }
}

/// A change to a statistic, available through `Statistics::drain_changes`.
#[derive(Debug, Clone, PartialEq)]
pub struct StatChange {
    /// Statistic identifier.
    pub id: String,
    /// Previous and new base values.
    pub base: (f64, f64),
    /// Previous and new unmodified values.
    pub current: (f64, f64),
    /// Previous and new effective values.
    pub effective: (f64, f64),
}

/// A character's registered statistics and pending change events.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Statistics {
    stats: BTreeMap<String, Stat>,
    #[serde(skip)]
    changes: Vec<StatChange>,
}

impl PartialEq for Statistics {
    fn eq(&self, other: &Self) -> bool {
        self.stats == other.stats
    }
}

impl Statistics {
    /// Checks the invariants needed to restore saved statistics.
    pub fn valid_snapshot(&self) -> bool {
        self.stats.iter().all(|(id, stat)| {
            !id.trim().is_empty()
                && stat.base.is_finite()
                && stat.current.is_finite()
                && stat.min.is_finite()
                && stat.max.is_finite()
                && stat.min <= stat.max
                && (stat.min..=stat.max).contains(&stat.base)
                && (stat.min..=stat.max).contains(&stat.current)
                && stat.modifiers.iter().all(|(key, modifier)| {
                    !key.trim().is_empty()
                        && *key == modifier.id
                        && modifier.additive.is_finite()
                        && modifier.multiplier.is_finite()
                        && modifier.multiplier >= 0.0
                        && modifier
                            .remaining
                            .is_none_or(|duration| !duration.is_zero())
                })
                && stat.calculate().is_ok()
        })
    }
    /// Adds a new statistic.
    pub fn define(&mut self, id: &str, stat: Stat) -> Result<(), ProgressError> {
        valid_id(id)?;
        if self.stats.contains_key(id) {
            return Err(ProgressError::Duplicate {
                kind: "statistic",
                id: id.into(),
            });
        }
        self.stats.insert(id.into(), stat);
        Ok(())
    }
    /// Reads a registered statistic.
    pub fn get(&self, id: &str) -> Option<&Stat> {
        self.stats.get(id)
    }
    fn edit(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut Stat) -> Result<(), ProgressError>,
    ) -> Result<(), ProgressError> {
        let before = self
            .stats
            .get(id)
            .ok_or_else(|| ProgressError::Unknown {
                kind: "statistic",
                id: id.into(),
            })?
            .clone();
        let mut after = before.clone();
        f(&mut after)?;
        let effective = (before.value(), after.calculate()?);
        let change = StatChange {
            id: id.into(),
            base: (before.base, after.base),
            current: (before.current, after.current),
            effective,
        };
        if change.base.0 != change.base.1
            || change.current.0 != change.current.1
            || change.effective.0 != change.effective.1
        {
            self.changes.push(change);
        }
        self.stats.insert(id.into(), after);
        Ok(())
    }
    /// Changes the base without automatically changing the current value.
    pub fn set_base(&mut self, id: &str, value: f64) -> Result<(), ProgressError> {
        self.edit(id, |stat| {
            if !value.is_finite() || !(stat.min..=stat.max).contains(&value) {
                return Err(ProgressError::Invalid("statistic base".into()));
            }
            stat.base = value;
            Ok(())
        })
    }
    /// Sets the unmodified current value, clamped to its bounds.
    pub fn set_current(&mut self, id: &str, value: f64) -> Result<(), ProgressError> {
        self.edit(id, |stat| {
            if !value.is_finite() {
                return Err(ProgressError::Invalid("statistic value".into()));
            }
            stat.current = value.clamp(stat.min, stat.max);
            Ok(())
        })
    }
    /// Restores current to base.
    pub fn reset(&mut self, id: &str) -> Result<(), ProgressError> {
        let base = self
            .stats
            .get(id)
            .ok_or_else(|| ProgressError::Unknown {
                kind: "statistic",
                id: id.into(),
            })?
            .base;
        self.set_current(id, base)
    }
    /// Adds a uniquely named modifier.
    pub fn add_modifier(&mut self, id: &str, modifier: StatModifier) -> Result<(), ProgressError> {
        valid_id(&modifier.id)?;
        if !modifier.additive.is_finite()
            || !modifier.multiplier.is_finite()
            || modifier.multiplier < 0.0
            || modifier
                .remaining
                .is_some_and(|duration| duration.is_zero())
        {
            return Err(ProgressError::Invalid("statistic modifier".into()));
        }
        self.edit(id, |stat| {
            if stat.modifiers.contains_key(&modifier.id) {
                return Err(ProgressError::Duplicate {
                    kind: "modifier",
                    id: modifier.id,
                });
            }
            stat.modifiers.insert(modifier.id.clone(), modifier);
            Ok(())
        })
    }
    /// Removes a modifier by its source identifier.
    pub fn remove_modifier(&mut self, id: &str, modifier: &str) -> Result<(), ProgressError> {
        self.edit(id, |stat| {
            stat.modifiers
                .remove(modifier)
                .ok_or_else(|| ProgressError::Unknown {
                    kind: "modifier",
                    id: modifier.into(),
                })?;
            Ok(())
        })
    }
    /// Expires temporary modifiers after `delta`.
    pub fn advance(&mut self, delta: Duration) -> Result<(), ProgressError> {
        // Stage all changes so arithmetic errors never partially expire effects.
        let mut staged = self.clone();
        let ids: Vec<_> = staged.stats.keys().cloned().collect();
        for id in ids {
            staged.edit(&id, |stat| {
                stat.modifiers.retain(|_, modifier| {
                    if let Some(remaining) = &mut modifier.remaining {
                        *remaining = remaining.saturating_sub(delta);
                        !remaining.is_zero()
                    } else {
                        true
                    }
                });
                Ok(())
            })?;
        }
        *self = staged;
        Ok(())
    }
    /// Takes all pending statistic changes.
    pub fn drain_changes(&mut self) -> Vec<StatChange> {
        std::mem::take(&mut self.changes)
    }
}
