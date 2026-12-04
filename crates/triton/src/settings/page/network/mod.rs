//! The Network page: Wi-Fi, wired, VPN and proxy.

pub(crate) mod draft;

use self::draft::{Details, ProxyDraft};
use crate::keys::KeyPress;
use crate::settings::blocks::{Elements, Setting, choice, group, send, toggle};
use crate::settings::blocks::{host, placeholder};
use crate::settings::{NetField, NetworkMsg, Security, SettingsMsg, State};
use crate::shell::ShellMessage;
use crate::state::ShellState;
use crate::surfaces::panel::quick_settings::wifi_content;
use triton_design::icon::Icon;
use triton_design::metric::settings as m;
use triton_design::typography::TypeStyle;
use triton_engine::ui::ClickHandler;
use triton_engine::{Element, InputEvent, NodeKey, ViewContext, col, row, text};
use triton_kit::{
    Button, ButtonSize, ButtonTone, PasswordField, SearchField, SearchMode, SectionStyle,
    TextInputState, button, password_field, search_field, section_header,
};
use triton_services::{Family, IpMethod, IpProblem, Link, LinkState, Metered, ProxyMode};

// ── Connect ──────────────────────────────────────────────────────────────────

pub(super) fn body(
    settings: &State,
    state: &ShellState,
    width: f32,
    ctx: &mut ViewContext<'_>,
) -> Elements {
    let rest = rest(settings, state, ctx);
    if !state.system.network.wifi_present {
        let wired = if state.system.network.wired_connected {
            "Connected by cable"
        } else {
            "No Wi-Fi hardware"
        };
        let mut page = placeholder(Icon::Lan, wired, state);
        page.extend(rest);
        return page;
    }
    let (controls, networks) = wifi_content(&settings.controls, state, host(width), ctx);
    let head = Setting::new("Wi-Fi")
        .glyph(Icon::Wifi)
        .control(row().gap(m::ROW_GAP).items_center().children(controls))
        .build(state);
    let mut page = vec![group("", [head], state), networks];
    page.extend(rest);
    page
}

type Message = Element<ShellMessage>;

fn msg(msg: NetworkMsg) -> SettingsMsg {
    SettingsMsg::Network(msg)
}

fn typed(field: NetField, event: &InputEvent) -> Option<ShellMessage> {
    let press = KeyPress::from_event(event)?;
    Some(ShellMessage::Settings(msg(NetworkMsg::Typed(field, press))))
}

fn line(
    key: &str,
    which: NetField,
    value: &TextInputState,
    hint: &str,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    search_field(
        &state.theme,
        ctx.interaction,
        ctx.text,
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
            on_click: Some(ClickHandler::new(send(msg(on)))),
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
    let mut setting = Setting::new("Join other network")
        .subtitle("Hidden or enterprise network")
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
            NetField::Name,
            &form.name,
            "Network name",
            state,
            ctx,
        ))
        .child(choice("settings-wifi-security", kinds, state));
    if form.enterprise() {
        below = below.child(line(
            "settings-wifi-identity",
            NetField::Identity,
            &form.identity,
            "User name",
            state,
            ctx,
        ));
    }
    if form.security != Security::Open {
        below = below.child(password_field(
            &state.theme,
            ctx.interaction,
            ctx.anim,
            ctx.text,
            &form.password,
            PasswordField {
                key: NodeKey::named("settings-wifi-password"),
                placeholder: "Password".to_owned(),
                revealed: form.revealed,
                error: None,
                caps_lock_override: None,
                on_toggle_reveal: Some(ClickHandler::new(send(msg(NetworkMsg::Reveal)))),
                on_submit: Some(ClickHandler::new(send(msg(NetworkMsg::Join)))),
                on_event: Some(Box::new(|event| typed(NetField::Password, event))),
                ..PasswordField::default()
            },
        ));
    }
    let failed = form.sent.is_some() && state.system.network.failed_ssid == form.sent;
    if failed {
        below = below.child(text(
            "Connection failed. Check the name and password.",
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

fn wired(state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let on = state.system.network.wired_connected;
    let flip = send(msg(NetworkMsg::Wired(!on)));
    Setting::new("Wired")
        .glyph(Icon::Lan)
        .subtitle(if on { "Connected" } else { "Off, or no cable" })
        .control(toggle("settings-wired", on, flip, state, ctx))
        .build(state)
}

fn error(problem: &str, state: &ShellState) -> Message {
    text(
        problem.to_owned(),
        TypeStyle::BODY_S,
        state.theme.scheme.error,
    )
}

fn heading(label: &str, state: &ShellState) -> Message {
    section_header(label, SectionStyle::Group, &state.theme)
}

/// One IP version of a connection's details.
fn ip_form(
    details: &Details,
    family: Family,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let ip = details.ip(family);
    let (name, tag, example, dns_example) = match family {
        Family::V4 => ("IPv4", "4", "192.168.1.20/24", "1.1.1.1, 9.9.9.9"),
        Family::V6 => ("IPv6", "6", "fd00::20/64", "2606:4700:4700::1111"),
    };
    let methods = [
        (IpMethod::Auto, "Automatic"),
        (IpMethod::Manual, "Manual"),
        (IpMethod::Disabled, "Off"),
    ]
    .map(|(method, label)| {
        let pick = msg(NetworkMsg::Method(family, method));
        (label.to_owned(), ip.method == method, pick)
    });
    let mut form = col()
        .gap(m::HEADING_GAP)
        .child(heading(name, state))
        .child(choice(&format!("settings-ip-method-{tag}"), methods, state));
    if ip.method == IpMethod::Manual {
        form = form
            .child(line(
                &format!("settings-ip-address-{tag}"),
                NetField::Address(family),
                &ip.address,
                &format!("Address, such as {example}"),
                state,
                ctx,
            ))
            .child(line(
                &format!("settings-ip-gateway-{tag}"),
                NetField::Gateway(family),
                &ip.gateway,
                "Gateway",
                state,
                ctx,
            ));
    }
    if ip.method != IpMethod::Disabled {
        let auto = ip.auto_dns;
        let key = match family {
            Family::V4 => "settings-dns-auto-4",
            Family::V6 => "settings-dns-auto-6",
        };
        let flip = send(msg(NetworkMsg::AutoDns(family, !auto)));
        form = form
            .child(
                Setting::new("Automatic name servers")
                    .control(toggle(key, auto, flip, state, ctx))
                    .build(state),
            )
            .child(line(
                &format!("settings-ip-dns-{tag}"),
                NetField::Dns(family),
                &ip.dns,
                &format!("Name servers, such as {dns_example}"),
                state,
                ctx,
            ));
    }
    form
}

/// A connection in use, and its details while they are open.
fn link(
    link: &Link,
    open: Option<&Details>,
    state: &ShellState,
    ctx: &mut ViewContext<'_>,
) -> Message {
    let open = open.filter(|d| d.id == link.id);
    let (label, toggle_to) = match open {
        Some(_) => ("Close", None),
        None => ("Details", Some(link.id.clone())),
    };
    let control = action(
        &format!("settings-link-{}", link.id),
        label,
        ButtonTone::Tonal,
        NetworkMsg::Details(toggle_to),
        state,
        ctx,
    );
    let about = if link.addresses.is_empty() {
        "No address yet".to_owned()
    } else {
        link.addresses.join(" · ")
    };
    let mut setting = Setting::new(&link.name)
        .glyph(if link.wired { Icon::Lan } else { Icon::Wifi })
        .subtitle(about)
        .control(control);
    let Some(details) = open else {
        return setting.build(state);
    };
    let metered = [
        (Metered::Auto, "Automatic"),
        (Metered::Yes, "Limited"),
        (Metered::No, "Unlimited"),
    ]
    .map(|(choice, label)| {
        let pick = msg(NetworkMsg::Metered(choice));
        (label.to_owned(), details.metered == choice, pick)
    });
    let mut below = col()
        .gap(m::HEADING_GAP)
        .child(heading("Data limit (metered)", state))
        .child(choice("settings-metered", metered, state))
        .child(ip_form(details, Family::V4, state, ctx))
        .child(ip_form(details, Family::V6, state, ctx));
    match details.settings().problem() {
        Some(problem) => below = below.child(error(problem_text(problem), state)),
        None => {
            below = below.child(action(
                "settings-link-save",
                "Save",
                ButtonTone::Filled,
                NetworkMsg::SaveDetails,
                state,
                ctx,
            ));
        }
    }
    setting = setting.below(below);
    setting.build(state)
}

fn proxy_form(draft: &ProxyDraft, state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let modes = [
        (ProxyMode::None, "Off"),
        (ProxyMode::Manual, "Manual"),
        (ProxyMode::Auto, "Automatic"),
    ]
    .map(|(mode, label)| {
        let pick = msg(NetworkMsg::ProxyMode(mode));
        (label.to_owned(), draft.mode == mode, pick)
    });
    let mut form = col()
        .gap(m::HEADING_GAP)
        .child(choice("settings-proxy-mode", modes, state));
    let fields: &[(&str, NetField, &TextInputState, &str)] = match draft.mode {
        ProxyMode::None => &[],
        ProxyMode::Auto => &[(
            "settings-proxy-url",
            NetField::ProxyUrl,
            &draft.url,
            "Configuration URL",
        )],
        ProxyMode::Manual => &[
            (
                "settings-proxy-http",
                NetField::ProxyHttp,
                &draft.http,
                "HTTP proxy, host:port",
            ),
            (
                "settings-proxy-https",
                NetField::ProxyHttps,
                &draft.https,
                "HTTPS proxy, host:port",
            ),
            (
                "settings-proxy-ftp",
                NetField::ProxyFtp,
                &draft.ftp,
                "FTP proxy, host:port",
            ),
            (
                "settings-proxy-socks",
                NetField::ProxySocks,
                &draft.socks,
                "SOCKS host, host:port",
            ),
            (
                "settings-proxy-ignore",
                NetField::ProxyIgnore,
                &draft.ignore,
                "Hosts to reach directly, separated by commas",
            ),
        ],
    };
    for (key, field, value, hint) in fields {
        form = form.child(line(key, *field, value, hint, state, ctx));
    }
    form.child(action(
        "settings-proxy-save",
        "Save",
        ButtonTone::Filled,
        NetworkMsg::SaveProxy,
        state,
        ctx,
    ))
}

fn proxy(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let held = state.system.network.proxy.mode;
    let draft = settings.network.proxy.as_ref();
    let control = action(
        "settings-proxy-edit",
        if draft.is_some() { "Cancel" } else { "Change" },
        ButtonTone::Tonal,
        NetworkMsg::ProxyForm,
        state,
        ctx,
    );
    let about = match held {
        ProxyMode::None => "Off",
        ProxyMode::Manual => "Set by hand",
        ProxyMode::Auto => "From a configuration URL",
    };
    let mut setting = Setting::new("Proxy").subtitle(about).control(control);
    if let Some(draft) = draft {
        setting = setting.below(proxy_form(draft, state, ctx));
    }
    setting.build(state)
}

fn import(settings: &State, state: &ShellState, ctx: &mut ViewContext<'_>) -> Message {
    let open = settings.network.import.as_ref();
    let control = action(
        "settings-vpn-import",
        if open.is_some() { "Cancel" } else { "Import" },
        ButtonTone::Tonal,
        NetworkMsg::ImportForm,
        state,
        ctx,
    );
    let mut setting = Setting::new("Import from file")
        .subtitle("OpenVPN (.ovpn) or WireGuard (.conf)")
        .control(control);
    let Some(open) = open else {
        return setting.build(state);
    };
    let mut below = col().gap(m::HEADING_GAP);
    for (at, path) in open.found.iter().enumerate().take(8) {
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let row = Setting::new(name)
            .subtitle(
                path.parent()
                    .map_or_else(String::new, |p| p.display().to_string()),
            )
            .control(action(
                &format!("settings-vpn-file-{at}"),
                "Add",
                ButtonTone::Tonal,
                NetworkMsg::Import(Some(path.clone())),
                state,
                ctx,
            ));
        below = below.child(row.build(state));
    }
    if open.found.is_empty() {
        below = below.child(text(
            "No VPN files in Downloads or the home folder.",
            TypeStyle::BODY_S,
            state.theme.scheme.on_surface_variant,
        ));
    }
    below = below.child(line(
        "settings-vpn-path",
        NetField::ImportPath,
        &open.path,
        "Or type the file's path",
        state,
        ctx,
    ));
    if !open.path.value.trim().is_empty() {
        below = below.child(action(
            "settings-vpn-path-add",
            "Add",
            ButtonTone::Filled,
            NetworkMsg::Import(None),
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
    let mut joins = Elements::new();
    if net.wired_present {
        joins.push(wired(state, ctx));
    }
    if net.wifi_present && net.wifi_enabled {
        joins.push(other(settings, state, ctx));
    }
    if !joins.is_empty() {
        page.push(group("", joins, state));
    }
    let open = settings.network.details.as_ref();
    let links: Elements = net
        .links
        .iter()
        .map(|l| link(l, open, state, ctx))
        .collect();
    if !links.is_empty() {
        page.push(group("Connected", links, state));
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
    vpns.push(import(settings, state, ctx));
    vpns.push(proxy(settings, state, ctx));
    page.push(group("VPN and proxy", vpns, state));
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

/// Why the address settings cannot be saved, in words.
fn problem_text(problem: IpProblem) -> &'static str {
    match problem {
        IpProblem::Address(Family::V4) => "The IPv4 address should read like 192.168.1.20/24",
        IpProblem::Address(Family::V6) => "The IPv6 address should read like fd00::20/64",
        IpProblem::Gateway(Family::V4) => "The IPv4 gateway is not an address",
        IpProblem::Gateway(Family::V6) => "The IPv6 gateway is not an address",
        IpProblem::NameServer(Family::V4) => "An IPv4 name server is not an address",
        IpProblem::NameServer(Family::V6) => "An IPv6 name server is not an address",
    }
}
