//! The wallpaper picker, driven at the `TritonShell` seam.

use std::path::{Path, PathBuf};

use triton::{
    BackendMode, PanelCommand, PanelKind, ShellEvent, ShellMessage, SurfaceRole, TritonShell,
};
use triton_engine::{HeadlessSession, InputEvent, Key, ShellApp};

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
        let _ = self.shell.handle_event(event, self.session.now());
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
            ctrl: false,
            shift: false,
            alt: false,
            caps_lock: false,
        });
        for message in messages {
            let _ = self.shell.update(id, message, self.session.now());
        }
    }

    fn set(&self) -> Option<&Path> {
        self.shell.state().wallpaper.default_path.as_deref()
    }

    fn sample(&self, at: usize) -> PathBuf {
        self.shell.state().wallpapers[at].path.clone()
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
    let last = rig.sample(rig.shell.state().wallpapers.len() - 1);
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
