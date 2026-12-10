//! Tier 2 dynamic headless design-system audit runner (Material 3 Futura).
//!
//! Mounts real Triton surfaces in [`HeadlessSession`] and delegates generic
//! frame checks to [`triton_engine::audit`] (thresholds from
//! [`triton_design::audit`]). Zero Wayland, zero PNG decoding, zero LLM tokens.

use std::fs;
use std::time::Duration;

use tempfile::TempDir;
use triton::settings::Page;
use triton::testing::{OsdPayload, PanelCommand, PanelKind, SurfaceRole};
use triton::{
    BackendMode, IpcCommand, ShellEvent, ShellMessage, SurfaceId, TritonShell, headless, parse_args,
};
use triton_engine::audit;
use triton_engine::{HeadlessSession, NodeKind, ShellApp, SurfaceSize, SurfaceSpec};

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

/// Domain 8 ("Calm at rest"): after springs settle, stationary surfaces must
/// consume zero continuous frames (`is_animating() == false`).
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

    // 3. Launcher (keyboard-summoned: must be instant and calm at rest)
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

/// Domain 8 ("Reduced motion"): with `reduce_motion = true`, surfaces settle
/// quickly and never keep requesting frames.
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

/// Domains 1, 2, 7 & 8 across EVERY Settings page (`Page::ALL`):
/// bounds/overflow, hit-target ergonomics, segmented-group ceilings, optical
/// rail alignment, and zero idle-frame churn.
#[test]
fn all_settings_pages_pass_layout_rail_ergonomics_and_idle_audit() {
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

        let frame = session.frame();
        for v in audit::check_bounds(frame, vw as f32)
            .into_iter()
            .chain(audit::check_hit_targets(frame))
            .chain(audit::check_segmented_groups(frame))
        {
            violations.push(format!("Settings '{}': {v}", page.name()));
        }

        if let Some(heading) = frame
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, NodeKind::Text(t) if t == page.title()) && n.rect.x > 200.0)
            && let Some(card_row) = frame.nodes.iter().find(|n| {
                matches!(n.kind, NodeKind::Container)
                    && n.rect.x > 200.0
                    && n.rect.y > heading.rect.y
                    && n.rect.w > 400.0
                    && n.rect.h >= 40.0
                    && n.rect.h <= 120.0
            })
        {
            let inset = heading.rect.x - card_row.rect.x;
            if (inset - triton_kit::metric::list::PAD_X).abs() > 1.0 {
                violations.push(format!(
                    "Settings '{}': [optical-rail] heading (x={:.1}) should align to card rail \
                     (card.x={:.1} + PAD_X={:.1}), got inset {:.1}px",
                    page.name(),
                    heading.rect.x,
                    card_row.rect.x,
                    triton_kit::metric::list::PAD_X,
                    inset
                ));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "Settings design audit violations:\n  - {}",
        violations.join("\n  - ")
    );
}

/// Domain 7 ("No loose horizontal selection chips"): core panels must use
/// connected button groups (`segmented`) instead of loose horizontal chip rows.
#[test]
fn no_loose_horizontal_selection_chips() {
    let panels = [
        ("launcher", PanelKind::Launcher),
        ("clipboard", PanelKind::Clipboard),
        ("notifications", PanelKind::Notifications),
        ("quick-settings", PanelKind::QuickSettings),
    ];

    let mut violations = Vec::new();
    for (name, kind) in panels {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
        let (id, spec) = open_panel(&mut shell, &mut session, kind);
        settle(&mut shell, &mut session, id, spec.sizing, 400);

        for v in audit::check_loose_chip_rows(session.frame()) {
            violations.push(format!("Surface '{name}': {v}"));
        }
    }

    assert!(
        violations.is_empty(),
        "Loose horizontal selection chips detected:\n  - {}",
        violations.join("\n  - ")
    );
}

/// Domain 1 & 6 ("Long text in tall containers wraps instead of clipping"):
/// exercises Clipboard's text preview stage and verifies `check_unwrapped_long_text`.
#[test]
fn long_text_in_tall_containers_wraps_instead_of_clipping() {
    let mut shell = TritonShell::new(BackendMode::Fake);
    let mut session = HeadlessSession::new((1920.0, 1080.0), 1.0);
    shell
        .state_mut()
        .system
        .clipboard
        .get_or_insert_with(Vec::new)
        .insert(
            0,
            triton_services::ClipEntry {
                id: 9999,
                content: triton_services::ClipContent::Text(
                    "Let's try to take Apple's Human Interface Guidelines and Google Material 3 \
                     Expressive and codify them into static and dynamic checks."
                        .into(),
                ),
                pinned: false,
                sensitive: false,
                copied_at: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000_000),
            },
        );
    let (id, spec) = open_panel(&mut shell, &mut session, PanelKind::Clipboard);
    settle(&mut shell, &mut session, id, spec.sizing, 400);

    let frame = session.frame();
    let saw_preview = frame.nodes.iter().any(|n| {
        matches!(&n.kind, NodeKind::Text(s) if s.chars().count() >= triton_design::audit::UNWRAPPED_TEXT_MIN_CHARS)
            && n.clip.is_some_and(|c| c.h >= triton_design::audit::TALL_CONTAINER_MIN_HEIGHT)
    });
    assert!(
        saw_preview,
        "audit test did not locate the Clipboard text preview node inside a tall stage"
    );

    let violations = audit::check_unwrapped_long_text(frame);
    assert!(
        violations.is_empty(),
        "Unwrapped long text in tall containers:\n  - {}",
        violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n  - ")
    );
}

/// Domain 1 ("Worst-case resilience"): rendering core surfaces with worst-case
/// long labels and counts must produce valid, non-degenerate layout trees with
/// no unclipped horizontal overflow.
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

/// All 24 shell surfaces (`--all`) plus Installer & OOBE must pass the full
/// Material 3 Futura frame audit suite (bounds, hit targets, segmented groups,
/// loose chip rows, unwrapped long text, text overlap) in Demo and Worst-Case.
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
            "Design audit violations ({data} dataset):\n  - {}",
            report
                .violations
                .iter()
                .map(|(s, v)| format!("{s}: {v}"))
                .collect::<Vec<_>>()
                .join("\n  - ")
        );
    }
}
