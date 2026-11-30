//! Drawing the Mouse & Touchpad page.

use triton_design::metric::settings as m;
use triton_engine::{Element, NodeKey, ViewContext};
use triton_kit::{SliderOptions, slider};

use super::SettingsMsg;
use super::pages::{Elements, Setting, choice, group, send, toggle};
use crate::pointer::{CLICK_METHODS, Change, Device, Pointer};
use crate::shell::ShellMessage;
use crate::state::ShellState;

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
        NodeKey::named(key),
        f32::from(held + 10) / 20.0,
        width - 2.0 * m::ROW_PAD,
        SliderOptions::default(),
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

#[allow(clippy::too_many_arguments)]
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

    let mouse_rows = [
        speed(
            "settings-mouse-speed",
            Device::Mouse,
            mouse.speed,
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

    let mut touch_rows = vec![speed(
        "settings-touchpad-speed",
        Device::Touchpad,
        touchpad.speed,
        width,
        state,
        ctx,
    )];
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
        Setting::new("Pressing the touchpad")
            .subtitle("Which button a press is")
            .below(choice("settings-click", methods, state))
            .build(state),
    );

    vec![
        group("Mouse", mouse_rows, state),
        group("Touchpad", touch_rows, state),
    ]
}
