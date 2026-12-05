//! What has been copied, and the rules for keeping it. Memory only: nothing
//! copied is written to disk.

use std::fmt;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

/// Unpinned entries kept.
const KEPT: usize = 100;
/// And at most this much of them together.
const KEPT_BYTES: usize = 32 * 1024 * 1024;
/// Pinned entries are kept until unpinned, but no more than this many, nor
/// this much together: a pin past either is refused.
const PINNED: usize = 500;
const PINNED_BYTES: usize = 128 * 1024 * 1024;
/// A secret is forgotten this long after it was copied.
pub const SECRET_TTL: Duration = Duration::from_secs(30);

/// What an entry holds.
#[derive(Clone, PartialEq, Eq)]
pub enum ClipContent {
    Text(Arc<str>),
    Image {
        png: Arc<[u8]>,
        width: u32,
        height: u32,
    },
    /// `file://` URIs, as a file manager copies them.
    Files(Arc<[String]>),
}

impl ClipContent {
    /// Bytes held.
    fn len(&self) -> usize {
        match self {
            Self::Text(text) => text.len(),
            Self::Image { png, .. } => png.len(),
            Self::Files(files) => files.iter().map(String::len).sum(),
        }
    }
}

// Copied things are private, so they never reach a log.
impl fmt::Debug for ClipContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => write!(f, "Text({} bytes)", text.len()),
            Self::Image { width, height, .. } => write!(f, "Image({width}x{height})"),
            Self::Files(files) => write!(f, "Files({})", files.len()),
        }
    }
}

impl ClipContent {
    /// Text as copied, or the image a PNG holds. `None` for nothing worth
    /// keeping.
    #[must_use]
    pub fn from_bytes(mime: &str, bytes: Vec<u8>) -> Option<Self> {
        if mime == "image/png" {
            let (width, height) = png_size(&bytes)?;
            return Some(Self::Image {
                png: bytes.into(),
                width,
                height,
            });
        }
        let text = String::from_utf8(bytes).ok()?;
        if mime == "text/uri-list" {
            let files: Vec<String> = text
                .lines()
                .filter(|line| line.starts_with("file://"))
                .map(str::to_owned)
                .collect();
            if !files.is_empty() {
                return Some(Self::Files(files.into()));
            }
        }
        (!text.trim().is_empty()).then(|| Self::Text(text.into()))
    }
}

/// Width and height from a PNG's header.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let header = png.strip_prefix(b"\x89PNG\r\n\x1a\n")?.get(8..16)?;
    let (width, height) = header.split_at(4);
    Some((
        u32::from_be_bytes(width.try_into().ok()?),
        u32::from_be_bytes(height.try_into().ok()?),
    ))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipEntry {
    pub id: u64,
    pub content: ClipContent,
    pub pinned: bool,
    /// Marked by its source as a password: masked, and short-lived.
    pub sensitive: bool,
    pub copied_at: SystemTime,
}

/// The entries, newest first.
#[derive(Debug, Clone, Default)]
pub struct History {
    entries: Vec<ClipEntry>,
    last_id: u64,
}

impl History {
    /// Carry on from entries already kept, newest first.
    #[must_use]
    pub fn resume(entries: Vec<ClipEntry>) -> Self {
        let last_id = entries.iter().map(|e| e.id).max().unwrap_or(0);
        Self { entries, last_id }
    }

    #[must_use]
    pub fn into_entries(self) -> Vec<ClipEntry> {
        self.entries
    }

    #[must_use]
    pub fn entries(&self) -> &[ClipEntry] {
        &self.entries
    }

    #[must_use]
    pub fn get(&self, id: u64) -> Option<&ClipEntry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// Something was copied. Copying it again moves it to the front.
    pub fn push(&mut self, content: ClipContent, sensitive: bool, now: SystemTime) {
        if let Some(at) = self.entries.iter().position(|e| e.content == content) {
            let mut entry = self.entries.remove(at);
            entry.copied_at = now;
            entry.sensitive |= sensitive;
            entry.pinned &= !entry.sensitive;
            self.entries.insert(0, entry);
            return;
        }
        self.last_id += 1;
        self.entries.insert(
            0,
            ClipEntry {
                id: self.last_id,
                content,
                pinned: false,
                sensitive,
                copied_at: now,
            },
        );
        let (mut unpinned, mut bytes) = (0, 0);
        self.entries.retain(|e| {
            unpinned += usize::from(!e.pinned);
            bytes += usize::from(!e.pinned) * e.content.len();
            e.pinned || (unpinned <= KEPT && bytes <= KEPT_BYTES)
        });
    }

    /// Put an entry back on the clipboard: returns what to offer. A secret is
    /// good for one paste.
    pub fn take_for_paste(&mut self, id: u64, now: SystemTime) -> Option<(ClipContent, bool)> {
        let at = self.entries.iter().position(|e| e.id == id)?;
        let mut entry = self.entries.remove(at);
        let offer = (entry.content.clone(), entry.sensitive);
        if !entry.sensitive {
            entry.copied_at = now;
            self.entries.insert(0, entry);
        }
        Some(offer)
    }

    /// Secrets cannot be pinned, nor anything past the pinned entries' cap.
    pub fn pin(&mut self, id: u64, pinned: bool) {
        self.pin_within(id, pinned, PINNED, PINNED_BYTES);
    }

    /// [`History::pin`], with at most `most` pinned of `most_bytes`.
    fn pin_within(&mut self, id: u64, pinned: bool, most: usize, most_bytes: usize) {
        let (count, bytes) = self
            .entries
            .iter()
            .filter(|e| e.pinned && e.id != id)
            .fold((0, 0), |(n, b), e| (n + 1, b + e.content.len()));
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            let room = count < most && bytes + entry.content.len() <= most_bytes;
            entry.pinned = pinned && !entry.sensitive && room;
        }
    }

    pub fn delete(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
    }

    /// Forget everything not pinned.
    pub fn clear(&mut self) {
        self.entries.retain(|e| e.pinned);
    }

    /// When the next secret is due to go.
    #[must_use]
    pub fn next_expiry(&self) -> Option<SystemTime> {
        self.entries
            .iter()
            .filter(|e| e.sensitive)
            .map(|e| e.copied_at + SECRET_TTL)
            .min()
    }

    /// Drop the secrets that are due.
    pub fn expire(&mut self, now: SystemTime) {
        self.entries
            .retain(|e| !e.sensitive || e.copied_at + SECRET_TTL > now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(value: &str) -> ClipContent {
        ClipContent::Text(value.into())
    }

    #[test]
    fn copies_move_up_pins_survive_a_clear_and_secrets_expire() {
        let start = SystemTime::UNIX_EPOCH;
        let mut history = History::default();
        history.push(text("one"), false, start);
        history.push(text("two"), false, start);
        history.push(text("one"), false, start);
        let ids: Vec<u64> = history.entries().iter().map(|e| e.id).collect();
        assert_eq!(ids, [1, 2], "no duplicate, newest first");

        history.push(text("hunter2"), true, start);
        history.pin(3, true);
        history.pin(2, true);
        history.clear();
        assert_eq!(
            history.entries().iter().map(|e| e.id).collect::<Vec<_>>(),
            [2],
            "a secret cannot be pinned"
        );

        history.push(text("hunter2"), true, start);
        assert_eq!(history.next_expiry(), Some(start + SECRET_TTL));
        history.expire(start + SECRET_TTL);
        assert_eq!(history.entries().len(), 1);

        history.push(text("hunter3"), true, start);
        let id = history.entries()[0].id;
        assert!(history.take_for_paste(id, start).is_some());
        assert!(history.get(id).is_none(), "good for one paste");
    }

    #[test]
    fn pins_are_capped() {
        let start = SystemTime::UNIX_EPOCH;
        let mut history = History::default();
        for i in 0..=PINNED {
            history.push(text(&i.to_string()), false, start);
            let id = history.entries()[0].id;
            history.pin(id, true);
        }
        let pinned = history.entries().iter().filter(|e| e.pinned).count();
        assert_eq!(pinned, PINNED, "the last pin is refused");
        // Pinning one already pinned again is not refused.
        let id = history.entries().iter().find(|e| e.pinned).unwrap().id;
        history.pin(id, true);
        assert!(history.get(id).unwrap().pinned);

        let mut history = History::default();
        history.push(text("12345"), false, start);
        history.pin_within(1, true, PINNED, 8);
        history.push(text("6789"), false, start);
        history.pin_within(2, true, PINNED, 8);
        assert!(history.get(1).unwrap().pinned);
        assert!(!history.get(2).unwrap().pinned, "past the bytes cap");
        history.pin_within(1, false, PINNED, 8);
        history.pin_within(2, true, PINNED, 8);
        assert!(
            history.get(2).unwrap().pinned,
            "room once another is unpinned"
        );
    }

    #[test]
    fn bytes_become_the_right_kind_of_content() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 0, 4, 0, 0, 0, 3]);
        assert!(matches!(
            ClipContent::from_bytes("image/png", png),
            Some(ClipContent::Image {
                width: 4,
                height: 3,
                ..
            })
        ));
        assert!(matches!(
            ClipContent::from_bytes("text/uri-list", b"file:///a\r\nfile:///b\r\n".to_vec()),
            Some(ClipContent::Files(files)) if files.len() == 2
        ));
        assert_eq!(
            ClipContent::from_bytes("text/uri-list", b"https://a.test".to_vec()),
            Some(text("https://a.test"))
        );
        assert_eq!(
            ClipContent::from_bytes("text/plain", b"  \n".to_vec()),
            None
        );
    }
}
