//! The Displays page's working copy: choices are staged here until applied.

use crate::displays::{Display, Transform, change, normalize, place};
use crate::settings::OpenList;
use triton_design::metric::settings as m;

/// Which list of choices is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Picker {
    Orientation,
    Resolution,
    Refresh,
    Scale,
}

/// How the layout is drawn: where its origin falls and how small.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fit {
    pub scale: f32,
    pub left: f32,
    pub top: f32,
}

impl Fit {
    /// Centre the screens in `width` × `height`, with room to drag around.
    pub fn new(displays: &[Display], width: f32, height: f32) -> Self {
        let areas = || displays.iter().filter(|d| d.setup.on).map(Display::area);
        let left = areas().map(|a| a.0).min().unwrap_or(0);
        let top = areas().map(|a| a.1).min().unwrap_or(0);
        let wide = areas().map(|a| a.0 + a.2).max().unwrap_or(1) - left;
        let tall = areas().map(|a| a.1 + a.3).max().unwrap_or(1) - top;
        let pad = 2.0 * m::ARRANGE_PAD;
        let scale = ((width - pad) / wide.max(1) as f32).min((height - pad) / tall.max(1) as f32);
        Self {
            scale,
            left: (width - wide as f32 * scale) / 2.0 - left as f32 * scale,
            top: (height - tall as f32 * scale) / 2.0 - top as f32 * scale,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DisplayMsg {
    Select(String),
    /// Show or hide a list of choices.
    Open(Picker),
    Enable(bool),
    Rotate(Transform),
    Resolution(u32, u32),
    Refresh(u32),
    Scale(u32),
    Vrr(bool),
    /// A screen in the arrangement was taken hold of.
    Grab(String, Fit),
    /// It is this far, on the page, from where it was taken.
    Drag(f32, f32),
    Drop,
    Apply,
    Cancel,
}

#[derive(Debug, Clone)]
struct Drag {
    from: Vec<Display>,
    index: usize,
    fit: Fit,
}

/// What has been chosen but not applied.
#[derive(Debug, Clone, Default)]
pub struct Draft {
    edits: Option<Vec<Display>>,
    selected: Option<String>,
    drag: Option<Drag>,
}

impl Draft {
    /// The screens as the page shows them.
    pub fn shown<'a>(&'a self, live: &'a [Display]) -> &'a [Display] {
        self.edits.as_deref().unwrap_or(live)
    }

    pub fn selected(&self, live: &[Display]) -> usize {
        self.shown(live)
            .iter()
            .position(|d| Some(&d.name) == self.selected.as_ref())
            .unwrap_or(0)
    }

    pub fn changed(&self) -> bool {
        self.edits.is_some()
    }

    /// The arrangement keeps its scale while something is dragged.
    pub fn fit(&self) -> Option<Fit> {
        self.drag.as_ref().map(|d| d.fit)
    }

    /// niri reported again: edits for screens that came or went are void.
    pub fn sync(&mut self, live: &[Display]) {
        let stale = self.edits.as_ref().is_some_and(|edits| {
            edits.len() != live.len()
                || edits.iter().zip(live).any(|(a, b)| a.name != b.name)
                || edits.as_slice() == live
        });
        if stale {
            self.edits = None;
            self.drag = None;
        }
    }

    fn edit(&mut self, live: &[Display], edit: impl FnOnce(&mut Vec<Display>, usize)) {
        let index = self.selected(live);
        let mut edits = self.edits.take().unwrap_or_else(|| live.to_vec());
        if index < edits.len() {
            edit(&mut edits, index);
        }
        self.edits = (edits.as_slice() != live).then_some(edits);
    }

    /// Take a choice; the screens to set up, if it applies them. `open` is
    /// the window's one open list.
    pub fn update(
        &mut self,
        msg: DisplayMsg,
        live: &[Display],
        open: &mut Option<OpenList>,
    ) -> Option<Vec<Display>> {
        match msg {
            DisplayMsg::Select(name) => {
                self.selected = Some(name);
                *open = None;
            }
            DisplayMsg::Open(picker) => {
                OpenList::toggle(open, OpenList::Display(picker));
            }
            DisplayMsg::Enable(on) => self.edit(live, |all, i| {
                // There is always somewhere left to see.
                let others = all
                    .iter()
                    .enumerate()
                    .any(|(other, d)| other != i && d.setup.on);
                if on || others {
                    change(all, i, |s| s.on = on);
                }
            }),
            DisplayMsg::Rotate(transform) => {
                *open = None;
                self.edit(live, |all, i| change(all, i, |s| s.transform = transform));
            }
            DisplayMsg::Resolution(width, height) => {
                *open = None;
                self.edit(live, |all, i| {
                    let Some(mode) = all[i].mode_at((width, height)) else {
                        return;
                    };
                    change(all, i, |s| s.mode = mode);
                    // A smaller picture may no longer bear the scale.
                    let scale = all[i].setup.scale;
                    let current = all[i].setup;
                    all[i].setup.scale = 0;
                    let offered: Vec<u32> =
                        all[i].scales().into_iter().filter(|&s| s > 0).collect();
                    all[i].setup = current;
                    let best = offered.iter().rev().find(|&&s| s <= scale).copied();
                    if let Some(best) = best.filter(|&s| s != scale) {
                        change(all, i, |setup| setup.scale = best);
                    }
                });
            }
            DisplayMsg::Refresh(refresh) => {
                *open = None;
                self.edit(live, |all, i| all[i].setup.mode.refresh = refresh);
            }
            DisplayMsg::Scale(scale) => {
                *open = None;
                self.edit(live, |all, i| change(all, i, |s| s.scale = scale));
            }
            DisplayMsg::Vrr(vrr) => self.edit(live, |all, i| all[i].setup.vrr = vrr),
            DisplayMsg::Grab(name, fit) => {
                self.selected = Some(name);
                *open = None;
                self.drag = Some(Drag {
                    from: self.shown(live).to_vec(),
                    index: self.selected(live),
                    fit,
                });
            }
            DisplayMsg::Drag(dx, dy) => {
                let Some(drag) = &self.drag else {
                    return None;
                };
                let mut moved = drag.from.clone();
                let from = drag.from.get(drag.index)?.setup;
                let in_layout = |px: f32| (px / drag.fit.scale).round() as i32;
                place(
                    &mut moved,
                    drag.index,
                    from.x + in_layout(dx),
                    from.y + in_layout(dy),
                    in_layout(m::SNAP),
                );
                self.edits = Some(moved);
            }
            DisplayMsg::Drop => {
                self.drag = None;
                self.edit(live, |all, _| normalize(all));
            }
            DisplayMsg::Apply => {
                *open = None;
                return self.edits.take();
            }
            DisplayMsg::Cancel => {
                *open = None;
                self.edits = None;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::displays::fake;

    #[test]
    fn choices_are_staged_until_applied_and_can_be_taken_back() {
        let live = fake();
        let mut draft = Draft::default();
        draft.update(DisplayMsg::Scale(240), &live, &mut None);
        assert!(draft.changed());
        assert_eq!(draft.shown(&live)[1].setup.x, 1440);
        // Back to what it was is not a change.
        draft.update(DisplayMsg::Scale(210), &live, &mut None);
        assert!(!draft.changed());
        draft.update(DisplayMsg::Enable(false), &live, &mut None);
        let applied = draft.update(DisplayMsg::Apply, &live, &mut None);
        assert!(applied.is_some_and(|d| !d[0].setup.on));
        assert!(!draft.changed());
    }

    #[test]
    fn the_last_screen_cannot_be_turned_off() {
        let live = vec![fake().remove(0)];
        let mut draft = Draft::default();
        draft.update(DisplayMsg::Enable(false), &live, &mut None);
        assert!(!draft.changed());
    }

    #[test]
    fn a_smaller_resolution_lowers_a_scale_it_cannot_bear() {
        let mut live = fake();
        live[0].setup.scale = 360;
        let mut draft = Draft::default();
        draft.update(DisplayMsg::Resolution(1920, 1080), &live, &mut None);
        assert_eq!(draft.shown(&live)[0].setup.scale, 270);
    }

    #[test]
    fn dragging_moves_a_screen_to_the_other_side() {
        let live = fake();
        let mut draft = Draft::default();
        let fit = Fit::new(&live, 700.0, 220.0);
        draft.update(DisplayMsg::Grab("eDP-1".to_owned(), fit), &live, &mut None);
        draft.update(DisplayMsg::Drag(4000.0 * fit.scale, 0.0), &live, &mut None);
        draft.update(DisplayMsg::Drop, &live, &mut None);
        let shown = draft.shown(&live);
        assert_eq!(shown[1].setup.x, 0);
        assert_eq!(shown[0].setup.x, 2560);
    }
}
