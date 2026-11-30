//! Typed timer tags for `TritonShell`'s `AppCommand::ScheduleTimer` / `on_timer`.
//!
//! Single source of truth for encoding and decoding to `triton-engine`'s `u32`
//! timer tag space so fixed and per-output tags can never collide.

use crate::state::OutputKey;

/// Base value for per-output Bar Autohide reveal/hide timers.
const BAR_OUTPUT_BASE: u32 = 0x1000;

/// Typed timer identifier owned by `TritonShell`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TimerTag {
    /// 1.2 s OSD hold deadline (re-armed on every OSD event).
    OsdHide,
    /// Minute-aligned live Bar clock tick.
    BarClock,
    /// Release outgoing wallpaper textures once a crossfade settles.
    WallpaperSettle,
    /// The power menu's countdown ran out.
    PowerCountdown,
    /// A toast is due to leave, or has left.
    Toasts,
    /// A player has been paused long enough to leave the bar.
    MediaFade,
    /// Move the popover's clock.
    MediaTick,
    /// Say what a media key did.
    MediaAnnounce,
    /// Paste from clipboard history.
    Paste,
    /// The screenshot card has been up long enough.
    ScreenshotHide,
    /// The pointer has rested on a workspace number.
    PreviewShow,
    /// The pointer has left the number and the preview.
    PreviewHide,
    /// Alt has been held long enough for the switcher to show.
    SwitcherShow,
    /// A display change was not kept in time.
    DisplayRevert,
    /// Read the screens again, once a change has settled.
    DisplayRead,
    /// See whether a kept display change is what niri does.
    DisplayCheck,
    /// The screen has been off long enough to lock.
    AutoLock,
    /// Autohide Bar hover-reveal timer for `output`.
    BarReveal(OutputKey),
    /// Autohide Bar pointer-leave hide timer for `output`.
    BarHide(OutputKey),
}

impl TimerTag {
    /// Encode this tag as the `u32` accepted by `AppCommand::ScheduleTimer`.
    pub const fn to_u32(self) -> u32 {
        match self {
            Self::OsdHide => 1,
            Self::BarClock => 2,
            Self::WallpaperSettle => 4,
            Self::PowerCountdown => 6,
            Self::Toasts => 7,
            Self::MediaFade => 8,
            Self::MediaTick => 9,
            Self::MediaAnnounce => 10,
            Self::Paste => 11,
            Self::ScreenshotHide => 12,
            Self::PreviewShow => 14,
            Self::PreviewHide => 15,
            Self::SwitcherShow => 16,
            Self::DisplayRevert => 18,
            Self::DisplayRead => 19,
            Self::DisplayCheck => 20,
            Self::AutoLock => 21,
            Self::BarReveal(output) => BAR_OUTPUT_BASE + output.0 * 2,
            Self::BarHide(output) => BAR_OUTPUT_BASE + output.0 * 2 + 1,
        }
    }

    /// Decode a raw `u32` timer tag back into its typed [`TimerTag`].
    pub const fn from_u32(tag: u32) -> Option<Self> {
        match tag {
            1 => Some(Self::OsdHide),
            2 => Some(Self::BarClock),
            4 => Some(Self::WallpaperSettle),
            6 => Some(Self::PowerCountdown),
            7 => Some(Self::Toasts),
            8 => Some(Self::MediaFade),
            9 => Some(Self::MediaTick),
            10 => Some(Self::MediaAnnounce),
            11 => Some(Self::Paste),
            12 => Some(Self::ScreenshotHide),
            14 => Some(Self::PreviewShow),
            15 => Some(Self::PreviewHide),
            16 => Some(Self::SwitcherShow),
            18 => Some(Self::DisplayRevert),
            19 => Some(Self::DisplayRead),
            20 => Some(Self::DisplayCheck),
            21 => Some(Self::AutoLock),
            t if t >= BAR_OUTPUT_BASE => {
                let offset = t - BAR_OUTPUT_BASE;
                let key = OutputKey(offset / 2);
                if key.0 == 0 {
                    return None;
                }
                if offset.is_multiple_of(2) {
                    Some(Self::BarReveal(key))
                } else {
                    Some(Self::BarHide(key))
                }
            }
            _ => None,
        }
    }
}

impl From<TimerTag> for u32 {
    fn from(tag: TimerTag) -> Self {
        tag.to_u32()
    }
}
