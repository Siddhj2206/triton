//! Differential test of the retained [`LayoutTree`] against a fresh solve.
//!
//! The retained tree reuses Taffy nodes from one frame to the next, and Taffy
//! keeps per-node state (layout caches, the boxes it positioned) that a reused
//! node can carry into the next frame. When that state goes stale the shell
//! crashes inside a frame (`ce1a455`: a container emptied of children kept its
//! old positioned boxes). This test drives one retained tree through long runs
//! of random edits, the kind a view makes between frames, and checks every
//! frame against a tree laid out from nothing: neither may panic, and both must
//! place every node in the same spot.

use taffy::{Display, FlexDirection};
use triton_engine::TextEngine;
use triton_engine::draw::DrawList;
use triton_engine::ui::{LayoutTree, layout_and_paint};
use triton_engine::{
    BuiltFrame, Element, FontSpec, ImageId, ImageStore, ImageStyle, InteractionState, Rgba, box_,
    col, image, row, text,
};

/// Small deterministic generator (xorshift64*), so a failure names its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len() as u64) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Col,
    Row,
    Grid,
    Text,
    WrapText,
    Box,
    Image,
}

/// The shape of one element, kept between frames so each frame is a small
/// edit of the one before, the way views change.
#[derive(Clone, Debug)]
struct Spec {
    kind: Kind,
    absolute: bool,
    hidden: bool,
    flex_1: bool,
    wrap: bool,
    scroll: bool,
    size: Option<(f32, f32)>,
    max_w: Option<f32>,
    pad: f32,
    gap: f32,
    label: u32,
    children: Vec<Spec>,
}

const KINDS: [Kind; 7] = [
    Kind::Col,
    Kind::Row,
    Kind::Grid,
    Kind::Text,
    Kind::WrapText,
    Kind::Box,
    Kind::Image,
];

impl Spec {
    fn random(rng: &mut Rng, depth: u32) -> Self {
        let kind = if depth >= 4 {
            rng.pick(&[Kind::Text, Kind::WrapText, Kind::Box, Kind::Image])
        } else {
            rng.pick(&KINDS)
        };
        let mut spec = Self {
            kind,
            absolute: rng.chance(12),
            hidden: rng.chance(6),
            flex_1: rng.chance(25),
            wrap: rng.chance(15),
            scroll: rng.chance(8),
            size: rng
                .chance(40)
                .then(|| (rng.below(120) as f32, rng.below(80) as f32)),
            max_w: rng.chance(15).then(|| 20.0 + rng.below(200) as f32),
            pad: rng.pick(&[0.0, 4.0, 12.0]),
            gap: rng.pick(&[0.0, 2.0, 8.0]),
            label: rng.below(6) as u32,
            children: Vec::new(),
        };
        if spec.is_container() {
            let n = rng.below(5);
            spec.children = (0..n).map(|_| Self::random(rng, depth + 1)).collect();
        }
        spec
    }

    fn is_container(&self) -> bool {
        matches!(self.kind, Kind::Col | Kind::Row | Kind::Grid)
    }

    /// One random edit somewhere in this subtree.
    fn mutate(&mut self, rng: &mut Rng, depth: u32) {
        if self.is_container() && !self.children.is_empty() && rng.chance(60) {
            let i = rng.below(self.children.len() as u64) as usize;
            self.children[i].mutate(rng, depth + 1);
            return;
        }
        match rng.below(11) {
            // Change what this node is, keeping or dropping its children.
            0 => {
                self.kind = rng.pick(&KINDS);
                if !self.is_container() {
                    self.children.clear();
                }
            }
            // Empty it: the shape behind `ce1a455`.
            1 => self.children.clear(),
            2 if self.is_container() && depth < 4 => {
                let at = rng.below(self.children.len() as u64 + 1) as usize;
                self.children.insert(at, Self::random(rng, depth + 1));
            }
            3 if !self.children.is_empty() => {
                let at = rng.below(self.children.len() as u64) as usize;
                self.children.remove(at);
            }
            4 if self.children.len() > 1 => {
                let a = rng.below(self.children.len() as u64) as usize;
                let b = rng.below(self.children.len() as u64) as usize;
                self.children.swap(a, b);
            }
            5 => self.absolute = !self.absolute,
            6 => self.hidden = !self.hidden,
            7 => self.label = rng.below(6) as u32,
            8 => {
                self.size = rng
                    .chance(60)
                    .then(|| (rng.below(120) as f32, rng.below(80) as f32));
            }
            9 => {
                self.flex_1 = !self.flex_1;
                self.wrap = !self.wrap;
            }
            // Replace the whole subtree.
            _ => *self = Self::random(rng, depth),
        }
    }

    fn element(&self, path: &mut Vec<usize>) -> Element<()> {
        const WORDS: [&str; 6] = [
            "",
            "a",
            "Wi-Fi",
            "Do not disturb",
            "a fairly long label that has to wrap or be cut short",
            "12:45",
        ];
        let label = WORDS[self.label as usize];
        let mut e = match self.kind {
            Kind::Col | Kind::Grid => col(),
            Kind::Row => row(),
            Kind::Text => text(label, FontSpec::ui(13.0), Rgba::WHITE),
            Kind::WrapText => text(label, FontSpec::ui(13.0), Rgba::WHITE).text_wrap(),
            Kind::Box => box_().bg(Rgba::BLACK),
            Kind::Image => image(ImageId(1), ImageStyle::default()),
        };
        // Stable keys, so the rect comparison lines up node for node.
        e = e.id(format!("{path:?}").as_str());
        if let Some((w, h)) = self.size {
            e = e.size(w, h);
        }
        if let Some(w) = self.max_w {
            e = e.max_w(w);
        }
        if self.flex_1 {
            e = e.flex_1();
        }
        if self.absolute {
            e = e.absolute().inset_xy(self.pad, self.gap);
        }
        if self.is_container() {
            e = e.p(self.pad).gap(self.gap);
            if self.wrap {
                e = e.wrap();
            }
            if self.scroll {
                e = e.scroll_y();
            }
            for (i, child) in self.children.iter().enumerate() {
                path.push(i);
                e = e.child(child.element(path));
                path.pop();
            }
        }
        if self.kind == Kind::Grid {
            e.layout.display = Display::Grid;
        } else if self.kind == Kind::Row {
            e.layout.flex_direction = FlexDirection::Row;
        }
        if self.hidden {
            e.layout.display = Display::None;
        }
        e
    }
}

type Rects = Vec<(Option<u64>, [i32; 4])>;

fn rects(frame: &BuiltFrame<()>) -> Rects {
    frame
        .nodes
        .iter()
        .map(|n| {
            (
                n.key.map(|k| k.0),
                [
                    (n.rect.x * 100.0).round() as i32,
                    (n.rect.y * 100.0).round() as i32,
                    (n.rect.w * 100.0).round() as i32,
                    (n.rect.h * 100.0).round() as i32,
                ],
            )
        })
        .collect()
}

fn run(seed: u64, frames: usize) {
    let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    let mut te = TextEngine::new();
    let images = ImageStore::new();
    let interaction = InteractionState::default();
    let mut dl = DrawList::default();
    let mut retained = LayoutTree::new();
    let mut spec = Spec::random(&mut rng, 0);
    for frame in 0..frames {
        // A few edits per frame, now and then none (a paint-only frame).
        for _ in 0..rng.below(4) {
            spec.mutate(&mut rng, 0);
        }
        let avail = match rng.below(4) {
            0 => (Some(320.0), None),
            1 => (Some(320.0), Some(240.0)),
            2 => (None, None),
            _ => (Some(rng.below(400) as f32), Some(rng.below(300) as f32)),
        };
        let at = || format!("seed {seed}, frame {frame}, avail {avail:?}\n{spec:#?}");
        let tree = spec.element(&mut Vec::new());
        let kept = retained.layout_and_paint(
            tree,
            avail,
            &mut triton_engine::ViewContext {
                now: std::time::Instant::now(),
                logical_size: (
                    avail.0.unwrap_or_default() as u32,
                    avail.1.unwrap_or_default() as u32,
                ),
                scale: 1.25,
                interaction: &interaction,
                anim: &mut triton_engine::Animator::new(),
                text: &mut te,
                images: &images,
            },
            &mut dl,
        );
        let fresh = layout_and_paint(
            spec.element(&mut Vec::new()),
            avail,
            1.25,
            &interaction,
            &mut te,
            &images,
            &mut dl,
        );
        assert_eq!(kept.content_size, fresh.content_size, "{}", at());
        assert_eq!(rects(&kept), rects(&fresh), "{}", at());
    }
}

/// `TRITON_LAYOUT_SEEDS=5000 cargo test --release -p triton-engine --test
/// retained_layout_fuzz` soaks it for longer after a change to `ui/layout.rs`.
#[test]
fn retained_layout_survives_random_edits_and_matches_a_fresh_solve() {
    let seeds = std::env::var("TRITON_LAYOUT_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(150);
    for seed in 0..seeds {
        run(seed, 60);
    }
}
