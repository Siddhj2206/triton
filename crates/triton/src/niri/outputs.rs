//! `triton/outputs.kdl`: the screens' `output` blocks, written for niri to
//! set them up when it starts.

use kdl::KdlDocument;
use tracing::warn;

use super::files::{node_block, quoted};
use crate::displays::{Display, Mode, SCALE_UNIT};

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

/// The `output` blocks of `text`, each with the name it is for. A file
/// niri could not read either keeps nothing.
fn blocks(text: &str) -> Vec<(String, String)> {
    let doc = match KdlDocument::parse_v1(text) {
        Ok(doc) => doc,
        Err(err) => {
            warn!(%err, "outputs.kdl does not parse; the screens that are away are forgotten");
            return Vec::new();
        }
    };
    doc.nodes()
        .iter()
        .filter(|node| node.name().value() == "output")
        .filter_map(|node| {
            let name = node.entries().iter().find(|e| e.name().is_none())?;
            Some((name.value().as_string()?.to_owned(), node_block(node, 0)))
        })
        .collect()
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

    #[test]
    fn a_block_indented_by_hand_is_kept_for_a_screen_that_is_away() {
        let mut all = fake();
        let before = "  output \"HDMI-A-1\" {\n\tmode \"1920x1080@60.000\"\n\
                      \tscale 1.5 ; position x=0 y=-1080; }\n";
        let after = render("", &all, before);
        assert!(
            after.contains(
                "output \"HDMI-A-1\" {\n    mode \"1920x1080@60.000\"\n    scale 1.5\n    \
                 position x=0 y=-1080\n}\n"
            ),
            "{after}"
        );
        // A kept block reads back as itself.
        assert_eq!(render("", &all, &after), after);
        // Plugged in again, the screen gets a block of its own instead.
        all.push(Display {
            name: "HDMI-A-1".to_owned(),
            serial: None,
            ..all[1].clone()
        });
        let again = render("", &all, &after);
        assert_eq!(again.matches("output \"HDMI-A-1\"").count(), 1);
        assert!(!again.contains("y=-1080"), "{again}");
    }
}
