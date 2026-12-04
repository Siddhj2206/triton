//! The shell's colours for Ghostty: a `triton` theme beside the user's config,
//! as dux-shell's matugen template wrote `dankcolors`. Ghostty reloads it on
//! `SIGUSR2`.

use std::path::{Path, PathBuf};

use material_colors::blend::harmonize;
use material_colors::color::Rgb;
use material_colors::hct::Hct;
use triton_design::color::{Color, Scheme, Variant};

use crate::util::fs_util;

/// What the theme is called, and the file it is written to.
const THEME: &str = "triton";
/// The theme dux-shell left the config pointing at.
const DUX_THEME: &str = "dankcolors";

/// The ANSI hues, red to cyan, before they lean towards the wallpaper.
const HUES: [f64; 6] = [25.0, 140.0, 90.0, 265.0, 330.0, 195.0];
const CHROMA: f64 = 56.0;

/// `palette` lines 0 to 15: the dark and light ends from the surface and
/// text, the six hues at a readable tone over the background and a brighter
/// one for their bright twins.
fn palette(s: &Scheme, variant: Variant) -> [Color; 16] {
    let (normal, bright) = match variant {
        Variant::Dark => (72.0, 82.0),
        Variant::Light => (42.0, 34.0),
    };
    let seed = to_rgb(s.primary);
    let hue = |at: usize, tone: f64| {
        let ansi = Rgb::from(Hct::from(HUES[at], CHROMA, tone));
        from_rgb(harmonize(ansi, seed))
    };
    let mut colors = [s.surface; 16];
    colors[0] = s.surface_container_high;
    colors[7] = s.on_surface_variant;
    colors[8] = s.outline;
    colors[15] = s.on_surface;
    for at in 0..6 {
        colors[1 + at] = hue(at, normal);
        colors[9 + at] = hue(at, bright);
    }
    colors
}

/// The theme file Ghostty reads.
pub(crate) fn render(s: &Scheme, variant: Variant) -> String {
    let mut out = format!(
        "# Written by triton from the wallpaper's colours; changes are overwritten.\n\
         background = {}\nforeground = {}\ncursor-color = {}\n\
         selection-background = {}\nselection-foreground = {}\n\n",
        hex(s.surface),
        hex(s.on_surface),
        hex(s.primary),
        hex(s.primary_container),
        hex(s.on_primary_container),
    );
    for (at, color) in palette(s, variant).into_iter().enumerate() {
        out.push_str(&format!("palette = {at}={}\n", hex(color)));
    }
    out
}

/// `config` pointing at the `triton` theme where it pointed at dux-shell's.
fn repoint(config: &str) -> Option<String> {
    let mut changed = false;
    let lines: Vec<String> = config
        .lines()
        .map(|line| {
            let mut parts = line.splitn(2, '=');
            let key = parts.next().unwrap_or_default().trim();
            let value = parts.next().map(str::trim);
            if key == "theme" && value == Some(DUX_THEME) {
                changed = true;
                format!("theme = {THEME}")
            } else {
                line.to_owned()
            }
        })
        .collect();
    changed.then(|| lines.join("\n") + "\n")
}

/// Write the theme under `config_root` if Ghostty is set up there, move the
/// config off dux-shell's theme, and have running terminals reload. Blocking.
pub(crate) fn write(
    config_root: &Path,
    scheme: &Scheme,
    variant: Variant,
) -> Result<(), (&'static str, PathBuf, std::io::Error)> {
    let dir = config_root.join("ghostty");
    if !dir.is_dir() {
        return Ok(());
    }
    let theme = dir.join("themes").join(THEME);
    let text = render(scheme, variant);
    let mut changed = std::fs::read_to_string(&theme).ok().as_deref() != Some(text.as_str());
    if changed {
        fs_util::atomic_write(&theme, &text, THEME)?;
    }
    let config = dir.join("config");
    if let Some(now) = std::fs::read_to_string(&config)
        .ok()
        .and_then(|was| repoint(&was))
    {
        fs_util::atomic_write(&config, &now, "config")?;
        changed = true;
    }
    if changed {
        // Ghostty reloads its config on SIGUSR2; none running is fine. This
        // runs on a writer thread, so waiting on pkill blocks nothing.
        let _ = std::process::Command::new("pkill")
            .args(["-USR2", "-x", "ghostty"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .and_then(|mut child| child.wait());
    }
    Ok(())
}

fn hex(c: Color) -> String {
    let rgb = to_rgb(c);
    format!("#{:02x}{:02x}{:02x}", rgb.red, rgb.green, rgb.blue)
}

fn to_rgb(c: Color) -> Rgb {
    let channel = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Rgb::new(channel(c.r), channel(c.g), channel(c.b))
}

fn from_rgb(rgb: Rgb) -> Color {
    Color::from_rgb8(rgb.red, rgb.green, rgb.blue)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_has_every_colour_ghostty_takes() {
        let text = render(&Scheme::reference(Variant::Dark), Variant::Dark);
        for at in 0..16 {
            assert!(text.contains(&format!("palette = {at}=#")), "palette {at}");
        }
        for key in [
            "background",
            "foreground",
            "cursor-color",
            "selection-background",
        ] {
            assert!(text.contains(&format!("{key} = #")), "{key}");
        }
    }

    #[test]
    fn the_config_moves_off_dux_shells_theme_once() {
        let config = "font-size = 12\ntheme = dankcolors\nconfig-file = ?overrides.conf\n";
        let now = repoint(config).expect("repointed");
        assert_eq!(
            now,
            "font-size = 12\ntheme = triton\nconfig-file = ?overrides.conf\n"
        );
        assert_eq!(repoint(&now), None);
        assert_eq!(repoint("theme = Dracula\n"), None);
    }

    #[test]
    fn it_writes_only_where_ghostty_is_set_up() {
        let dir = tempfile::tempdir().expect("tempdir");
        let scheme = Scheme::reference(Variant::Dark);
        write(dir.path(), &scheme, Variant::Dark).expect("nothing to write");
        assert!(!dir.path().join("ghostty").exists());
        std::fs::create_dir(dir.path().join("ghostty")).expect("ghostty");
        std::fs::write(dir.path().join("ghostty/config"), "theme = dankcolors\n").expect("config");
        write(dir.path(), &scheme, Variant::Dark).expect("writes");
        assert!(dir.path().join("ghostty/themes/triton").is_file());
        let config = std::fs::read_to_string(dir.path().join("ghostty/config")).expect("read");
        assert_eq!(config, "theme = triton\n");
    }
}
