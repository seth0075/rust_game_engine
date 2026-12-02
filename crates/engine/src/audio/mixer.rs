use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use rodio::{OutputStream, OutputStreamHandle, Sink, Source, source::ChannelVolume};

use super::{AudioError, Sound};
use crate::{
    AssetManager, BuildError, EngineBuilder, EntityAnimationEvent, EventCursor, Handle, Phase,
    Plugin, Stage, SystemConfig, SystemResult, Time, Vec2, World,
};

/// Independent volume groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioChannel {
    /// Background music.
    Music,
    /// Short sound effects.
    Effects,
    /// Environmental ambience.
    Ambient,
}

impl AudioChannel {
    fn index(self) -> usize {
        match self {
            Self::Music => 0,
            Self::Effects => 1,
            Self::Ambient => 2,
        }
    }
}

/// Position and audible range for a spatial sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioPosition {
    /// Emitter position in world units.
    pub emitter: Vec2,
    /// Distance at which the sound becomes silent; must be positive.
    pub max_distance: f32,
}

impl AudioPosition {
    fn validate(self) -> Result<(), AudioError> {
        if !self.emitter.is_finite() || !self.max_distance.is_finite() || self.max_distance <= 0.0 {
            return Err(AudioError::Invalid("position or maximum distance"));
        }
        Ok(())
    }
}

/// Playback settings for one instance.
#[derive(Debug, Clone, Copy)]
pub struct AudioOptions {
    /// Volume group.
    pub channel: AudioChannel,
    /// Instance gain from zero to one.
    pub volume: f32,
    /// Repeat until stopped.
    pub looping: bool,
    /// Optional positional panning and attenuation.
    pub position: Option<AudioPosition>,
    /// Fade in over this real-time duration.
    pub fade_in: Duration,
}

impl Default for AudioOptions {
    fn default() -> Self {
        Self {
            channel: AudioChannel::Effects,
            volume: 1.0,
            looping: false,
            position: None,
            fade_in: Duration::ZERO,
        }
    }
}

/// Identifies one playback instance, not the sound asset itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PlaybackId(u64);

struct Fade {
    start: f32,
    target: f32,
    duration: Duration,
    elapsed: Duration,
    stop: bool,
}

struct Playback {
    sink: VoiceSink,
    // Holding the handle prevents unload_unused from unloading a playing asset.
    _sound: Handle<Sound>,
    options: AudioOptions,
    fade_level: f32,
    fade: Option<Fade>,
    pan: Option<Arc<[AtomicU32; 2]>>,
}

enum Output {
    Device {
        _stream: OutputStream,
        handle: OutputStreamHandle,
    },
    #[cfg(test)]
    Test,
}

enum VoiceSink {
    Device(Sink),
    #[cfg(test)]
    Test {
        paused: bool,
        stopped: bool,
        volume: f32,
    },
}

impl VoiceSink {
    fn volume(&mut self, value: f32) {
        match self {
            Self::Device(sink) => sink.set_volume(value),
            #[cfg(test)]
            Self::Test { volume, .. } => *volume = value,
        }
    }
    fn pause(&mut self) {
        match self {
            Self::Device(sink) => sink.pause(),
            #[cfg(test)]
            Self::Test { paused, .. } => *paused = true,
        }
    }
    fn resume(&mut self) {
        match self {
            Self::Device(sink) => sink.play(),
            #[cfg(test)]
            Self::Test { paused, .. } => *paused = false,
        }
    }
    fn paused(&self) -> bool {
        match self {
            Self::Device(sink) => sink.is_paused(),
            #[cfg(test)]
            Self::Test { paused, .. } => *paused,
        }
    }
    fn stop(&mut self) {
        match self {
            Self::Device(sink) => sink.stop(),
            #[cfg(test)]
            Self::Test { stopped, .. } => *stopped = true,
        }
    }
    fn empty(&self) -> bool {
        match self {
            Self::Device(sink) => sink.empty(),
            #[cfg(test)]
            Self::Test { stopped, .. } => *stopped,
        }
    }
}

/// Owns the audio output and active voices. Dropping it stops playback.
pub struct Audio {
    output: Output,
    instances: BTreeMap<PlaybackId, Playback>,
    next_id: u64,
    limit: usize,
    master: f32,
    channels: [f32; 3],
    listener: Vec2,
    music: Option<(crate::AssetId, PlaybackId)>,
    ambient: Option<(crate::AssetId, PlaybackId)>,
}

impl Audio {
    /// Opens an output device. Returns an error when no device can be opened.
    pub fn open(limit: usize) -> Result<Self, AudioError> {
        if limit == 0 {
            return Err(AudioError::Invalid("instance limit must be positive"));
        }
        let (stream, handle) = OutputStream::try_default()?;
        Ok(Self::with_output(
            limit,
            Output::Device {
                _stream: stream,
                handle,
            },
        ))
    }

    fn with_output(limit: usize, output: Output) -> Self {
        Self {
            output,
            instances: BTreeMap::new(),
            next_id: 0,
            limit,
            master: 1.0,
            channels: [1.0; 3],
            listener: Vec2::ZERO,
            music: None,
            ambient: None,
        }
    }

    /// Number of active instances, including paused and fading voices.
    pub fn active_count(&self) -> usize {
        self.instances.len()
    }
    /// Whether an instance is still tracked.
    pub fn is_active(&self, id: PlaybackId) -> bool {
        self.instances.contains_key(&id)
    }
    /// Master gain from zero to one.
    pub fn master_volume(&self) -> f32 {
        self.master
    }
    /// Gain for one channel.
    pub fn channel_volume(&self, channel: AudioChannel) -> f32 {
        self.channels[channel.index()]
    }

    /// Sets the master gain and immediately updates existing voices.
    pub fn set_master_volume(&mut self, volume: f32) -> Result<(), AudioError> {
        validate_volume(volume)?;
        self.master = volume;
        self.refresh();
        Ok(())
    }
    /// Sets one channel's gain and immediately updates existing voices.
    pub fn set_channel_volume(
        &mut self,
        channel: AudioChannel,
        volume: f32,
    ) -> Result<(), AudioError> {
        validate_volume(volume)?;
        self.channels[channel.index()] = volume;
        self.refresh();
        Ok(())
    }
    /// Moves the listener and immediately updates positional voices.
    pub fn set_listener(&mut self, position: Vec2) -> Result<(), AudioError> {
        if !position.is_finite() {
            return Err(AudioError::Invalid("listener position"));
        }
        self.listener = position;
        self.refresh();
        Ok(())
    }
    /// Moves an active positional emitter.
    pub fn set_emitter(&mut self, id: PlaybackId, position: Vec2) -> Result<(), AudioError> {
        if !position.is_finite() {
            return Err(AudioError::Invalid("emitter position"));
        }
        let instance = self
            .instances
            .get_mut(&id)
            .ok_or(AudioError::UnknownPlayback(id))?;
        instance
            .options
            .position
            .as_mut()
            .ok_or(AudioError::Invalid("instance is not positional"))?
            .emitter = position;
        self.refresh();
        Ok(())
    }

    /// Plays a loaded sound. Voices beyond the configured limit are rejected.
    pub fn play(
        &mut self,
        assets: &AssetManager,
        handle: &Handle<Sound>,
        options: AudioOptions,
    ) -> Result<PlaybackId, AudioError> {
        validate_volume(options.volume)?;
        if let Some(position) = options.position {
            position.validate()?;
        }
        let sound = assets
            .shared(handle)
            .ok_or_else(|| AudioError::SoundUnavailable(handle.id().clone()))?;
        self.reap();
        if self.instances.len() >= self.limit {
            return Err(AudioError::InstanceLimit(self.limit));
        }
        let next = self.next_id.checked_add(1).ok_or(AudioError::IdOverflow)?;
        let pan = options.position.map(|position| {
            let (_, gains) = spatial(self.listener, position);
            Arc::new([
                AtomicU32::new(gains[0].to_bits()),
                AtomicU32::new(gains[1].to_bits()),
            ])
        });
        let sink = match &self.output {
            Output::Device { handle, .. } => {
                let decoder = sound.decoder()?;
                let channels = decoder.channels();
                let sink = Sink::try_new(handle)?;
                sink.pause();
                let source = decoder.convert_samples::<f32>();
                if options.looping {
                    append(&sink, source.repeat_infinite(), channels, pan.clone());
                } else {
                    append(&sink, source, channels, pan.clone());
                }
                VoiceSink::Device(sink)
            }
            #[cfg(test)]
            Output::Test => VoiceSink::Test {
                paused: true,
                stopped: false,
                volume: 0.0,
            },
        };
        let fade_level = if options.fade_in.is_zero() { 1.0 } else { 0.0 };
        let fade = (!options.fade_in.is_zero()).then_some(Fade {
            start: 0.0,
            target: 1.0,
            duration: options.fade_in,
            elapsed: Duration::ZERO,
            stop: false,
        });
        let id = PlaybackId(next);
        self.instances.insert(
            id,
            Playback {
                sink,
                _sound: handle.clone(),
                options,
                fade_level,
                fade,
                pan,
            },
        );
        self.next_id = next;
        self.refresh();
        self.instances
            .get_mut(&id)
            .expect("voice was inserted")
            .sink
            .resume();
        Ok(id)
    }

    /// Pauses a voice and its fade.
    pub fn pause(&mut self, id: PlaybackId) -> Result<(), AudioError> {
        self.voice(id)?.sink.pause();
        Ok(())
    }
    /// Resumes a paused voice and its fade.
    pub fn resume(&mut self, id: PlaybackId) -> Result<(), AudioError> {
        self.voice(id)?.sink.resume();
        Ok(())
    }
    /// Stops and removes a voice immediately.
    pub fn stop(&mut self, id: PlaybackId) -> Result<(), AudioError> {
        let mut voice = self
            .instances
            .remove(&id)
            .ok_or(AudioError::UnknownPlayback(id))?;
        voice.sink.stop();
        if self.music.as_ref().is_some_and(|(_, music)| *music == id) {
            self.music = None;
        }
        if self
            .ambient
            .as_ref()
            .is_some_and(|(_, ambient)| *ambient == id)
        {
            self.ambient = None;
        }
        Ok(())
    }
    /// Fades a voice to silence and stops it. A zero duration stops immediately.
    pub fn fade_out(&mut self, id: PlaybackId, duration: Duration) -> Result<(), AudioError> {
        if duration.is_zero() {
            return self.stop(id);
        }
        let voice = self.voice(id)?;
        voice.fade = Some(Fade {
            start: voice.fade_level,
            target: 0.0,
            duration,
            elapsed: Duration::ZERO,
            stop: true,
        });
        if self.music.as_ref().is_some_and(|(_, music)| *music == id) {
            self.music = None;
        }
        if self
            .ambient
            .as_ref()
            .is_some_and(|(_, ambient)| *ambient == id)
        {
            self.ambient = None;
        }
        Ok(())
    }

    /// Crossfades to looping music; choosing the already-playing track is a no-op.
    pub fn play_music(
        &mut self,
        assets: &AssetManager,
        sound: &Handle<Sound>,
        fade: Duration,
    ) -> Result<PlaybackId, AudioError> {
        self.play_background(assets, sound, fade, AudioChannel::Music)
    }

    /// Crossfades to looping environmental ambience.
    pub fn play_ambient(
        &mut self,
        assets: &AssetManager,
        sound: &Handle<Sound>,
        fade: Duration,
    ) -> Result<PlaybackId, AudioError> {
        self.play_background(assets, sound, fade, AudioChannel::Ambient)
    }

    fn play_background(
        &mut self,
        assets: &AssetManager,
        sound: &Handle<Sound>,
        fade: Duration,
        channel: AudioChannel,
    ) -> Result<PlaybackId, AudioError> {
        self.reap();
        let current = match channel {
            AudioChannel::Music => &self.music,
            AudioChannel::Ambient => &self.ambient,
            AudioChannel::Effects => unreachable!(),
        };
        if let Some((id, playback)) = current
            && id == sound.id()
            && self.instances.contains_key(playback)
        {
            return Ok(*playback);
        }
        let next = self.play(
            assets,
            sound,
            AudioOptions {
                channel,
                looping: true,
                fade_in: fade,
                ..AudioOptions::default()
            },
        )?;
        let previous = match channel {
            AudioChannel::Music => self.music.take(),
            AudioChannel::Ambient => self.ambient.take(),
            AudioChannel::Effects => unreachable!(),
        };
        if let Some((_, previous)) = previous {
            self.fade_out(previous, fade)?;
        }
        match channel {
            AudioChannel::Music => self.music = Some((sound.id().clone(), next)),
            AudioChannel::Ambient => self.ambient = Some((sound.id().clone(), next)),
            AudioChannel::Effects => unreachable!(),
        }
        Ok(next)
    }

    /// Fades out the current music or ambient track, if any.
    pub fn stop_background(
        &mut self,
        channel: AudioChannel,
        fade: Duration,
    ) -> Result<(), AudioError> {
        self.reap();
        let previous = match channel {
            AudioChannel::Music => self.music.take(),
            AudioChannel::Ambient => self.ambient.take(),
            AudioChannel::Effects => {
                return Err(AudioError::Invalid("effects are not background audio"));
            }
        };
        if let Some((_, id)) = previous {
            self.fade_out(id, fade)?;
        }
        Ok(())
    }

    /// Advances fades and removes completed voices. Call once per frame.
    pub fn update(&mut self, delta: Duration) {
        let mut finished = Vec::new();
        for (id, voice) in &mut self.instances {
            if voice.sink.paused() {
                continue;
            }
            if let Some(fade) = &mut voice.fade {
                fade.elapsed = fade.elapsed.saturating_add(delta).min(fade.duration);
                let fraction = (fade.elapsed.as_secs_f64() / fade.duration.as_secs_f64()) as f32;
                voice.fade_level = fade.start + (fade.target - fade.start) * fraction;
                if fade.elapsed == fade.duration {
                    if fade.stop {
                        voice.sink.stop();
                        finished.push(*id);
                    }
                    voice.fade = None;
                }
            }
        }
        for id in finished {
            self.instances.remove(&id);
        }
        self.refresh();
        self.reap();
    }

    fn voice(&mut self, id: PlaybackId) -> Result<&mut Playback, AudioError> {
        self.instances
            .get_mut(&id)
            .ok_or(AudioError::UnknownPlayback(id))
    }
    fn refresh(&mut self) {
        for voice in self.instances.values_mut() {
            let (attenuation, pan) = voice
                .options
                .position
                .map_or((1.0, [1.0, 1.0]), |position| {
                    spatial(self.listener, position)
                });
            voice.sink.volume(
                self.master
                    * self.channels[voice.options.channel.index()]
                    * voice.options.volume
                    * voice.fade_level
                    * attenuation,
            );
            if let Some(shared) = &voice.pan {
                shared[0].store(pan[0].to_bits(), Ordering::Relaxed);
                shared[1].store(pan[1].to_bits(), Ordering::Relaxed);
            }
        }
    }
    fn reap(&mut self) {
        self.instances.retain(|_, voice| !voice.sink.empty());
        if self
            .music
            .as_ref()
            .is_some_and(|(_, id)| !self.instances.contains_key(id))
        {
            self.music = None;
        }
        if self
            .ambient
            .as_ref()
            .is_some_and(|(_, id)| !self.instances.contains_key(id))
        {
            self.ambient = None;
        }
    }
}

fn validate_volume(volume: f32) -> Result<(), AudioError> {
    if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
        Err(AudioError::Invalid("volume must be between zero and one"))
    } else {
        Ok(())
    }
}

fn spatial(listener: Vec2, position: AudioPosition) -> (f32, [f32; 2]) {
    // Use f64 so subtraction and distance remain finite even for large f32 coordinates.
    let dx = f64::from(position.emitter.x) - f64::from(listener.x);
    let dy = f64::from(position.emitter.y) - f64::from(listener.y);
    let range = f64::from(position.max_distance);
    let attenuation = (1.0 - dx.hypot(dy) / range).clamp(0.0, 1.0) as f32;
    let pan = (dx / range).clamp(-1.0, 1.0) as f32;
    (
        attenuation,
        [((1.0 - pan) * 0.5).sqrt(), ((1.0 + pan) * 0.5).sqrt()],
    )
}

fn append<S>(sink: &Sink, source: S, channels: u16, pan: Option<Arc<[AtomicU32; 2]>>)
where
    S: Source<Item = f32> + Send + 'static,
{
    if let Some(pan) = pan {
        sink.append(spatial_source(source, channels, pan));
    } else {
        sink.append(source);
    }
}

fn spatial_source<S>(
    source: S,
    channels: u16,
    pan: Arc<[AtomicU32; 2]>,
) -> impl Source<Item = f32> + Send
where
    S: Source<Item = f32> + Send + 'static,
{
    // Downmix to mono before panning; average channels to avoid clipping.
    let mono = source.amplify(1.0 / f32::from(channels));
    let initial = vec![
        f32::from_bits(pan[0].load(Ordering::Relaxed)),
        f32::from_bits(pan[1].load(Ordering::Relaxed)),
    ];
    ChannelVolume::new(mono, initial).periodic_access(Duration::from_millis(10), move |source| {
        source.set_volume(0, f32::from_bits(pan[0].load(Ordering::Relaxed)));
        source.set_volume(1, f32::from_bits(pan[1].load(Ordering::Relaxed)));
    })
}

/// Opt-in audio plugin; requires `AssetPlugin` and an available output device.
pub struct AudioPlugin {
    /// Maximum simultaneous voices, including music and ambience.
    pub max_instances: usize,
}

impl Default for AudioPlugin {
    fn default() -> Self {
        Self { max_instances: 64 }
    }
}

impl Plugin for AudioPlugin {
    fn name(&self) -> &str {
        "audio"
    }
    fn build(&self, builder: &mut EngineBuilder) -> Result<(), BuildError> {
        // Check the required asset manager before opening a device.
        drop(builder.world_mut().resource::<AssetManager>()?);
        let audio = Audio::open(self.max_instances)?;
        let mut events = EventCursor::<super::SoundEvent>::new();
        let mut animations = EventCursor::<EntityAnimationEvent>::new();
        builder
            .insert_resource(audio)
            .insert_resource(super::SoundCues::default())
            .register_event::<super::SoundEvent>()
            .register_event::<EntityAnimationEvent>()
            .add_system(
                Phase::Frame,
                SystemConfig::new("audio_update", move |world: &mut World| -> SystemResult {
                    super::cues::dispatch(world, &mut events, &mut animations)?;
                    let delta = world.resource::<Time>()?.real_delta();
                    world.resource_mut::<Audio>()?.update(delta);
                    Ok(())
                })
                .stage(Stage::Last),
            )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnimationEvent, SoundCue, SoundCues, SoundEvent, Soundtrack, SoundtrackRule};

    fn wav() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&38_u32.to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&8000_u32.to_le_bytes());
        bytes.extend_from_slice(&16000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&2_u32.to_le_bytes());
        bytes.extend_from_slice(&0_i16.to_le_bytes());
        bytes
    }

    fn setup() -> (
        tempfile::TempDir,
        AssetManager,
        Handle<Sound>,
        Handle<Sound>,
    ) {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(directory.path().join("one.wav"), wav()).unwrap();
        std::fs::write(directory.path().join("two.wav"), wav()).unwrap();
        let mut assets = AssetManager::new(directory.path());
        let first = assets.load::<Sound>("one.wav").unwrap();
        let second = assets.load::<Sound>("two.wav").unwrap();
        (directory, assets, first, second)
    }

    fn fake(limit: usize) -> Audio {
        Audio::with_output(limit, Output::Test)
    }

    fn volume(audio: &Audio, id: PlaybackId) -> f32 {
        match &audio.instances[&id].sink {
            VoiceSink::Test { volume, .. } => *volume,
            VoiceSink::Device(_) => panic!("expected test backend"),
        }
    }

    #[test]
    fn mixer_limits_instances_and_changes_live_volumes() {
        let (_dir, assets, sound, _) = setup();
        let mut audio = fake(2);
        let first = audio
            .play(&assets, &sound, AudioOptions::default())
            .unwrap();
        let second = audio
            .play(
                &assets,
                &sound,
                AudioOptions {
                    channel: AudioChannel::Ambient,
                    looping: true,
                    ..AudioOptions::default()
                },
            )
            .unwrap();
        assert!(matches!(
            audio.play(&assets, &sound, AudioOptions::default()),
            Err(AudioError::InstanceLimit(2))
        ));
        audio.set_master_volume(0.5).unwrap();
        audio
            .set_channel_volume(AudioChannel::Ambient, 0.4)
            .unwrap();
        assert_eq!(volume(&audio, first), 0.5);
        assert_eq!(volume(&audio, second), 0.2);
        assert!(audio.set_master_volume(f32::NAN).is_err());
        assert_eq!(audio.master_volume(), 0.5);
        audio.stop(first).unwrap();
        assert!(matches!(
            audio.stop(first),
            Err(AudioError::UnknownPlayback(_))
        ));
        audio
            .play(&assets, &sound, AudioOptions::default())
            .unwrap();
    }

    #[test]
    fn fades_pause_resume_and_stop_at_exact_boundaries() {
        let (_dir, assets, sound, _) = setup();
        let mut audio = fake(4);
        let id = audio
            .play(
                &assets,
                &sound,
                AudioOptions {
                    fade_in: Duration::from_secs(2),
                    ..AudioOptions::default()
                },
            )
            .unwrap();
        assert_eq!(volume(&audio, id), 0.0);
        audio.update(Duration::from_secs(1));
        assert_eq!(volume(&audio, id), 0.5);
        audio.pause(id).unwrap();
        audio.update(Duration::from_secs(10));
        assert_eq!(volume(&audio, id), 0.5);
        audio.resume(id).unwrap();
        audio.update(Duration::from_secs(1));
        assert_eq!(volume(&audio, id), 1.0);
        audio.fade_out(id, Duration::from_secs(2)).unwrap();
        audio.update(Duration::from_secs(1));
        assert_eq!(volume(&audio, id), 0.5);
        audio.update(Duration::from_secs(1));
        assert!(!audio.is_active(id));
    }

    #[test]
    fn spatial_audio_tracks_listener_and_emitter() {
        let (_dir, assets, sound, _) = setup();
        let mut audio = fake(4);
        let id = audio
            .play(
                &assets,
                &sound,
                AudioOptions {
                    position: Some(AudioPosition {
                        emitter: Vec2::new(5.0, 0.0),
                        max_distance: 10.0,
                    }),
                    ..AudioOptions::default()
                },
            )
            .unwrap();
        assert_eq!(volume(&audio, id), 0.5);
        let pan = audio.instances[&id].pan.as_ref().unwrap();
        assert!(
            f32::from_bits(pan[1].load(Ordering::Relaxed))
                > f32::from_bits(pan[0].load(Ordering::Relaxed))
        );
        audio.set_listener(Vec2::new(5.0, 0.0)).unwrap();
        assert_eq!(volume(&audio, id), 1.0);
        audio.set_emitter(id, Vec2::new(15.0, 0.0)).unwrap();
        assert_eq!(volume(&audio, id), 0.0);
        assert!(audio.set_listener(Vec2::splat(f32::INFINITY)).is_err());
    }

    #[test]
    fn positional_source_downmixes_and_updates_stereo_gains() {
        let pan = Arc::new([
            AtomicU32::new(0.25_f32.to_bits()),
            AtomicU32::new(0.75_f32.to_bits()),
        ]);
        let source = rodio::buffer::SamplesBuffer::new(2, 100, vec![0.6_f32, 0.2, 0.6, 0.2]);
        let mut output = spatial_source(source, 2, Arc::clone(&pan));
        assert!((output.next().unwrap() - 0.1).abs() < 0.00001);
        assert!((output.next().unwrap() - 0.3).abs() < 0.00001);
        pan[0].store(1.0_f32.to_bits(), Ordering::Relaxed);
        pan[1].store(0.0_f32.to_bits(), Ordering::Relaxed);
        assert!((output.next().unwrap() - 0.4).abs() < 0.00001);
        assert_eq!(output.next().unwrap(), 0.0);
    }

    #[test]
    fn music_crossfades_and_failed_transition_preserves_old_track() {
        let (_dir, assets, first, second) = setup();
        let mut audio = fake(2);
        let old = audio.play_music(&assets, &first, Duration::ZERO).unwrap();
        assert_eq!(
            audio
                .play_music(&assets, &first, Duration::from_secs(1))
                .unwrap(),
            old
        );
        let new = audio
            .play_music(&assets, &second, Duration::from_secs(2))
            .unwrap();
        audio.update(Duration::from_secs(1));
        assert_eq!(volume(&audio, old), 0.5);
        assert_eq!(volume(&audio, new), 0.5);
        assert!(matches!(
            audio.play_music(&assets, &first, Duration::from_secs(1)),
            Err(AudioError::InstanceLimit(2))
        ));
        audio.update(Duration::from_secs(1));
        assert!(!audio.is_active(old));
        assert!(audio.is_active(new));
        audio
            .stop_background(AudioChannel::Music, Duration::ZERO)
            .unwrap();
        assert!(!audio.is_active(new));
    }

    #[test]
    fn soundtrack_uses_priority_midnight_and_environment() {
        let (_dir, assets, day, rain) = setup();
        let mut tracks = Soundtrack::default();
        tracks
            .add(SoundtrackRule {
                channel: AudioChannel::Music,
                scene: None,
                environment: None,
                minutes: (0, 0),
                priority: 0,
                sound: day.clone(),
            })
            .unwrap();
        tracks
            .add(SoundtrackRule {
                channel: AudioChannel::Music,
                scene: Some("town".into()),
                environment: Some("rain".into()),
                minutes: (1200, 360),
                priority: 1,
                sound: rain.clone(),
            })
            .unwrap();
        assert_eq!(
            tracks
                .select(AudioChannel::Music, "town", 60, Some("rain"))
                .unwrap(),
            Some(&rain)
        );
        assert_eq!(
            tracks
                .select(AudioChannel::Music, "town", 360, Some("rain"))
                .unwrap(),
            Some(&day)
        );
        assert_eq!(
            tracks
                .select(AudioChannel::Music, "forest", 60, Some("rain"))
                .unwrap(),
            Some(&day)
        );
        assert!(
            tracks
                .select(AudioChannel::Music, "town", 1440, None)
                .is_err()
        );
        let mut audio = fake(4);
        tracks
            .sync(
                &mut audio,
                &assets,
                "town",
                60,
                Some("rain"),
                Duration::ZERO,
            )
            .unwrap();
        assert_eq!(audio.music.as_ref().unwrap().0, *rain.id());
    }

    #[test]
    fn gameplay_and_animation_events_play_configured_cues() {
        let (_dir, assets, sound, _) = setup();
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world
            .insert(entity, crate::FootstepSurface("wood".into()))
            .unwrap();
        let mut cues = SoundCues::new(0);
        cues.register(
            "footstep.wood",
            SoundCue {
                variants: vec![sound.clone()],
                channel: AudioChannel::Effects,
                volume: 1.0,
                max_distance: 10.0,
            },
        )
        .unwrap();
        cues.register(
            "bell",
            SoundCue {
                variants: vec![sound],
                channel: AudioChannel::Effects,
                volume: 1.0,
                max_distance: 10.0,
            },
        )
        .unwrap();
        world.insert_resource(assets);
        world.insert_resource(fake(4));
        world.insert_resource(cues);
        world.register_event::<SoundEvent>();
        world.register_event::<EntityAnimationEvent>();
        world
            .send_event(SoundEvent {
                cue: "bell".into(),
                position: None,
            })
            .unwrap();
        world
            .send_event(EntityAnimationEvent {
                entity,
                event: AnimationEvent::Frame {
                    frame: 1,
                    name: "footstep".into(),
                },
            })
            .unwrap();
        let mut events = EventCursor::new();
        let mut animation = EventCursor::new();
        crate::audio::cues::dispatch(&world, &mut events, &mut animation).unwrap();
        assert_eq!(world.resource::<Audio>().unwrap().active_count(), 2);
        crate::audio::cues::dispatch(&world, &mut events, &mut animation).unwrap();
        assert_eq!(world.resource::<Audio>().unwrap().active_count(), 2);
    }

    #[test]
    fn seeded_variants_are_reproducible_and_use_both_sounds() {
        let (_dir, assets, first, second) = setup();
        let cue = SoundCue {
            variants: vec![first, second],
            channel: AudioChannel::Effects,
            volume: 1.0,
            max_distance: 10.0,
        };
        let mut a = SoundCues::new(42);
        let mut b = SoundCues::new(42);
        a.register("steps", cue.clone()).unwrap();
        b.register("steps", cue).unwrap();
        let mut audio = fake(1);
        let mut selected = std::collections::BTreeSet::new();
        for _ in 0..20 {
            let id = a.play(&mut audio, &assets, "steps", None).unwrap();
            let first = audio.instances[&id]._sound.id().clone();
            audio.stop(id).unwrap();
            let id = b.play(&mut audio, &assets, "steps", None).unwrap();
            assert_eq!(audio.instances[&id]._sound.id(), &first);
            audio.stop(id).unwrap();
            selected.insert(first);
        }
        assert_eq!(selected.len(), 2);
    }

    #[test]
    #[ignore = "requires an available audio output device"]
    fn real_device_smoke_test() {
        let (_dir, assets, sound, _) = setup();
        let mut audio = Audio::open(2).unwrap();
        let id = audio
            .play(
                &assets,
                &sound,
                AudioOptions {
                    looping: true,
                    position: Some(AudioPosition {
                        emitter: Vec2::ZERO,
                        max_distance: 10.0,
                    }),
                    ..AudioOptions::default()
                },
            )
            .unwrap();
        audio.set_emitter(id, Vec2::new(1.0, 0.0)).unwrap();
        audio.pause(id).unwrap();
        audio.resume(id).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        audio.stop(id).unwrap();
    }
}
