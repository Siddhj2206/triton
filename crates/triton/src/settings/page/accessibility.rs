//! Drawing the Accessibility page, after GNOME's: seeing, typing, pointing
//! and the screen reader. niri has no sticky, slow or bounce keys, mouse keys
//! or pointer locating, so those are not offered.

use crate::accessibility::{Change, DOUBLE_CLICKS};
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, Setting, choice, group, send, toggle};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::theme::installed::CURSOR_SIZES;
use triton_engine::ViewContext;

type Element = triton_engine::Element<ShellMessage>;

fn switch_row(
    key: &'static str,
    title: &str,
    subtitle: &str,
    on: bool,
    msg: SettingsMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element {
    Setting::new(title)
        .subtitle(subtitle)
        .control(toggle(key, on, send(msg), state, ctx))
        .build(state)
}

pub(super) fn body(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let a11y = state.a11y;
    let a = |change| SettingsMsg::A11y(change);
    let (_, size) = &state.cursor;
    let sizes = CURSOR_SIZES.map(|s| (s.to_string(), s == *size, SettingsMsg::CursorSize(s)));
    let seeing = vec![
        switch_row(
            "settings-a11y-contrast",
            "High contrast",
            "Stronger lines and colours in applications",
            a11y.high_contrast,
            a(Change::HighContrast(!a11y.high_contrast)),
            state,
            ctx,
        ),
        switch_row(
            "settings-a11y-motion",
            "Reduce motion",
            "Fades instead of movement, here and in applications",
            state.prefs.reduce_motion,
            SettingsMsg::ReduceMotion(!state.prefs.reduce_motion),
            state,
            ctx,
        ),
        switch_row(
            "settings-a11y-large-text",
            "Large text",
            "Text a quarter bigger in applications",
            a11y.large_text,
            a(Change::LargeText(!a11y.large_text)),
            state,
            ctx,
        ),
        Setting::new("Cursor size")
            .below(choice("settings-a11y-cursor-size", sizes, state))
            .build(state),
        switch_row(
            "settings-a11y-scrollbars",
            "Always show scrollbars",
            "Instead of only while scrolling",
            a11y.scrollbars,
            a(Change::Scrollbars(!a11y.scrollbars)),
            state,
            ctx,
        ),
    ];
    let typing = vec![switch_row(
        "settings-a11y-blink",
        "Cursor blinking",
        "The text cursor blinks in text fields",
        a11y.cursor_blink,
        a(Change::CursorBlink(!a11y.cursor_blink)),
        state,
        ctx,
    )];
    let hover = state.input.hover_focus();
    let mut hover_row = Setting::new("Activate windows on hover");
    hover_row = if state.input.hover_focus_theirs() {
        hover_row.subtitle("Turned on in niri's own configuration")
    } else {
        hover_row
            .subtitle("Place the pointer over a window to focus it")
            .control(toggle(
                "settings-a11y-hover",
                hover,
                send(SettingsMsg::HoverFocus(!hover)),
                state,
                ctx,
            ))
    };
    let delays = DOUBLE_CLICKS.map(|ms| {
        let label = format!("{:.2} s", f64::from(ms) / 1000.0);
        (label, ms == a11y.double_click, a(Change::DoubleClick(ms)))
    });
    let pointing = vec![
        hover_row.build(state),
        Setting::new("Double-click delay")
            .subtitle("How quickly two clicks must follow to count as one")
            .below(choice("settings-a11y-double-click", delays, state))
            .build(state),
    ];
    let mut page = vec![
        group("Seeing", seeing, state),
        group("Typing", typing, state),
        group("Pointing & clicking", pointing, state),
    ];
    if a11y.has_orca {
        page.push(group(
            "Screen reader",
            [switch_row(
                "settings-a11y-reader",
                "Screen reader",
                "Orca reads out what is on the screen",
                a11y.screen_reader,
                a(Change::ScreenReader(!a11y.screen_reader)),
                state,
                ctx,
            )],
            state,
        ));
    }
    page
}
