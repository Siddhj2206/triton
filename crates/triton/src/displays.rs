//! The screens: what niri reports about each, what can be chosen for it, how
//! they sit beside each other, and the `output` blocks that keep it.

/// niri's fractional scales are multiples of 1/120.
pub const SCALE_UNIT: u32 = 120;

/// Smallest logical area a scale may leave, as niri judges it.
const MIN_LOGICAL_AREA: u64 = 800 * 480;

/// A resolution and a refresh rate in millihertz.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
}

impl Mode {
    pub fn size(self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// How the picture is turned, in niri's names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Transform {
    #[default]
    Normal,
    Rotate90,
    Rotate180,
    Rotate270,
    Flipped,
    Flipped90,
    Flipped180,
    Flipped270,
}

impl Transform {
    /// The turns GNOME offers; the mirrored ones are only ever kept.
    pub const OFFERED: [Self; 4] = [
        Self::Normal,
        Self::Rotate90,
        Self::Rotate270,
        Self::Rotate180,
    ];

    const ALL: [Self; 8] = [
        Self::Normal,
        Self::Rotate90,
        Self::Rotate180,
        Self::Rotate270,
        Self::Flipped,
        Self::Flipped90,
        Self::Flipped180,
        Self::Flipped270,
    ];

    /// From the config file's spelling.
    pub fn from_config(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.config() == text)
    }

    /// As the config file spells it.
    pub const fn config(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Rotate90 => "90",
            Self::Rotate180 => "180",
            Self::Rotate270 => "270",
            Self::Flipped => "flipped",
            Self::Flipped90 => "flipped-90",
            Self::Flipped180 => "flipped-180",
            Self::Flipped270 => "flipped-270",
        }
    }

    /// As niri's IPC spells it.
    pub const fn ipc(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Rotate90 => "90",
            Self::Rotate180 => "180",
            Self::Rotate270 => "270",
            Self::Flipped => "Flipped",
            Self::Flipped90 => "Flipped90",
            Self::Flipped180 => "Flipped180",
            Self::Flipped270 => "Flipped270",
        }
    }

    pub fn from_ipc(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|t| t.ipc() == name)
            .unwrap_or_default()
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Normal => "Landscape",
            Self::Rotate90 => "Portrait right",
            Self::Rotate180 => "Landscape (flipped)",
            Self::Rotate270 => "Portrait left",
            Self::Flipped => "Mirrored",
            Self::Flipped90 => "Mirrored, portrait right",
            Self::Flipped180 => "Mirrored, upside down",
            Self::Flipped270 => "Mirrored, portrait left",
        }
    }

    const fn is_sideways(self) -> bool {
        matches!(
            self,
            Self::Rotate90 | Self::Rotate270 | Self::Flipped90 | Self::Flipped270
        )
    }
}

/// Everything chosen for one screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Setup {
    pub on: bool,
    pub mode: Mode,
    /// In [`SCALE_UNIT`]ths.
    pub scale: u32,
    pub transform: Transform,
    /// Top left corner in the layout, in logical pixels.
    pub x: i32,
    pub y: i32,
    pub vrr: bool,
}

/// A connected screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Display {
    /// The connector, such as `eDP-1`.
    pub name: String,
    pub make: String,
    pub model: String,
    pub serial: Option<String>,
    pub modes: Vec<Mode>,
    pub vrr_supported: bool,
    pub setup: Setup,
}

/// A rectangle in the layout: x, y, width, height.
pub type Area = (i32, i32, i32, i32);

fn overlaps(a: Area, b: Area) -> bool {
    a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
}

pub fn scale_label(scale: u32) -> String {
    format!("{}%", (scale * 100 + SCALE_UNIT / 2) / SCALE_UNIT)
}

pub fn resolution_label((width, height): (u32, u32)) -> String {
    format!("{width} × {height}")
}

/// `90 Hz`, or `59.94 Hz` where the whole number would hide a difference.
pub fn refresh_label(refresh: u32, among: &[u32]) -> String {
    let whole = |r: u32| (r + 500) / 1000;
    if among
        .iter()
        .any(|&r| r != refresh && whole(r) == whole(refresh))
    {
        format!("{:.2} Hz", f64::from(refresh) / 1000.0)
    } else {
        format!("{} Hz", whole(refresh))
    }
}

impl Display {
    pub fn is_built_in(&self) -> bool {
        ["eDP", "LVDS", "DSI"]
            .iter()
            .any(|kind| self.name.starts_with(kind))
    }

    pub fn title(&self) -> String {
        if self.is_built_in() {
            "Built-in display".to_owned()
        } else if self.make == "Unknown" && self.model == "Unknown" {
            self.name.clone()
        } else {
            format!("{} {}", self.make, self.model)
        }
    }

    /// The name its `output` block goes by: the screen itself where it can be
    /// told apart, else the socket it is in.
    pub fn config_name(&self) -> String {
        match &self.serial {
            Some(serial) => format!("{} {} {serial}", self.make, self.model),
            None => self.name.clone(),
        }
    }

    /// Whether an `output` block of this name is about this screen, as niri
    /// reads it.
    fn answers_to(&self, name: &str) -> bool {
        let serial = self.serial.as_deref().unwrap_or("Unknown");
        name.eq_ignore_ascii_case(&self.name)
            || name.eq_ignore_ascii_case(&format!("{} {} {serial}", self.make, self.model))
    }

    /// Size in the layout; nothing while off.
    pub fn logical_size(&self) -> (i32, i32) {
        if !self.setup.on {
            return (0, 0);
        }
        let Mode {
            mut width,
            mut height,
            ..
        } = self.setup.mode;
        if self.setup.transform.is_sideways() {
            std::mem::swap(&mut width, &mut height);
        }
        let logical = |side: u32| {
            let scale = u64::from(self.setup.scale.max(1));
            ((u64::from(side) * u64::from(SCALE_UNIT) + scale / 2) / scale) as i32
        };
        (logical(width), logical(height))
    }

    pub fn area(&self) -> Area {
        let (w, h) = self.logical_size();
        (self.setup.x, self.setup.y, w, h)
    }

    /// Sizes worth offering, largest first.
    pub fn resolutions(&self) -> Vec<(u32, u32)> {
        let current = self.setup.mode.size();
        let mut all: Vec<_> = self
            .modes
            .iter()
            .map(|m| m.size())
            .filter(|&(w, h)| (w >= 1024 && h >= 720) || (w, h) == current)
            .collect();
        all.sort_unstable_by(|a, b| b.cmp(a));
        all.dedup();
        all
    }

    /// Refresh rates at the chosen size, fastest first.
    pub fn refresh_rates(&self) -> Vec<u32> {
        let size = self.setup.mode.size();
        let mut all: Vec<_> = self
            .modes
            .iter()
            .filter(|m| m.size() == size)
            .map(|m| m.refresh)
            .collect();
        all.sort_unstable_by(|a, b| b.cmp(a));
        all.dedup();
        all
    }

    /// Quarter steps that leave enough room, and whatever is set now.
    pub fn scales(&self) -> Vec<u32> {
        let Mode { width, height, .. } = self.setup.mode;
        let area = u64::from(width) * u64::from(height);
        let unit = u64::from(SCALE_UNIT);
        let mut all: Vec<u32> = (4..=16)
            .map(|quarters| quarters * SCALE_UNIT / 4)
            .filter(|&s| area * unit * unit >= MIN_LOGICAL_AREA * u64::from(s) * u64::from(s))
            .chain([self.setup.scale])
            .collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    /// The mode of `size` nearest the refresh rate now chosen.
    pub fn mode_at(&self, size: (u32, u32)) -> Option<Mode> {
        let wanted = self.setup.mode.refresh;
        self.modes
            .iter()
            .filter(|m| m.size() == size)
            .min_by_key(|m| m.refresh.abs_diff(wanted))
            .copied()
    }
}

/// Move the whole layout so that it starts at the origin.
pub fn normalize(displays: &mut [Display]) {
    let on = || displays.iter().filter(|d| d.setup.on);
    let Some(x) = on().map(|d| d.setup.x).min() else {
        return;
    };
    let Some(y) = on().map(|d| d.setup.y).min() else {
        return;
    };
    for display in displays.iter_mut().filter(|d| d.setup.on) {
        display.setup.x -= x;
        display.setup.y -= y;
    }
}

/// Change one screen and keep its neighbours against it: what lay beyond its
/// right or bottom edge moves by as much as that edge did. A screen turned on
/// goes to the right of the others.
pub fn change(displays: &mut [Display], index: usize, edit: impl FnOnce(&mut Setup)) {
    let Some(display) = displays.get_mut(index) else {
        return;
    };
    let was_on = display.setup.on;
    let (x, y, w, h) = display.area();
    edit(&mut display.setup);
    if !was_on && display.setup.on {
        let right = displays
            .iter()
            .enumerate()
            .filter(|(i, d)| *i != index && d.setup.on)
            .map(|(_, d)| (d.setup.x + d.logical_size().0, d.setup.y))
            .max();
        let (x, y) = right.unwrap_or_default();
        displays[index].setup.x = x;
        displays[index].setup.y = y;
    } else if was_on {
        let (new_w, new_h) = displays[index].logical_size();
        for (i, other) in displays.iter_mut().enumerate() {
            if i == index {
                continue;
            }
            if other.setup.x >= x + w {
                other.setup.x += new_w - w;
            }
            if other.setup.y >= y + h {
                other.setup.y += new_h - h;
            }
        }
    }
    normalize(displays);
}

/// Where along a neighbour's edge a screen of length `len` asked for at `at`
/// ends up: still touching, and lined up if it came close.
fn along(at: i32, len: i32, other: i32, other_len: i32, within: i32) -> i32 {
    let at = at.clamp(other - len + 1, other + other_len - 1);
    [
        other,
        other + other_len - len,
        other + (other_len - len) / 2,
    ]
    .into_iter()
    .filter(|line| line.abs_diff(at) <= within.unsigned_abs())
    .min_by_key(|line| line.abs_diff(at))
    .unwrap_or(at)
}

/// Put screen `index` as near `(x, y)` as it can go while sharing an edge with
/// another and covering none, lining up within `snap` pixels.
pub fn place(displays: &mut [Display], index: usize, x: i32, y: i32, snap: i32) {
    let Some(moved) = displays.get(index).filter(|d| d.setup.on) else {
        return;
    };
    let (w, h) = moved.logical_size();
    let others: Vec<Area> = displays
        .iter()
        .enumerate()
        .filter(|(i, d)| *i != index && d.setup.on)
        .map(|(_, d)| d.area())
        .collect();
    let best = others
        .iter()
        .flat_map(|&(ox, oy, ow, oh)| {
            let beside = along(y, h, oy, oh, snap);
            let stacked = along(x, w, ox, ow, snap);
            [
                (ox - w, beside),
                (ox + ow, beside),
                (stacked, oy - h),
                (stacked, oy + oh),
            ]
        })
        .filter(|&(cx, cy)| !others.iter().any(|&o| overlaps((cx, cy, w, h), o)))
        .min_by_key(|&(cx, cy)| {
            let (dx, dy) = (i64::from(cx - x), i64::from(cy - y));
            dx * dx + dy * dy
        });
    if let Some((x, y)) = best {
        displays[index].setup.x = x;
        displays[index].setup.y = y;
    }
}

// ── The config file ──────────────────────────────────────────────────────────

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

/// Two screens, for the headless runner and tests.
pub fn fake() -> Vec<Display> {
    let mode = |width, height, refresh| Mode {
        width,
        height,
        refresh,
    };
    let setup = |mode, scale, x| Setup {
        on: true,
        mode,
        scale,
        transform: Transform::Normal,
        x,
        y: 0,
        vrr: false,
    };
    vec![
        Display {
            name: "eDP-1".to_owned(),
            make: "Samsung Display Corp.".to_owned(),
            model: "0x4171".to_owned(),
            serial: None,
            modes: vec![
                mode(2880, 1800, 90_001),
                mode(2880, 1800, 60_001),
                mode(1920, 1200, 90_001),
                mode(1920, 1080, 60_000),
            ],
            vrr_supported: false,
            setup: setup(mode(2880, 1800, 90_001), 210, 0),
        },
        Display {
            name: "DP-1".to_owned(),
            make: "Dell Inc.".to_owned(),
            model: "U2720Q".to_owned(),
            serial: Some("7XK1Y".to_owned()),
            modes: vec![
                mode(3840, 2160, 60_000),
                mode(3840, 2160, 59_940),
                mode(2560, 1440, 59_951),
                mode(1920, 1080, 60_000),
            ],
            vrr_supported: true,
            setup: setup(mode(3840, 2160, 60_000), 180, 1646),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn areas(displays: &[Display]) -> Vec<Area> {
        displays.iter().map(Display::area).collect()
    }

    #[test]
    fn a_neighbour_stays_against_a_screen_that_changes_size() {
        let mut all = fake();
        assert_eq!(areas(&all)[0], (0, 0, 1646, 1029));
        change(&mut all, 0, |s| s.scale = 240);
        assert_eq!(areas(&all), [(0, 0, 1440, 900), (1440, 0, 2560, 1440)]);
        change(&mut all, 0, |s| s.on = false);
        assert_eq!(areas(&all)[1], (0, 0, 2560, 1440));
        change(&mut all, 0, |s| s.on = true);
        assert_eq!(areas(&all)[0], (2560, 0, 1440, 900));
    }

    #[test]
    fn a_dragged_screen_lands_against_another_and_lines_up() {
        let mut all = fake();
        // Roughly to the left, a little low: bottoms are close enough to meet.
        place(&mut all, 0, -1700, 420, 40);
        assert_eq!((all[0].setup.x, all[0].setup.y), (0, 411));
        // Dropped on top of the other, it goes above it instead.
        place(&mut all, 0, 2000, -900, 40);
        let (x, y, _, h) = all[0].area();
        assert_eq!((x, y + h), (2000, all[1].setup.y));
        normalize(&mut all);
        assert_eq!(all[0].setup.y, 0);
    }

    #[test]
    fn choices_follow_the_screen() {
        let all = fake();
        assert_eq!(
            all[0].resolutions(),
            [(2880, 1800), (1920, 1200), (1920, 1080)]
        );
        assert_eq!(all[0].refresh_rates(), [90_001, 60_001]);
        let rates = all[1].refresh_rates();
        assert_eq!(refresh_label(rates[0], &rates), "60.00 Hz");
        assert_eq!(refresh_label(rates[1], &rates), "59.94 Hz");
        assert_eq!(scale_label(210), "175%");
        assert_eq!(all[0].scales().first(), Some(&120));
        assert_eq!(all[0].scales().last(), Some(&420));
        assert_eq!(
            all[0].mode_at((1920, 1080)).map(|m| m.refresh),
            Some(60_000)
        );
    }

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
