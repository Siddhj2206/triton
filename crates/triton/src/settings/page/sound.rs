//! The Sound page.

use crate::metric::settings as m;
use crate::settings::blocks::{
    Elements, Setting, group, host, level, options, placeholder, send, toggle,
};
use crate::settings::{SettingsMsg, State};
use crate::shell::ShellMessage;
use crate::sounds::Sounds;
use crate::state::ShellState;
use crate::surfaces::panel::quick_settings::{QsMessage, sound_content};
use triton_design::icon::Icon;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, NodeKey, Rgba, Spring, ViewContext, box_, row};
use triton_kit::{Button, ButtonSize, ButtonTone, SliderOptions, button, slider, switch};
use triton_services::{AudioStream, Command};

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let audio = &state.system.audio;
    if !audio.available {
        return placeholder(Icon::VolumeOff, "No sound system", state);
    }
    let inner = width - 2.0 * m::ROW_PAD;
    let volume = if audio.muted { 0 } else { audio.volume };
    let volume_level = level(
        "settings-volume",
        (volume, state.max_volume()),
        QsMessage::SetVolume,
        inner,
        state,
        ctx,
    );
    let mute = || ShellMessage::QuickSettings(QsMessage::ToggleMute);
    let row = Setting::new("Volume")
        .glyph(Icon::VolumeUp)
        .subtitle(if audio.muted {
            "Muted".to_owned()
        } else {
            format!("{volume}%")
        })
        .control(toggle("settings-sound", !audio.muted, mute, state, ctx))
        .below(volume_level)
        .build(state);
    let amplify = state.prefs.over_amplify;
    let over = Setting::new("Over-amplification")
        .subtitle(format!(
            "Up to {}%; louder, and may distort",
            crate::prefs::AMPLIFIED
        ))
        .control(toggle(
            "settings-over-amplify",
            amplify,
            send(SettingsMsg::OverAmplify(!amplify)),
            state,
            ctx,
        ))
        .build(state);
    let mut page = vec![
        group("", [row, over], state),
        sound_content(state, host(width), ctx),
    ];
    if let (Some(level), false) = (settings.mic_level, audio.inputs.is_empty()) {
        let meter = Setting::new("Input level")
            .glyph(Icon::Mic)
            .subtitle("Speak to see it move")
            .below(meter(level, inner, state, ctx))
            .build(state);
        page.push(group("", [meter], state));
    }
    let speakers = speakers(audio, inner, state, ctx);
    if !speakers.is_empty() {
        page.push(group("Speakers", speakers, state));
    }
    if !audio.streams.is_empty() {
        let rows: Elements = audio
            .streams
            .iter()
            .map(|stream| app_volume(stream, width, state, ctx))
            .collect();
        page.push(group("Applications", rows, state));
    }
    let mut alerts = Elements::new();
    if !state.catalog.alerts.is_empty() {
        let held = state.alert.as_ref();
        let none = ("None".to_owned(), held.is_none(), SettingsMsg::Alert(None));
        let sounds = state.catalog.alerts.iter().map(|(name, path)| {
            let msg = SettingsMsg::Alert(Some(path.clone()));
            (name.clone(), held == Some(path), msg)
        });
        let choices = std::iter::once(none).chain(sounds).collect();
        alerts.push(
            Setting::new("Alert sound")
                .below(options(choices, state))
                .build(state),
        );
    }
    let alert_volume = audio.alert_volume.min(100);
    let alert_level = slider(
        NodeKey::named("settings-alert-volume"),
        f32::from(alert_volume) / 100.0,
        inner,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            ShellMessage::Settings(SettingsMsg::Service(Command::SetAlertVolume(percent)))
        },
    );
    alerts.push(
        Setting::new("Alert volume")
            .subtitle(format!("{alert_volume}%"))
            .below(alert_level)
            .build(state),
    );
    page.push(group("Alerts", alerts, state));
    page.push(group("Event sounds", event_sounds(state, ctx), state));
    page
}

/// Which of the shell's own sounds play, at the alert volume.
fn event_sounds(state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let held = state.prefs.sounds;
    type Flip = fn(&mut Sounds) -> &mut bool;
    let mut rows: Vec<(&'static str, &'static str, Option<&'static str>, Flip)> = vec![
        (
            "settings-sound-notifications",
            "New notification",
            Some("Not while do not disturb is on, unless urgent"),
            |s| &mut s.notifications,
        ),
        (
            "settings-sound-volume",
            "Volume changed",
            Some("When the volume keys or the bar change it"),
            |s| &mut s.volume,
        ),
    ];
    if state.system.power.battery.is_some() {
        rows.push((
            "settings-sound-charger",
            "Charger plugged in or out",
            None,
            |s| &mut s.charger,
        ));
        rows.push(("settings-sound-battery", "Low battery", None, |s| {
            &mut s.low_battery
        }));
    }
    rows.into_iter()
        .map(|(key, title, subtitle, flip)| {
            let mut next = held;
            let on = *flip(&mut next);
            *flip(&mut next) = !on;
            let row = Setting::new(title).control(toggle(
                key,
                on,
                send(SettingsMsg::Sounds(next)),
                state,
                ctx,
            ));
            match subtitle {
                Some(s) => row.subtitle(s),
                None => row,
            }
            .build(state)
        })
        .collect()
}

/// Balance and a test of each speaker of the default output.
fn speakers(
    audio: &triton_services::Audio,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let mut rows = Elements::new();
    let sides = |side: &str| audio.channels.iter().any(|c| c.contains(side));
    if sides("left") && sides("right") {
        let balance = audio.balance;
        let about = match balance {
            0 => "Centered".to_owned(),
            b if b < 0 => format!("{}% to the left", b.unsigned_abs()),
            b => format!("{b}% to the right"),
        };
        let level = slider(
            NodeKey::named("settings-balance"),
            (f32::from(balance) + 100.0) / 200.0,
            width,
            SliderOptions::default(),
            &state.theme,
            ctx.interaction,
            ctx.anim,
            |v| {
                let balance = (v.clamp(0.0, 1.0) * 200.0 - 100.0).round() as i8;
                // Close to the middle is the middle, so it is easy to find again.
                let balance = if balance.abs() < 4 { 0 } else { balance };
                ShellMessage::Settings(SettingsMsg::Service(Command::SetBalance(balance)))
            },
        );
        rows.push(
            Setting::new("Balance")
                .subtitle(about)
                .below(level)
                .build(state),
        );
    }
    if !audio.channels.is_empty() {
        let tests = audio.channels.iter().map(|position| {
            button(
                &state.theme,
                ctx.interaction,
                ctx.anim,
                Button {
                    key: NodeKey::named(&format!("settings-test-{position}")),
                    label: speaker_name(position),
                    tone: ButtonTone::Tonal,
                    size: ButtonSize::S,
                    on_click: Some(ClickHandler::new(send(SettingsMsg::Service(
                        Command::TestSpeaker(position.clone()),
                    )))),
                    ..Button::default()
                },
            )
        });
        let buttons = row().w(width).wrap().gap(m::ROW_GAP).children(tests);
        rows.push(
            Setting::new("Test")
                .subtitle("Each speaker says where it is")
                .below(buttons)
                .build(state),
        );
    }
    rows
}

/// What a speaker position is called, from `PulseAudio`'s name for it.
fn speaker_name(position: &str) -> String {
    let named = match position {
        "mono" => "Mono",
        "front-left" => "Left",
        "front-right" => "Right",
        "front-center" => "Center",
        "lfe" => "Subwoofer",
        "rear-left" => "Rear left",
        "rear-right" => "Rear right",
        "rear-center" => "Rear center",
        "side-left" => "Side left",
        "side-right" => "Side right",
        other => {
            let mut name = other.replace('-', " ");
            if let Some(first) = name.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            return name;
        }
    };
    named.to_owned()
}

/// How loud the microphone is now, as a bar.
fn meter(
    level: u8,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let scheme = &state.theme.scheme;
    let height = 8.0;
    let target = width * f32::from(level.min(100)) / 100.0;
    let fill = ctx
        .anim
        .spring_px("settings-mic-meter", target, Spring::EFFECTS);
    box_()
        .w(width)
        .h(height)
        .pill(height)
        .clip()
        .bg(Rgba::from_color(scheme.secondary_container))
        .child(
            box_()
                .w(fill.clamp(0.0, width))
                .h(height)
                .pill(height)
                .bg(Rgba::from_color(scheme.primary)),
        )
}

/// One application's own level.
fn app_volume(
    stream: &AudioStream,
    width: f32,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let (index, muted) = (stream.index, stream.muted);
    let volume = if muted { 0 } else { stream.volume.min(100) };
    let level = slider(
        NodeKey::named(&format!("settings-stream-{index}")),
        f32::from(volume) / 100.0,
        width - 2.0 * m::ROW_PAD,
        SliderOptions::default(),
        &state.theme,
        ctx.interaction,
        ctx.anim,
        move |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            let command = Command::SetStreamVolume(index, percent);
            ShellMessage::Settings(SettingsMsg::Service(command))
        },
    );
    let mute = switch(
        NodeKey::named(&format!("settings-stream-mute-{index}")),
        !muted,
        false,
        &state.theme,
        ctx.interaction,
        ctx.anim,
        send(SettingsMsg::Service(Command::SetStreamMuted(index, !muted))),
    );
    let about = if muted {
        "Muted".to_owned()
    } else {
        format!("{volume}%")
    };
    Setting::new(stream.app.clone())
        .subtitle(about)
        .control(mute)
        .below(level)
        .build(state)
}
