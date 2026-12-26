//! Filenames that are safe on both Windows and Android.

/// Leaves room for long folder paths. Counted in UTF-8 bytes because Android limits
/// filenames to 255 bytes, and non-Latin letters use several bytes each.
const MAX_STEM_BYTES: usize = 150;

/// The filename for a song: `Title.mp3`. If `number` is above 1, it is added to tell songs with
/// the same title apart, as in `Title (2).mp3`.
pub fn track_filename(title: &str, number: usize) -> String {
    let title = clean(title);
    let title = if title.is_empty() { "Untitled" } else { &title };
    let stem = truncate(title, MAX_STEM_BYTES);
    // Windows doesn't allow names such as `CON`, even with an extension.
    let prefix = if is_reserved(stem) { "_" } else { "" };
    if number > 1 {
        format!("{prefix}{stem} ({number}).mp3")
    } else {
        format!("{prefix}{stem}.mp3")
    }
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

    #[test]
    fn uses_only_the_title() {
        assert_eq!(track_filename("밤편지 (Café)", 1), "밤편지 (Café).mp3");
        assert_eq!(track_filename("Song", 2), "Song (2).mp3");
    }

    #[test]
    fn removes_unsafe_characters() {
        let name = track_filename("..\\..\\a:b*c?\r\n\"<d>|\u{202E}3pm.", 1);
        assert_eq!(name, "a b c d 3pm.mp3");
        assert_eq!(track_filename("AC/DC", 1), "AC DC.mp3");
    }

    #[test]
    fn handles_missing_names() {
        assert_eq!(track_filename("...", 1), "Untitled.mp3");
        assert_eq!(track_filename("???", 3), "Untitled (3).mp3");
    }

    #[test]
    fn avoids_reserved_windows_names() {
        assert_eq!(track_filename("con", 1), "_con.mp3");
        assert_eq!(track_filename("con.song", 1), "_con.song.mp3");
        assert_eq!(track_filename("LPT1", 2), "_LPT1 (2).mp3");
        assert_eq!(track_filename("Concert", 1), "Concert.mp3");
        // Must not panic on multi-byte text.
        assert_eq!(track_filename("밤밤", 1), "밤밤.mp3");
    }

    #[test]
    fn limits_length_without_splitting_characters() {
        let name = track_filename("밤".repeat(200).as_str(), 1);
        assert!(name.len() <= MAX_STEM_BYTES + ".mp3".len());
        assert!(name.ends_with("밤.mp3"));
    }
}
