//! Plays one MP3 at a time on the default audio device.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use rodio::{CpalErrorKind, Decoder, DeviceSinkBuilder, MixerDeviceSink, Player, Source};

#[derive(Debug, Clone, PartialEq)]
pub enum OutputError {
    /// There is a problem with the audio device, so trying another song won't help.
    Device(String),
    /// There is a problem with this file.
    File(String),
}

/// Separate from the engine so the engine can be tested without playing sound.
pub trait Output {
    fn load(&mut self, path: &Path, position: Duration, play: bool) -> Result<(), OutputError>;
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
    /// Where the current player started in the song.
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
    fn load(&mut self, path: &Path, position: Duration, play: bool) -> Result<(), OutputError> {
        let path = PathBuf::from(path);
        let source = open_at(&path, position)?;
        self.player = None;
        let volume = self.volume;
        let player = Player::connect_new(self.open_device()?.mixer());
        // Set these before adding the song so it can't start too loud or when paused.
        player.set_volume(loudness(volume));
        if !play {
            player.pause();
        }
        player.append(source);
        self.player = Some(player);
        self.start = position;
        Ok(())
    }

    fn unload(&mut self) {
        self.player = None;
        self.start = Duration::ZERO;
    }

    fn set_playing(&mut self, playing: bool) {
        if let Some(player) = &self.player {
            if playing {
                player.play();
            } else {
                player.pause();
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
            self.player = None;
            self.device = None;
        }
        lost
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
