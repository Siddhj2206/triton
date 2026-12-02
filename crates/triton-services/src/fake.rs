//! The fake backend: believable hardware that reacts to commands, with no I/O.
//!
//! It is the default for development and for every headless test, so each
//! command has the same visible effect a real service would report.

use std::time::{Duration, SystemTime};

use jiff::Timestamp;
use jiff::civil::date;
use jiff::tz::TimeZone;

use crate::history::{ClipContent, ClipEntry, History};
use crate::model::{
    AccessPoint, Account, Asker, Audio, AudioCard, AudioDevice, AudioPort, AudioStream,
    AuthRequest, Battery, Bluetooth, BluetoothDevice, Calendar, CalendarEvent, CalendarState,
    CardProfile, ComboJack, Command, DayWeather, DeviceKind, EventTime, FoundPrinter, Host,
    HourWeather, Inhibitor, KeyboardLight, Link, LinkSettings, LinkState, Locks, MediaAction,
    MediaPlayer, Network, Notification, NotificationImage, NotificationTimeout, Orientation, Place,
    Places, Power, PowerProfile, PrintJob, Printer, PrinterState, Printers, PromptId, PromptKind,
    Proxy, Repeat, SessionCaps, SystemState, TimeState, TrayEntry, TrayIcon, TrayItem, TrayMenu,
    Update, Urgency, Vpn, Weather, WeatherNow, WifiSecurity,
};
use crate::web::link_host;

/// The password the fake secure networks accept.
pub const FAKE_PASSWORD: &str = "password123";

/// Notifications from a few applications, oldest first, for the development
/// backend to deliver.
pub fn notifications() -> Vec<Notification> {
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
    vec![
        note(
            1,
            "Geary",
            "Build passed",
            "triton: all checks green on master.",
        ),
        note(
            2,
            "Geary",
            "Weekly digest",
            "Eleven updates across three projects.",
        ),
        Notification {
            progress: Some(64),
            ..note(3, "Files", "Copying photos", "128 of 200 items")
        },
        Notification {
            actions: vec![action("open", "Open"), action("later", "Later")],
            reply_placeholder: Some("Reply".to_owned()),
            ..note(
                4,
                "Fractal",
                "Maya",
                "Are we still on for tonight? I can book the table for eight.",
            )
        },
        Notification {
            urgency: Urgency::Critical,
            ..note(
                5,
                "System",
                "Disk almost full",
                "Less than 2 GB left on the root volume.",
            )
        },
    ]
}

/// A populated laptop: Wi-Fi, Bluetooth, audio, battery, backlight, a player.
/// Answer the pretend prompt: only "wrong" is wrong; `None` dismisses it.
fn auth(prompt: &mut Option<AuthRequest>, id: PromptId, answer: Option<&str>) {
    let Some(request) = prompt.as_mut().filter(|r| r.id == id) else {
        return;
    };
    if answer == Some("wrong") {
        request.failures += 1;
        request.error = Some("Incorrect password. Try again.".to_owned());
    } else {
        *prompt = None;
    }
}

/// A sample incoming call.
pub fn call() -> Notification {
    let mut note = notifications().remove(0);
    note.id = 90;
    "Calls".clone_into(&mut note.app_name);
    "Mia Kovac".clone_into(&mut note.summary);
    "Incoming call".clone_into(&mut note.body);
    note.actions = vec![
        ("accept".to_owned(), "Accept".to_owned()),
        ("decline".to_owned(), "Decline".to_owned()),
    ];
    note.category = Some("call.incoming".to_owned());
    note
}

/// A sample password prompt.
pub fn auth_request() -> AuthRequest {
    AuthRequest {
        id: PromptId {
            asker: Asker::Polkit,
            serial: 1,
        },
        kind: PromptKind::Password,
        action_id: "org.freedesktop.systemd1.manage-units".to_owned(),
        title: None,
        message: "Authentication is required to restart the Bluetooth service.".to_owned(),
        user: "triton".to_owned(),
        prompt: "Password".to_owned(),
        echo: false,
        info: None,
        error: None,
        failures: 0,
        busy: false,
    }
}

pub fn state() -> SystemState {
    SystemState {
        network: initial_network(),
        bluetooth: initial_bluetooth(),
        audio: initial_audio(),
        power: initial_power(),
        brightness: Some(70),
        monitors: Vec::new(),
        media: initial_players(),
        session: SessionCaps {
            lock: true,
            suspend: true,
            log_out: true,
            restart: true,
            power_off: true,
        },
        night_light: Some(false),
        airplane: Some(false),
        clipboard: Some(initial_clipboard()),
        tray: initial_tray(),
        tray_menu: None,
        auth: None,
        network_auth: None,
        bluetooth_auth: None,
        drive_auth: None,
        keyring_auth: None,
        orientation: Some(Orientation::Normal),
        blockers: Vec::new(),
        others: Vec::new(),
        restart_targets: Vec::new(),
        wifi_share: None,
        camera_in_use: false,
        location_in_use: false,
        locks: Locks::default(),
        kept_awake: vec![Inhibitor {
            who: "Videos".to_owned(),
            why: "Playing a film".to_owned(),
        }],
        account: Some(Account {
            user: "ada".to_owned(),
            name: "Ada Lovelace".to_owned(),
            icon: None,
            fingerprints: Some(vec!["right-index-finger".to_owned()]),
            auto_login: Some(false),
        }),
        enroll: None,
        time: Some(TimeState {
            zone: "Europe/London".to_owned(),
            ntp: true,
            can_ntp: true,
        }),
        printers: Some(Printers {
            list: vec![Printer {
                name: "Office".to_owned(),
                description: "HP LaserJet Pro".to_owned(),
                location: "Upstairs".to_owned(),
                state: PrinterState::Printing,
                reason: None,
                default: true,
                accepting: true,
                jobs: vec![PrintJob {
                    id: 12,
                    owner: "ada".to_owned(),
                    size: 102_400,
                }],
            }],
            found: None,
            searching: false,
        }),
        stats: None,
        processes: None,
        process_detail: None,
        drive_health: None,
        host: Some(Host {
            name: "Triton Test Machine".to_owned(),
            hostname: "triton-test-machine".to_owned(),
            model: Some("ASUSTeK Zenbook".to_owned()),
            firmware: Some("UM3402YAR.310".to_owned()),
            kernel: Some("Linux 6.18.0".to_owned()),
            system: Some("Fedora Linux 45 (Silverblue)".to_owned()),
        }),
        calendars: initial_calendars(),
        weather: Some(initial_weather()),
        places: None,
    }
}

/// A mild day, in the middle of the week the snapshots are taken.
fn initial_weather() -> Weather {
    let today = date(2025, 10, 15);
    let ahead = |days: i64| today.saturating_add(jiff::Span::new().days(days));
    let hours = (9..18)
        .map(|hour: i8| HourWeather {
            at: today.at(hour, 0, 0, 0),
            temperature: 210 + i16::from(hour - 9) * 8,
            code: if hour < 12 { 1 } else { 3 },
            day: true,
            rain: if hour == 10 { 30 } else { 0 },
        })
        .collect();
    let days = [
        (2, 271, 188, 20),
        (61, 249, 191, 80),
        (80, 236, 184, 65),
        (3, 255, 179, 10),
        (1, 268, 173, 0),
        (0, 279, 181, 0),
        (95, 252, 190, 90),
    ]
    .into_iter()
    .zip(0..)
    .map(|((code, high, low, rain), after)| DayWeather {
        date: ahead(after),
        code,
        high,
        low,
        rain,
        sunrise: Some(jiff::civil::time(6, 12, 0, 0)),
        sunset: Some(jiff::civil::time(17, 58, 0, 0)),
    })
    .collect();
    Weather {
        place: Place {
            name: "Bengaluru".to_owned(),
            region: "Karnataka, India".to_owned(),
            latitude: 129_716,
            longitude: 775_946,
        },
        // Twelve minutes before the snapshots' clock, which reads UTC.
        fetched: today
            .at(9, 29, 0, 0)
            .to_zoned(TimeZone::UTC)
            .map_or(Timestamp::UNIX_EPOCH, |zoned| zoned.timestamp()),
        now: WeatherNow {
            temperature: 214,
            feels: 223,
            humidity: 68,
            wind: 12,
            wind_from: 225,
            uv: 4,
            code: 1,
            day: true,
        },
        hours,
        days,
    }
}

/// Two calendars with a few things on around 15 October 2025, the day the
/// headless snapshots are taken.
fn initial_calendars() -> Vec<Calendar> {
    let timed = |day: i8, from: (i8, i8), to: (i8, i8), title: &str, place: &str| {
        let at = |(hour, minute): (i8, i8)| {
            date(2025, 10, day)
                .at(hour, minute, 0, 0)
                .to_zoned(TimeZone::system())
                .map_or(Timestamp::UNIX_EPOCH, |zoned| zoned.timestamp())
        };
        CalendarEvent {
            title: title.to_owned(),
            place: place.to_owned(),
            when: EventTime::At {
                start: at(from),
                end: at(to),
            },
        }
    };
    let whole = |day: i8, title: &str| CalendarEvent {
        title: title.to_owned(),
        place: String::new(),
        when: EventTime::Days {
            first: date(2025, 10, day),
            last: date(2025, 10, day),
        },
    };
    vec![
        Calendar {
            name: "Work".to_owned(),
            state: CalendarState::Read,
            events: vec![
                timed(15, (10, 0), (11, 0), "Design review", "Meet"),
                whole(16, "Release day"),
                timed(16, (9, 30), (10, 0), "Stand-up", ""),
                timed(3, (15, 0), (16, 0), "Planning", ""),
            ],
        },
        Calendar {
            name: "Personal".to_owned(),
            state: CalendarState::Read,
            events: vec![
                timed(15, (14, 30), (15, 0), "Dentist", "Indiranagar"),
                timed(15, (19, 0), (21, 0), "Dinner with Asha", ""),
                whole(24, "Trip"),
            ],
        },
    ]
}

/// A drawn square standing in for an icon an app sends as pixels.
fn drawn_icon() -> NotificationImage {
    const SIDE: u32 = 48;
    let rgba: Vec<u8> = (0..SIDE * SIDE)
        .flat_map(|i| {
            let (x, y) = (i % SIDE, i / SIDE);
            let dx = x.abs_diff(SIDE / 2);
            let dy = y.abs_diff(SIDE / 2);
            // A diamond.
            let alpha = if dx + dy < SIDE / 2 { 255 } else { 0 };
            [0x7F, 0xB0, 0xFF, alpha]
        })
        .collect();
    NotificationImage::Pixels {
        width: SIDE,
        height: SIDE,
        rgba: rgba.into(),
    }
}

fn initial_tray() -> Vec<TrayItem> {
    let item = |id: &str, title: &str, icon, attention| TrayItem {
        id: id.to_owned(),
        title: title.to_owned(),
        icon,
        attention,
        menu_only: false,
        has_menu: true,
    };
    vec![
        item("backup", "Backup", TrayIcon::Pixels(drawn_icon()), false),
        item("vpn", "VPN", TrayIcon::None, false),
        item("updates", "Updates", TrayIcon::None, true),
    ]
}

fn sample_menu(item: &str) -> TrayMenu {
    let line = |id, label: &str| TrayEntry {
        id,
        label: label.to_owned(),
        enabled: true,
        ..TrayEntry::default()
    };
    TrayMenu {
        item: item.to_owned(),
        entries: vec![
            line(1, "Open"),
            TrayEntry {
                enabled: false,
                ..line(2, "Last run today, 09:12")
            },
            TrayEntry {
                separator: true,
                ..line(3, "")
            },
            TrayEntry {
                checked: Some(true),
                ..line(4, "Pause while on battery")
            },
            TrayEntry {
                submenu: true,
                children: vec![line(6, "Every hour"), line(7, "Every day")],
                ..line(5, "Schedule")
            },
            line(8, "Quit"),
        ],
    }
}

/// Flip the check item with this id.
fn tick(entries: &mut [TrayEntry], id: i32) {
    for entry in entries {
        if entry.id == id {
            entry.checked = entry.checked.map(|on| !on);
        }
        tick(&mut entry.children, id);
    }
}

fn tray(state: &mut SystemState, command: &Command) {
    match command {
        Command::TrayOpenMenu(id) => {
            state.tray_menu = state
                .tray
                .iter()
                .any(|i| &i.id == id)
                .then(|| sample_menu(id));
        }
        Command::TrayCloseMenu => state.tray_menu = None,
        Command::TrayClick(_, entry) => {
            if let Some(menu) = &mut state.tray_menu {
                tick(&mut menu.entries, *entry);
            }
        }
        _ => {}
    }
}

/// One of each kind, newest first, with a pin and a secret. A fixture: it is
/// made once, when the fake starts.
fn initial_clipboard() -> Vec<ClipEntry> {
    let now = SystemTime::now();
    let entry = |id, content, pinned, sensitive, seconds| ClipEntry {
        id,
        content,
        pinned,
        sensitive,
        copied_at: now - Duration::from_secs(seconds),
    };
    let text = |value: &str| ClipContent::Text(value.into());
    let picture = include_bytes!("../assets/sample.png").to_vec();
    let picture = ClipContent::from_bytes("image/png", picture).unwrap_or_else(|| text("Picture"));
    let files = ["notes.md", "budget.ods", "poster.pdf"]
        .map(|name| format!("file:///home/triton/Documents/{name}"));
    vec![
        entry(7, picture, false, false, 120),
        entry(6, text("#2458C8"), false, false, 300),
        entry(
            5,
            text("Meeting notes: the bar reveals in 150 ms and never covers a fullscreen window."),
            false,
            false,
            840,
        ),
        entry(4, text("https://m3.material.io/blog"), false, false, 1320),
        entry(
            3,
            ClipContent::Files(files.to_vec().into()),
            false,
            false,
            3600,
        ),
        entry(2, text("correct horse"), false, true, 6),
        entry(
            1,
            text("ssh triton@neptune.local -p 2222"),
            true,
            false,
            86_400,
        ),
    ]
}

/// What the clipboard commands do to a fake history.
fn clipboard(entries: &mut Option<Vec<ClipEntry>>, command: &Command, now: SystemTime) {
    let Some(kept) = entries else {
        return;
    };
    let mut history = History::resume(std::mem::take(kept));
    match command {
        Command::CopyClip(id) => {
            history.take_for_paste(*id, now);
        }
        Command::CopyText(text) => {
            history.push(ClipContent::Text(text.expose().into()), false, now);
        }
        Command::PinClip(id, pinned) => history.pin(*id, *pinned),
        Command::DeleteClip(id) => history.delete(*id),
        Command::ClearClipboard => history.clear(),
        _ => {}
    }
    *kept = history.into_entries();
}

fn initial_network() -> Network {
    let ap = |ssid: &str, strength, secure, saved, state| AccessPoint {
        ssid: ssid.to_owned(),
        strength,
        secure,
        saved,
        enterprise: false,
        state,
        autoconnect: saved,
    };
    let mut network = Network {
        available: true,
        wifi_present: true,
        wifi_enabled: true,
        access_points: vec![
            ap("Neptune", 86, true, true, LinkState::Connected),
            ap("Proteus", 64, true, true, LinkState::Idle),
            ap("Nereid", 71, true, false, LinkState::Idle),
            ap("Cafe Guest", 48, false, false, LinkState::Idle),
        ],
        vpns: vec![Vpn {
            id: "work".to_owned(),
            name: "Work".to_owned(),
            state: LinkState::Idle,
        }],
        wired_present: true,
        links: vec![Link {
            id: "neptune".to_owned(),
            name: "Neptune".to_owned(),
            wired: false,
            addresses: vec![
                "192.168.1.20/24".to_owned(),
                "fe80::1c2:3ff:fe4d:5e6f/64".to_owned(),
            ],
            settings: LinkSettings::default(),
        }],
        wifi_details: Some(crate::WifiDetails {
            frequency_mhz: 5180,
            bitrate_mbps: 866,
            security: "WPA2".to_owned(),
        }),
        proxy: Proxy {
            ignore: vec![
                "localhost".to_owned(),
                "127.0.0.0/8".to_owned(),
                "::1".to_owned(),
            ],
            ..Proxy::default()
        },
        ..Network::default()
    };
    network.sort();
    network
}

fn initial_bluetooth() -> Bluetooth {
    let device = |id: &str, name: &str, kind, battery| BluetoothDevice {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        paired: true,
        trusted: true,
        battery: Some(battery),
        address: Some(format!("00:1A:7D:DA:71:{battery:02X}")),
        ..BluetoothDevice::default()
    };
    Bluetooth {
        present: true,
        powered: false,
        discovering: false,
        devices: vec![
            device("buds", "Pixel Buds", DeviceKind::Audio, 72),
            device("mouse", "MX Master 3", DeviceKind::Mouse, 55),
        ],
    }
}

fn initial_audio() -> Audio {
    let device = |id: &str, label: &str, is_default| AudioDevice {
        id: id.to_owned(),
        label: label.to_owned(),
        is_default,
        ..AudioDevice::default()
    };
    let port = |name: &str, label: &str| AudioPort {
        name: name.to_owned(),
        label: label.to_owned(),
    };
    let profile = |name: &str, label: &str| CardProfile {
        name: name.to_owned(),
        label: label.to_owned(),
    };
    let speakers = AudioDevice {
        card: Some("pci".to_owned()),
        ports: vec![port("speaker", "Speaker"), port("headphones", "Headphones")],
        port: Some("speaker".to_owned()),
        ..device("speakers", "Speakers", true)
    };
    Audio {
        available: true,
        volume: 65,
        mic_volume: 80,
        outputs: vec![speakers, device("headphones", "Headphones", false)],
        cards: vec![
            AudioCard {
                name: "pci".to_owned(),
                label: "Built-in Audio".to_owned(),
                bluetooth: None,
                profiles: vec![
                    profile("stereo", "Analogue Stereo Duplex"),
                    profile("pro-audio", "Pro Audio"),
                ],
                active: "stereo".to_owned(),
                jack: Some(ComboJack {
                    plugged: false,
                    headset: true,
                    mic: true,
                }),
            },
            AudioCard {
                name: "bluez_card.00_1A_7D_DA_71_48".to_owned(),
                label: "Pixel Buds".to_owned(),
                bluetooth: Some("00:1A:7D:DA:71:48".to_owned()),
                profiles: vec![
                    profile(
                        "a2dp-sink-sbc",
                        "High Fidelity Playback (A2DP Sink, codec SBC)",
                    ),
                    profile(
                        "a2dp-sink-aac",
                        "High Fidelity Playback (A2DP Sink, codec AAC)",
                    ),
                    profile(
                        "headset-head-unit-msbc",
                        "Headset Head Unit (HSP/HFP, codec mSBC)",
                    ),
                ],
                active: "a2dp-sink-aac".to_owned(),
                jack: None,
            },
        ],
        inputs: vec![device("mic", "Internal microphone", true)],
        streams: vec![AudioStream {
            index: 1,
            app: "Music".to_owned(),
            volume: 80,
            muted: false,
        }],
        channels: vec!["front-left".to_owned(), "front-right".to_owned()],
        alert_volume: 100,
        ..Audio::default()
    }
}

fn initial_power() -> Power {
    Power {
        battery: Some(Battery {
            percent: 84,
            charging: false,
            seconds_left: Some(5 * 3600 + 40 * 60),
        }),
        profiles: vec![
            PowerProfile::PowerSaver,
            PowerProfile::Balanced,
            PowerProfile::Performance,
        ],
        active_profile: Some(PowerProfile::Balanced),
        charge_limit: Some(100),
        keyboard_light: Some(KeyboardLight { level: 1, max: 3 }),
        critical_action: Some("HybridSleep".to_owned()),
        ..Power::default()
    }
}

fn initial_players() -> Vec<MediaPlayer> {
    let playing = MediaPlayer {
        id: "fake.player".to_owned(),
        app: "Amberol".to_owned(),
        title: "Triton Rising".to_owned(),
        artist: "The Moons".to_owned(),
        album: "Retrograde".to_owned(),
        art_path: None,
        playing: true,
        can_previous: true,
        can_next: true,
        can_seek: true,
        position_us: 72_000_000,
        length_us: 214_000_000,
        shuffle: Some(false),
        repeat: Some(Repeat::Off),
        volume: Some(80),
    };
    let paused = MediaPlayer {
        id: "fake.browser".to_owned(),
        app: "Firefox".to_owned(),
        title: "Weightless".to_owned(),
        artist: "Marconi Union".to_owned(),
        album: String::new(),
        playing: false,
        shuffle: None,
        repeat: None,
        volume: None,
        position_us: 30_000_000,
        length_us: 480_000_000,
        ..playing.clone()
    };
    vec![playing, paused]
}

fn printers_apply(printers: &mut Printers, command: &Command) {
    match command {
        Command::WatchPrinters(false) => printers.found = None,
        Command::FindPrinters => {
            printers.found = Some(vec![FoundPrinter {
                uri: "ipp://brother.local:631/ipp/print".to_owned(),
                info: "Brother HL-L2350DW".to_owned(),
                model: Some("Brother HL-L2350DW series".to_owned()),
            }]);
        }
        Command::AddPrinter { uri: _, info } => {
            let name = crate::printers::queue_name(info, &printers.list);
            printers.list.push(Printer {
                name,
                description: info.clone(),
                accepting: true,
                ..Printer::default()
            });
            printers.found = None;
        }
        Command::RemovePrinter(name) => printers.list.retain(|p| p.name != *name),
        Command::SetDefaultPrinter(name) => {
            for printer in &mut printers.list {
                printer.default = printer.name == *name;
            }
        }
        Command::PausePrinter(name, paused) => {
            if let Some(printer) = printers.list.iter_mut().find(|p| p.name == *name) {
                printer.state = if *paused {
                    PrinterState::Stopped
                } else {
                    PrinterState::Idle
                };
                printer.reason = paused.then(|| "Paused".to_owned());
            }
        }
        Command::CancelPrintJob(id) => {
            for printer in &mut printers.list {
                printer.jobs.retain(|j| j.id != *id);
            }
        }
        _ => {}
    }
}

/// What is running, for the process list.
pub fn processes() -> Vec<crate::Process> {
    let one = |pid, ppid, name: &str, user: &str, cpu, memory: u64| crate::Process {
        pid,
        ppid,
        name: name.to_owned(),
        command: format!("/usr/bin/{}", name.to_lowercase()),
        user: user.to_owned(),
        mine: user == "ada",
        threads: 4,
        cpu,
        cpu_time: u64::from(cpu) * 3,
        memory: memory * 1024 * 1024,
        read: (user == "ada").then_some(0),
        write: (user == "ada").then_some(0),
        started: 1_796_100_000,
        ..crate::Process::default()
    };
    let mut list = vec![
        one(1, 0, "systemd", "root", 0, 12),
        one(812, 1, "pipewire", "ada", 8, 18),
        one(1203, 1, "niri", "ada", 34, 240),
        one(2210, 1203, "firefox", "ada", 152, 1310),
        one(2291, 2210, "Isolated Web Co", "ada", 41, 420),
        one(3005, 1203, "nautilus", "ada", 0, 96),
        one(3120, 1203, "cargo", "ada", 611, 760),
    ];
    list[3].gpu = Some(84);
    list[3].vram = Some(180 * 1024 * 1024);
    list[2].gpu = Some(120);
    list[6].read = Some(12 * 1024 * 1024);
    list[6].write = Some(3 * 1024 * 1024);
    list
}

/// How the drives are wearing.
pub fn drive_health() -> Vec<crate::DriveHealth> {
    vec![crate::DriveHealth {
        name: "nvme0n1".to_owned(),
        model: Some("Micron 2450 NVMe 512GB".to_owned()),
        temp: Some(549),
        power_on_hours: Some(11_147),
        used: Some(17),
        spare: Some(100),
        warnings: Vec::new(),
        media_errors: Some(0),
        unsafe_shutdowns: Some(175),
        power_cycles: Some(1_423),
    }]
}

/// How busy the machine is.
pub fn stats() -> crate::Stats {
    use crate::sysmon::{Cpu, Disk, Filesystem, Gpu, Memory, Network, Sensor, SensorKind};
    const GIB: u64 = 1024 * 1024 * 1024;
    crate::Stats {
        cpu: Cpu {
            model: "AMD Ryzen 7 5825U with Radeon Graphics".to_owned(),
            cores: 8,
            threads: vec![
                420, 180, 90, 610, 30, 220, 120, 40, 330, 80, 150, 60, 20, 90, 250, 110,
            ],
            usage: 186,
            mhz: 2850,
            max_mhz: 4546,
            temp: Some(587),
            governor: Some("powersave".to_owned()),
        },
        memory: Memory {
            total: 16 * GIB,
            used: 9 * GIB,
            available: 7 * GIB,
            cached: 4 * GIB,
            shared: GIB / 2,
            buffers: GIB / 8,
            swap_total: 8 * GIB,
            swap_used: GIB,
        },
        gpus: vec![Gpu {
            card: "card1".to_owned(),
            name: "Barcelo".to_owned(),
            driver: "amdgpu".to_owned(),
            usage: Some(140),
            vram_used: Some(GIB / 4),
            vram_total: Some(GIB / 2),
            temp: Some(512),
            power: Some(6_500),
            mhz: Some(800),
        }],
        disks: vec![Disk {
            name: "nvme0n1".to_owned(),
            model: Some("Micron 2450 NVMe 512GB".to_owned()),
            read: 2 * 1024 * 1024,
            write: 512 * 1024,
            read_total: 90 * GIB,
            written_total: 120 * GIB,
            removable: false,
            size: 512 * GIB,
        }],
        filesystems: vec![Filesystem {
            mount: "/var/home".to_owned(),
            device: "/dev/nvme0n1p3".to_owned(),
            kind: "btrfs".to_owned(),
            total: 475 * GIB,
            used: 301 * GIB,
        }],
        networks: vec![Network {
            name: "wlp1s0".to_owned(),
            down: 1_400_000,
            up: 96_000,
            received: 8 * GIB,
            sent: GIB,
        }],
        sensors: vec![Sensor {
            chip: "k10temp".to_owned(),
            label: "Tctl".to_owned(),
            kind: SensorKind::Temperature,
            value: 587,
        }],
        uptime: 3 * 3600 + 25 * 60,
        load: [182, 145, 120],
        tasks: 412,
    }
}

/// The updates a real backend would report after `command`, at `now`.
pub fn apply(current: &SystemState, command: &Command, now: SystemTime) -> Vec<Update> {
    let mut next = current.clone();
    match command {
        Command::WatchPrinters(_)
        | Command::FindPrinters
        | Command::AddPrinter { .. }
        | Command::RemovePrinter(_)
        | Command::SetDefaultPrinter(_)
        | Command::PausePrinter(..)
        | Command::CancelPrintJob(_)
        | Command::PrintTestPage(_) => {
            if let Some(printers) = &mut next.printers {
                printers_apply(printers, command);
            }
        }
        Command::ShareWifi(ssid) => {
            next.wifi_share = ssid.as_ref().map(|ssid| crate::WifiShare {
                ssid: ssid.clone(),
                kind: "WPA".to_owned(),
                password: Some(crate::Secret::new("correct horse")),
            });
        }
        Command::ReadRestartTargets => {
            next.restart_targets = vec![
                crate::RestartTarget {
                    label: "Firmware setup".to_owned(),
                    into: crate::RestartInto::Firmware,
                },
                crate::RestartTarget {
                    label: "Windows Boot Manager".to_owned(),
                    into: crate::RestartInto::Efi("0002".to_owned()),
                },
            ];
        }
        Command::WatchStats(on) => next.stats = on.then(|| Box::new(stats())),
        Command::WatchProcesses(on) => {
            next.processes = on.then(processes);
            next.drive_health = on.then(drive_health);
            if !on {
                next.process_detail = None;
            }
        }
        Command::InspectProcess(pid) => {
            next.process_detail = pid.map(|pid| crate::ProcessDetail {
                pid,
                exe: Some("/usr/bin/firefox".to_owned()),
                unit: Some("app-niri-firefox-2210.scope".to_owned()),
                open_files: Some(212),
                ..crate::ProcessDetail::default()
            });
        }
        Command::SignalProcess { pid, signal, .. } => {
            if let Some(list) = &mut next.processes {
                match signal {
                    crate::Signal::Term | crate::Signal::Kill => list.retain(|p| p.pid != *pid),
                    crate::Signal::Stop | crate::Signal::Cont => {
                        for p in list.iter_mut().filter(|p| p.pid == *pid) {
                            p.state = if *signal == crate::Signal::Stop {
                                crate::sysmon::ProcState::Stopped
                            } else {
                                crate::sysmon::ProcState::Sleeping
                            };
                        }
                    }
                }
            }
        }
        Command::SetPriority { pid, nice } => {
            for p in next
                .processes
                .iter_mut()
                .flatten()
                .filter(|p| p.pid == *pid)
            {
                p.nice = *nice;
            }
        }
        Command::SetWeather(place) => {
            next.weather = place.as_ref().map(|place| Weather {
                place: place.clone(),
                ..initial_weather()
            });
        }
        Command::SearchPlaces(query) => {
            next.places = Some(Places {
                query: query.clone(),
                found: Some(vec![Place {
                    name: query.clone(),
                    region: "Karnataka, India".to_owned(),
                    latitude: 129_716,
                    longitude: 775_946,
                }]),
            });
        }
        Command::SetCalendars(links) => {
            next.calendars = links
                .iter()
                .map(|link| Calendar {
                    name: link_host(link.expose()).to_owned(),
                    state: CalendarState::Read,
                    events: Vec::new(),
                })
                .collect();
        }
        Command::SetWifi(..)
        | Command::ScanWifi
        | Command::ConnectWifi { .. }
        | Command::DisconnectWifi
        | Command::SetAutoconnect { .. }
        | Command::SetHotspot(_)
        | Command::ForgetWifi { .. }
        | Command::JoinWifi { .. }
        | Command::SetVpn(..)
        | Command::SetLink(..)
        | Command::SetWired(_)
        | Command::SetProxy(_) => network(&mut next.network, command),
        Command::ImportVpn(path) => {
            let name = path
                .file_stem()
                .map_or_else(|| "VPN".to_owned(), |s| s.to_string_lossy().into_owned());
            next.network.vpns.push(Vpn {
                id: path.display().to_string(),
                name,
                state: LinkState::Idle,
            });
        }
        Command::SetBluetooth(..)
        | Command::SetDiscovery(..)
        | Command::ConnectDevice(..)
        | Command::DisconnectDevice(..)
        | Command::TrustDevice(..)
        | Command::ForgetDevice(..) => bluetooth(&mut next.bluetooth, command),
        Command::SetVolume(..)
        | Command::SetMuted(..)
        | Command::SetMicVolume(..)
        | Command::SetMicMuted(..)
        | Command::SetOutput(..)
        | Command::SetInput(..)
        | Command::SetCardProfile { .. }
        | Command::SetPort { .. }
        | Command::UseJack { .. }
        | Command::SetBalance(..)
        | Command::SetAlertVolume(..) => audio(&mut next.audio, command),
        // The pretend machine has no speakers to hear or microphone to meter.
        Command::TestSpeaker(_) | Command::WatchMicLevel(_) => {}
        Command::SetBrightness(percent) => {
            next.brightness = next.brightness.map(|_| (*percent).min(100));
        }
        Command::SetPowerProfile(profile) => next.power.active_profile = Some(*profile),
        Command::HoldPowerSaver(hold) if *hold != next.power.saver_held => {
            next.power.saver_held = *hold;
            next.power.active_profile = Some(if *hold {
                PowerProfile::PowerSaver
            } else {
                PowerProfile::Balanced
            });
        }
        Command::HoldPowerSaver(_) => {}
        Command::SetChargeLimit(percent) => next.power.charge_limit = Some(*percent),
        Command::SetKeyboardLight(level) => {
            if let Some(light) = &mut next.power.keyboard_light {
                light.level = (*level).min(light.max);
            }
        }
        // The pretend machine has no external monitor to find.
        Command::DetectMonitors => {}
        Command::SetMonitorBrightness(bus, percent) => {
            for monitor in next.monitors.iter_mut().filter(|m| m.bus == *bus) {
                monitor.percent = (*percent).min(100);
            }
        }
        Command::SetNightLight(on) => next.night_light = next.night_light.map(|_| *on),
        Command::SetAirplane(on) => {
            next.airplane = Some(*on);
            next.network.wifi_enabled = !on;
            next.bluetooth.powered = !on;
        }
        Command::SetNightLightTemperature(_)
        | Command::SetColorProfiles(_)
        | Command::ReleaseSleep
        | Command::ChangePassword { .. }
        | Command::EnrollFinger(_)
        | Command::StopEnroll
        | Command::Locate
        | Command::RefreshCalendars
        | Command::RefreshWeather
        | Command::OpenDrive(_)
        | Command::EjectDrive(_)
        | Command::ForceEjectDrive(_)
        | Command::EnrollThunderbolt(_) => {}
        Command::SetStreamVolume(index, volume) => {
            if let Some(s) = next.audio.streams.iter_mut().find(|s| s.index == *index) {
                s.volume = *volume;
            }
        }
        Command::SetStreamMuted(index, muted) => {
            if let Some(s) = next.audio.streams.iter_mut().find(|s| s.index == *index) {
                s.muted = *muted;
            }
        }
        Command::SetRealName(name) => {
            if let Some(account) = &mut next.account {
                account.name.clone_from(name);
            }
        }
        Command::SetAutoLogin(on) => {
            if let Some(account) = &mut next.account {
                account.auto_login = account.auto_login.map(|_| *on);
            }
        }
        Command::SetAvatar(path) => {
            if let Some(account) = &mut next.account {
                account.icon = (!path.is_empty()).then(|| path.into());
            }
        }
        Command::DeleteFingers => {
            if let Some(account) = &mut next.account {
                account.fingerprints = account.fingerprints.as_ref().map(|_| Vec::new());
            }
        }
        Command::SetTimezone(zone) => {
            if let Some(time) = &mut next.time {
                time.zone.clone_from(zone);
            }
        }
        Command::SetDeviceName(name) => {
            if let Some(host) = &mut next.host {
                host.name = name.trim().to_owned();
                host.hostname = crate::host::static_name(&host.name);
            }
        }
        Command::SetNtp(on) => {
            if let Some(time) = &mut next.time {
                time.ntp = *on;
            }
        }
        Command::CopyClip(_)
        | Command::CopyText(_)
        | Command::PinClip(..)
        | Command::DeleteClip(_)
        | Command::ClearClipboard => clipboard(&mut next.clipboard, command, now),
        Command::AuthRespond(serial, answer) => {
            auth(&mut next.auth, *serial, Some(answer.expose()));
            auth(&mut next.network_auth, *serial, Some(answer.expose()));
            auth(&mut next.bluetooth_auth, *serial, Some(answer.expose()));
            auth(&mut next.drive_auth, *serial, Some(answer.expose()));
            auth(&mut next.keyring_auth, *serial, Some(answer.expose()));
        }
        Command::AuthCancel(serial) => {
            auth(&mut next.auth, *serial, None);
            auth(&mut next.network_auth, *serial, None);
            auth(&mut next.bluetooth_auth, *serial, None);
            auth(&mut next.drive_auth, *serial, None);
            auth(&mut next.keyring_auth, *serial, None);
        }
        Command::TrayOpenMenu(_) | Command::TrayCloseMenu | Command::TrayClick(..) => {
            tray(&mut next, command);
        }
        Command::Media(id, action) => media(&mut next.media, id, *action),
        Command::SeekMedia(id, position) => {
            if let Some(player) = player(&mut next.media, id) {
                player.position_us = (*position).min(player.length_us);
            }
        }
        Command::SetShuffle(id, on) => {
            if let Some(player) = player(&mut next.media, id) {
                player.shuffle = Some(*on);
            }
        }
        Command::SetRepeat(id, repeat) => {
            if let Some(player) = player(&mut next.media, id) {
                player.repeat = Some(*repeat);
            }
        }
        Command::SetMediaVolume(id, volume) => {
            if let Some(player) = player(&mut next.media, id) {
                player.volume = Some((*volume).min(100));
            }
        }
        // The fake session never types, locks or powers off the machine, and
        // its background apps have no windows to raise.
        Command::TrayActivate(_)
        | Command::TraySecondary(_)
        | Command::TrayOpenSubmenu(..)
        | Command::PasteKeys { .. }
        | Command::Session(_)
        | Command::RestartInto(_)
        | Command::Locked(_)
        | Command::HoldKeys { .. }
        | Command::Refresh
        | Command::CloseNotification(..)
        | Command::InvokeAction(..)
        | Command::ActivationToken(..)
        | Command::ReplyToNotification(..) => {}
    }
    diff(current, next)
}

fn diff(old: &SystemState, new: SystemState) -> Vec<Update> {
    let mut updates = Vec::new();
    if old.network != new.network {
        updates.push(Update::Network(Box::new(new.network)));
    }
    if old.bluetooth != new.bluetooth {
        updates.push(Update::Bluetooth(new.bluetooth));
    }
    if old.audio != new.audio {
        updates.push(Update::Audio(new.audio));
    }
    if old.power != new.power {
        updates.push(Update::Power(new.power));
    }
    if old.brightness != new.brightness {
        updates.push(Update::Brightness(new.brightness));
    }
    if old.monitors != new.monitors {
        updates.push(Update::Monitors(new.monitors));
    }
    if old.media != new.media {
        updates.push(Update::Media(new.media));
    }
    if old.night_light != new.night_light {
        updates.push(Update::NightLight(new.night_light));
    }
    if old.airplane != new.airplane {
        updates.push(Update::Airplane(new.airplane));
    }
    if old.account != new.account {
        updates.push(Update::Account(new.account));
    }
    if old.weather != new.weather {
        updates.push(Update::Weather(new.weather));
    }
    if old.places != new.places {
        updates.push(Update::Places(new.places));
    }
    if old.calendars != new.calendars {
        updates.push(Update::Calendars(new.calendars));
    }
    if old.time != new.time {
        updates.push(Update::Time(new.time));
    }
    if old.host != new.host {
        updates.push(Update::Host(new.host));
    }
    if old.stats != new.stats {
        updates.push(Update::Stats(new.stats));
    }
    if old.processes != new.processes {
        updates.push(Update::Processes(new.processes));
    }
    if old.process_detail != new.process_detail {
        updates.push(Update::ProcessDetail(new.process_detail));
    }
    if old.wifi_share != new.wifi_share {
        updates.push(Update::WifiShare(new.wifi_share));
    }
    if old.restart_targets != new.restart_targets {
        updates.push(Update::RestartTargets(new.restart_targets));
    }
    if old.drive_health != new.drive_health {
        updates.push(Update::DriveHealth(new.drive_health));
    }
    if old.printers != new.printers {
        updates.push(Update::Printers(new.printers));
    }
    if old.tray != new.tray {
        updates.push(Update::Tray(new.tray));
    }
    if old.tray_menu != new.tray_menu {
        updates.push(Update::TrayMenu(new.tray_menu));
    }
    if old.network_auth != new.network_auth {
        updates.push(Update::NetworkAuth(new.network_auth));
    }
    if old.drive_auth != new.drive_auth {
        updates.push(Update::DriveAuth(new.drive_auth.clone()));
    }
    if old.orientation != new.orientation {
        updates.push(Update::Orientation(new.orientation));
    }
    if old.keyring_auth != new.keyring_auth {
        updates.push(Update::KeyringAuth(new.keyring_auth.clone()));
    }
    if old.bluetooth_auth != new.bluetooth_auth {
        updates.push(Update::BluetoothAuth(new.bluetooth_auth));
    }
    if old.auth != new.auth {
        updates.push(Update::Auth(new.auth));
    }
    if old.clipboard != new.clipboard {
        updates.push(Update::Clipboard(new.clipboard));
    }
    updates
}

fn network(net: &mut Network, command: &Command) {
    match command {
        Command::SetWifi(on) => {
            net.wifi_enabled = *on;
            net.failed_ssid = None;
            for ap in &mut net.access_points {
                ap.state = LinkState::Idle;
            }
            if *on && let Some(ap) = net.access_points.iter_mut().find(|ap| ap.saved) {
                ap.state = LinkState::Connected;
            }
        }
        Command::ConnectWifi { ssid, password } => {
            let Some(index) = net.access_points.iter().position(|ap| ap.ssid == *ssid) else {
                return;
            };
            let ap = &net.access_points[index];
            let wrong = ap.secure
                && !ap.saved
                && password
                    .as_ref()
                    .is_none_or(|p| p.expose() != FAKE_PASSWORD);
            if wrong {
                net.failed_ssid = Some(ssid.clone());
                return;
            }
            net.failed_ssid = None;
            for ap in &mut net.access_points {
                ap.state = LinkState::Idle;
            }
            let ap = &mut net.access_points[index];
            ap.state = LinkState::Connected;
            ap.saved = true;
        }
        Command::JoinWifi {
            ssid,
            hidden: _,
            security,
        } => {
            let right = match security {
                WifiSecurity::Open => true,
                WifiSecurity::Password(p) | WifiSecurity::Enterprise { password: p, .. } => {
                    p.expose() == FAKE_PASSWORD
                }
            };
            if !right {
                net.failed_ssid = Some(ssid.clone());
                return;
            }
            net.failed_ssid = None;
            for ap in &mut net.access_points {
                ap.state = LinkState::Idle;
            }
            net.access_points.retain(|ap| ap.ssid != *ssid);
            net.access_points.push(AccessPoint {
                ssid: ssid.clone(),
                strength: 60,
                secure: *security != WifiSecurity::Open,
                saved: true,
                enterprise: matches!(security, WifiSecurity::Enterprise { .. }),
                state: LinkState::Connected,
                autoconnect: true,
            });
        }
        Command::SetLink(id, settings) => {
            for link in net.links.iter_mut().filter(|l| l.id == *id) {
                link.settings = settings.clone();
            }
        }
        Command::SetWired(on) => net.wired_connected = *on,
        Command::SetProxy(proxy) => net.proxy = proxy.clone(),
        Command::SetVpn(id, on) => {
            for vpn in net.vpns.iter_mut().filter(|v| v.id == *id) {
                vpn.state = if *on {
                    LinkState::Connected
                } else {
                    LinkState::Idle
                };
            }
        }
        Command::DisconnectWifi => {
            for ap in &mut net.access_points {
                ap.state = LinkState::Idle;
            }
        }
        Command::ForgetWifi { ssid } => {
            for ap in net.access_points.iter_mut().filter(|ap| ap.ssid == *ssid) {
                ap.saved = false;
                ap.autoconnect = false;
                ap.state = LinkState::Idle;
            }
        }
        Command::SetAutoconnect { ssid, on } => {
            for ap in net.access_points.iter_mut().filter(|ap| ap.ssid == *ssid) {
                ap.autoconnect = *on && ap.saved;
            }
        }
        Command::SetHotspot(on) => net.hotspot = on.then(|| "triton".to_owned()),
        _ => {}
    }
    net.sort();
}

fn bluetooth(bt: &mut Bluetooth, command: &Command) {
    match command {
        Command::SetBluetooth(on) => {
            bt.powered = *on;
            if !on {
                bt.discovering = false;
                for device in &mut bt.devices {
                    device.state = LinkState::Idle;
                }
            }
        }
        Command::SetDiscovery(on) => bt.discovering = *on && bt.powered,
        Command::ConnectDevice(id) | Command::DisconnectDevice(id) => {
            let connect = matches!(command, Command::ConnectDevice(_));
            for device in bt.devices.iter_mut().filter(|d| d.id == *id) {
                device.state = if connect && bt.powered {
                    device.paired = true;
                    LinkState::Connected
                } else {
                    LinkState::Idle
                };
            }
        }
        Command::TrustDevice(id, on) => {
            for device in bt.devices.iter_mut().filter(|d| d.id == *id) {
                device.trusted = *on;
            }
        }
        Command::ForgetDevice(id) => bt.devices.retain(|d| d.id != *id),
        _ => {}
    }
    bt.sort();
}

fn audio(audio: &mut Audio, command: &Command) {
    match command {
        Command::SetVolume(percent) => {
            audio.volume = (*percent).min(150);
            audio.muted = false;
        }
        Command::SetMuted(muted) => audio.muted = *muted,
        Command::SetMicVolume(percent) => {
            audio.mic_volume = (*percent).min(150);
            audio.mic_muted = false;
        }
        Command::SetMicMuted(muted) => audio.mic_muted = *muted,
        Command::SetBalance(balance) => audio.balance = (*balance).clamp(-100, 100),
        Command::SetAlertVolume(percent) => audio.alert_volume = (*percent).min(100),
        Command::SetOutput(id) => {
            for device in &mut audio.outputs {
                device.is_default = device.id == *id;
            }
        }
        Command::SetInput(id) => {
            for device in &mut audio.inputs {
                device.is_default = device.id == *id;
            }
        }
        Command::SetCardProfile { card, profile } => {
            for c in audio.cards.iter_mut().filter(|c| c.name == *card) {
                c.active.clone_from(profile);
            }
        }
        Command::SetPort {
            input,
            device,
            port,
        } => {
            let devices = if *input {
                &mut audio.inputs
            } else {
                &mut audio.outputs
            };
            for d in devices.iter_mut().filter(|d| d.id == *device) {
                d.port = Some(port.clone());
            }
        }
        _ => {}
    }
}

fn player<'a>(players: &'a mut [MediaPlayer], id: &str) -> Option<&'a mut MediaPlayer> {
    players.iter_mut().find(|p| p.id == id)
}

fn media(players: &mut [MediaPlayer], id: &str, action: MediaAction) {
    let Some(player) = player(players, id) else {
        return;
    };
    match action {
        MediaAction::PlayPause => player.playing = !player.playing,
        MediaAction::Next | MediaAction::Previous => {
            player.position_us = 0;
            player.playing = true;
        }
    }
}
