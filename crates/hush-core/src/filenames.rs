//! Filenames that are safe on both Windows and Android.

/// Leaves room for long folder paths. Counted in UTF-8 bytes because Android limits
/// filenames to 255 bytes, and non-Latin letters use several bytes each.
const MAX_STEM_BYTES: usize = 150;

/// The permanent filename for a song: `Artist - Title [a1b2c3d4].mp3`.
///
/// The short ID keeps names unique even if they differ only by capitalization. It also
/// means a name can never be a reserved Windows name such as `CON` or end in a dot or space.
pub fn track_filename(artist: &str, title: &str, track_id: &str) -> String {
    let artist = clean(artist);
    let title = clean(title);
    let stem = match (artist.is_empty(), title.is_empty()) {
        (false, false) => format!("{artist} - {title}"),
        (true, false) => title,
        (false, true) => artist,
        (true, true) => "Untitled".to_string(),
    };
    let stem = truncate(&stem, MAX_STEM_BYTES);
    let stem = if is_reserved(stem) {
        format!("_{stem}")
    } else {
        stem.to_string()
    };
    let short_id: String = track_id
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(8)
        .collect();
    format!("{stem} [{short_id}].mp3")
}

/// Windows also reserves these names when they are followed by a dot, as in `CON.song`.
fn is_reserved(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or_default().trim_end();
    let upper = base.to_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let mut chars = upper.chars();
    let prefix: String = chars.by_ref().take(3).collect();
    let rest: String = chars.collect();
    matches!(prefix.as_str(), "COM" | "LPT")
        && matches!(
            rest.as_str(),
            "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
        )
}

fn clean(text: &str) -> String {
    let replaced: String = text
        .chars()
        .filter(|c| !is_invisible(*c))
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => ' ',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let joined = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.trim_matches(['.', ' ']).to_string()
}

/// Text-direction marks can make a filename look different from what it really is.
fn is_invisible(c: char) -> bool {
    matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}')
}

fn truncate(text: &str, max_bytes: usize) -> &str {
    let mut end = text.len().min(max_bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].trim_end_matches(['.', ' '])
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "a1b2c3d4-0000-4000-8000-000000000000";

    #[test]
    fn keeps_unicode_and_adds_the_short_id() {
        assert_eq!(
            track_filename("아이유", "밤편지 (Café)", ID),
            "아이유 - 밤편지 (Café) [a1b2c3d4].mp3"
        );
    }

    #[test]
    fn removes_unsafe_characters() {
        let name = track_filename("AC/DC", "..\\..\\a:b*c?\r\n\"<d>|\u{202E}3pm.", ID);
        assert_eq!(name, "AC DC - a b c d 3pm [a1b2c3d4].mp3");
    }

    #[test]
    fn handles_missing_names() {
        assert_eq!(track_filename("", "Song", ID), "Song [a1b2c3d4].mp3");
        assert_eq!(track_filename("???", "...", ID), "Untitled [a1b2c3d4].mp3");
    }

    #[test]
    fn avoids_reserved_windows_names() {
        assert_eq!(
            track_filename("", "con.song", ID),
            "_con.song [a1b2c3d4].mp3"
        );
        assert_eq!(track_filename("", "LPT1", ID), "_LPT1 [a1b2c3d4].mp3");
        assert_eq!(track_filename("", "Concert", ID), "Concert [a1b2c3d4].mp3");
        // Must not panic on multi-byte text.
        assert_eq!(track_filename("", "밤밤", ID), "밤밤 [a1b2c3d4].mp3");
    }

    #[test]
    fn limits_length_without_splitting_characters() {
        let name = track_filename("밤".repeat(200).as_str(), "편지", ID);
        assert!(name.len() <= MAX_STEM_BYTES + " [a1b2c3d4].mp3".len());
        assert!(name.ends_with("밤 [a1b2c3d4].mp3"));
    }
}
