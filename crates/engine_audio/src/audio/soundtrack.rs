use std::time::Duration;

use super::{Audio, AudioChannel, AudioError, Sound};
use crate::{AssetManager, Handle};

/// One context-dependent background track.
#[derive(Debug, Clone)]
pub struct SoundtrackRule {
    /// Music or ambient channel.
    pub channel: AudioChannel,
    /// Scene name, or any scene when absent.
    pub scene: Option<String>,
    /// Optional environment label, such as a weather name.
    pub environment: Option<String>,
    /// Start and end minute of day, start inclusive and end exclusive.
    /// A range crossing midnight wraps; equal endpoints cover the whole day.
    pub minutes: (u16, u16),
    /// Higher priority wins. Ties use registration order.
    pub priority: i32,
    /// Looping track.
    pub sound: Handle<Sound>,
}

/// Selects music and ambience for a scene, time, and environment.
#[derive(Debug, Default, Clone)]
pub struct Soundtrack {
    rules: Vec<SoundtrackRule>,
}

impl Soundtrack {
    /// Adds a validated rule.
    pub fn add(&mut self, rule: SoundtrackRule) -> Result<(), AudioError> {
        if rule.channel == AudioChannel::Effects
            || rule.minutes.0 >= 1440
            || rule.minutes.1 >= 1440
            || rule
                .scene
                .as_ref()
                .is_some_and(|name| name.trim().is_empty())
            || rule
                .environment
                .as_ref()
                .is_some_and(|name| name.trim().is_empty())
        {
            return Err(AudioError::Invalid("soundtrack rule"));
        }
        self.rules.push(rule);
        Ok(())
    }

    /// Finds the highest-priority matching rule.
    pub fn select(
        &self,
        channel: AudioChannel,
        scene: &str,
        minute: u16,
        environment: Option<&str>,
    ) -> Result<Option<&Handle<Sound>>, AudioError> {
        if channel == AudioChannel::Effects || minute >= 1440 || scene.trim().is_empty() {
            return Err(AudioError::Invalid("soundtrack context"));
        }
        let mut selected: Option<&SoundtrackRule> = None;
        for rule in &self.rules {
            let (start, end) = rule.minutes;
            let time_matches = if start == end {
                true
            } else if start < end {
                minute >= start && minute < end
            } else {
                minute >= start || minute < end
            };
            if rule.channel == channel
                && rule.scene.as_deref().is_none_or(|value| value == scene)
                && rule
                    .environment
                    .as_deref()
                    .is_none_or(|value| Some(value) == environment)
                && time_matches
                && selected.is_none_or(|current| rule.priority > current.priority)
            {
                selected = Some(rule);
            }
        }
        Ok(selected.map(|rule| &rule.sound))
    }

    /// Applies current context, crossfading changed tracks and stopping unmatched ones.
    /// The host supplies the scene, clock, and environment each time they change.
    pub fn sync(
        &self,
        audio: &mut Audio,
        assets: &AssetManager,
        scene: &str,
        minute: u16,
        environment: Option<&str>,
        fade: Duration,
    ) -> Result<(), AudioError> {
        let music = self.select(AudioChannel::Music, scene, minute, environment)?;
        let ambient = self.select(AudioChannel::Ambient, scene, minute, environment)?;
        match music {
            Some(sound) => {
                audio.play_music(assets, sound, fade)?;
            }
            None => audio.stop_background(AudioChannel::Music, fade)?,
        }
        match ambient {
            Some(sound) => {
                audio.play_ambient(assets, sound, fade)?;
            }
            None => audio.stop_background(AudioChannel::Ambient, fade)?,
        }
        Ok(())
    }
}
