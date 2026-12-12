use super::*;
#[derive(Debug, Clone)]
pub(super) struct TitleTransition {
    initialized_at: Option<Instant>,
    current: Option<TitleSnapshot>,
    outgoing: Option<TitleSnapshot>,
    kind: TitleSwapKind,
    anim: Animated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TitleSnapshot {
    window_id: u64,
    app_id: Option<String>,
    name: String,
    document: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TitleSwapKind {
    /// The entire slot, including the divider, enters or exits.
    Slot,
    /// The window or application changes, leaving the divider in place.
    Window,
    /// Only the document changes.
    Document,
}

impl TitleTransition {
    pub(super) fn new(reduce_motion: bool, now: Instant) -> Self {
        Self {
            initialized_at: None,
            current: None,
            outgoing: None,
            kind: TitleSwapKind::Slot,
            anim: Animated::new(
                1.0,
                Motion::ENTER.or_reduced(reduce_motion),
                TITLE_EPSILON,
                now,
            ),
        }
    }

    pub(super) fn sync(
        &mut self,
        next: Option<TitleSnapshot>,
        reduce_motion: bool,
        now: Instant,
    ) -> bool {
        // Startup events can all arrive at the same timestamp.
        if self.initialized_at.is_none() || self.initialized_at == Some(now) {
            self.initialized_at = Some(now);
            self.current = next;
            self.outgoing = None;
            self.kind = TitleSwapKind::Slot;
            self.anim.snap(f32::from(self.current.is_some()), now);
            return false;
        }
        if self.current == next {
            return false;
        }

        self.kind = match (&self.current, &next) {
            (Some(old), Some(new))
                if old.window_id == new.window_id
                    && old.app_id == new.app_id
                    && old.name == new.name =>
            {
                TitleSwapKind::Document
            }
            (Some(_), Some(_)) => TitleSwapKind::Window,
            _ => TitleSwapKind::Slot,
        };
        self.outgoing = std::mem::replace(&mut self.current, next);
        self.set_reduce_motion(reduce_motion, now);
        let target = f32::from(self.current.is_some());
        self.anim.snap(1.0 - target, now);
        self.anim.set_target(target, now);
        true
    }

    pub(super) fn set_reduce_motion(&mut self, enabled: bool, now: Instant) {
        let motion = if self.kind == TitleSwapKind::Slot && self.current.is_none() {
            Motion::EXIT
        } else {
            Motion::ENTER
        };
        self.anim.set_motion(motion.or_reduced(enabled), now);
    }

    pub(super) fn is_settled(&self, now: Instant) -> bool {
        self.anim.is_settled(now)
    }
}

/// The window's application icon, or a generic one.
fn window_icon_by_app(app_id: Option<&str>, state: &ShellState) -> Element<ShellMessage> {
    let loaded = app_id
        .and_then(|id| apps::find_by_app_id(&state.apps, id))
        .and_then(|app| app.icon.clone())
        .and_then(|name| state.pictures.get(&PictureKey::Icon(name)));
    match loaded {
        Some(id) => image(id, ImageStyle::default())
            .size(SIZE.icon_m, SIZE.icon_m)
            .flex_shrink(0.0),
        None => icon(
            Icon::WebAsset,
            IconStyle::Filled,
            SIZE.icon_m,
            Rgba::from_color(state.theme.scheme.primary),
        ),
    }
}

/// The application's name and, when it says more, the window's title.
fn window_names(win: &crate::state::FocusedWindow, state: &ShellState) -> (String, String) {
    let app = win.app_id.as_deref().map(|id| {
        apps::find_by_app_id(&state.apps, id).map_or_else(|| id.to_owned(), |app| app.name.clone())
    });
    match app {
        Some(app) if app.eq_ignore_ascii_case(&win.title) => (app, String::new()),
        Some(app) => (app, win.title.clone()),
        None => (win.title.clone(), String::new()),
    }
}

pub(super) fn title_snapshot(state: &ShellState, output_name: &str) -> Option<TitleSnapshot> {
    let win = titled_window(state, output_name)?;
    let (name, document) = window_names(&win, state);
    (!name.is_empty()).then_some(TitleSnapshot {
        window_id: win.id,
        app_id: win.app_id,
        name,
        document,
    })
}

fn title_content(
    snapshot: &TitleSnapshot,
    state: &ShellState,
    document: Option<Element<ShellMessage>>,
) -> Element<ShellMessage> {
    row()
        .gap(metric::bar::TITLE_GAP)
        .items_center()
        .child(window_icon_by_app(snapshot.app_id.as_deref(), state))
        .child(text(
            snapshot.name.clone(),
            TypeStyle::LABEL_L,
            Rgba::from_color(state.theme.scheme.on_surface),
        ))
        .child_opt(document)
}

fn title_doc(document: &str, room: f32, theme: &Theme) -> Option<Element<ShellMessage>> {
    (!document.is_empty() && room > 0.0).then(|| {
        box_().max_w(room).child(
            text(
                document.to_owned(),
                TypeStyle::BODY_S,
                Rgba::from_color(theme.scheme.on_surface_variant),
            )
            .text_overflow(TextOverflow::Fade(metric::bar::TITLE_FADE as u16)),
        )
    })
}

fn title_transform(opacity: f32, slide: f32, reduce_motion: bool) -> SubtreeTransform {
    SubtreeTransform {
        translate_y: if reduce_motion {
            0.0
        } else {
            slide * (1.0 - opacity)
        },
        opacity,
        ..SubtreeTransform::IDENTITY
    }
}

/// Keep the divider and application identity in place when only the document changes.
pub(super) fn view_focused_title(
    title_state: Option<&TitleTransition>,
    output_name: &str,
    state: &ShellState,
    room: f32,
    now: Instant,
    reduce_motion: bool,
) -> Option<Element<ShellMessage>> {
    let theme = &state.theme;
    let key = NodeKey::named(&format!("bar-title-{output_name}"));
    let with_divider = |title| {
        row()
            .gap(metric::bar::TITLE_PAD)
            .px(metric::bar::TITLE_PAD)
            .items_center()
            .child(
                divider(Orientation::Vertical, DividerStyle::OnGlass, theme)
                    .h(metric::bar::DIVIDER),
            )
            .child(title)
    };
    let doc = |snapshot: &TitleSnapshot| title_doc(&snapshot.document, room, theme);
    let content = |snapshot| title_content(snapshot, state, doc(snapshot));
    let Some(transition) = title_state.filter(|ts| ts.initialized_at.is_some()) else {
        let current = title_snapshot(state, output_name)?;
        return Some(with_divider(content(&current).id(key)));
    };

    let p = transition.anim.value(now).clamp(0.0, 1.0);
    let Some(cur) = &transition.current else {
        let old = transition.outgoing.as_ref()?;
        if transition.is_settled(now) && p <= TITLE_EPSILON {
            return None;
        }
        return Some(
            box_().w(0.0).h(metric::bar::ITEM).items_center().child(
                with_divider(content(old).id(key))
                    .absolute()
                    .inset_xy(0.0, 0.0)
                    .h(metric::bar::ITEM)
                    .transform(title_transform(p, -TITLE_SLIDE_PX, reduce_motion)),
            ),
        );
    };

    let animating = !transition.is_settled(now) && p < 1.0 - TITLE_EPSILON;
    let incoming = if animating {
        title_transform(p, TITLE_SLIDE_PX, reduce_motion)
    } else {
        SubtreeTransform::IDENTITY
    };
    let outgoing = title_transform(1.0 - p, -TITLE_SLIDE_PX, reduce_motion);
    let overlay = |el: Element<ShellMessage>| el.absolute().inset_xy(0.0, 0.0).transform(outgoing);
    let old = transition.outgoing.as_ref().filter(|_| animating);
    Some(match transition.kind {
        TitleSwapKind::Slot => with_divider(content(cur).id(key)).transform(incoming),
        TitleSwapKind::Window => with_divider(
            box_()
                .id(key)
                .items_center()
                .child(content(cur).transform(incoming))
                .child_opt(old.map(|snapshot| overlay(content(snapshot)))),
        ),
        TitleSwapKind::Document => {
            let next_doc = doc(cur);
            let prev_doc = old.and_then(doc);
            let document = (next_doc.is_some() || prev_doc.is_some()).then(|| {
                let slot = box_()
                    .id(NodeKey::named(&format!("bar-title-doc-{output_name}")))
                    .items_center();
                if let Some(next) = next_doc {
                    slot.child(next.transform(incoming))
                        .child_opt(prev_doc.map(overlay))
                } else {
                    slot.w(0.0).h(metric::bar::ITEM).child(overlay(
                        row()
                            .h(metric::bar::ITEM)
                            .items_center()
                            .child_opt(prev_doc),
                    ))
                }
            });
            with_divider(title_content(cur, state, document).id(key))
        }
    })
}
