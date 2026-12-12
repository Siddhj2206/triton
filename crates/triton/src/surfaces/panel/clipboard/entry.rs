//! How an entry reads: its kind, its two lines in the list and its search text.

use std::time::SystemTime;

use triton_design::icon::Icon;
use triton_engine::Rgba;
use triton_services::{ClipContent, ClipEntry, SECRET_TTL};

use crate::surfaces::notifications::card::age;

/// Characters of a title worth shaping; the row cuts it off long before.
const TITLE: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Secret,
    Image,
    Files,
    Color,
    Link,
    Text,
}

pub(crate) fn kind(entry: &ClipEntry) -> Kind {
    if entry.sensitive {
        return Kind::Secret;
    }
    match &entry.content {
        ClipContent::Image { .. } => Kind::Image,
        ClipContent::Files(_) => Kind::Files,
        ClipContent::Text(text) => {
            let text = text.trim();
            if color(text).is_some() {
                Kind::Color
            } else if link(text).is_some() {
                Kind::Link
            } else {
                Kind::Text
            }
        }
    }
}

/// `#RGB`, `#RRGGBB` or `#RRGGBBAA`.
pub(crate) fn color(text: &str) -> Option<Rgba> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let wide: String = match hex.len() {
        3 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex.to_owned(),
        _ => return None,
    };
    let channel = |at: usize| {
        let byte = u8::from_str_radix(wide.get(at..at + 2)?, 16).ok()?;
        Some(f32::from(byte) / 255.0)
    };
    Some(Rgba::from_rgba(
        channel(0)?,
        channel(2)?,
        channel(4)?,
        channel(6).unwrap_or(1.0),
    ))
}

/// The host of a single web address.
fn link(text: &str) -> Option<&str> {
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))?;
    if text.contains(char::is_whitespace) {
        return None;
    }
    rest.split(['/', '?', '#']).next().filter(|h| !h.is_empty())
}

/// The last part of a `file://` URI.
pub(crate) fn file_name(uri: &str) -> String {
    let path = uri.trim_end_matches('/');
    let name = path.rsplit('/').next().unwrap_or(path);
    name.replace("%20", " ")
}

pub(crate) fn glyph(kind: Kind) -> Icon {
    match kind {
        Kind::Secret => Icon::Key,
        Kind::Image => Icon::Image,
        Kind::Files => Icon::Folder,
        Kind::Color => Icon::Palette,
        Kind::Link => Icon::Link,
        Kind::Text => Icon::Notes,
    }
}

/// The first line, kept short enough to shape cheaply.
pub(crate) fn title(entry: &ClipEntry) -> String {
    match (&entry.content, kind(entry)) {
        (_, Kind::Secret) => "••••••••••".to_owned(),
        (ClipContent::Image { .. }, _) => "Image".to_owned(),
        (ClipContent::Files(files), _) => match files.as_ref() {
            [only] => file_name(only),
            many => format!("{} files", many.len()),
        },
        (ClipContent::Text(text), kind) => {
            let line = text.trim().lines().next().unwrap_or_default();
            // Copied spaces or line breaks would leave the row without a name.
            if line.is_empty() {
                return "Blank text".to_owned();
            }
            let line = if kind == Kind::Link {
                line.split_once("://").map_or(line, |(_, rest)| rest)
            } else {
                line
            };
            line.chars().take(TITLE).collect()
        }
    }
}

/// Seconds a secret has left.
pub(crate) fn seconds_left(entry: &ClipEntry, now: SystemTime) -> u64 {
    let kept = now.duration_since(entry.copied_at).unwrap_or_default();
    SECRET_TTL.saturating_sub(kept).as_secs()
}

/// `4 min ago`, or `just now`.
pub(crate) fn copied(entry: &ClipEntry, now: SystemTime) -> String {
    let elapsed = now.duration_since(entry.copied_at).unwrap_or_default();
    match age(elapsed).as_str() {
        "now" => "just now".to_owned(),
        short => format!("{short} ago"),
    }
}

/// `412 KB`, `3 B`, `1.2 MB`.
pub(crate) fn size(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", bytes / 1024),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

/// The second line.
pub(crate) fn detail(entry: &ClipEntry, now: SystemTime) -> String {
    let when = copied(entry, now);
    let what = match (&entry.content, kind(entry)) {
        (_, Kind::Secret) => {
            return format!("Hidden · clears in {} s", seconds_left(entry, now));
        }
        (ClipContent::Image { png, width, height }, _) => {
            format!("{width} × {height} · {}", size(png.len()))
        }
        (ClipContent::Files(files), _) => {
            let names: Vec<String> = files.iter().take(3).map(|f| file_name(f)).collect();
            if files.len() == 1 {
                "File".to_owned()
            } else {
                names.join(", ")
            }
        }
        (ClipContent::Text(text), Kind::Link) => link(text.trim()).unwrap_or("Link").to_owned(),
        (_, Kind::Color) => "Color".to_owned(),
        _ => "Text".to_owned(),
    };
    format!("{what} · {when}")
}

/// Whether `needle` (lower case) is in what the entry shows or holds. Secrets
/// answer only to an empty search.
pub(crate) fn mentions(entry: &ClipEntry, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    if entry.sensitive {
        return false;
    }
    let found = |text: &str| text.to_lowercase().contains(needle);
    match &entry.content {
        ClipContent::Text(text) => found(text),
        ClipContent::Files(files) => files.iter().any(|f| found(&file_name(f))),
        _ => found("image"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_and_links_are_told_apart_from_text() {
        assert!(color("#2458C8").is_some() && color("#fff").is_some());
        assert!(color("#hashtag").is_none() && color("2458C8").is_none());
        assert_eq!(link("https://m3.material.io/blog"), Some("m3.material.io"));
        assert_eq!(link("see https://a.test"), None);
        assert_eq!(file_name("file:///home/me/My%20notes.md"), "My notes.md");
        assert_eq!(size(2248), "2 KB");
    }

    #[test]
    fn copied_spaces_still_have_a_name() {
        let entry = ClipEntry {
            id: 1,
            content: ClipContent::Text(" \n\t ".into()),
            pinned: false,
            sensitive: false,
            copied_at: SystemTime::UNIX_EPOCH,
        };
        assert_eq!(title(&entry), "Blank text");
    }
}
