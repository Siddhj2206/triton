//! Drawing the Mouse & Touchpad page.

use crate::metric::settings as m;
use crate::pointer::{CLICK_METHODS, Change, Device, Hit, Pointer, SCROLL_MAX, SCROLL_MIN};
use crate::settings::SettingsMsg;
use crate::settings::blocks::{Elements, Setting, choice, group, send, toggle};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use triton_design::{Material, TypeStyle};
use triton_engine::{Element, NodeKey, Rgba, ScrollDelta, ViewContext, box_, col, text};
use triton_kit::slider;

type Message = Element<ShellMessage>;

fn msg(device: Device, change: Change) -> SettingsMsg {
    SettingsMsg::Pointer(device, change)
}

fn speed(
    key: &'static str,
    device: Device,
    held: i8,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let control = slider(
        triton_kit::Slider::new(
            NodeKey::named(key),
            f32::from(held + 10) / 20.0,
            width - 2.0 * m::ROW_PAD,
        ),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let tenths = (v.clamp(0.0, 1.0) * 20.0).round() as i8 - 10;
            ShellMessage::Settings(msg(device, Change::Speed(tenths)))
        },
    );
    Setting::new("Pointer speed").below(control).build(state)
}

fn scroll_speed(
    key: &'static str,
    device: Device,
    held: u8,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let span = f32::from(SCROLL_MAX - SCROLL_MIN);
    let control = slider(
        triton_kit::Slider::new(
            NodeKey::named(key),
            f32::from(held.saturating_sub(SCROLL_MIN)) / span,
            width - 2.0 * m::ROW_PAD,
        ),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let tenths = (v.clamp(0.0, 1.0) * span).round() as u8 + SCROLL_MIN;
            ShellMessage::Settings(msg(device, Change::ScrollSpeed(tenths)))
        },
    );
    Setting::new("Scroll speed").below(control).build(state)
}

/// GNOME's Test Settings, in place: what the last click or scroll was, to try
/// the buttons, the double-click and the scrolling against.
fn test_area(state: &ShellState) -> Message {
    let s = &state.theme.scheme;
    let felt = state
        .settings
        .as_ref()
        .and_then(|open| open.pointer_test)
        .map_or("Click, double-click or scroll here", |(hit, _)| hit.label());
    let test = |hit: Hit| ShellMessage::Settings(SettingsMsg::PointerTest(hit));
    let area = box_()
        .id(NodeKey::named("settings-pointer-test"))
        .h(m::TEST_AREA)
        .items_center()
        .justify_center()
        .rounded(m::PREVIEW_RADIUS)
        .bg(state.theme.material_fill(Material::Glass))
        .hover_bg(Rgba::from_color(s.surface_container_highest))
        .on_click(move || test(Hit::Primary))
        .on_secondary_click(move || test(Hit::Secondary))
        .on_middle_click(move || test(Hit::Middle))
        .on_scroll(move |_: ScrollDelta| Some(test(Hit::Scroll)))
        .child(text(
            felt,
            TypeStyle::BODY_L,
            Rgba::from_color(s.on_surface),
        ));
    col().p(m::ROW_PAD).child(area)
}

#[allow(
    clippy::too_many_arguments,
    reason = "a page view takes the window context positionally, like a kit widget"
)]
fn switch_row(
    key: &'static str,
    title: &str,
    device: Device,
    on: bool,
    with: fn(bool) -> Change,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let flip = send(msg(device, with(!on)));
    Setting::new(title)
        .control(toggle(key, on, flip, state, ctx))
        .build(state)
}

pub(super) fn body(state: &ShellState, width: f32, ctx: &mut ViewContext<'_>) -> Elements {
    let mouse = Pointer::of(&state.input, Device::Mouse);
    let touchpad = Pointer::of(&state.input, Device::Touchpad);

    let buttons = [("Left", false), ("Right", true)].map(|(label, left_handed)| {
        let pick = SettingsMsg::PrimaryButton(left_handed);
        (label.to_owned(), mouse.left_handed == left_handed, pick)
    });
    let paste = send(SettingsMsg::MiddlePaste(!state.middle_paste));
    let general = [
        Setting::new("Primary button")
            .subtitle("Order of physical buttons on mice and touchpads")
            .below(choice("settings-primary-button", buttons, state))
            .build(state),
        Setting::new("Middle-click paste")
            .subtitle("Paste what is selected with the middle button")
            .control(toggle(
                "settings-middle-paste",
                state.middle_paste,
                paste,
                state,
                ctx,
            ))
            .build(state),
    ];

    let mouse_rows = [
        speed(
            "settings-mouse-speed",
            Device::Mouse,
            mouse.speed,
            width,
            state,
            ctx,
        ),
        scroll_speed(
            "settings-mouse-scroll",
            Device::Mouse,
            mouse.scroll,
            width,
            state,
            ctx,
        ),
        switch_row(
            "settings-mouse-accel",
            "Acceleration",
            Device::Mouse,
            mouse.acceleration,
            Change::Acceleration,
            state,
            ctx,
        ),
        switch_row(
            "settings-mouse-natural",
            "Natural scrolling",
            Device::Mouse,
            mouse.natural_scroll,
            Change::NaturalScroll,
            state,
            ctx,
        ),
    ];

    let mut touch_rows = vec![
        switch_row(
            "settings-touchpad-enabled",
            "Touchpad",
            Device::Touchpad,
            touchpad.enabled,
            Change::Enabled,
            state,
            ctx,
        ),
        speed(
            "settings-touchpad-speed",
            Device::Touchpad,
            touchpad.speed,
            width,
            state,
            ctx,
        ),
        scroll_speed(
            "settings-touchpad-scroll",
            Device::Touchpad,
            touchpad.scroll,
            width,
            state,
            ctx,
        ),
    ];
    type Row = (&'static str, &'static str, bool, fn(bool) -> Change);
    let switches: [Row; 4] = [
        (
            "settings-touchpad-accel",
            "Acceleration",
            touchpad.acceleration,
            Change::Acceleration,
        ),
        (
            "settings-touchpad-natural",
            "Natural scrolling",
            touchpad.natural_scroll,
            Change::NaturalScroll,
        ),
        (
            "settings-touchpad-tap",
            "Tap to click",
            touchpad.tap,
            Change::Tap,
        ),
        (
            "settings-touchpad-dwt",
            "Disable while typing",
            touchpad.disable_while_typing,
            Change::DisableWhileTyping,
        ),
    ];
    for (key, title, on, with) in switches {
        let device = Device::Touchpad;
        touch_rows.push(switch_row(key, title, device, on, with, state, ctx));
    }
    let methods = CLICK_METHODS.map(|(id, label)| {
        let pick = msg(Device::Touchpad, Change::ClickMethod(id));
        (label.to_owned(), id == touchpad.click_method, pick)
    });
    touch_rows.push(
        Setting::new("Click method")
            .below(choice("settings-click", methods, state))
            .build(state),
    );

    vec![
        group("General", general, state),
        group("Mouse", mouse_rows, state),
        group("Touchpad", touch_rows, state),
        group("Test", [test_area(state)], state),
    ]
}
