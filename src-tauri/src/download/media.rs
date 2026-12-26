//! Checks MP3s, writes their tags and prepares artwork.

use std::path::Path;
use std::process::Command;

use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::{Tag, TagType};
use serde::Deserialize;

use super::process::{self, CancelToken};
use super::tools::Tools;
use crate::error::{Error, Result};

#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    format: Option<ProbeFormat>,
}

#[derive(Deserialize)]
struct ProbeStream {
    codec_name: Option<String>,
    codec_type: Option<String>,
}

#[derive(Deserialize)]
struct ProbeFormat {
    format_name: Option<String>,
    duration: Option<String>,
}

/// Checks that a file is a playable MP3 and returns its length in milliseconds.
pub fn check_mp3(tools: &Tools, path: &Path, cancel: &CancelToken) -> Result<i64> {
    let not_mp3 = || Error::msg("That file isn't a valid MP3.");
    let mut command = Command::new(tools.path("ffprobe"));
    command
        .args(["-v", "quiet", "-of", "json", "-show_entries"])
        .arg("format=format_name,duration:stream=codec_name,codec_type")
        .arg("-i")
        .arg(path);
    let json = match process::output(&mut command, cancel) {
        Err(Error::Message(_)) => return Err(not_mp3()),
        other => other?,
    };
    let probe: Probe = serde_json::from_str(&json).map_err(|_| not_mp3())?;
    let format = probe.format.ok_or_else(not_mp3)?;
    let has_mp3_audio = probe.streams.iter().any(|stream| {
        stream.codec_type.as_deref() == Some("audio") && stream.codec_name.as_deref() == Some("mp3")
    });
    let seconds: f64 = format
        .duration
        .and_then(|d| d.parse().ok())
        .unwrap_or_default();
    if !has_mp3_audio || format.format_name.as_deref() != Some("mp3") || seconds <= 0.0 {
        return Err(not_mp3());
    }
    Ok((seconds * 1000.0).round() as i64)
}

/// Loudness given to silent files, which have no real value.
const SILENCE: f64 = -120.0;

/// Measures a song's average loudness in LUFS and its highest true peak in dBFS.
pub fn measure_loudness(tools: &Tools, path: &Path, cancel: &CancelToken) -> Result<(f64, f64)> {
    // ffmpeg reads the file through its input, because opening it by name would stop Hush from
    // renaming it until ffmpeg finished.
    let file = std::fs::File::open(path)?;
    let mut command = Command::new(tools.path("ffmpeg"));
    command
        .args(["-hide_banner", "-nostats", "-threads", "1", "-i", "pipe:0"])
        .args(["-map", "0:a:0", "-af", "ebur128=peak=true:framelog=quiet"])
        .args(["-f", "null", "-"]);
    // The summary comes last, with lines such as "I: -9.3 LUFS" and "Peak: -0.4 dBFS".
    let (mut loudness, mut peak) = (None, None);
    let read = |line: &str, name: &str, unit: &str| -> Option<f64> {
        let value = line.trim().strip_prefix(name)?.strip_suffix(unit)?;
        let value: f64 = value.trim().parse().ok()?;
        Some(value.max(SILENCE))
    };
    let ok = process::run_with_input(&mut command, file.into(), cancel, |line| {
        loudness = read(line, "I:", "LUFS").or(loudness);
        peak = read(line, "Peak:", "dBFS").or(peak);
    })?;
    match (ok, loudness, peak) {
        (true, Some(loudness), Some(peak)) => Ok((loudness, peak)),
        _ => Err(Error::msg("its loudness couldn't be measured")),
    }
}

/// Makes two square JPEGs from a thumbnail: one for the MP3 and a small one for the app.
pub fn make_artwork(
    tools: &Tools,
    thumbnail: &Path,
    cover: &Path,
    small: &Path,
    cancel: &CancelToken,
) -> Result<()> {
    let mut command = Command::new(tools.path("ffmpeg"));
    command
        .args(["-v", "error", "-nostdin", "-y", "-i"])
        .arg(thumbnail);
    for (size, output) in [(600, cover), (192, small)] {
        command
            .args(["-map", "0:v:0", "-frames:v", "1", "-q:v", "3", "-vf"])
            .arg(format!(
                "crop='min(iw,ih)':'min(iw,ih)',scale={size}:{size},format=yuvj420p"
            ))
            .args(["-update", "1"])
            .arg(output);
    }
    process::output(&mut command, cancel)?;
    Ok(())
}

/// Details read from an MP3's tags. Empty fields weren't in the tags.
#[derive(Default)]
pub struct FoundTags {
    pub title: String,
    pub artist: String,
    pub source_url: Option<String>,
    pub cover: Option<Vec<u8>>,
}

/// Reads an MP3's tags. A file without readable tags gives empty details.
pub fn read_tags(path: &Path) -> FoundTags {
    let Ok(file) = lofty::read_from_path(path) else {
        return FoundTags::default();
    };
    let Some(tag) = file.tag(TagType::Id3v2).or_else(|| file.first_tag()) else {
        return FoundTags::default();
    };
    FoundTags {
        title: tag.title().map(|t| t.into_owned()).unwrap_or_default(),
        artist: tag.artist().map(|a| a.into_owned()).unwrap_or_default(),
        source_url: tag.comment().map(|c| c.trim().to_string()),
        cover: tag
            .pictures()
            .iter()
            .find(|p| p.pic_type() == PictureType::CoverFront)
            .or_else(|| tag.pictures().first())
            .map(|p| p.data().to_vec()),
    }
}

/// Saves ID3v2.3 tags, which older music apps can also read. Without a new cover, the existing
/// artwork is kept. `source_url` records where the song came from, so it can be recognized if
/// the library has to be added again.
pub fn write_tags(
    path: &Path,
    title: &str,
    artist: &str,
    cover: Option<Vec<u8>>,
    source_url: Option<&str>,
) -> Result<()> {
    let tag_error = |e: &dyn std::fmt::Display| Error::msg(format!("Couldn't save MP3 tags: {e}"));
    let mut tag = lofty::read_from_path(path)
        .map_err(|e| tag_error(&e))?
        .tag(TagType::Id3v2)
        .cloned()
        .unwrap_or_else(|| Tag::new(TagType::Id3v2));
    tag.set_title(title.to_string());
    if artist.is_empty() {
        tag.remove_artist();
    } else {
        tag.set_artist(artist.to_string());
    }
    if let Some(url) = source_url {
        // Saved as a comment, which every music app keeps.
        tag.set_comment(url.to_string());
    }
    if let Some(cover) = cover {
        while !tag.pictures().is_empty() {
            tag.remove_picture(0);
        }
        tag.push_picture(
            Picture::unchecked(cover)
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Jpeg)
                .build(),
        );
    }
    let options = WriteOptions::new().remove_others(true).use_id3v23(true);
    tag.save_to_path(path, options).map_err(|e| tag_error(&e))
}

#[cfg(test)]
mod tests {
    use super::super::tools::tests::fake_tools;
    use super::*;

    fn ffmpeg(tools: &Tools, args: &[&str], output: &Path) {
        let mut command = Command::new(tools.path("ffmpeg"));
        command.args(["-v", "error", "-f", "lavfi"]).args(args);
        process::output(command.arg(output), &CancelToken::default()).unwrap();
    }

    #[test]
    fn tags_and_artwork_are_saved_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let tools = fake_tools(&dir.path().join("data"));
        let cancel = CancelToken::default();
        let path = |name: &str| dir.path().join(name);
        let (mp3, thumb) = (path("a.mp3"), path("thumb.webp"));
        ffmpeg(&tools, &["-i", "sine=duration=2", "-b:a", "192k"], &mp3);
        ffmpeg(
            &tools,
            &[
                "-i",
                "color=red:size=1280x720",
                "-frames:v",
                "1",
                "-c:v",
                "png",
                "-f",
                "image2",
            ],
            &thumb,
        );

        make_artwork(
            &tools,
            &thumb,
            &path("cover.jpg"),
            &path("small.jpg"),
            &cancel,
        )
        .unwrap();
        let cover = std::fs::read(path("cover.jpg")).unwrap();
        assert!(cover.starts_with(&[0xFF, 0xD8]));
        assert!(path("small.jpg").metadata().unwrap().len() < cover.len() as u64);

        let url = "https://www.youtube.com/watch?v=video000001";
        write_tags(&mp3, "밤편지 é", "아이유", Some(cover.clone()), Some(url)).unwrap();
        // "ID3" followed by major version 3 means ID3v2.3.
        assert!(std::fs::read(&mp3).unwrap().starts_with(b"ID3\x03"));

        write_tags(&mp3, "New title", "", None, None).unwrap();
        let file = lofty::read_from_path(&mp3).unwrap();
        let tag = file.tag(TagType::Id3v2).unwrap();
        assert_eq!(tag.title().as_deref(), Some("New title"));
        assert_eq!(tag.artist(), None);
        assert_eq!(tag.pictures().len(), 1);
        assert_eq!(tag.pictures()[0].data(), cover);

        write_tags(&mp3, "밤편지 é", "아이유", None, None).unwrap();
        let file = lofty::read_from_path(&mp3).unwrap();
        let tag = file.tag(TagType::Id3v2).unwrap();
        assert_eq!(tag.title().as_deref(), Some("밤편지 é"));
        assert_eq!(tag.artist().as_deref(), Some("아이유"));
        let found = read_tags(&mp3);
        assert_eq!(
            (found.title.as_str(), found.artist.as_str()),
            ("밤편지 é", "아이유")
        );
        assert_eq!(
            found.source_url.as_deref(),
            Some(url),
            "edits keep the source link"
        );
        assert_eq!(found.cover, Some(cover.clone()));

        let duration = check_mp3(&tools, &mp3, &cancel).unwrap();
        assert!((1900..2200).contains(&duration), "{duration}");
    }

    #[test]
    fn rejects_files_that_are_not_mp3s() {
        let dir = tempfile::tempdir().unwrap();
        let tools = fake_tools(&dir.path().join("data"));
        let cancel = CancelToken::default();
        let text = dir.path().join("text.mp3");
        std::fs::write(&text, "not audio").unwrap();
        assert!(check_mp3(&tools, &text, &cancel).is_err());
        assert!(check_mp3(&tools, &dir.path().join("missing.mp3"), &cancel).is_err());

        // A WAV file that has been renamed to .mp3.
        let wav = dir.path().join("wav.mp3");
        ffmpeg(&tools, &["-i", "sine=duration=1", "-f", "wav"], &wav);
        assert!(check_mp3(&tools, &wav, &cancel).is_err());
    }
}
