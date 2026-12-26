//! Plays one MP3 at a time on the default audio device.
//!
//! The device is only open while music plays. An open device keeps sending audio, even
//! silence, and Windows won't sleep while it does.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rodio::source::LimitSettings;
use rodio::{CpalErrorKind, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

#[derive(Debug, Clone, PartialEq)]
pub enum OutputError {
    /// There is a problem with the audio device, so trying another song won't help.
    Device(String),
    /// There is a problem with this file.
    File(String),
}

/// The loudness every song is played at, in LUFS. Spotify and YouTube use the same level.
const TARGET_LOUDNESS: f64 = -14.0;
/// Limits how much quiet songs are raised, so noise in very quiet recordings stays quiet.
const MAX_BOOST_DB: f64 = 12.0;
/// Peaks are kept below this, because sound above 0 dB distorts.
const MAX_PEAK_DB: f64 = -1.0;
/// Anything quieter than this is silence, so there's nothing to balance.
const SILENT_BELOW: f64 = -60.0;

/// How much to change a song's volume so that all songs sound about as loud as each other.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Level {
    gain_db: f64,
    /// Whether the change could make the song's loudest moments distort.
    limit: bool,
}

impl Level {
    /// Songs that haven't been measured yet play unchanged.
    pub fn new(loudness: Option<f64>, peak: Option<f64>) -> Self {
        match (loudness, peak) {
            (Some(loudness), Some(peak)) if loudness > SILENT_BELOW => {
                let gain_db = (TARGET_LOUDNESS - loudness).min(MAX_BOOST_DB);
                Self {
                    gain_db,
                    limit: gain_db > 0.0 && peak + gain_db > MAX_PEAK_DB,
                }
            }
            _ => Self::default(),
        }
    }

    fn apply(self, source: impl Source + Send + 'static) -> Box<dyn Source + Send> {
        let source = source.amplify_decibel(self.gain_db as f32);
        if self.limit {
            // Reacts at once. Even a short delay would let sudden sounds, like drums, distort.
            let settings = LimitSettings::default()
                .with_threshold(MAX_PEAK_DB as f32)
                .with_attack(Duration::ZERO);
            Box::new(source.limit(settings))
        } else {
            Box::new(source)
        }
    }
}

/// Separate from the engine so the engine can be tested without playing sound.
pub trait Output {
    fn load(
        &mut self,
        path: &Path,
        level: Level,
        position: Duration,
        play: bool,
    ) -> Result<(), OutputError>;
    /// Stops the song and closes its file.
    fn unload(&mut self);
    fn set_playing(&mut self, playing: bool);
    /// From 0.0 to 1.0.
    fn set_volume(&mut self, volume: f32);
    fn position(&self) -> Duration;
    fn finished(&self) -> bool;
    /// Returns true once after the audio device changes or stops working. The song must then
    /// be loaded again.
    fn take_device_lost(&mut self) -> bool;
}

#[derive(Default)]
pub struct DeviceOutput {
    // Fields are dropped in order, so the player stops before its device closes.
    player: Option<Player>,
    device: Option<MixerDeviceSink>,
    device_lost: Arc<AtomicBool>,
    /// The loaded song, kept while paused so it can be opened again.
    path: Option<PathBuf>,
    level: Level,
    /// Where the current player started in the song, or where the song is paused.
    start: Duration,
    volume: f32,
}

impl DeviceOutput {
    fn open_device(&mut self) -> Result<&MixerDeviceSink, OutputError> {
        if self.device.is_none() {
            // Each device gets its own flag, so a late error from an old device is ignored.
            let lost = Arc::new(AtomicBool::new(false));
            let flag = lost.clone();
            let device_error = |e: rodio::DeviceSinkError| {
                OutputError::Device(format!("Hush couldn't use your audio device. {e}"))
            };
            let mut device = DeviceSinkBuilder::from_default_device()
                .map_err(device_error)?
                .with_error_callback(move |error: rodio::CpalError| {
                    // These are brief problems, and playback continues.
                    if !matches!(
                        error.kind(),
                        CpalErrorKind::Xrun | CpalErrorKind::RealtimeDenied
                    ) {
                        flag.store(true, Ordering::SeqCst);
                    }
                })
                .open_stream()
                .map_err(device_error)?;
            device.log_on_drop(false);
            self.device_lost = lost;
            self.device = Some(device);
        }
        self.device
            .as_ref()
            .ok_or_else(|| OutputError::Device("No audio device was found.".into()))
    }
}

/// Opens an MP3 at a position. Seeking here doesn't depend on the audio device, unlike
/// `Player::try_seek`, which waits forever if the device stops responding.
fn open_at(path: &Path, position: Duration) -> Result<impl Source + Send + 'static, OutputError> {
    let file_error =
        |e: &dyn std::fmt::Display| OutputError::File(format!("This MP3 can't be played. {e}"));
    let file = File::open(path).map_err(|e| file_error(&e))?;
    let mut decoder = Decoder::try_from(file).map_err(|e| file_error(&e))?;
    if !position.is_zero() {
        decoder.try_seek(position).map_err(|e| file_error(&e))?;
    }
    Ok(decoder)
}

impl Output for DeviceOutput {
    fn load(
        &mut self,
        path: &Path,
        level: Level,
        position: Duration,
        play: bool,
    ) -> Result<(), OutputError> {
        // Checks the file now, even when paused, so a bad file is reported straight away.
        let source = open_at(path, position)?;
        self.close();
        self.path = Some(path.to_path_buf());
        self.level = level;
        self.start = position;
        if !play {
            return Ok(());
        }
        let volume = self.volume;
        let player = Player::connect_new(self.open_device()?.mixer());
        // Set before adding the song so it can't start too loud.
        player.set_volume(loudness(volume));
        player.append(level.apply(source));
        self.player = Some(player);
        Ok(())
    }

    fn unload(&mut self) {
        self.close();
        self.path = None;
        self.start = Duration::ZERO;
    }

    fn set_playing(&mut self, playing: bool) {
        if !playing {
            self.start = self.position();
            self.close();
        } else if self.player.is_none() {
            if let Some(path) = self.path.clone() {
                if self.load(&path, self.level, self.start, true).is_err() {
                    // The engine loads the song again and reports what went wrong.
                    self.device_lost.store(true, Ordering::SeqCst);
                }
            }
        }
    }

    fn set_volume(&mut self, volume: f32) {
        self.volume = volume;
        if let Some(player) = &self.player {
            player.set_volume(loudness(volume));
        }
    }

    fn position(&self) -> Duration {
        let played = self.player.as_ref().map(Player::get_pos);
        self.start + played.unwrap_or_default()
    }

    fn finished(&self) -> bool {
        self.player.as_ref().is_some_and(Player::empty)
    }

    fn take_device_lost(&mut self) -> bool {
        let lost = self.device_lost.swap(false, Ordering::SeqCst);
        if lost {
            self.close();
        }
        lost
    }
}

impl DeviceOutput {
    /// Stops the song and closes the audio device, so Windows can sleep.
    fn close(&mut self) {
        self.player = None;
        self.device = None;
    }
}

/// People hear loudness on a curve, so this makes the volume slider feel even.
fn loudness(volume: f32) -> f32 {
    volume * volume
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::process::{self, CancelToken};
    use crate::download::tools::tests::fake_tools;
    use std::time::Instant;

    #[test]
    fn seeking_in_a_long_mp3_is_fast_and_accurate() {
        let dir = tempfile::tempdir().unwrap();
        let tools = fake_tools(&dir.path().join("data"));
        let mp3 = dir.path().join("long.mp3");
        let mut ffmpeg = std::process::Command::new(tools.path("ffmpeg"));
        ffmpeg.args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=600"]);
        ffmpeg.args(["-b:a", "192k"]).arg(&mp3);
        process::output(&mut ffmpeg, &CancelToken::default()).unwrap();

        let start = Instant::now();
        let source = open_at(&mp3, Duration::from_secs(590)).unwrap();
        let took = start.elapsed();
        println!("seek took {took:?}");
        let samples_per_second = source.sample_rate().get() * u32::from(source.channels().get());
        let remaining = source.count() as f64 / f64::from(samples_per_second);
        assert!((9.8..10.3).contains(&remaining), "{remaining} seconds left");
        // Debug builds are much slower than the released app.
        assert!(took < Duration::from_secs(2), "{took:?}");
    }

    #[test]
    fn the_audio_device_is_closed_unless_music_is_playing() {
        let dir = tempfile::tempdir().unwrap();
        let tools = fake_tools(&dir.path().join("data"));
        let mp3 = dir.path().join("song.mp3");
        let mut ffmpeg = std::process::Command::new(tools.path("ffmpeg"));
        ffmpeg.args(["-v", "error", "-f", "lavfi", "-i", "sine=duration=30"]);
        ffmpeg.args(["-b:a", "192k"]).arg(&mp3);
        process::output(&mut ffmpeg, &CancelToken::default()).unwrap();

        let mut output = DeviceOutput::default();
        output
            .load(&mp3, Level::default(), Duration::from_secs(12), false)
            .unwrap();
        assert!(
            output.device.is_none(),
            "a paused song doesn't open the device"
        );
        assert_eq!(output.position(), Duration::from_secs(12));
        assert!(!output.finished());

        // Pausing remembers the position and closes the device. Machines without sound
        // can't play, so the rest only runs where a device opens.
        output.set_playing(true);
        if output.device.is_some() {
            output.set_playing(false);
            assert!(output.device.is_none());
            assert!(output.position() >= Duration::from_secs(12));
        }
        output.unload();
        assert!(output.device.is_none());
        assert_eq!(output.position(), Duration::ZERO);
    }

    #[test]
    fn quiet_and_loud_songs_play_equally_loud() {
        let dir = tempfile::tempdir().unwrap();
        let tools = fake_tools(&dir.path().join("data"));
        // Average level in dB and highest sample, after balancing.
        let play = |filter: &str| {
            let mp3 = dir.path().join("song.mp3");
            let mut ffmpeg = std::process::Command::new(tools.path("ffmpeg"));
            ffmpeg.args(["-v", "error", "-y", "-f", "lavfi", "-i", filter]);
            ffmpeg.args(["-b:a", "192k"]).arg(&mp3);
            process::output(&mut ffmpeg, &CancelToken::default()).unwrap();
            let (loudness, peak) =
                crate::download::media::measure_loudness(&tools, &mp3, &CancelToken::default())
                    .unwrap();
            let level = Level::new(Some(loudness), Some(peak));
            let samples: Vec<f32> = level
                .apply(open_at(&mp3, Duration::ZERO).unwrap())
                .collect();
            let mean = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
            let highest = samples.iter().fold(0.0f32, |high, s| high.max(s.abs()));
            (10.0 * mean.log10(), highest, loudness, level)
        };
        // The test tone peaks at 1/8 of full volume.
        let (loud, _, loud_before, _) = play("sine=duration=5,volume=7");
        let (quiet, _, quiet_before, _) = play("sine=duration=5,volume=0.7");
        assert!(loud_before - quiet_before > 18.0);
        assert!((loud - quiet).abs() < 0.5, "{loud} dB and {quiet} dB");

        // Quiet music with short loud moments must be raised without distorting.
        let (_, highest, _, level) =
            play("sine=duration=8,volume='if(lt(mod(t,2),0.05),6,0.4)':eval=frame");
        assert!(level.limit, "{level:?}");
        assert!((0.5..=1.0).contains(&highest), "{highest}");
    }

    #[test]
    fn unmeasured_and_silent_songs_are_unchanged() {
        assert_eq!(Level::new(None, None), Level::default());
        assert_eq!(Level::new(Some(-70.0), Some(-120.0)), Level::default());
        assert_eq!(Level::new(Some(-8.0), Some(0.5)).gain_db, -6.0);
        assert_eq!(Level::new(Some(-40.0), Some(-20.0)).gain_db, MAX_BOOST_DB);
    }

    #[test]
    fn bad_files_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.mp3");
        assert!(matches!(
            open_at(&path, Duration::ZERO).err(),
            Some(OutputError::File(_))
        ));
        std::fs::write(&path, "not audio").unwrap();
        assert!(matches!(
            open_at(&path, Duration::ZERO).err(),
            Some(OutputError::File(_))
        ));
    }
}
