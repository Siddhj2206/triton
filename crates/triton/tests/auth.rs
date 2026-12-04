//! The password prompt, driven at the `TritonShell` seam.

use std::time::Instant;

use triton::testing::{AuthMsg, KeyPress, PanelKind, SurfaceRole};
use triton::{BackendMode, ShellEvent, ShellMessage, SurfaceId, TritonShell};
use triton_engine::{Key, ShellApp};
use triton_services::{Command, Event, Secret, Update, fake};

fn asked() -> triton_services::PromptId {
    fake::auth_request().id
}

struct Rig {
    shell: TritonShell,
    now: Instant,
}

impl Rig {
    fn asked() -> Self {
        let mut shell = TritonShell::new(BackendMode::Fake);
        let now = Instant::now();
        let update = Update::Auth(Some(fake::auth_request()));
        let _ = shell.handle_event(ShellEvent::Service(Event::Update(update)), now);
        Self { shell, now }
    }

    fn id(&self) -> Option<SurfaceId> {
        self.shell
            .surfaces()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| id.role == SurfaceRole::Panel(PanelKind::Auth))
    }

    fn send(&mut self, msg: AuthMsg) {
        let id = self.id().expect("mounted");
        let _ = self.shell.update(id, ShellMessage::Auth(msg), self.now);
    }

    fn enter(&mut self, text: &str) {
        for c in text.chars() {
            self.send(AuthMsg::Key(KeyPress {
                key: Key::Char(c),
                utf8: Some(c.to_string()),
                ctrl: false,
                shift: false,
            }));
        }
        self.send(AuthMsg::Submit);
    }

    fn open(&self) -> bool {
        self.shell
            .state()
            .panel
            .as_ref()
            .is_some_and(triton::testing::Panel::is_open)
    }
}

#[test]
fn a_wrong_answer_stays_and_the_right_one_closes_without_cancelling() {
    let mut rig = Rig::asked();
    assert!(rig.open());
    rig.enter("wrong");
    assert!(rig.open());
    rig.enter("right");
    assert!(!rig.open());
    assert_eq!(
        rig.shell.sent_commands(),
        [
            Command::AuthRespond(asked(), Secret::new("wrong")),
            Command::AuthRespond(asked(), Secret::new("right")),
        ]
    );
}

#[test]
fn dismissing_the_card_refuses_the_request_once() {
    let mut rig = Rig::asked();
    rig.send(AuthMsg::Cancel);
    assert!(!rig.open());
    assert_eq!(rig.shell.sent_commands(), [Command::AuthCancel(asked())]);
}
