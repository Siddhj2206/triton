//! Universal headless runtime physics checks (see `docs/hig/audit.md`).
//!
//! Mounts real Triton surfaces in [`HeadlessSession`] and verifies the four
//! universal runtime laws: finite/non-overflowing bounds, pointer ergonomics,
//! no overlapping visible text, and zero idle-frame churn. Zero Wayland, zero
//! PNG decoding, zero LLM tokens.

use std::fs;
use std::time::Duration;

use tempfile::TempDir;
use triton::settings::Page;
use triton::testing::{OsdPayload, PanelCommand, PanelKind, SurfaceRole};
use triton::{
    BackendMode, IpcCommand, ShellEvent, ShellMessage, SurfaceId, TritonShell, headless, parse_args,
};
use triton_engine::audit;
use triton_engine::{HeadlessSession, ShellApp, SurfaceSize, SurfaceSpec};

fn find_surface(shell: &TritonShell, role: SurfaceRole) -> (SurfaceId, SurfaceSpec) {
    shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == role)
        .unwrap_or_else(|| panic!("surface {role:?} not mounted"))
}

fn open_settings(
    shell: &mut TritonShell,
    session: &mut HeadlessSession<ShellMessage>,
    page: &str,
) -> (SurfaceId, SurfaceSpec) {
    let (reply, _rx) = std::sync::mpsc::channel();
    let event = ShellEvent::Ipc {
        command: IpcCommand::Settings {
            page: Some(page.to_owned()),
        },
        reply,
    };
    let _ = shell.handle_event(event, session.now());
    find_surface(shell, SurfaceRole::Settings)
}

fn open_panel(
    shell: &mut TritonShell,
    session: &mut HeadlessSession<ShellMessage>,
    kind: PanelKind,
) -> (SurfaceId, SurfaceSpec) {
    let event = ShellEvent::Panel {
        kind,
        action: PanelCommand::Show,
        output: None,
    };
    let _ = shell.handle_event(event, session.now());
    shell
        .surfaces()
        .into_iter()
        .find(|(id, _)| id.role == SurfaceRole::Panel(kind) || id.role == SurfaceRole::Popout)
        .unwrap_or_else(|| panic!("panel {kind:?} not mounted"))
}

/// Settle a surface for `total_ms` in 16ms virtual steps, then render one final
/// frame so `session.is_animating()` reflects its true steady state.
fn settle(
    shell: &mut TritonShell,
    session: &mut HeadlessSession<ShellMessage>,
    id: SurfaceId,
    sizing: SurfaceSize,
    total_ms: u64,
) {
    let step = Duration::from_millis(16);
    let mut elapsed = 0u64;
    while elapsed < total_ms {
        session.render_surface(shell, id, sizing);
        session.advance(step);
        elapsed += 16;
    }
    session.render_surface(shell, id, sizing);
}

/// Calm at rest: after springs settle, stationary surfaces consume zero frames.
#[test]
fn stationary_surfaces_do_not_churn_frames_at_rest() {
    // 1. OSD with a settled determinate volume bar (60%)
    {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
        let _ = shell.handle_event(
            ShellEvent::ShowOsd {
                payload: OsdPayload::Volume {
                    level: 0.60,
                    muted: false,
                },
                output: None,
            },
            session.now(),
        );
        let (id, spec) = find_surface(&shell, SurfaceRole::Osd);
        settle(&mut shell, &mut session, id, spec.sizing, 1200);
        assert!(
            !session.is_animating(),
            "OSD with settled determinate volume (60%) must not churn frames at rest"
        );
    }

    // 2. Quick Settings panel at rest
    {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
        let (id, spec) = open_panel(&mut shell, &mut session, PanelKind::QuickSettings);
        settle(&mut shell, &mut session, id, spec.sizing, 1200);
        assert!(
            !session.is_animating(),
            "Quick Settings should stop requesting frames once settled"
        );
    }

    // 3. Launcher (keyboard-summoned: instant and calm at rest)
    {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
        let (id, spec) = open_panel(&mut shell, &mut session, PanelKind::Launcher);
        session.render_surface(&mut shell, id, spec.sizing);
        assert!(
            !session.is_animating(),
            "Launcher is keyboard-summoned and must not animate on open"
        );
    }
}

/// Reduced motion: with `reduce_motion = true`, surfaces settle quickly with zero churn.
#[test]
fn reduced_motion_surfaces_settle_with_zero_churn() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
    session.set_reduce_motion(true);

    let _ = shell.handle_event(
        ShellEvent::ShowOsd {
            payload: OsdPayload::Volume {
                level: 0.55,
                muted: false,
            },
            output: None,
        },
        session.now(),
    );
    let (id, spec) = find_surface(&shell, SurfaceRole::Osd);
    settle(&mut shell, &mut session, id, spec.sizing, 400);
    assert!(
        !session.is_animating(),
        "OSD under reduce_motion must settle with zero continuous frames"
    );
}

/// Every Settings page (`Page::ALL`) passes the universal runtime laws:
/// bounds/overflow, hit-target ergonomics, text overlap, and zero idle churn.
#[test]
fn all_settings_pages_pass_runtime_laws() {
    let (vw, vh) = (960u32, 720u32);
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::new((vw as f32, vh as f32), 1.0);
    let mut violations = Vec::new();

    for page in Page::ALL {
        let (id, _) = open_settings(&mut shell, &mut session, page.name());
        settle(
            &mut shell,
            &mut session,
            id,
            SurfaceSize::Fixed(vw, vh),
            900,
        );

        assert!(
            !session.is_animating(),
            "Settings page '{}' should not churn frames once settled",
            page.name()
        );

        for v in audit::check_all(session.frame(), vw as f32) {
            violations.push(format!("Settings '{}': {v}", page.name()));
        }
    }

    assert!(
        violations.is_empty(),
        "Settings runtime law violations:\n  - {}",
        violations.join("\n  - ")
    );
}

/// Worst-case dataset stays within bounds and produces no degenerate rects.
#[test]
fn worst_case_dataset_stays_within_bounds() {
    let dir = TempDir::new().expect("temp dir");
    let surfaces = [
        SurfaceRole::Bar,
        SurfaceRole::Panel(PanelKind::QuickSettings),
        SurfaceRole::Settings,
    ];
    let dir_str = dir.path().to_string_lossy().into_owned();
    let triton::CliCommand::Headless(args) = parse_args([
        "--tree",
        &dir_str,
        "--surface",
        "bar",
        "--surface",
        "quick-settings",
        "--surface",
        "settings",
        "--data",
        "worst",
    ])
    .expect("parse worst-case headless args") else {
        panic!("expected CliCommand::Headless");
    };
    headless::run(&args).expect("worst-case headless --tree run");

    for role in surfaces {
        let path = dir.path().join(format!("{}-dark.json", role.as_str()));
        let text = fs::read_to_string(&path).unwrap_or_else(|_| panic!("{path:?} written"));
        let doc: serde_json::Value = serde_json::from_str(&text).expect("valid tree json");
        let content_w = doc["content_size"][0].as_f64().expect("content_w");
        let nodes = doc["nodes"].as_array().expect("nodes array");
        assert!(!nodes.is_empty(), "{role:?} worst-case tree is empty");
        for node in nodes {
            let r = &node["rect"];
            let x = r["x"].as_f64().unwrap_or(f64::NAN);
            let y = r["y"].as_f64().unwrap_or(f64::NAN);
            let w = r["w"].as_f64().unwrap_or(f64::NAN);
            let h = r["h"].as_f64().unwrap_or(f64::NAN);
            assert!(
                x.is_finite() && y.is_finite() && w >= 0.0 && h >= 0.0,
                "{role:?} worst-case degenerate rect: {r}"
            );
            if node["clip"].is_null() && w > 0.0 {
                assert!(
                    x + w <= content_w + 1.0,
                    "{role:?} worst-case unclipped node overflows content width ({:.1} > {:.1}): {}",
                    x + w,
                    content_w,
                    node["kind"]
                );
            }
        }
    }
}

/// All shell surfaces (`--all`) pass the universal frame physics laws in both
/// Demo and Worst-Case datasets.
#[test]
fn all_surfaces_pass_design_audit() {
    for data in ["demo", "worst"] {
        let triton::CliCommand::Headless(args) =
            parse_args(["--audit", "--all", "--data", data]).expect("parse --audit --all")
        else {
            panic!("expected CliCommand::Headless");
        };
        let report = headless::run(&args).expect("headless --audit --all");
        assert!(
            report.violations.is_empty(),
            "Runtime law violations ({data} dataset):\n  - {}",
            report
                .violations
                .iter()
                .map(|(s, v)| format!("{s}: {v}"))
                .collect::<Vec<_>>()
                .join("\n  - ")
        );
    }
}
