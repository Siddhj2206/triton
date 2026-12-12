//! The repo's structural and token-boundary laws, checked instead of written
//! down. Each failure message says the rule and why it exists, so it is the
//! documentation.
//!
//! New checks must pass the 4-gate admission rule in `docs/hig/audit.md`
//! (law not taste, API/clippy first, widget-agnostic, low-exception cap).

use std::fs;
use std::path::{Path, PathBuf};

use triton::surfaces::panel::PanelKind;
use triton::testing::SurfaceRole;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: impl AsRef<Path>) -> String {
    let path = root().join(path);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

const CRATES: [&str; 5] = [
    "triton-design",
    "triton-engine",
    "triton-kit",
    "triton-services",
    "triton",
];

fn manifest(krate: &str) -> String {
    read(format!("crates/{krate}/Cargo.toml"))
}

/// The lines of every `[..dependencies]` table in a manifest.
fn dependency_lines(manifest: &str) -> Vec<(String, String)> {
    let mut table = String::new();
    let mut out = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            table = line.to_owned();
            continue;
        }
        if table.ends_with("dependencies]") && !line.is_empty() && !line.starts_with('#') {
            out.push((table.clone(), line.to_owned()));
        }
    }
    out
}

fn dependency_names(manifest: &str, table: &str) -> Vec<String> {
    dependency_lines(manifest)
        .into_iter()
        .filter(|(t, _)| t == table)
        .map(|(_, line)| {
            line.split(['.', ' ', '='])
                .next()
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

/// Layers depend one way: design → engine → kit → triton, with services
/// beside them and never drawing anything.
#[test]
fn layers_depend_one_way() {
    let allowed: [(&str, &[&str]); 5] = [
        ("triton-design", &[]),
        ("triton-engine", &["triton-design"]),
        ("triton-kit", &["triton-design", "triton-engine"]),
        ("triton-services", &[]),
        (
            "triton",
            &[
                "triton-design",
                "triton-engine",
                "triton-kit",
                "triton-services",
            ],
        ),
    ];
    for (krate, internal) in allowed {
        for dep in dependency_names(&manifest(krate), "[dependencies]") {
            if dep.starts_with("triton") {
                assert!(
                    internal.contains(&dep.as_str()),
                    "{krate} depends on {dep}: layers go design → engine → kit → triton, \
                     and services (no UI) sit beside them"
                );
            }
        }
    }
}

#[test]
fn crates_keep_to_their_job() {
    let design = dependency_names(&manifest("triton-design"), "[dependencies]");
    assert!(
        design.is_empty(),
        "triton-design has zero runtime dependencies (tokens and pure rules only): {design:?}"
    );
    let kit = dependency_names(&manifest("triton-kit"), "[dependencies]");
    for banned in ["zbus", "tokio", "futures-util", "kdl", "triton-services"] {
        assert!(
            !kit.contains(&banned.to_owned()),
            "triton-kit is styled components only: {banned} (D-Bus, async, niri) belongs in \
             triton-services or the shell"
        );
    }
    for krate in CRATES.into_iter().filter(|k| *k != "triton") {
        let deps = dependency_names(&manifest(krate), "[dependencies]");
        assert!(
            !deps.contains(&"anyhow".to_owned()),
            "{krate} is a library: use a thiserror enum a caller can match; anyhow is for the \
             binary"
        );
    }
}

/// One edit bumps a dependency: members take every dependency from
/// `[workspace.dependencies]`, and opt into the workspace lints.
#[test]
fn members_inherit_versions_and_lints() {
    for krate in CRATES {
        let text = manifest(krate);
        assert!(
            text.contains("[lints]\nworkspace = true"),
            "crates/{krate}/Cargo.toml needs `[lints] workspace = true`: workspace lints are \
             not inherited by default"
        );
        for (table, line) in dependency_lines(&text) {
            assert!(
                line.contains("workspace = true") || line.contains(".workspace = true"),
                "crates/{krate}/Cargo.toml {table} `{line}`: put the version in the root \
                 [workspace.dependencies] and write `name.workspace = true` here"
            );
        }
    }
}

/// Dependencies that keep their default features, each with why. Everything
/// else in `[workspace.dependencies]` is `default-features = false`, and the
/// member that needs a feature names it, so nobody pays for features they don't use.
const DEFAULT_FEATURES_ON: [&str; 17] = [
    "jiff",       // its defaults are std, tz and tzdb, all used
    "clap",       // derive needs its defaults
    "libloading", // no features
    "serde_json", // std only
    "thiserror",  // std only
    "tracing",    // std and attributes, used
    // triton-services' protocols and keyring crypto have always built with
    // their defaults; trim them one at a time with a build to prove it.
    "wayland-protocols",
    "wayland-protocols-misc",
    "wayland-protocols-wlr",
    "wayland-server",
    "aes",
    "base64",
    "cbc",
    "getrandom",
    "hkdf",
    "sha2",
    "ttf-parser", // a test-only parser, as fontdb has it
];

#[test]
fn workspace_dependencies_default_features_off() {
    let text = read("Cargo.toml");
    let mut in_table = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_table = line == "[workspace.dependencies]";
            continue;
        }
        if !in_table || line.is_empty() || line.starts_with('#') || line.contains("path =") {
            continue;
        }
        let name = line.split([' ', '=']).next().unwrap_or_default();
        if line.contains("git =") {
            assert!(
                line.contains("rev ="),
                "{name}: a git dependency pins a `rev`, with a comment saying why"
            );
        }
        let off = line.contains("default-features = false");
        let listed = DEFAULT_FEATURES_ON.contains(&name);
        assert!(
            off || listed,
            "{name}: workspace dependencies are `default-features = false`, members enable \
             what they use; or add it to DEFAULT_FEATURES_ON with the reason"
        );
    }
}

/// The toolchain is configured once, in mise.toml (no separate rust-toolchain files).
/// When mise.toml pins a concrete version, `rust-version` matches it.
#[test]
fn one_toolchain_pin() {
    let mise = read("mise.toml");
    let pin = mise
        .lines()
        .find_map(|l| l.strip_prefix("rust = { version = \""))
        .and_then(|l| l.split('"').next())
        .expect("mise.toml declares rust");
    let cargo = read("Cargo.toml");
    let declared = cargo
        .lines()
        .find_map(|l| l.strip_prefix("rust-version = \""))
        .and_then(|l| l.split('"').next())
        .expect("workspace rust-version");
    if pin != "latest" && pin != "stable" {
        assert!(
            pin.starts_with(declared),
            "rust-version {declared} must equal the mise pin {pin}: bump both in one commit"
        );
    }
    for file in ["rust-toolchain", "rust-toolchain.toml"] {
        assert!(
            !root().join(file).exists(),
            "{file}: the toolchain is declared in mise.toml only; two pins drift"
        );
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `unsafe` lives only in the engine's FFI and GL modules.
#[test]
fn unsafe_only_in_the_engine() {
    for (krate, root_file) in [
        ("triton-design", "src/lib.rs"),
        ("triton-kit", "src/lib.rs"),
        ("triton-services", "src/lib.rs"),
        ("triton", "src/lib.rs"),
        ("triton", "src/main.rs"),
    ] {
        let text = read(format!("crates/{krate}/{root_file}"));
        assert!(
            text.contains("#![forbid(unsafe_code)]"),
            "crates/{krate}/{root_file} must `#![forbid(unsafe_code)]`: only the engine's \
             platform, gpu and text modules use unsafe"
        );
    }
    let mut files = Vec::new();
    rust_files(&root().join("crates"), &mut files);
    for file in files
        .into_iter()
        // Judged from the repo root: a checkout may itself sit under a `src`.
        .filter(|f| {
            f.strip_prefix(root())
                .is_ok_and(|rel| rel.components().any(|c| c.as_os_str() == "src"))
        })
    {
        let text = fs::read_to_string(&file).unwrap_or_default();
        let engine = file.components().any(|c| c.as_os_str() == "triton-engine");
        if text.contains("allow(unsafe_code") {
            assert!(
                engine,
                "{}: unsafe is for the engine's FFI and GL only",
                file.display()
            );
        }
        assert!(
            !text.contains("#[non_exhaustive]"),
            "{}: no #[non_exhaustive]; every crate is built together, so match exhaustively \
             and let the compiler find the arm someone forgot",
            file.display()
        );
    }
}

/// Layer-shell namespaces are user-facing API: niri `layer-rule`s match on
/// them, so they are all `triton-<role>`.
#[test]
fn layer_namespaces_are_triton_role() {
    // A new role fails to compile here until it is listed below.
    const fn listed(role: SurfaceRole) {
        match role {
            SurfaceRole::Background
            | SurfaceRole::Bar
            | SurfaceRole::Osd
            | SurfaceRole::Toasts
            | SurfaceRole::Screenshot
            | SurfaceRole::Preview
            | SurfaceRole::Switcher
            | SurfaceRole::Lock
            | SurfaceRole::Greeter
            | SurfaceRole::Installer
            | SurfaceRole::Oobe
            | SurfaceRole::Settings
            | SurfaceRole::Monitor
            | SurfaceRole::Panel(_)
            | SurfaceRole::Popout
            | SurfaceRole::DisplayLabel => {}
        }
    }
    let windows = [SurfaceRole::Settings, SurfaceRole::Monitor];
    let mut roles = vec![
        SurfaceRole::Background,
        SurfaceRole::Bar,
        SurfaceRole::Osd,
        SurfaceRole::Toasts,
        SurfaceRole::Screenshot,
        SurfaceRole::Preview,
        SurfaceRole::Switcher,
        SurfaceRole::Lock,
        SurfaceRole::Greeter,
        SurfaceRole::Installer,
        SurfaceRole::Oobe,
        SurfaceRole::Popout,
        SurfaceRole::DisplayLabel,
    ];
    roles.extend(PanelKind::ALL.map(SurfaceRole::Panel));
    for role in roles {
        listed(role);
        let ns = role.namespace();
        assert!(
            ns.starts_with("triton-")
                && ns[7..].chars().all(|c| c.is_ascii_lowercase() || c == '-'),
            "{role:?} has namespace {ns:?}: layer surfaces are `triton-<role>`, which niri \
             layer-rules match on"
        );
    }
    for role in windows {
        assert!(
            role.namespace().starts_with("org.triton."),
            "{role:?}: windows use an app id"
        );
    }
}

/// Design values come from `triton-design` tokens or a kit component, never a
/// literal in a surface. These files have a literal colour for a
/// reason: a snapshot backdrop, a scrim whose alpha animates, a token-built
/// scrim, and a swatch parsed from copied text.
const LITERAL_COLOURS: [&str; 4] = [
    "headless.rs",
    "theme/backdrop.rs",
    "surfaces/panel/power.rs",
    "surfaces/panel/clipboard/entry.rs",
];

#[test]
fn surfaces_take_design_values_from_tokens() {
    for krate in ["triton", "triton-kit"] {
        let src = root().join("crates").join(krate).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        for file in files {
            let text = fs::read_to_string(&file).unwrap_or_default();
            let rel = file.strip_prefix(&src).unwrap_or(&file).to_string_lossy();
            let literal_colour = [
                "Rgba::from_rgba(",
                "Rgba::from_rgb(",
                "Color::from_rgba(",
                "Color::from_rgb(",
            ]
            .iter()
            .any(|c| text.contains(c));
            assert!(
                !literal_colour || LITERAL_COLOURS.contains(&rel.as_ref()),
                "{krate}/src/{rel}: a literal colour; take it from the scheme, a material or a \
                 token, or list the file in LITERAL_COLOURS with the reason"
            );
            let literal_radius = text
                .match_indices(".rounded(")
                .any(|(i, m)| text[i + m.len()..].starts_with(|c: char| c.is_ascii_digit()));
            assert!(
                !literal_radius,
                "{krate}/src/{rel}: `.rounded(<number>)`; radii are tokens (`triton_design` \
                 shape) so every surface rounds alike"
            );
            assert!(
                !text.contains("Easing::EASE_IN"),
                "{krate}/src/{rel}: `Easing::EASE_IN` starts slow and feels sluggish in UI; \
                 use `Easing::OUT_STRONG`, `Easing::STANDARD`, or a spring"
            );
            assert!(
                !text.contains("scale(0.0"),
                "{krate}/src/{rel}: `scale(0.0)` makes elements pop out of nothing; start from \
                 `>= 0.95` with opacity instead"
            );
            if krate == "triton" {
                let raw_font = ["FontSpec::ui(", "FontSpec::display(", "FontSpec::mono("]
                    .iter()
                    .any(|f| text.contains(f));
                assert!(
                    !raw_font,
                    "{krate}/src/{rel}: raw `FontSpec::ui/display/mono(...)`; use \
                     `FontSpec::from(TypeStyle::...)` so optical tracking and leading stay coherent"
                );
                assert!(
                    !text.contains(".blur_behind()"),
                    "{krate}/src/{rel}: raw `.blur_behind()`; use `MaterialExt::material(...)` or \
                     a kit `panel`/`island`/`dialog_card` so material hierarchy stays consistent"
                );
                assert!(
                    !text.contains("Spring::new(") && !text.contains("Easing::CubicBezier("),
                    "{krate}/src/{rel}: custom `Spring::new` or `Easing::CubicBezier`; use \
                     `triton_design::motion` tokens so motion stays cohesive across surfaces"
                );
            }
        }
    }
}
