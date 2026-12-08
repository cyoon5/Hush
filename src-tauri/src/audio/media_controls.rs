//! Connects the player to media keys and the Windows media controls.

use std::path::{Path, PathBuf};
use std::time::Duration;

use hush_core::library::Track;
use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};

use super::engine::{Command, PlayerHandle};

const SEEK_STEP: Duration = Duration::from_secs(10);

pub struct WindowsControls {
    controls: MediaControls,
    /// Shown when a song has no cover. Otherwise, Windows keeps showing the previous cover.
    default_cover: PathBuf,
    /// The song and revision Windows is showing.
    shown: Option<(String, i64)>,
}

impl WindowsControls {
    /// `hwnd` is the main window's handle.
    pub fn new(hwnd: *mut std::ffi::c_void, default_cover: PathBuf) -> Result<Self, String> {
        let controls = MediaControls::new(PlatformConfig {
            display_name: "Hush",
            dbus_name: "hush",
            hwnd: Some(hwnd),
        })
        .map_err(|e| e.to_string())?;
        Ok(Self {
            controls,
            default_cover,
            shown: None,
        })
    }

    pub fn attach(&mut self, player: PlayerHandle) -> Result<(), String> {
        self.controls
            .attach(move |event| {
                if let Some(command) = command_for(event) {
                    let _ = player.send(command);
                }
            })
            .map_err(|e| e.to_string())
    }

    pub fn update(
        &mut self,
        track: Option<&Track>,
        cover: Option<&Path>,
        playing: bool,
        position: Duration,
    ) {
        let Some(track) = track else {
            self.shown = None;
            let _ = self.controls.set_playback(MediaPlayback::Stopped);
            return;
        };
        let version = (track.id.clone(), track.revision);
        if self.shown.as_ref() != Some(&version) {
            let cover = cover
                .filter(|path| path.is_file())
                .unwrap_or(&self.default_cover);
            let cover_url = format!("file://{}", cover.display());
            let metadata = MediaMetadata {
                title: Some(&track.title),
                artist: Some(&track.artist),
                album: Some(""),
                cover_url: Some(&cover_url),
                duration: Some(Duration::from_millis(track.duration_ms.max(0) as u64)),
            };
            // If the cover can't be loaded, still show the song's details.
            if self.controls.set_metadata(metadata.clone()).is_err() {
                let _ = self.controls.set_metadata(MediaMetadata {
                    cover_url: None,
                    ..metadata
                });
            }
            self.shown = Some(version);
        }
        let progress = Some(MediaPosition(position));
        let _ = self.controls.set_playback(if playing {
            MediaPlayback::Playing { progress }
        } else {
            MediaPlayback::Paused { progress }
        });
    }
}

fn command_for(event: MediaControlEvent) -> Option<Command> {
    let seek = |direction, step: Duration| {
        let ms = i64::try_from(step.as_millis()).unwrap_or(i64::MAX);
        Command::SeekBy(match direction {
            SeekDirection::Forward => ms,
            SeekDirection::Backward => -ms,
        })
    };
    Some(match event {
        MediaControlEvent::Play => Command::Play,
        MediaControlEvent::Pause | MediaControlEvent::Stop => Command::Pause,
        MediaControlEvent::Toggle => Command::Toggle,
        MediaControlEvent::Next => Command::Next,
        MediaControlEvent::Previous => Command::Previous,
        MediaControlEvent::Seek(direction) => seek(direction, SEEK_STEP),
        MediaControlEvent::SeekBy(direction, step) => seek(direction, step),
        MediaControlEvent::SetPosition(MediaPosition(position)) => Command::Seek(position),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_keys_control_the_player() {
        assert!(matches!(
            command_for(MediaControlEvent::Stop),
            Some(Command::Pause)
        ));
        assert!(matches!(
            command_for(MediaControlEvent::Seek(SeekDirection::Backward)),
            Some(Command::SeekBy(-10_000))
        ));
        assert!(command_for(MediaControlEvent::Quit).is_none());
    }
}
