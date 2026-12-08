//! Accepts only links to single YouTube videos and reduces them to a video ID, so text
//! that the user pastes never reaches yt-dlp.

use url::{Host, Url};

use crate::{Error, Result};

pub fn parse_video_id(input: &str) -> Result<String> {
    let not_youtube = || Error::invalid("Paste a full YouTube link that starts with https://.");
    let url = Url::parse(input.trim()).map_err(|_| not_youtube())?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return Err(not_youtube());
    }
    let Some(Host::Domain(host)) = url.host() else {
        return Err(not_youtube());
    };
    let mut segments = url.path_segments().ok_or_else(not_youtube)?;
    let first = segments.next().unwrap_or_default();

    let id = match host {
        "youtu.be" => Some(first.to_string()),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" | "music.youtube.com" => match first {
            "watch" => url
                .query_pairs()
                .find(|(key, _)| key == "v")
                .map(|(_, value)| value.into_owned()),
            "shorts" | "live" | "embed" => segments.next().map(str::to_string),
            "playlist" => {
                return Err(Error::invalid(
                    "Hush can't import whole playlists. Paste a link to one video.",
                ))
            }
            _ => None,
        },
        _ => return Err(not_youtube()),
    };

    id.filter(|id| is_video_id(id))
        .ok_or_else(|| Error::invalid("That link doesn't point to a YouTube video."))
}

pub fn is_video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The only kind of URL that Hush passes to yt-dlp.
pub fn watch_url(video_id: &str) -> String {
    format!("https://www.youtube.com/watch?v={video_id}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_video_links() {
        for link in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "  https://youtube.com/watch?list=PL123&v=aqz-KE-bpKQ&t=3s ",
            "https://m.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://music.youtube.com/watch?v=aqz-KE-bpKQ&si=x",
            "https://youtu.be/aqz-KE-bpKQ?si=x",
            "https://www.youtube.com/shorts/aqz-KE-bpKQ",
            "HTTPS://WWW.YOUTUBE.COM/watch?v=aqz-KE-bpKQ",
        ] {
            assert_eq!(parse_video_id(link).unwrap(), "aqz-KE-bpKQ", "{link}");
        }
    }

    #[test]
    fn rejects_everything_else() {
        for link in [
            "",
            "aqz-KE-bpKQ",
            "--exec=calc.exe",
            "file:///C:/Windows/win.ini",
            "http://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://youtube.com.evil.example/watch?v=aqz-KE-bpKQ",
            "https://evil.example/www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://notyoutube.com/watch?v=aqz-KE-bpKQ",
            "https://youtube.com@evil.example/watch?v=aqz-KE-bpKQ",
            "https://user:pass@youtube.com/watch?v=aqz-KE-bpKQ",
            "https://www.youtube.com:8443/watch?v=aqz-KE-bpKQ",
            "https://127.0.0.1/watch?v=aqz-KE-bpKQ",
            "https://www.youtube.com/watch?v=--exec=calc",
            "https://www.youtube.com/watch?v=aqz-KE-bpK%26",
            "https://www.youtube.com/playlist?list=PL123",
            "https://www.youtube.com/@BlenderOfficial",
            "https://youtu.be/",
        ] {
            assert!(parse_video_id(link).is_err(), "{link}");
        }
    }
}
