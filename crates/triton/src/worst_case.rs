//! The data headless snapshots are taken with: the fake backend's tidy demo,
//! the worst a real machine plausibly reports, or nothing at all.
//!
//! Development only. `--data worst` (or `empty`) on a `--snap` run swaps
//! what the fake backend reports, at the same boundary the demo enters by:
//! the shell's state, the notifications delivered, the machine's readings.
//! Every value here is something a real account, network, app or device
//! produces, or the longest the format allows (an SSID is 32 bytes, a login
//! 32 characters, a hostname 63).

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use triton_services::{
    AccessPoint, AudioDevice, AudioStream, Battery, BluetoothDevice, CalendarEvent, DeviceKind,
    EventTime, Inhibitor, LinkState, MediaPlayer, Notification, NotificationTimeout, PrintJob,
    TrayIcon, TrayItem, Urgency, Vpn,
};
use triton_services::{ClipContent, ClipEntry};

use crate::session::greeter::Person;
use crate::state::{FocusedWindow, ShellState, WindowInfo, WorkspaceInfo};

/// Which data a headless run shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, clap::ValueEnum)]
pub enum Dataset {
    /// The fake backend as it is: what the design was drawn with.
    #[default]
    Demo,
    /// The longest names, the most items, the edge-case counts.
    Worst,
    /// No windows, devices, notifications or history.
    Empty,
}

/// The longest SSID there can be: 32 bytes.
const LONG_SSID: &str = "NORTHWIND-INDUSTRIES-CORP-5GHZ-2";
/// A title the way mail clients write it.
const LONG_TITLE: &str = "Re: [triton] bar: only the crowded side gives up items (#412) — \
     bartholomew.fitzgerald@northwind-industries-holdings.example.com — Mail";
const LONG_NAME: &str = "Aleksandra Wiśniewska-Kowalczyk";
/// 31 characters: logins stop at 32.
const LONG_LOGIN: &str = "aleksandra.wisniewska-kowalczyk";
const LONG_URL: &str = "https://northwind-industries-holdings.example.com/projects/q3-planning/\
     documents/2025-10-15/Q3-report-final-v12-reviewed.pdf?utm_source=newsletter&utm_medium=email";

/// Put `data` into a fake-backend shell state.
pub(crate) fn apply(state: &mut ShellState, data: Dataset, now: Instant) {
    match data {
        Dataset::Demo => return,
        Dataset::Worst => worst(state),
        Dataset::Empty => empty(state),
    }
    state.media.sync(&state.system.media, now);
}

/// The notifications a run delivers.
pub(crate) fn notifications(data: Dataset) -> Vec<Notification> {
    match data {
        Dataset::Demo => {
            let mut notes = triton_services::fake::notifications();
            notes.push(triton_services::fake::call());
            notes
        }
        Dataset::Worst => worst_notifications(),
        Dataset::Empty => Vec::new(),
    }
}

/// The machine's readings a run graphs.
pub(crate) fn stats(data: Dataset) -> triton_services::Stats {
    let mut stats = triton_services::fake::stats();
    if data == Dataset::Worst {
        const GIB: u64 = 1024 * 1024 * 1024;
        "13th Gen Intel(R) Core(TM) i9-13980HX".clone_into(&mut stats.cpu.model);
        stats.cpu.cores = 24;
        stats.cpu.threads = (0..32).map(|i| (i * 31 % 1000) as u16).collect();
        stats.cpu.usage = 1000;
        stats.cpu.temp = Some(1003);
        stats.memory.total = 128 * GIB;
        stats.memory.used = 127 * GIB;
        let disk = stats.disks[0].clone();
        stats.disks.push(triton_services::sysmon::Disk {
            name: "sda".to_owned(),
            model: Some("Samsung Portable SSD T7 Shield 4TB USB 3.2".to_owned()),
            removable: true,
            size: 4000 * GIB,
            read: 1_048_576_000,
            ..disk
        });
        let fs = stats.filesystems[0].clone();
        stats.filesystems.push(triton_services::sysmon::Filesystem {
            mount: "/run/media/aleksandra/Wiśniewska Backup 2TB (do not unplug)".to_owned(),
            device: "/dev/mapper/luks-3f2a9c1e-7b4d-4e8a-9f0c-2d1b6a5e8c7f".to_owned(),
            kind: "exfat".to_owned(),
            total: 1863 * GIB,
            used: 1862 * GIB,
        });
        stats.filesystems.push(fs);
        let link = stats.networks[0].clone();
        stats.networks.push(triton_services::sysmon::Network {
            name: "enp0s13f0u1u4c2".to_owned(),
            down: 118_000_000,
            ..link
        });
        stats.uptime = 41 * 86_400 + 23 * 3600 + 59 * 60;
        stats.tasks = 2048;
    }
    stats
}

/// The processes the monitor lists.
pub(crate) fn processes(data: Dataset) -> Vec<triton_services::Process> {
    let mut list = triton_services::fake::processes();
    match data {
        Dataset::Demo => {}
        Dataset::Empty => list.truncate(1),
        Dataset::Worst => {
            let base = list[3].clone();
            list.push(triton_services::Process {
                pid: 4_194_302,
                name: "WebKitWebProces".to_owned(),
                command: format!(
                    "/usr/lib64/webkit2gtk-4.1/WebKitWebProcess 7 41 --uri {LONG_URL}"
                ),
                user: LONG_LOGIN.to_owned(),
                cpu: 1000,
                memory: 31 * 1024 * 1024 * 1024,
                ..base.clone()
            });
            list.push(triton_services::Process {
                pid: 7,
                name: "kworker/u64:3-events_unbound".to_owned(),
                command: String::new(),
                user: "root".to_owned(),
                mine: false,
                cpu: 0,
                memory: 0,
                ..base
            });
        }
    }
    list
}

/// The lock screen's user and the apps it has notes from.
pub(crate) fn lock_user(data: Dataset) -> (String, String, Vec<(String, usize)>) {
    match data {
        Dataset::Demo => (
            "ada".to_owned(),
            "Ada Lovelace".to_owned(),
            vec![("Fractal".to_owned(), 3), ("Geary".to_owned(), 2)],
        ),
        Dataset::Worst => (
            LONG_LOGIN.to_owned(),
            LONG_NAME.to_owned(),
            vec![
                ("Microsoft Teams (work or school)".to_owned(), 1284),
                ("Fractal".to_owned(), 1),
                ("Geary".to_owned(), 99),
                ("Signal".to_owned(), 12),
                ("Thunderbird".to_owned(), 7),
            ],
        ),
        Dataset::Empty => ("jo".to_owned(), String::new(), Vec::new()),
    }
}

/// The people the login screen offers.
pub(crate) fn people(data: Dataset) -> Option<Vec<Person>> {
    let person = |login: &str, name: &str| Person {
        login: login.to_owned(),
        name: name.to_owned(),
    };
    match data {
        Dataset::Demo => None,
        Dataset::Worst => Some(vec![
            person(LONG_LOGIN, LONG_NAME),
            person("jo", "Jo"),
            person("bfitzgerald", "Bartholomew Fitzgerald-Montgomery III"),
            person("nguyen", "Nguyễn Thị Minh Khai"),
            person("ahmed", "أحمد الفارسي"),
            person("guest", ""),
            person("tanaka", "田中 太郎"),
        ]),
        Dataset::Empty => Some(Vec::new()),
    }
}

fn worst(state: &mut ShellState) {
    let output = state.focused_output.clone().unwrap_or_default();
    let names: [Option<&str>; 10] = [
        Some("Research — quarterly planning and hiring"),
        None,
        Some("日本語"),
        None,
        None,
        Some("🎧"),
        None,
        None,
        None,
        None,
    ];
    state.workspaces = (1..=10_u8)
        .zip(names)
        .map(|(idx, name)| WorkspaceInfo {
            id: u64::from(idx),
            idx,
            name: name.map(str::to_owned),
            output: output.clone(),
            is_active: idx == 1,
            is_focused: idx == 1,
            is_urgent: matches!(idx, 4 | 10),
            active_window_id: (idx <= 8).then_some(u64::from(idx) * 10),
        })
        .collect();
    let window = |id: u64, title: &str, app_id: Option<&str>| WindowInfo {
        id,
        title: title.to_owned(),
        app_id: app_id.map(str::to_owned),
        workspace_id: Some(id / 10),
        is_focused: id == 10,
        is_urgent: id == 40,
        is_floating: false,
        covers_bar: true,
        focused_at: u128::from(1000 - id),
    };
    state.windows = vec![
        window(10, LONG_TITLE, Some("org.gnome.Geary")),
        window(20, "", Some("com.mitchellh.ghostty")),
        window(
            30,
            "🎉 Launch party planning — Google Docs — Mozilla Firefox Private Browsing",
            Some("firefox"),
        ),
        window(40, "Untitled", None),
        window(
            50,
            "/home/aleksandra.wisniewska-kowalczyk/src/northwind/services/billing/src/invoices/reconcile.rs",
            Some("dev.zed.Zed"),
        ),
        window(60, "Подключение к серверу…", Some("org.telegram.desktop")),
        window(70, "x", Some("org.gnome.Calculator")),
        window(
            80,
            "LibreOffice Calc — Budget FY2026 (final) (2).ods",
            Some("libreoffice-calc"),
        ),
    ];
    state.focused_window = Some(FocusedWindow {
        id: 10,
        title: LONG_TITLE.to_owned(),
        app_id: Some("org.gnome.Geary".to_owned()),
        tile: (0, 0),
        output: Some(output),
    });

    let mut apps = (*state.apps).clone();
    let long_app = |id: &str, name: &str, generic: Option<&str>| triton_services::apps::App {
        id: id.to_owned(),
        name: name.to_owned(),
        generic_name: generic.map(str::to_owned),
        icon: None,
        exec: vec![id.to_owned()],
        ..triton_services::apps::App::default()
    };
    apps.extend([
        long_app(
            "com.microsoft.Teams",
            "Microsoft Teams (work or school)",
            Some("Chat, meetings, calls and collaboration"),
        ),
        long_app(
            "org.libreoffice.LibreOffice.impress",
            "LibreOffice Impress",
            Some("Presentation"),
        ),
        long_app(
            "com.visualstudio.code-insiders",
            "Visual Studio Code - Insiders",
            None,
        ),
        long_app("org.gnome.Extensions", "Extensions", None),
        long_app(
            "io.github.flattool.Warehouse",
            "Warehouse",
            Some("Flatpak manager"),
        ),
    ]);
    apps.sort_by_key(|a| a.name.to_lowercase());
    state.apps = Arc::new(apps);

    let system = &mut state.system;
    // The tray.
    system.tray = (0..12)
        .map(|i| TrayItem {
            id: format!("item{i}"),
            title: match i {
                0 => "Nextcloud — Syncing 1,284 files (2.3 GB of 14.8 GB)".to_owned(),
                // What the service shows for an item with no title or id.
                1 => "App".to_owned(),
                _ => format!("Background app {i}"),
            },
            icon: TrayIcon::None,
            attention: i == 3,
            menu_only: false,
            has_menu: true,
        })
        .collect();

    // Wi-Fi: the longest SSID, connected, among many.
    let ap = |ssid: &str, strength, secure, state| AccessPoint {
        ssid: ssid.to_owned(),
        strength,
        secure,
        saved: state == LinkState::Connected,
        enterprise: false,
        state,
        autoconnect: false,
    };
    system.network.access_points = [
        (LONG_SSID, 100, true, LinkState::Connected),
        ("Wiśniewska-Kowalczyk_5G_Guest", 4, true, LinkState::Idle),
        ("☕ Café Zürich — Free WiFi", 51, false, LinkState::Idle),
        ("DIRECT-7F-HP OfficeJet Pro 9010", 30, true, LinkState::Idle),
        ("x", 12, false, LinkState::Idle),
        ("FRITZ!Box 7590 XY", 66, true, LinkState::Idle),
        ("TP-Link_5G_AB12", 22, true, LinkState::Idle),
        ("eduroam", 70, true, LinkState::Idle),
        ("Vodafone-8C3A", 9, true, LinkState::Idle),
        ("iPhone von Aleksandra", 40, true, LinkState::Idle),
        ("Telekom_FON", 18, false, LinkState::Idle),
        ("Pretty Fly for a WiFi", 2, true, LinkState::Idle),
    ]
    .into_iter()
    .map(|(ssid, strength, secure, state)| ap(ssid, strength, secure, state))
    .collect();
    system.network.sort();
    system.network.vpns = vec![
        Vpn {
            id: "work".to_owned(),
            name: "Northwind Industries — Frankfurt (WireGuard, split tunnel)".to_owned(),
            state: LinkState::Connected,
        },
        Vpn {
            id: "home".to_owned(),
            name: "Home".to_owned(),
            state: LinkState::Idle,
        },
    ];
    if let Some(link) = system.network.links.first_mut() {
        LONG_SSID.clone_into(&mut link.name);
        link.addresses
            .push("2001:0db8:85a3:0000:0000:8a2e:0370:7334/128".to_owned());
    }

    // Bluetooth: on, connected to the longest name, a battery about to go.
    let device = |id: &str, name: &str, kind, battery, state| BluetoothDevice {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        paired: true,
        trusted: true,
        state,
        battery,
        address: Some("F4:4E:FD:00:12:9A".to_owned()),
        failed: false,
    };
    system.bluetooth.powered = true;
    system.bluetooth.devices = vec![
        device(
            "xm5",
            "Aleksandra's WH-1000XM5 Wireless Noise Cancelling Headphones",
            DeviceKind::Audio,
            Some(1),
            LinkState::Connected,
        ),
        device(
            "mx",
            "MX Master 3S",
            DeviceKind::Mouse,
            Some(100),
            LinkState::Connected,
        ),
        device("kb", "K", DeviceKind::Keyboard, None, LinkState::Idle),
        device(
            "tv",
            "[TV] Samsung 7 Series (55)",
            DeviceKind::Other,
            None,
            LinkState::Idle,
        ),
        device(
            "pad",
            "Xbox Wireless Controller",
            DeviceKind::Other,
            Some(0),
            LinkState::Idle,
        ),
    ];

    // Sound: the names PipeWire gives, at the top of the range.
    let audio = &mut system.audio;
    audio.volume = 100;
    audio.mic_volume = 100;
    audio.outputs = vec![
        AudioDevice {
            id: "hda".to_owned(),
            label: "Family 17h/19h/1ah HD Audio Controller Analog Stereo".to_owned(),
            is_default: true,
            ..AudioDevice::default()
        },
        AudioDevice {
            id: "hdmi".to_owned(),
            label: "Rembrandt Radeon High Definition Audio Controller Digital Stereo (HDMI 3)"
                .to_owned(),
            ..AudioDevice::default()
        },
        AudioDevice {
            id: "xm5".to_owned(),
            label: "Aleksandra's WH-1000XM5 Wireless Noise Cancelling Headphones".to_owned(),
            ..AudioDevice::default()
        },
    ];
    audio.inputs = vec![AudioDevice {
        id: "dmic".to_owned(),
        label: "Family 17h/19h/1ah HD Audio Controller Digital Microphone".to_owned(),
        is_default: true,
        ..AudioDevice::default()
    }];
    audio.streams = vec![
        AudioStream {
            index: 1,
            app: "Firefox Developer Edition — YouTube — Lo-fi beats to study to".to_owned(),
            volume: 100,
            muted: false,
        },
        AudioStream {
            index: 2,
            app: "Microsoft Teams (work or school)".to_owned(),
            volume: 0,
            muted: true,
        },
        AudioStream {
            index: 3,
            app: String::new(),
            volume: 37,
            muted: false,
        },
    ];
    audio.mic_app = Some("Microsoft Teams (work or school)".to_owned());

    system.power.battery = Some(Battery {
        percent: 100,
        charging: true,
        seconds_left: None,
    });
    system.brightness = Some(100);

    // A long classical track, over an hour, by several people.
    let track = MediaPlayer {
        id: "fake.player".to_owned(),
        app: "Firefox Developer Edition".to_owned(),
        title: "Symphony No. 6 in B minor, Op. 74 \u{201c}Pathétique\u{201d}: I. Adagio – Allegro non troppo"
            .to_owned(),
        artist: "Пётр Ильич Чайковский, Berliner Philharmoniker, Herbert von Karajan".to_owned(),
        album: "Tchaikovsky: The Complete Symphonies (Remastered 2023) [Disc 4 of 6]".to_owned(),
        position_us: 3_599_000_000,
        length_us: 3_725_000_000,
        ..system.media[0].clone()
    };
    let bare = MediaPlayer {
        id: "fake.browser".to_owned(),
        app: String::new(),
        title: String::new(),
        artist: String::new(),
        album: String::new(),
        length_us: 0,
        position_us: 0,
        playing: false,
        ..system.media[1].clone()
    };
    system.media = vec![track, bare];

    system.kept_awake = vec![
        Inhibitor {
            who: "Firefox Developer Edition".to_owned(),
            why: "Playing audio and video on youtube.com in a background tab".to_owned(),
        },
        Inhibitor {
            who: "gnome-software".to_owned(),
            why: String::new(),
        },
    ];
    if let Some(account) = &mut system.account {
        LONG_LOGIN.clone_into(&mut account.user);
        LONG_NAME.clone_into(&mut account.name);
    }
    if let Some(host) = &mut system.host {
        "Aleksandra's ThinkPad X1 Carbon Gen 12 (Northwind)".clone_into(&mut host.name);
        "aleksandra-thinkpad-x1-carbon-gen12-northwind-industries-de-fra"
            .clone_into(&mut host.hostname);
    }
    if let Some(printers) = &mut system.printers
        && let Some(printer) = printers.list.first_mut()
    {
        "Brother MFC-L8900CDW series (Second Floor, Accounts Payable)"
            .clone_into(&mut printer.description);
        "Building C, 2nd floor, by the kitchen".clone_into(&mut printer.location);
        printer.reason = Some("Toner low; paper jam in tray 2".to_owned());
        printer.jobs = (1..=25)
            .map(|id| PrintJob {
                id,
                owner: LONG_LOGIN.to_owned(),
                size: 48 * 1024 * 1024,
            })
            .collect();
    }

    // Weather: a long place, double-digit frost.
    if let Some(weather) = &mut system.weather {
        "Llanfairpwllgwyngyllgogerychwyrndrobwllllantysiliogogogoch"
            .clone_into(&mut weather.place.name);
        "Isle of Anglesey, Wales, United Kingdom".clone_into(&mut weather.place.region);
        weather.now.temperature = -124;
        weather.now.feels = -201;
        weather.now.wind = 118;
        weather.now.humidity = 100;
        weather.now.uv = 11;
        for (i, day) in weather.days.iter_mut().enumerate() {
            day.high = -38 - i16::try_from(i).unwrap_or(0) * 10;
            day.low = -221;
            day.rain = 100;
        }
        for hour in &mut weather.hours {
            hour.temperature = -188;
        }
    }
    state.weather.place = system.weather.as_ref().map(|w| w.place.clone());

    // A crowded day on the calendar.
    if let Some(work) = system.calendars.first_mut() {
        let day = work.events.first().cloned();
        if let Some(CalendarEvent {
            when: EventTime::At { start, end },
            ..
        }) = day
        {
            for i in 0..8 {
                let shift = jiff::SignedDuration::from_mins(i * 30);
                work.events.push(CalendarEvent {
                    title: if i == 0 {
                        "Quarterly planning with Northwind Industries Holdings — budget, \
                         hiring and the 2026 roadmap"
                            .to_owned()
                    } else {
                        format!("Meeting {i}")
                    },
                    place: if i == 0 {
                        "Conference Room 4B (Building C) / https://meet.example.com/abc-defg-hij"
                            .to_owned()
                    } else {
                        String::new()
                    },
                    when: EventTime::At {
                        start: start.saturating_add(shift).unwrap_or(start),
                        end: end.saturating_add(shift).unwrap_or(end),
                    },
                });
            }
        }
    }

    // Clipboard: forty entries, the awkward kinds first.
    let now = SystemTime::now();
    let entry = |id, text: &str, seconds| ClipEntry {
        id,
        content: ClipContent::Text(text.into()),
        pinned: false,
        sensitive: false,
        copied_at: now - Duration::from_secs(seconds),
    };
    let mut clips = vec![
        entry(100, LONG_URL, 4),
        entry(
            99,
            "fn main() {\n    let total: u64 = invoices.iter().map(|i| i.amount).sum();\n    \
             println!(\"{total}\");\n}\n",
            30,
        ),
        entry(98, "   ", 60),
        entry(97, "مرحبا بالعالم — هذا نص طويل من اليمين إلى اليسار", 90),
        entry(96, "👍🏽", 120),
        entry(
            95,
            "bartholomew.fitzgerald@northwind-industries-holdings.example.com",
            400,
        ),
    ];
    clips.extend((60..95).map(|id| entry(id, &format!("Copied line {id}"), 3600 * id)));
    if let Some(first) = clips.first_mut() {
        first.pinned = true;
    }
    system.clipboard = Some(clips);
}

fn empty(state: &mut ShellState) {
    state.workspaces.truncate(1);
    if let Some(ws) = state.workspaces.first_mut() {
        ws.active_window_id = None;
    }
    state.windows.clear();
    state.focused_window = None;
    let system = &mut state.system;
    system.tray.clear();
    system.network.access_points.clear();
    system.network.vpns.clear();
    system.network.links.clear();
    system.network.wifi_details = None;
    system.bluetooth.devices.clear();
    system.audio.streams.clear();
    system.audio.mic_app = None;
    system.power.battery = None;
    system.media.clear();
    system.kept_awake.clear();
    system.clipboard = Some(Vec::new());
    system.calendars.clear();
    system.weather = None;
    if let Some(printers) = &mut system.printers {
        printers.list.clear();
    }
    state.weather.place = None;
}

fn worst_notifications() -> Vec<Notification> {
    let note = |id, app: &str, summary: &str, body: &str| Notification {
        id,
        app_name: app.to_owned(),
        app_icon: None,
        desktop_entry: None,
        summary: summary.to_owned(),
        body: body.to_owned(),
        actions: Vec::new(),
        default_action: true,
        reply_placeholder: None,
        urgency: Urgency::Normal,
        timeout: NotificationTimeout::Default,
        image: None,
        progress: None,
        transient: false,
        resident: false,
        category: None,
    };
    let action = |key: &str, label: &str| (key.to_owned(), label.to_owned());
    let mut notes: Vec<Notification> = (0..30)
        .map(|i| {
            note(
                200 + i,
                "Geary",
                &format!("Message {i}"),
                "Newsletter: eleven updates.",
            )
        })
        .collect();
    notes.extend([
        note(1, "Jo", "Jo", ""),
        Notification {
            actions: vec![
                action("read", "Mark as read and archive"),
                action("snooze", "Snooze until tomorrow morning"),
                action("unsub", "Unsubscribe from this thread"),
            ],
            reply_placeholder: Some("Reply to Bartholomew Fitzgerald-Montgomery III".to_owned()),
            ..note(
                2,
                "Microsoft Teams (work or school)",
                "Bartholomew Fitzgerald-Montgomery III mentioned you in Northwind Industries \
                 Holdings › Q3 Planning › General",
                &format!(
                    // As the service hands it on, with the sender's markup
                    // reduced to text.
                    "Bartholomew & 11 others: can you check {LONG_URL} before \
                     the 09:00 call? Thanks!! 🙏🏽"
                ),
            )
        },
        Notification {
            progress: Some(100),
            ..note(
                3,
                "Files",
                "Copying “Wiśniewska Backup 2TB (do not unplug)”",
                "1,284 of 1,284 items — 0 seconds left",
            )
        },
        Notification {
            urgency: Urgency::Critical,
            ..note(4, "System", "Battery critically low", "")
        },
        note(
            5,
            "",
            "",
            "A notification with no app, no summary, only a body.",
        ),
        note(
            6,
            "Signal",
            "أحمد الفارسي",
            "مرحبا! هل أنت متاح للاجتماع غدا؟",
        ),
    ]);
    let mut call = triton_services::fake::call();
    "Bartholomew Fitzgerald-Montgomery III".clone_into(&mut call.summary);
    "Incoming video call from Northwind Industries Holdings".clone_into(&mut call.body);
    notes.push(call);
    notes
}
