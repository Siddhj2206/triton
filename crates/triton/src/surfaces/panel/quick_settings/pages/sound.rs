use super::*;
/// A card profile in words: a Bluetooth headset's says what it is for and
/// with which codec.
fn profile_words(profile: &CardProfile) -> (String, Option<&'static str>) {
    let codec = profile
        .label
        .rsplit_once("codec ")
        .map(|(_, codec)| codec.trim_end_matches(')').trim().to_owned());
    let with = |what: &str| match &codec {
        Some(codec) => format!("{what} · {codec}"),
        None => what.to_owned(),
    };
    if profile.name.starts_with("a2dp") {
        (with("Music"), Some("Best sound, without the microphone"))
    } else if profile.name.starts_with("headset") {
        (with("Calls"), Some("With the microphone, plainer sound"))
    } else {
        (profile.label.clone(), None)
    }
}

/// A card's profiles to choose from, the one in use checked.
pub(super) fn profile_rows(card: &AudioCard, theme: &Theme, fill: ListFill) -> Rows {
    card.profiles
        .iter()
        .map(|profile| {
            let (title, note) = profile_words(profile);
            let on = profile.name == card.active;
            let glyph = if profile.name.starts_with("headset") {
                Icon::HeadsetMic
            } else if profile.name.starts_with("a2dp") {
                Icon::MusicNote
            } else {
                Icon::Tune
            };
            entry(
                NodeKey::named(&format!("qs-profile-{}", profile.name)),
                glyph,
                &title,
                note,
                on.then_some(Icon::Check),
                on,
                QsMessage::SetCardProfile(card.name.clone(), profile.name.clone()),
                theme,
                fill,
            )
        })
        .collect()
}

/// A device's connectors as one connected group, when it has a choice.
fn port_picker(
    key: &str,
    device: &AudioDevice,
    input: bool,
    host: Host,
    theme: &Theme,
) -> Option<Element<ShellMessage>> {
    if device.ports.len() < 2 {
        return None;
    }
    let chosen = device
        .ports
        .iter()
        .position(|p| Some(&p.name) == device.port.as_ref());
    let items = device
        .ports
        .iter()
        .map(|port| SegmentedItem {
            icon: None,
            label: Some(port.label.clone()),
            on_click: Some(ClickHandler::new(message(QsMessage::SetPort(
                input,
                device.id.clone(),
                port.name.clone(),
            )))),
        })
        .collect();
    let group = segmented(
        NodeKey::named(key),
        SegmentedStyle::Veil,
        chosen,
        theme,
        items,
    );
    Some(
        col()
            .gap(m::GAP)
            .child(section("Port", host, theme))
            .child(row().w(host.width).child(group.flex_1())),
    )
}

pub(crate) fn sound(state: &ShellState, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let body = sound_content(state, PANEL, ctx);
    page(
        "qs-page-sound",
        "Sound",
        Vec::new(),
        body,
        &state.theme,
        ctx,
    )
}

/// The outputs and inputs to choose from, and the microphone's level.
pub(crate) fn sound_content(
    state: &ShellState,
    host: Host,
    ctx: &mut ViewContext<'_>,
) -> Element<ShellMessage> {
    let audio = &state.system.audio;
    let theme = &state.theme;
    let mut rows = Rows::new();
    for device in &audio.outputs {
        rows.push(audio_row(
            "qs-output",
            device,
            Icon::Speaker,
            QsMessage::SelectOutput(device.id.clone()),
            theme,
            host.fill,
        ));
    }
    let mut body = col().gap(m::GAP);
    if rows.is_empty() {
        body = body.child(placeholder(
            Icon::VolumeOff,
            "No output devices",
            "Plug in speakers or headphones",
            theme,
        ));
    } else {
        body = body.child(section("Output", host, theme)).child(list(
            "qs-output-list",
            rows,
            host,
            theme,
            ctx,
        ));
        // How the output in use is reached, and how its card is used.
        if let Some(output) = audio.outputs.iter().find(|d| d.is_default) {
            body = body.child_opt(port_picker("qs-output-port", output, false, host, theme));
            if let Some(card) = audio.card_of(output).filter(|c| c.profiles.len() > 1) {
                body = body
                    .child(section("Profile", host, theme))
                    .child(list_group(
                        host.fill,
                        theme,
                        profile_rows(card, theme, host.fill),
                    ));
            }
        }
    }
    if !audio.inputs.is_empty() {
        let rows = audio
            .inputs
            .iter()
            .map(|device| {
                audio_row(
                    "qs-input",
                    device,
                    Icon::Mic,
                    QsMessage::SelectInput(device.id.clone()),
                    theme,
                    host.fill,
                )
            })
            .collect();
        let port = audio
            .inputs
            .iter()
            .find(|d| d.is_default)
            .and_then(|input| port_picker("qs-input-port", input, true, host, theme));
        body = body
            .child(section("Input", host, theme))
            .child(list("qs-input-list", rows, host, theme, ctx))
            .child_opt(port)
            .child(mic_level(state, host, ctx));
    }
    body
}

fn audio_row(
    prefix: &str,
    device: &AudioDevice,
    glyph: Icon,
    action: QsMessage,
    theme: &Theme,
    fill: ListFill,
) -> Element<ShellMessage> {
    entry(
        NodeKey::named(&format!("{prefix}-{}", device.id)),
        glyph,
        &device.label,
        None,
        device.is_default.then_some(Icon::Check),
        device.is_default,
        action,
        theme,
        fill,
    )
}

fn mic_level(state: &ShellState, host: Host, ctx: &mut ViewContext<'_>) -> Element<ShellMessage> {
    let audio = &state.system.audio;
    let theme = &state.theme;
    let glyph = if audio.mic_muted {
        Icon::MicOff
    } else {
        Icon::Mic
    };
    let mute = icon_action(
        "qs-mic-mute",
        glyph,
        false,
        QsMessage::ToggleMicMute,
        theme,
        ctx,
    );
    let width = host.width - SIZE.control_s - m::GAP;
    row().gap(m::GAP).items_center().child(mute).child(slider(
        NodeKey::named("qs-mic"),
        f32::from(audio.mic_volume.min(100)) / 100.0,
        width,
        SliderOptions {
            surface: host.slider,
            ..SliderOptions::default()
        },
        theme,
        ctx.interaction,
        ctx.anim,
        |v| {
            let percent = (v.clamp(0.0, 1.0) * 100.0).round() as u8;
            ShellMessage::QuickSettings(QsMessage::SetMicVolume(percent))
        },
    ))
}
