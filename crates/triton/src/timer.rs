//! The shell's timers, as named in `AppCommand::ScheduleTimer` and `on_timer`.

use crate::state::OutputKey;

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
    /// A display change was not kept in time.
    DisplayRevert,
    /// Read the screens again, once a change has settled.
    DisplayRead,
    /// See whether a kept display change is what niri does.
    DisplayCheck,
    /// The screen has been off long enough to lock.
    AutoLock,
    /// Try the lock screen again after it kept crashing.
    LockerRetry,
    /// See whether Caffeinate's time is up.
    KeepAwake,
    /// See whether Do Not Disturb's time is up.
    DndEnds,
    /// Tell systemd the main loop still runs.
    Watchdog,
    /// Autohide Bar hover-reveal timer for `output`.
    BarReveal(OutputKey),
    /// Autohide Bar pointer-leave hide timer for `output`.
    BarHide(OutputKey),
}

/// The one timer of the lock screen and the greeter: the clock's next minute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NextMinute;
