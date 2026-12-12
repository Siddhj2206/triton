use super::*;
pub(super) fn mock_network() -> Network {
    Network {
        available: true,
        wifi_present: true,
        wifi_enabled: true,
        scanning: false,
        wired_connected: false,
        access_points: vec![
            AccessPoint {
                ssid: "Home-5G".to_owned(),
                strength: 86,
                secure: true,
                saved: false,
                enterprise: false,
                state: LinkState::Idle,
                autoconnect: false,
            },
            AccessPoint {
                ssid: "Mercury-Studio".to_owned(),
                strength: 64,
                secure: true,
                saved: true,
                enterprise: false,
                state: LinkState::Idle,
                autoconnect: true,
            },
            AccessPoint {
                ssid: "CoffeeShop-Open".to_owned(),
                strength: 42,
                secure: false,
                saved: false,
                enterprise: false,
                state: LinkState::Idle,
                autoconnect: false,
            },
        ],
        ..Network::default()
    }
}

pub(super) fn greetd_handoff(sock: &Path, username: &str, password: &Secret) -> Result<(), String> {
    let env = [
        "XDG_SESSION_TYPE=wayland".to_owned(),
        "XDG_SESSION_DESKTOP=niri".to_owned(),
    ];
    let cmd = vec![
        "systemd-cat".to_owned(),
        "-t".to_owned(),
        "triton-session".to_owned(),
        "/usr/bin/niri-session".to_owned(),
    ];
    Greetd::connect(sock)
        .map_err(|err| err.to_string())?
        .login(username, password, &cmd, &env, &mut |_| {})
        .map_err(|err| err.to_string())
}

pub(super) fn spawn_real_backend(
    tx: EventSender<OobeEvent>,
    services: Option<ServiceHandle>,
) -> TaskDispatch {
    // Probe system capabilities + fingerprint reader in background.
    let probe_tx = tx.clone();
    thread::spawn(move || {
        let caps = mercury::probe_capabilities_blocking();
        let has_fingerprint = fprintd::has_reader_blocking();
        let _ = probe_tx.send(OobeEvent::Capabilities {
            caps,
            has_fingerprint,
        });
    });

    // Dedicated worker thread for D-Bus / helper calls so fingerprint
    // enrollment can be cancelled cleanly if the user clicks Skip or Back.
    let (task_tx, task_rx) = std_mpsc::channel::<OobeTask>();
    let worker_tx = tx;
    thread::spawn(move || {
        let mut fprint_handle: Option<fprintd::EnrollHandle> = None;
        for task in task_rx {
            match task {
                OobeTask::SetLocale(code) => {
                    let entries = [format!("LANG={code}")];
                    let _ = localed::set_locale_blocking(&entries, false);
                }
                OobeTask::SetKeyboard { code, variant } => {
                    let _ =
                        localed::set_x11_keyboard_blocking(&code, "", &variant, "", true, false);
                }
                OobeTask::ScanWifi => {
                    if let Some(svc) = &services {
                        svc.send(Command::ScanWifi);
                    }
                }
                OobeTask::ConnectWifi { ssid, password } => {
                    if let Some(svc) = &services {
                        svc.send(Command::ConnectWifi { ssid, password });
                    }
                }
                OobeTask::SetNtp(on) => {
                    if let Some(svc) = &services {
                        svc.send(Command::SetNtp(on));
                    }
                }
                OobeTask::SetTimezone(zone) => {
                    if let Some(svc) = &services {
                        svc.send(Command::SetTimezone(zone));
                    }
                }
                OobeTask::CreateHome(req) => {
                    let user = req.user_name.clone();
                    let outcome = homed::create_home_blocking(&req)
                        .map(|()| user)
                        .map_err(|err| format!("could not create account: {err}"));
                    let _ = worker_tx.send(OobeEvent::AccountCreated(outcome));
                }
                OobeTask::StartFingerprint { username, finger } => {
                    if let Some(prev) = fprint_handle.take() {
                        prev.cancel();
                    }
                    let update_tx = worker_tx.clone();
                    let err_tx = worker_tx.clone();
                    fprint_handle = Some(fprintd::spawn_enroll(
                        username,
                        finger,
                        move |status| {
                            let _ = update_tx.send(OobeEvent::FingerprintUpdate(status));
                        },
                        move |err| {
                            let _ = err_tx.send(OobeEvent::FingerprintError(err));
                        },
                    ));
                }
                OobeTask::StopFingerprint => {
                    if let Some(prev) = fprint_handle.take() {
                        prev.cancel();
                    }
                }
                OobeTask::FinishOobe(req) => {
                    let result = mercury::finish_oobe_blocking(req);
                    let _ = worker_tx.send(OobeEvent::FinishComplete(result));
                }
                OobeTask::HandoffSession { username, password } => {
                    let outcome = std::env::var_os("GREETD_SOCK")
                        .map(PathBuf::from)
                        .ok_or_else(|| "GREETD_SOCK is not set".to_owned())
                        .and_then(|sock| greetd_handoff(&sock, &username, &password));
                    let _ = worker_tx.send(OobeEvent::HandoffDone(outcome));
                }
            }
        }
    });

    Box::new(move |task| {
        let _ = task_tx.send(task);
    })
}

pub(super) fn spawn_mock_backend(tx: EventSender<OobeEvent>) -> TaskDispatch {
    Box::new(move |task| match task {
        OobeTask::ConnectWifi { ssid, .. } => {
            let mut net = mock_network();
            for ap in &mut net.access_points {
                if ap.ssid == ssid {
                    ap.state = LinkState::Connected;
                    ap.saved = true;
                }
            }
            let _ = tx.send(OobeEvent::Network(Box::new(net)));
        }
        OobeTask::CreateHome(req) => {
            let _ = tx.send(OobeEvent::AccountCreated(Ok(req.user_name)));
        }
        OobeTask::FinishOobe(req) => {
            let _ = tx.send(OobeEvent::FinishComplete(Ok(OobeFinishResult {
                marker: "/var/lib/mercury/oobe-complete".to_owned(),
                tpm2_enrolled_devices: if req.enroll_tpm2 {
                    vec!["/dev/nvme0n1p2".to_owned()]
                } else {
                    Vec::new()
                },
                secure_boot_enrolled: req.enroll_secure_boot,
            })));
        }
        OobeTask::SetLocale(_)
        | OobeTask::SetKeyboard { .. }
        | OobeTask::ScanWifi
        | OobeTask::SetNtp(_)
        | OobeTask::SetTimezone(_)
        | OobeTask::StartFingerprint { .. }
        | OobeTask::StopFingerprint
        | OobeTask::HandoffSession { .. } => {}
    })
}
