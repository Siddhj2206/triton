use super::*;
pub(super) type RawIsland = (Element<ShellMessage>, NodeKey, f32);

pub(super) struct RawParts {
    pub(super) left: Option<RawIsland>,
    pub(super) centre: Vec<RawIsland>,
    pub(super) pivot: Option<usize>,
    pub(super) right: Option<RawIsland>,
}

impl RawParts {
    /// Which halves of an output `screen` wide the corners and the centre
    /// overrun.
    pub(super) fn over(&self, screen: f32, frame_extra_w: f32) -> Side {
        let gap = metric::bar::ISLAND_GAP;
        let corner = |el: &Option<RawIsland>| {
            el.as_ref()
                .map_or(0.0, |(_, _, w)| w + frame_extra_w + metric::bar::SIDE + gap)
        };
        let left = corner(&self.left);
        let right = corner(&self.right);
        let widths: Vec<f32> = self
            .centre
            .iter()
            .map(|(_, _, w)| w + frame_extra_w)
            .collect();
        let run = |w: &[f32]| w.iter().map(|w| w + gap).sum::<f32>();
        let half = screen * 0.5;
        let (left, right) = match self.pivot.and_then(|at| Some((at, *widths.get(at)?))) {
            Some((at, pivot)) => {
                let middle = pivot * 0.5;
                (
                    left + run(&widths[..at]) + middle,
                    right + run(&widths[at + 1..]) + middle,
                )
            }
            None => {
                let middle = run(&widths) * 0.5;
                (left + middle, right + middle)
            }
        };
        Side::of(left > half, right > half)
    }
}

/// The bar's pieces, ready to be placed.
pub(super) struct Parts {
    pub(super) left: Option<Element<ShellMessage>>,
    /// The centre's islands, in order.
    pub(super) centre: Vec<Element<ShellMessage>>,
    /// The clock's place among them, which keeps the middle of the screen.
    pub(super) pivot: Option<usize>,
    pub(super) right: Option<Element<ShellMessage>>,
}

/// A half of the bar, either, or both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Side {
    Neither,
    Left,
    Right,
    Both,
}

impl Side {
    const fn of(left: bool, right: bool) -> Self {
        match (left, right) {
            (false, false) => Self::Neither,
            (true, false) => Self::Left,
            (false, true) => Self::Right,
            (true, true) => Self::Both,
        }
    }

    const fn meets(self, other: Self) -> bool {
        match (self, other) {
            (Self::Neither, _) | (_, Self::Neither) => false,
            (Self::Both, _) | (_, Self::Both) => true,
            (a, b) => matches!(
                (a, b),
                (Self::Left, Self::Left) | (Self::Right, Self::Right)
            ),
        }
    }

    /// The half `item` takes room from: its corner's, or in the centre the
    /// clock's side it sits on; the clock itself, or a centre without one,
    /// takes from both.
    pub(super) fn holding(item: BarItem, layout: &BarLayout) -> Self {
        match layout.section_of(item) {
            None => Self::Neither,
            Some(Section::Left) => Self::Left,
            Some(Section::Right) => Self::Right,
            Some(Section::Centre) => {
                let centre = layout.section(Section::Centre);
                let at = |i: BarItem| centre.iter().position(|c| *c == i);
                match (at(item), at(BarItem::Clock)) {
                    (Some(i), Some(clock)) if i < clock => Self::Left,
                    (Some(i), Some(clock)) if i > clock => Self::Right,
                    _ => Self::Both,
                }
            }
        }
    }
}

/// How much detail the bar keeps, from all of it down.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fit {
    /// How wide the focused window's document may be; none at zero.
    pub(super) title: f32,
    pub(super) date: bool,
    pub(super) figure: bool,
    pub(super) weather: bool,
    pub(super) media: PillDetail,
}

impl Fit {
    pub(super) const FULL: Self = Self {
        title: metric::bar::TITLE_MAX,
        date: true,
        figure: true,
        weather: true,
        media: PillDetail::Full,
    };

    /// The next thing to give up from the side `over` that has run out of
    /// room: the title, the player, the date, the battery figure, the weather.
    pub(super) fn smaller(self, over: Side, layout: &BarLayout) -> Option<Self> {
        let on = |item: BarItem| Side::holding(item, layout).meets(over);
        if self.title > 0.0 && on(BarItem::Title) {
            let title = if self.title > metric::bar::TITLE_MAX * 0.5 {
                metric::bar::TITLE_MAX * 0.5
            } else {
                0.0
            };
            return Some(Self { title, ..self });
        }
        if on(BarItem::Media) {
            match self.media {
                PillDetail::Full => {
                    return Some(Self {
                        media: PillDetail::NoArtist,
                        ..self
                    });
                }
                PillDetail::NoArtist => {
                    return Some(Self {
                        media: PillDetail::Compact,
                        ..self
                    });
                }
                PillDetail::Compact => {}
            }
        }
        if self.date && on(BarItem::Clock) {
            return Some(Self {
                date: false,
                ..self
            });
        }
        if self.figure && on(BarItem::Status) {
            return Some(Self {
                figure: false,
                ..self
            });
        }
        if self.weather && on(BarItem::Weather) {
            return Some(Self {
                weather: false,
                ..self
            });
        }
        None
    }
}

/// How an island the bar has not drawn before comes in.
#[derive(Debug, Clone, Copy)]
pub(super) enum Arriving {
    /// With the bar, which has its own way in.
    Shown,
    /// Onto a bar already up: it fades in.
    Fade,
}

/// `cluster` in a box whose width springs to the cluster's, so an island
/// grows and shrinks as a chip comes and goes instead of jumping, with how far
/// the island is in.
pub(super) fn settle(
    cluster: Element<ShellMessage>,
    width: f32,
    key: NodeKey,
    section: Section,
    arriving: Arriving,
    ctx: &mut ViewContext<'_>,
) -> (Element<ShellMessage>, f32) {
    let drawn = ctx
        .anim
        .spring_px(key.child("width"), width, Spring::SPATIAL);
    let from = match arriving {
        Arriving::Shown => 1.0,
        Arriving::Fade => 0.0,
    };
    let shown = ctx
        .anim
        .animate_from(key.child("in"), from, 1.0, Motion::ENTER);
    let held = row()
        .w(drawn)
        .flex_shrink(0.0)
        .items_center()
        .clip()
        .child(cluster.flex_shrink(0.0));
    let held = match section {
        Section::Left => held,
        Section::Centre => held.justify_center(),
        Section::Right => held.justify_end(),
    };
    (held, shown)
}

pub(super) fn width_of(element: &Element<ShellMessage>, ctx: &mut ViewContext<'_>) -> f32 {
    measure_tree(element, (None, None), ctx.text).0
}

/// The centre's islands. With the clock among them it keeps the exact middle
/// and the rest grow out from it, so it stays put whatever comes and goes;
/// without, they are centred together.
pub(super) fn centre_row(
    mut islands: Vec<Element<ShellMessage>>,
    pivot: Option<usize>,
    gap: f32,
) -> Element<ShellMessage> {
    let Some(at) = pivot else {
        return row()
            .w_full()
            .items_center()
            .justify_center()
            .gap(gap)
            .children(islands);
    };
    let after = islands.split_off(at + 1);
    let clock = islands.pop();
    row()
        .w_full()
        .items_center()
        .child(
            row()
                .flex_1()
                .min_w(0.0)
                .justify_end()
                .gap(gap)
                .children(islands),
        )
        .child_opt(clock.map(|c| c.flex_shrink(0.0).m(Edges::new(0.0, gap, 0.0, gap))))
        .child(row().flex_1().min_w(0.0).gap(gap).children(after))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything `over` gives up, in turn.
    fn giving_up(over: Side) -> Vec<Fit> {
        let layout = BarLayout::default();
        std::iter::successors(Some(Fit::FULL), |fit| fit.smaller(over, &layout))
            .skip(1)
            .collect()
    }

    #[test]
    fn a_crowded_left_keeps_the_right_whole() {
        let steps = giving_up(Side::Left);
        let last = steps.last().expect("gives something up");
        assert!(last.figure && last.weather, "the right keeps its own");
        assert!(!last.date, "the clock is on both sides");
        assert_eq!(last.title, 0.0);
        assert_eq!(last.media, PillDetail::Compact);
        // The title goes before the player, and the player before the date.
        assert!(steps[0].title < metric::bar::TITLE_MAX && steps[0].media == PillDetail::Full);
        let player = steps.iter().position(|f| f.media != PillDetail::Full);
        let date = steps.iter().position(|f| !f.date);
        assert!(player < date);
    }

    #[test]
    fn a_crowded_right_keeps_the_title_and_player() {
        let last = *giving_up(Side::Right).last().expect("gives something up");
        assert_eq!(last.title, metric::bar::TITLE_MAX);
        assert_eq!(last.media, PillDetail::Full);
        assert!(!last.date && !last.figure && !last.weather);
    }
}
