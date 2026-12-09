//! Integration tests for `triton::niri::owned`, the 4-file owned niri config writer.
//! Every test targets an ephemeral `TempDir`; nothing here may
//! touch the host's `~/.config/niri`.

use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::process::Command;

use triton::niri::owned::{self, INCLUDE_LINES};
use triton::niri::{binds, rules, window_rules};
use triton::state::BarMode;
use triton_design::color::{Scheme, Variant};

fn owned_dir(config_dir: &Path) -> std::path::PathBuf {
    config_dir.join(owned::OWNED_DIR)
}

fn read(path: &Path) -> String {
    fs::read_to_string(path).expect("read generated file")
}

/// Extract the text of the `layer-rule { ... }` block matching `namespace`.
fn layer_rule_block<'a>(doc: &'a str, namespace: &str) -> &'a str {
    let needle = format!("namespace=\"^{namespace}$\"");
    let start = doc
        .find(&needle)
        .unwrap_or_else(|| panic!("no layer-rule for {namespace}"));
    let rule_start = doc[..start]
        .rfind("layer-rule")
        .expect("layer-rule opener before match");
    let rest = &doc[rule_start..];
    let end = rest.find("\n}\n").map(|i| i + "\n}\n".len());
    match end {
        Some(end) => &rest[..end],
        None => &rest[start - rule_start..],
    }
}

#[test]
fn install_writes_all_four_owned_files_and_appends_include_lines() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let config_dir = tmp.path().join("niri");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(config_dir.join("config.kdl"), "").unwrap();

    owned::install(&config_dir, &Scheme::DARK, Variant::Dark, BarMode::Autohide).expect("install");

    let owned = owned_dir(&config_dir);
    for name in ["theme.kdl", "binds.kdl", "window-rules.kdl", "settings.kdl"] {
        assert!(
            owned.join(name).is_file(),
            "expected owned file {name} under {}",
            owned.display()
        );
        assert!(
            read(&owned.join(name)).ends_with('\n'),
            "{name} ends with a newline"
        );
    }

    let config = read(&config_dir.join("config.kdl"));
    for (_, line) in INCLUDE_LINES {
        assert_eq!(
            config.matches(line).count(),
            1,
            "config.kdl contains exactly one `{line}`:\n{config}"
        );
    }
}

#[test]
fn install_is_idempotent_and_preserves_user_content() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let config_dir = tmp.path().join("niri");
    fs::create_dir_all(&config_dir).unwrap();

    let user_config = "\
// My hand-written niri config. Do not touch!

input {
    keyboard {
        repeat-delay 300 // tuned by hand
    }
}

/* block comment mentioning triton/theme.kdl must not count */
";
    fs::write(config_dir.join("config.kdl"), user_config).unwrap();

    for round in 0..3 {
        owned::install(&config_dir, &Scheme::DARK, Variant::Dark, BarMode::Autohide)
            .unwrap_or_else(|err| panic!("install round {round}: {err}"));
    }

    let config = read(&config_dir.join("config.kdl"));
    assert!(
        config.starts_with(user_config),
        "user content preserved verbatim:\n{config}"
    );
    assert_eq!(
        config.matches("triton/theme.kdl").count(),
        2, // one in the block comment above, one appended line
        "exactly one active include line appended:\n{config}"
    );
    for (_, line) in INCLUDE_LINES {
        assert_eq!(config.matches(line).count(), 1);
    }
}

#[test]
fn install_skips_append_when_user_already_includes_files() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let config_dir = tmp.path().join("niri");
    fs::create_dir_all(&config_dir).unwrap();

    let config_before = "// my config\n\
        include \"triton/theme.kdl\"\n\
        include \"triton/binds.kdl\"\n\
        include \"triton/window-rules.kdl\"\n\
        include \"triton/settings.kdl\"\n";
    fs::write(config_dir.join("config.kdl"), config_before).unwrap();

    owned::install(&config_dir, &Scheme::DARK, Variant::Dark, BarMode::Autohide).expect("install");

    let config = read(&config_dir.join("config.kdl"));
    assert_eq!(config, config_before, "no duplicate includes:\n{config}");
}

#[test]
fn install_respects_commented_out_include() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let config_dir = tmp.path().join("niri");
    fs::create_dir_all(&config_dir).unwrap();

    let config_before = "\
// include optional=true \"triton/theme.kdl\" (disabled for now)
// include optional=true \"triton/binds.kdl\"
// include optional=true \"triton/window-rules.kdl\"
// include optional=true \"triton/settings.kdl\"
";
    fs::write(config_dir.join("config.kdl"), config_before).unwrap();

    owned::install(&config_dir, &Scheme::DARK, Variant::Dark, BarMode::Autohide).expect("install");

    let config = read(&config_dir.join("config.kdl"));
    assert_eq!(
        config, config_before,
        "commented include lines left untouched"
    );
}

#[test]
fn install_appends_include_on_fresh_line_without_trailing_newline() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let config_dir = tmp.path().join("niri");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(
        config_dir.join("config.kdl"),
        "prefer-no-csd // no trailing newline",
    )
    .unwrap();

    owned::install(&config_dir, &Scheme::DARK, Variant::Dark, BarMode::Autohide).expect("install");

    let config = read(&config_dir.join("config.kdl"));
    assert!(
        config.contains(&format!("\n{}\n", INCLUDE_LINES[0].1)),
        "include line starts on its own line:\n{config}"
    );
}

#[test]
fn binds_cover_dux_shell_shortcuts() {
    let binds = binds::render_binds(&binds::default_binds());
    assert!(binds.contains("Mod+B"));
    assert!(binds.contains("spawn \"triton\" \"msg\" \"bar\" \"toggle\""));
    assert!(binds.contains("Mod+V"));
    assert!(binds.contains("Mod+Shift+V"));
    assert!(binds.contains("switch-focus-between-floating-and-tiling"));
    assert!(binds.contains("Mod+Alt+L allow-when-locked=true"));
    assert!(binds.contains(
        "XF86AudioRaiseVolume allow-when-locked=true { spawn \"triton\" \"msg\" \"volume\" \"up\"; }"
    ));
}

#[test]
fn layer_rules_never_emit_rule_side_blur() {
    for variant in [Variant::Dark, Variant::Light] {
        for mode in [BarMode::Autohide, BarMode::Pinned, BarMode::Hidden] {
            let rendered = rules::render_layer_rules(variant, mode);
            assert!(
                !rendered.contains("blur true"),
                "rule-side blur true in {variant:?}/{mode:?}:\n{rendered}"
            );
        }
    }
}

#[test]
fn layer_rules_leave_shape_and_shadow_to_the_surface() {
    for mode in [BarMode::Autohide, BarMode::Pinned] {
        let rendered = rules::render_layer_rules(Variant::Dark, mode);
        assert!(!rendered.contains("shadow"), "{rendered}");
        assert!(!rendered.contains("geometry-corner-radius"), "{rendered}");
    }
}

#[test]
fn settings_floats_at_its_own_size() {
    let rules = window_rules::render_rules(&window_rules::default_window_rules());
    assert!(
        rules.contains(r#"app-id="^org\\.triton\\.Settings$""#),
        "{rules}"
    );
    assert!(rules.contains("open-floating true"), "{rules}");
    assert!(rules.contains("blur true"), "{rules}");
    assert!(!rules.contains("geometry-corner-radius"), "{rules}");
}

#[test]
fn layer_rules_xray_follows_material_spec() {
    let autohide = rules::render_layer_rules(Variant::Dark, BarMode::Autohide);
    assert!(layer_rule_block(&autohide, "triton-bar").contains("xray false"));
    assert!(layer_rule_block(&autohide, "triton-osd").contains("xray false"));

    let pinned = rules::render_layer_rules(Variant::Dark, BarMode::Pinned);
    assert!(layer_rule_block(&pinned, "triton-bar").contains("xray true"));
    assert!(layer_rule_block(&pinned, "triton-osd").contains("xray false"));
}

#[test]
fn layer_rules_match_shell_surface_namespaces() {
    let rendered = rules::render_layer_rules(Variant::Dark, BarMode::Autohide);
    for namespace in ["triton-bar", "triton-osd"] {
        assert!(
            rendered.contains(&format!("namespace=\"^{namespace}$\"")),
            "rule for {namespace}:\n{rendered}"
        );
    }
}

#[test]
fn colors_kdl_renders_reference_scheme_roles() {
    let rendered = rules::render_colors(&Scheme::DARK);
    for hex in ["#b0c6ffff", "#8e9099ff", "#ffb4abff", "#111318ff"] {
        assert!(rendered.contains(hex), "colors contain {hex}:\n{rendered}");
    }
}

#[test]
fn write_theme_updates_only_theme_kdl() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let config_dir = tmp.path().join("niri");

    let path = owned::write_theme(&config_dir, &Scheme::LIGHT, Variant::Dark, BarMode::Pinned)
        .expect("write_theme");
    assert_eq!(path, owned_dir(&config_dir).join("theme.kdl"));

    let rendered = read(&path);
    assert!(
        rendered.contains("#2f5ac0ff"),
        "light primary in theme.kdl:\n{rendered}"
    );
    assert!(rendered.contains("xray true"));
    assert!(rendered.contains("recent-windows"));
    assert!(!owned_dir(&config_dir).join("binds.kdl").exists());
}

#[test]
fn renders_are_deterministic() {
    assert_eq!(
        binds::render_binds(&binds::default_binds()),
        binds::render_binds(&binds::default_binds())
    );
    assert_eq!(
        rules::render_theme(&Scheme::DARK, Variant::Dark, BarMode::Autohide),
        rules::render_theme(&Scheme::DARK, Variant::Dark, BarMode::Autohide)
    );
    assert_eq!(
        window_rules::render_rules(&window_rules::default_window_rules()),
        window_rules::render_rules(&window_rules::default_window_rules())
    );
}

#[test]
fn owned_writes_are_atomic_and_leave_no_temp_files() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let config_dir = tmp.path().join("niri");

    owned::install(&config_dir, &Scheme::DARK, Variant::Dark, BarMode::Autohide).expect("install");

    let mut leftovers = Vec::new();
    for entry in fs::read_dir(owned_dir(&config_dir)).unwrap() {
        let name = entry.unwrap().file_name();
        let name = name.to_string_lossy();
        if name.contains(".tmp") || name.starts_with('.') {
            leftovers.push(name.into_owned());
        }
    }
    assert!(
        leftovers.is_empty(),
        "temp files left behind: {leftovers:?}"
    );
}

#[test]
fn niri_validate_accepts_the_generated_config() {
    let tmp = tempfile::tempdir().expect("temp dir");
    let config_dir = tmp.path().join("niri");
    fs::create_dir_all(&config_dir).unwrap();
    fs::write(config_dir.join("config.kdl"), "").unwrap();
    owned::install(&config_dir, &Scheme::DARK, Variant::Dark, BarMode::Autohide).expect("install");
    let config = config_dir.join("config.kdl");

    run_niri_validate(&config);
}

#[expect(
    clippy::disallowed_methods,
    reason = "read-only `niri validate` is the spec'd config oracle; tests only"
)]
fn run_niri_validate(config: &Path) {
    let status = match Command::new("niri")
        .arg("validate")
        .arg("-c")
        .arg(config)
        .status()
    {
        Ok(status) => status,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            eprintln!("niri not on PATH; skipping niri validate check");
            return;
        }
        Err(err) => panic!("failed to spawn niri validate: {err}"),
    };
    assert!(
        status.success(),
        "niri validate -c {} failed",
        config.display()
    );
}

#[test]
fn write_owned_files_does_not_overwrite_existing_binds_or_window_rules() {
    let dir = tempfile::tempdir().expect("tempdir");
    let owned = owned_dir(dir.path());
    fs::create_dir_all(&owned).expect("owned dir");
    let custom_binds = "binds {\n    Mod+G { spawn \"gimp\"; }\n}\n";
    let custom_rules = "window-rule {\n    match app-id=\"^firefox$\"\n}\n";
    fs::write(owned.join("binds.kdl"), custom_binds).expect("write binds");
    fs::write(owned.join("window-rules.kdl"), custom_rules).expect("write rules");

    owned::write_owned_files(
        dir.path(),
        &Scheme::reference(Variant::Dark),
        Variant::Dark,
        BarMode::Autohide,
    )
    .expect("written");

    assert_eq!(read(&owned.join("binds.kdl")), custom_binds);
    assert_eq!(read(&owned.join("window-rules.kdl")), custom_rules);
}
