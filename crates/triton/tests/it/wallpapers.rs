//! The wallpaper picker, driven at the `TritonShell` seam.

use std::path::{Path, PathBuf};

use triton::testing::{PanelCommand, PanelKind, SurfaceRole};
use triton::{BackendMode, ShellEvent, ShellMessage, TritonShell};
use triton_engine::{AppCommand, HeadlessSession, InputEvent, Key, Modifiers, ShellApp};

const PICKER: SurfaceRole = SurfaceRole::Panel(PanelKind::Wallpapers);

struct Rig {
    shell: TritonShell,
    session: HeadlessSession<ShellMessage>,
}

impl Rig {
    fn new() -> Self {
        Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: HeadlessSession::new((1920.0, 1080.0), 1.0),
        }
    }

    fn open(&mut self) {
        let event = ShellEvent::Panel {
            kind: PanelKind::Wallpapers,
            action: PanelCommand::Show,
            output: None,
        };
        for command in self.shell.handle_event(event, self.session.now()) {
            if let AppCommand::ScrollIntoViewAligned(_, key, align) = command {
                self.session.scroll_into_view_aligned(key, align);
            }
        }
    }

    fn press(&mut self, key: Key) {
        let (id, spec) = self
            .shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == PICKER)
            .expect("mounted");
        self.session
            .render_surface(&mut self.shell, id, spec.sizing);
        let messages = self.session.dispatch(&InputEvent::KeyDown {
            key,
            utf8: None,
            modifiers: Modifiers {
                ctrl: false,
                shift: false,
                alt: false,
                ..Modifiers::default()
            },
        });
        for message in messages {
            for command in self.shell.update(id, message, self.session.now()) {
                if let AppCommand::ScrollIntoViewAligned(_, key, align) = command {
                    self.session.scroll_into_view_aligned(key, align);
                }
            }
        }
        self.session
            .render_surface(&mut self.shell, id, spec.sizing);
    }

    fn set(&self) -> Option<&Path> {
        self.shell.state().wallpaper.default_path.as_deref()
    }

    fn sample(&self, at: usize) -> PathBuf {
        self.shell.state().wallpapers.images[at].path.clone()
    }
}

#[test]
fn browsing_previews_and_escape_puts_the_old_one_back() {
    let mut rig = Rig::new();
    let before = rig.set().map(Path::to_path_buf);
    let scheme = rig.shell.state().theme.scheme;
    rig.open();
    rig.press(Key::Right);
    assert_eq!(rig.set(), Some(rig.sample(1).as_path()));
    rig.press(Key::Escape);
    assert_eq!(rig.set(), before.as_deref());
    assert_eq!(rig.shell.state().theme.scheme, scheme);
}

#[test]
fn enter_keeps_the_previewed_one_and_the_next_opening_starts_on_it() {
    let mut rig = Rig::new();
    rig.open();
    rig.press(Key::Left);
    rig.press(Key::Enter);
    let last = rig.sample(rig.shell.state().wallpapers.images.len() - 1);
    assert_eq!(rig.set(), Some(last.as_path()));

    rig.open();
    rig.press(Key::Right);
    assert_eq!(
        rig.set(),
        Some(rig.sample(0).as_path()),
        "wraps from the last"
    );
    rig.press(Key::Escape);
    assert_eq!(rig.set(), Some(last.as_path()));
}

#[test]
fn a_long_shelf_scrolls_to_keep_the_selection_in_the_middle() {
    const WIDTH: u32 = 800;
    let mut rig = Rig::new();
    rig.session = HeadlessSession::new((WIDTH as f32, 600.0), 1.0);
    rig.open();
    for _ in 0..3 {
        rig.press(Key::Right);
    }
    // Let the picker finish coming in, then draw where it landed.
    rig.session.advance(std::time::Duration::from_secs(1));
    rig.press(Key::Char('x'));
    let tile = rig.session.hit_rect("wallpaper-3").expect("selected tile");
    let middle = tile.x + tile.w / 2.0;
    assert!((middle - WIDTH as f32 / 2.0).abs() < 2.0, "at {middle}");
}

#[test]
fn the_shelf_opens_on_the_wallpaper_in_use() {
    let mut rig = Rig::new();
    rig.session = HeadlessSession::new((800.0, 600.0), 1.0);
    rig.open();
    rig.press(Key::Left);
    rig.press(Key::Enter);

    let mut again = Rig::new();
    again.session = HeadlessSession::new((800.0, 600.0), 1.0);
    again.shell = rig.shell;
    again.open();
    again.press(Key::Char('x'));
    again.session.advance(std::time::Duration::from_secs(1));
    again.press(Key::Char('x'));
    let tile = again
        .session
        .hit_rect("wallpaper-6")
        .expect("the last tile");
    assert!(tile.x + tile.w <= 800.0, "{tile:?}");
}

#[test]
fn a_folder_is_walked_into_without_trying_it_on() {
    let mut rig = Rig::new();
    let before = rig.set().map(Path::to_path_buf);
    rig.open();
    let mut listed = rig.shell.state().wallpapers.clone();
    listed.path = PathBuf::from("/elsewhere");
    listed.folders = vec![PathBuf::from("/elsewhere/trip")];
    let now = rig.session.now();
    let _ = rig
        .shell
        .handle_event(ShellEvent::WallpapersScanned(listed), now);
    // The first picture is selected, past the folder; left of it is the folder.
    rig.press(Key::Left);
    assert_eq!(rig.set(), before.as_deref());
    rig.press(Key::Right);
    assert_eq!(rig.set(), Some(rig.sample(0).as_path()));
}
