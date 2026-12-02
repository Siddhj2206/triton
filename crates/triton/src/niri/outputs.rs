//! `triton/outputs.kdl`: the screens' `output` blocks, written for niri to
//! set them up when it starts.

use crate::displays::{Display, Mode, SCALE_UNIT};

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn block(display: &Display) -> String {
    let setup = display.setup;
    let Mode {
        width,
        height,
        refresh,
    } = setup.mode;
    let mut out = format!("output {} {{\n", quoted(&display.config_name()));
    if !setup.on {
        out.push_str("    off\n");
    }
    out.push_str(&format!(
        "    mode \"{width}x{height}@{}.{:03}\"\n",
        refresh / 1000,
        refresh % 1000
    ));
    out.push_str(&format!(
        "    scale {}\n",
        f64::from(setup.scale) / f64::from(SCALE_UNIT)
    ));
    out.push_str(&format!("    transform \"{}\"\n", setup.transform.config()));
    if setup.on {
        out.push_str(&format!("    position x={} y={}\n", setup.x, setup.y));
    }
    if setup.vrr {
        out.push_str("    variable-refresh-rate\n");
    }
    out.push_str("}\n");
    out
}

/// The blocks of a file this module wrote, each with the name it is for.
fn blocks(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut open: Option<(String, String)> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("output \"") {
            let name = rest.trim_end_matches(['{', ' ']).trim_end_matches('"');
            let name = name.replace("\\\"", "\"").replace("\\\\", "\\");
            open = Some((name, String::new()));
        }
        if let Some((_, body)) = &mut open {
            body.push_str(line);
            body.push('\n');
            if line == "}" {
                found.extend(open.take());
            }
        }
    }
    found
}

/// `outputs.kdl` for the screens connected now, keeping what `before` held for
/// those that are not.
pub fn render(header: &str, displays: &[Display], before: &str) -> String {
    let mut out = String::from(header);
    for (name, body) in blocks(before) {
        if !displays.iter().any(|d| d.answers_to(&name)) {
            out.push_str(&body);
        }
    }
    for display in displays {
        out.push_str(&block(display));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::displays::fake;

    #[test]
    fn the_file_keeps_screens_that_are_away() {
        let mut all = fake();
        let first = render("// header\n", &all, "");
        assert!(
            first.contains("output \"eDP-1\" {\n    mode \"2880x1800@90.001\"\n    scale 1.75")
        );
        assert!(first.contains("output \"Dell Inc. U2720Q 7XK1Y\" {"));
        let away = all.pop().into_iter().count();
        assert_eq!(away, 1);
        all[0].setup.scale = 240;
        let second = render("// header\n", &all, &first);
        assert!(second.contains("output \"Dell Inc. U2720Q 7XK1Y\" {"));
        assert!(second.contains("scale 2\n"));
        assert_eq!(second.matches("output \"eDP-1\"").count(), 1);
    }
}
