//! Downloads the audio for one YouTube video.

use std::path::{Path, PathBuf};
use std::process::Command;

use hush_core::youtube;
use serde::Deserialize;

use super::process::{self, CancelToken};
use super::tools::Tools;
use crate::error::{Error, Result};

const META: &str = "HUSH-META ";
const PROGRESS: &str = "HUSH-PROGRESS ";
const CONVERT: &str = "HUSH-CONVERT";
/// MP3s are stereo, so a larger surround track would only waste data.
const STEREO_FIRST: &str = "bestaudio[audio_channels<=?2]/bestaudio/best";

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Metadata {
    id: String,
    title: Option<String>,
    artist: Option<String>,
    channel: Option<String>,
    uploader: Option<String>,
}

impl Metadata {
    pub fn title(&self) -> String {
        self.title
            .clone()
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "Untitled".into())
    }

    pub fn artist(&self) -> String {
        let name = [&self.artist, &self.channel, &self.uploader]
            .into_iter()
            .flatten()
            .find(|name| !name.trim().is_empty());
        // YouTube Music's automatic channels are named "Artist - Topic".
        name.map(|n| n.trim_end_matches(" - Topic").to_string())
            .unwrap_or_default()
    }
}

pub enum Update<'a> {
    Found(&'a Metadata),
    Percent(f64),
    Converting,
}

pub struct Downloaded {
    pub metadata: Metadata,
    pub mp3: PathBuf,
    pub thumbnail: Option<PathBuf>,
}

pub fn download(
    tools: &Tools,
    ytdlp: &Path,
    video_id: &str,
    work_dir: &Path,
    cancel: &CancelToken,
    mut on_update: impl FnMut(Update),
) -> Result<Downloaded> {
    // The ID was checked when the link was added. It is checked again here because it
    // becomes part of a command.
    if !youtube::is_video_id(video_id) {
        return Err(Error::msg("That isn't a valid YouTube video ID."));
    }

    let mut runtime = std::ffi::OsString::from("deno:");
    runtime.push(tools.path("deno"));
    let mut command = Command::new(ytdlp);
    command
        .args(["--ignore-config", "--no-plugin-dirs", "--no-playlist"])
        .args([
            "--no-remote-components",
            "--no-js-runtimes",
            "--js-runtimes",
        ])
        .arg(runtime)
        .arg("--ffmpeg-location")
        .arg(tools.dir())
        .arg("--cache-dir")
        .arg(&tools.cache)
        .arg("--paths")
        .arg(work_dir)
        .args(["--output", "audio.%(ext)s"])
        .args(["--match-filters", "!is_live"])
        .args(["--format", STEREO_FIRST, "--extract-audio"])
        .args(["--audio-format", "mp3", "--audio-quality", "192K"])
        .args(["--write-thumbnail", "--socket-timeout", "30"])
        .args([
            "--color",
            "never",
            "--no-simulate",
            "--progress",
            "--newline",
        ])
        .arg("--print")
        .arg(format!(
            "before_dl:{META}%(.{{id,title,artist,channel,uploader}})j"
        ))
        .arg("--progress-template")
        .arg(format!("download:{PROGRESS}%(progress._percent_str)s"))
        .arg("--progress-template")
        .arg(format!("postprocess:{CONVERT}"))
        .arg("--")
        .arg(youtube::watch_url(video_id))
        .current_dir(work_dir);

    let mut metadata = None;
    let mut errors = Vec::new();
    let ok = process::run(&mut command, cancel, |line| {
        if let Some(json) = line.strip_prefix(META) {
            if let Ok(found) = serde_json::from_str::<Metadata>(json) {
                on_update(Update::Found(&found));
                metadata = Some(found);
            }
        } else if let Some(percent) = line.strip_prefix(PROGRESS) {
            if let Ok(percent) = percent.trim().trim_end_matches('%').parse() {
                on_update(Update::Percent(percent));
            }
        } else if line.starts_with(CONVERT) {
            on_update(Update::Converting);
        } else if let Some(error) = line.strip_prefix("ERROR:") {
            errors.push(error.trim().to_string());
        }
    })?;
    if !ok {
        return Err(Error::msg(friendly_error(
            errors.last().map_or("", String::as_str),
        )));
    }

    // Live streams are skipped without an error, so there is no file or metadata.
    let mp3 = work_dir.join("audio.mp3");
    let metadata = metadata.filter(|_| mp3.is_file()).ok_or_else(|| {
        Error::msg("There was nothing to download. Hush can't save live streams.")
    })?;
    if metadata.id != video_id {
        return Err(Error::msg("YouTube returned a different video."));
    }
    let thumbnail = ["jpg", "jpeg", "png", "webp"]
        .iter()
        .map(|extension| work_dir.join(format!("audio.{extension}")))
        .find(|path| path.is_file());
    Ok(Downloaded {
        metadata,
        mp3,
        thumbnail,
    })
}

fn friendly_error(error: &str) -> String {
    let has = |words: &[&str]| words.iter().any(|word| error.contains(word));
    if has(&[
        "getaddrinfo",
        "Failed to resolve",
        "timed out",
        "Connection refused",
        "Unable to connect",
        "Network is unreachable",
    ]) {
        return "Hush couldn't reach YouTube. Check your internet connection and try again.".into();
    }
    if has(&["Private video"]) {
        return "This video is private.".into();
    }
    if has(&["confirm your age"]) {
        return "This video is age-restricted. Hush can't download it because it doesn't use a YouTube account.".into();
    }
    if has(&["confirm you’re not a bot", "confirm you're not a bot"]) {
        return "YouTube is asking for a sign-in check, which Hush doesn't support. Try again later.".into();
    }
    if has(&["Video unavailable", "has been removed"]) {
        return "This video isn't available.".into();
    }
    if has(&["No space left"]) {
        return "There isn't enough disk space.".into();
    }
    let detail: String = error.chars().take(300).collect();
    format!("The download failed. Try “Update downloader”, then try again. {detail}")
        .trim_end()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_the_best_artist_name() {
        let parse = |json| serde_json::from_str::<Metadata>(json).unwrap();
        let topic = parse(r#"{"id":"x","title":" ","artist":null,"channel":"IU - Topic"}"#);
        assert_eq!(
            (topic.title(), topic.artist()),
            ("Untitled".into(), "IU".into())
        );
        let music = parse(r#"{"title":"T","artist":"A","channel":"C"}"#);
        assert_eq!((music.title(), music.artist()), ("T".into(), "A".into()));
        assert_eq!(parse("{}").artist(), "");
    }

    #[test]
    fn explains_common_errors() {
        assert!(friendly_error("[youtube] x: Private video. Sign in").contains("private"));
        assert!(
            friendly_error("<urlopen error [Errno 11001] getaddrinfo failed>").contains("internet")
        );
        assert!(friendly_error("Something new").ends_with("Something new"));
        assert!(friendly_error("").ends_with("try again."));
    }
}
