//! The lower half of the Network page: a network typed in by hand, and VPNs.

use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_design::typography::TypeStyle;
use triton_engine::{Element, InputEvent, NodeKey, ViewContext, col, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, PasswordField, SearchField, SearchMode, TextInputState, button,
    password_field, search_field,
};
use triton_services::LinkState;

use super::pages::{Elements, Setting, choice, group, send, toggle};
use super::{NetworkMsg, Security, SettingsMsg, State, WifiField};
use crate::keys::KeyPress;
use crate::shell::ShellMessage;
use crate::state::ShellState;

type Message = Element<ShellMessage>;

fn msg(msg: NetworkMsg) -> SettingsMsg {
    SettingsMsg::Network(msg)
}

fn typed(field: WifiField, event: &InputEvent) -> Option<ShellMessage> {
    let press = KeyPress::from_event(event)?;
    Some(ShellMessage::Settings(msg(NetworkMsg::Typed(field, press))))
}

fn line(
    key: &str,
    which: WifiField,
    value: &TextInputState,
    hint: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    search_field(
        value,
        SearchField {
            key: NodeKey::named(key),
            placeholder: hint.to_owned(),
            // Plain text, without the magnifier's promise of results.
            mode: SearchMode::Command,
            keycap_hint: None,
            on_clear: None,
            on_event: Some(Box::new(move |event: &InputEvent| typed(which, event))),
        },
        &state.theme,
        ctx.interaction,
        ctx.text,
    )
}

fn action(
    key: &str,
    label: &str,
    tone: ButtonTone,
    on: NetworkMsg,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    button(
        &state.theme,
        ctx.interaction,
        ctx.anim,
        Button {
            key: NodeKey::named(key),
            label: label.to_owned(),
            tone,
            size: ButtonSize::S,
            on_click: Some(Box::new(send(msg(on)))),
            ..Button::default()
        },
    )
}

fn other(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let form = settings.network.form.as_ref();
    let label = if form.is_some() { "Cancel" } else { "Join" };
    let control = action(
        "settings-wifi-other",
        label,
        ButtonTone::Tonal,
        NetworkMsg::Form,
        state,
        ctx,
    );
    let mut setting = Setting::new("Another network")
        .subtitle("Hidden, or signed in to with a name")
        .control(control);
    let Some(form) = form else {
        return setting.build(state);
    };

    let kinds = [
        (Security::Open, "Open"),
        (Security::Password, "Password"),
        (Security::Peap, "PEAP"),
        (Security::Ttls, "TTLS"),
    ]
    .map(|(kind, label)| {
        let pick = msg(NetworkMsg::Security(kind));
        (label.to_owned(), form.security == kind, pick)
    });
    let mut below = col()
        .gap(m::HEADING_GAP)
        .child(line(
            "settings-wifi-name",
            WifiField::Name,
            &form.name,
            "Network name",
            state,
            ctx,
        ))
        .child(choice("settings-wifi-security", kinds, state));
    if form.enterprise() {
        below = below.child(line(
            "settings-wifi-identity",
            WifiField::Identity,
            &form.identity,
            "User name",
            state,
            ctx,
        ));
    }
    if form.security != Security::Open {
        below = below.child(password_field(
            &form.password,
            PasswordField {
                key: NodeKey::named("settings-wifi-password"),
                placeholder: "Password".to_owned(),
                revealed: form.revealed,
                error: None,
                caps_lock_override: None,
                on_toggle_reveal: Some(Box::new(send(msg(NetworkMsg::Reveal)))),
                on_submit: Some(Box::new(send(msg(NetworkMsg::Join)))),
                on_event: Some(Box::new(|event| typed(WifiField::Password, event))),
            },
            &state.theme,
            ctx.interaction,
            ctx.anim,
            ctx.text,
        ));
    }
    let failed = form.sent.is_some() && state.system.network.failed_ssid == form.sent;
    if failed {
        below = below.child(text(
            "Could not join. Check the name and password.",
            TypeStyle::BODY_S,
            state.theme.scheme.error,
        ));
    }
    if form.request().is_some() {
        below = below.child(action(
            "settings-wifi-join",
            "Connect",
            ButtonTone::Filled,
            NetworkMsg::Join,
            state,
            ctx,
        ));
    }
    setting = setting.below(below);
    setting.build(state)
}

pub(super) fn rest(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Elements {
    let net = &state.system.network;
    let mut page = Elements::new();
    if net.wifi_present && net.wifi_enabled {
        page.push(group("", [other(settings, state, ctx)], state));
    }
    let mut vpns = Elements::new();
    for vpn in &net.vpns {
        let on = vpn.state != LinkState::Idle;
        let flip = send(msg(NetworkMsg::Vpn(vpn.id.clone(), !on)));
        // Switch keys have to be static; one per place in the list.
        let Some(key) = VPN_SWITCHES.get(vpns.len()) else {
            break;
        };
        let mut row = Setting::new(&vpn.name)
            .glyph(Icon::VpnKey)
            .control(toggle(key, on, flip, state, ctx));
        if vpn.state == LinkState::Connecting {
            row = row.subtitle("Connecting…");
        }
        vpns.push(row.build(state));
    }
    if !vpns.is_empty() {
        page.push(group("VPN", vpns, state));
    }
    page
}

const VPN_SWITCHES: [&str; 8] = [
    "settings-vpn-0",
    "settings-vpn-1",
    "settings-vpn-2",
    "settings-vpn-3",
    "settings-vpn-4",
    "settings-vpn-5",
    "settings-vpn-6",
    "settings-vpn-7",
];
