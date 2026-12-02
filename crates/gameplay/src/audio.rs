//! Bridges gameplay events and world conditions to the engine audio subsystem.

use std::time::Duration;

use rust_game_engine::{
    AssetManager, Audio, AudioError, BuildError, EngineBuilder, EventCursor, Phase, Plugin,
    ResourceError, SoundEvent, Soundtrack, Stage, SystemConfig, SystemResult, World,
};

use crate::{GameClock, InteractionSound, SimulationError, Weather, weather_for};

/// Errors reading world conditions or applying a soundtrack.
#[derive(Debug, thiserror::Error)]
pub enum GameplayAudioError {
    /// A required world resource is missing or borrowed.
    #[error(transparent)]
    Resource(#[from] ResourceError),
    /// World conditions could not be read.
    #[error(transparent)]
    Simulation(#[from] SimulationError),
    /// An audio operation failed.
    #[error(transparent)]
    Audio(#[from] AudioError),
}

/// Synchronizes music and ambience using the game clock and effective weather.
/// Weather labels are `clear`, `rain`, `snow`, `wind`, and `storm`.
pub fn sync_world_soundtrack(
    world: &World,
    soundtrack: &Soundtrack,
    scene: &str,
    map: Option<&str>,
    fade: Duration,
) -> Result<(), GameplayAudioError> {
    let clock = world.resource::<GameClock>()?;
    let minute = u16::from(clock.hour()) * 60 + u16::from(clock.minute());
    let weather = match weather_for(world, map)? {
        Weather::Clear => "clear",
        Weather::Rain => "rain",
        Weather::Snow => "snow",
        Weather::Wind => "wind",
        Weather::Storm => "storm",
    };
    let assets = world.resource::<AssetManager>()?;
    let mut audio = world.resource_mut::<Audio>()?;
    soundtrack.sync(&mut audio, &assets, scene, minute, Some(weather), fade)?;
    Ok(())
}

/// Forwards interaction sound events to the engine audio cue system.
/// Add after the engine's `AudioPlugin`.
pub struct GameplayAudioPlugin;

impl Plugin for GameplayAudioPlugin {
    fn name(&self) -> &str {
        "gameplay_audio"
    }

    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        drop(builder.world_mut().resource::<Audio>()?);
        let mut cursor = EventCursor::<InteractionSound>::new();
        builder.register_event::<InteractionSound>().add_system(
            Phase::Frame,
            SystemConfig::new("gameplay_audio", move |world: &mut World| -> SystemResult {
                let sounds: Vec<_> = world
                    .events::<InteractionSound>()?
                    .read(&mut cursor)
                    .cloned()
                    .collect();
                for sound in sounds {
                    world.send_event(SoundEvent {
                        cue: sound.name,
                        position: Some(sound.position),
                    })?;
                }
                Ok(())
            })
            .stage(Stage::PostUpdate),
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_game_engine::{
        AssetPlugin, AudioChannel, AudioPlugin, EngineConfig, Sound, SoundCue, SoundCues,
        SoundtrackRule, Time, Vec2,
    };

    #[test]
    #[ignore = "requires an available audio output device"]
    fn interaction_and_world_soundtrack_reach_audio_backend() {
        let directory = tempfile::tempdir().unwrap();
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&16036_u32.to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16_u32.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&1_u16.to_le_bytes());
        wav.extend_from_slice(&8000_u32.to_le_bytes());
        wav.extend_from_slice(&16000_u32.to_le_bytes());
        wav.extend_from_slice(&2_u16.to_le_bytes());
        wav.extend_from_slice(&16_u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&16000_u32.to_le_bytes());
        wav.resize(16044, 0);
        std::fs::write(directory.path().join("silent.wav"), wav).unwrap();
        let config = EngineConfig {
            asset_root: directory.path().into(),
            ..EngineConfig::default()
        };
        let mut builder = EngineBuilder::new(config);
        builder.add_plugin(AssetPlugin).unwrap();
        builder.add_plugin(AudioPlugin::default()).unwrap();
        builder.add_plugin(GameplayAudioPlugin).unwrap();
        let sound = builder
            .world_mut()
            .resource_mut::<AssetManager>()
            .unwrap()
            .load::<Sound>("silent.wav")
            .unwrap();
        builder
            .world_mut()
            .resource_mut::<SoundCues>()
            .unwrap()
            .register(
                "open",
                SoundCue {
                    variants: vec![sound.clone()],
                    channel: AudioChannel::Effects,
                    volume: 1.0,
                    max_distance: 10.0,
                },
            )
            .unwrap();
        builder
            .world_mut()
            .insert_resource(GameClock::new(crate::GameClockConfig::default()).unwrap());
        builder.world_mut().insert_resource(crate::WorldConditions {
            weather: Weather::Rain,
            ..crate::WorldConditions::default()
        });
        let mut game = builder.build();
        game.world()
            .send_event(InteractionSound {
                name: "open".into(),
                position: Vec2::ZERO,
            })
            .unwrap();
        let mut time = Time::new(std::time::Instant::now());
        game.run_frame_with_time(&mut time).unwrap();
        assert_eq!(game.world().resource::<Audio>().unwrap().active_count(), 1);
        let mut soundtrack = Soundtrack::default();
        soundtrack
            .add(SoundtrackRule {
                channel: AudioChannel::Ambient,
                scene: Some("town".into()),
                environment: Some("rain".into()),
                minutes: (0, 0),
                priority: 1,
                sound,
            })
            .unwrap();
        sync_world_soundtrack(game.world(), &soundtrack, "town", None, Duration::ZERO).unwrap();
        assert_eq!(game.world().resource::<Audio>().unwrap().active_count(), 2);
    }
}
