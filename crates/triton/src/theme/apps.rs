//! The shell's colours for Qt and KDE applications: a qt6ct palette and the
//! colour groups of `kdeglobals`. The roles follow callisto's templates, which
//! follow dux-shell's.

use std::path::{Path, PathBuf};

use triton_design::color::{Color, Scheme};

use crate::util::fs_util;

const HEADER: &str = "# Written by triton. Changes here are overwritten.\n";

fn rgb(c: Color) -> [u8; 3] {
    [c.r, c.g, c.b].map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// One colour per `QPalette::ColorRole`, in Qt's order; qt6ct ignores a file
/// with any missing.
fn palette(s: &Scheme, disabled: bool) -> String {
    let text = if disabled { s.outline } else { s.on_surface };
    [
        text,                        // WindowText
        s.surface_container,         // Button
        s.surface_container_highest, // Light
        s.surface_container_high,    // Midlight
        s.surface_container_lowest,  // Dark
        s.surface_container_low,     // Mid
        text,                        // Text
        s.primary,                   // BrightText
        text,                        // ButtonText
        s.surface_container_lowest,  // Base
        s.surface,                   // Window
        Color::BLACK,                // Shadow
        s.primary,                   // Highlight
        s.on_primary,                // HighlightedText
        s.primary,                   // Link
        s.tertiary,                  // LinkVisited
        s.surface_container_low,     // AlternateBase
        Color::BLACK,                // NoRole
        s.surface_container_high,    // ToolTipBase
        s.on_surface,                // ToolTipText
        s.on_surface_variant,        // PlaceholderText
        s.primary,                   // Accent
    ]
    .map(|c| {
        let [r, g, b] = rgb(c);
        format!("#ff{r:02x}{g:02x}{b:02x}")
    })
    .join(", ")
}

fn qt6ct_colors(s: &Scheme) -> String {
    format!(
        "{HEADER}[ColorScheme]\nactive_colors={}\ndisabled_colors={}\ninactive_colors={}\n",
        palette(s, false),
        palette(s, true),
        palette(s, false),
    )
}

type Group = (String, Vec<(&'static str, String)>);

fn kde_groups(s: &Scheme) -> Vec<Group> {
    let value = |c: Color| {
        let [r, g, b] = rgb(c);
        format!("{r},{g},{b}")
    };
    // Each set: its background, the other background, and its text.
    let sets = [
        ("Window", s.surface, s.surface_container, s.on_surface),
        (
            "View",
            s.surface_container_lowest,
            s.surface_container_low,
            s.on_surface,
        ),
        (
            "Button",
            s.surface_container_high,
            s.surface_container,
            s.on_surface,
        ),
        ("Header", s.surface_container, s.surface, s.on_surface),
        ("Tooltip", s.surface_container_high, s.surface, s.on_surface),
        (
            "Complementary",
            s.surface_container,
            s.surface,
            s.on_surface,
        ),
        ("Selection", s.primary, s.primary_container, s.on_primary),
    ];
    let mut groups: Vec<Group> = sets
        .into_iter()
        .map(|(name, background, alternate, text)| {
            let selected = name == "Selection";
            let or_text = |c| value(if selected { text } else { c });
            let keys = vec![
                ("BackgroundNormal", value(background)),
                ("BackgroundAlternate", value(alternate)),
                ("ForegroundNormal", value(text)),
                ("ForegroundInactive", or_text(s.on_surface_variant)),
                ("ForegroundActive", or_text(s.primary)),
                ("ForegroundLink", or_text(s.primary)),
                ("ForegroundVisited", or_text(s.tertiary)),
                ("ForegroundNegative", or_text(s.error)),
                ("ForegroundNeutral", or_text(s.tertiary)),
                ("ForegroundPositive", or_text(s.secondary)),
                ("DecorationFocus", value(s.primary)),
                ("DecorationHover", value(s.primary)),
            ];
            (format!("Colors:{name}"), keys)
        })
        .collect();
    groups.push((
        "WM".to_owned(),
        vec![
            ("activeBackground", value(s.surface_container)),
            ("activeForeground", value(s.on_surface)),
            ("inactiveBackground", value(s.surface)),
            ("inactiveForeground", value(s.on_surface_variant)),
        ],
    ));
    groups
}

/// `text` with each group's keys set, and everything else as it was.
fn merge_ini(text: &str, groups: &[Group]) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    for (group, keys) in groups {
        let head = format!("[{group}]");
        let start = lines
            .iter()
            .position(|l| l.trim() == head)
            .unwrap_or_else(|| {
                if lines.last().is_some_and(|l| !l.is_empty()) {
                    lines.push(String::new());
                }
                lines.push(head.clone());
                lines.len() - 1
            });
        for (key, value) in keys {
            let end = lines[start + 1..]
                .iter()
                .position(|l| l.starts_with('['))
                .map_or(lines.len(), |at| start + 1 + at);
            let set = format!("{key}={value}");
            match (start + 1..end).find(|&i| {
                lines[i]
                    .split_once('=')
                    .is_some_and(|(k, _)| k.trim() == *key)
            }) {
                Some(at) => lines[at] = set,
                None => {
                    // Before the blank line that closes the group.
                    let mut at = end;
                    while at > start + 1 && lines[at - 1].is_empty() {
                        at -= 1;
                    }
                    lines.insert(at, set);
                }
            }
        }
    }
    lines.join("\n") + "\n"
}

/// Write the Qt/KDE colours under `config_root`: always updates `kdeglobals`
/// (used by KDE/Qt Flatpaks), and writes the `qt6ct` palette when `qt6ct/` exists.
/// Blocking.
pub(crate) fn write(
    config_root: &Path,
    scheme: &Scheme,
) -> Result<(), (&'static str, PathBuf, std::io::Error)> {
    let mut updates = vec![(config_root.join("kdeglobals"), kde_groups(scheme))];
    let qt6ct = config_root.join("qt6ct");
    if qt6ct.is_dir() {
        let colors = qt6ct.join("colors").join("triton.conf");
        fs_util::atomic_write(&colors, &qt6ct_colors(scheme), "triton.conf")?;
        let appearance = (
            "Appearance".to_owned(),
            vec![
                ("color_scheme_path", colors.display().to_string()),
                ("custom_palette", "true".to_owned()),
            ],
        );
        updates.push((qt6ct.join("qt6ct.conf"), vec![appearance]));
    }
    for (file, groups) in updates {
        let was = std::fs::read_to_string(&file).unwrap_or_default();
        let now = merge_ini(&was, &groups);
        if now != was {
            fs_util::atomic_write(&file, &now, "colors")?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_set_among_what_is_there() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir(dir.path().join("qt6ct")).expect("qt6ct");
        let conf = dir.path().join("qt6ct/qt6ct.conf");
        std::fs::write(
            &conf,
            "[Appearance]\ncolor_scheme_path=/old\nicon_theme=MoreWaita\n\n[Other]\nx=1\n",
        )
        .expect("write");
        write(dir.path(), &Scheme::DARK).expect("sync");
        write(dir.path(), &Scheme::DARK).expect("again");
        let text = std::fs::read_to_string(conf).expect("read");
        assert!(text.contains("icon_theme=MoreWaita\ncustom_palette=true\n\n[Other]\nx=1\n"));
        assert!(text.contains("qt6ct/colors/triton.conf"), "{text}");
        let kde = std::fs::read_to_string(dir.path().join("kdeglobals")).expect("kde");
        assert_eq!(kde.matches("[Colors:View]").count(), 1);
        assert_eq!(palette(&Scheme::DARK, false).split(", ").count(), 22);
    }

    #[test]
    fn kdeglobals_is_written_without_qt6ct() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), &Scheme::DARK).expect("sync");
        assert!(!dir.path().join("qt6ct").exists());
        let kde = std::fs::read_to_string(dir.path().join("kdeglobals")).expect("kde");
        assert!(kde.contains("[Colors:Window]"));
        assert!(kde.contains("[Colors:Selection]"));
    }
}
