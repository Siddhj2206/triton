//! Notifications, driven at the `TritonShell` seam: what arrives shows up,
//! and what the user does with it reaches the sender.

use triton::testing::{PanelKind, SurfaceRole, TOAST_TIMEOUT};
use triton::{BackendMode, IpcCommand, ShellEvent, ShellMessage, SurfaceId, TimerTag, TritonShell};
use triton_engine::{HeadlessSession, InputEvent, Key, ShellApp};
use triton_services::{CloseReason, Command, Event, fake};

const CENTER: SurfaceRole = SurfaceRole::Popout;

struct Rig {
    shell: TritonShell,
    session: HeadlessSession<ShellMessage>,
}

impl Rig {
    /// A shell that was just sent the fake notification `id`.
    fn notified(id: u32) -> Self {
        let mut rig = Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: HeadlessSession::new((1920.0, 1080.0), 1.0),
        };
        rig.notify(id);
        rig
    }

    /// What was sent, leaving out the sounds the notes play.
    fn sent(&self) -> Vec<Command> {
        let sound = |c: &&Command| matches!(c, Command::PlaySound { .. });
        let sent = self.shell.sent_commands().iter();
        sent.filter(|c| !sound(c)).cloned().collect()
    }

    fn notify(&mut self, id: u32) {
        let note = fake::notifications()
            .into_iter()
            .find(|n| n.id == id)
            .expect("a sample");
        let event = ShellEvent::Service(Event::Notified(Box::new(note)));
        let _ = self.shell.handle_event(event, self.session.now());
    }

    fn surface(&self, role: SurfaceRole) -> Option<SurfaceId> {
        self.shell
            .surfaces()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| id.role == role)
    }

    fn render(&mut self, role: SurfaceRole) -> SurfaceId {
        let (id, spec) = self
            .shell
            .surfaces()
            .into_iter()
            .find(|(id, _)| id.role == role)
            .expect("mounted");
        self.session
            .render_surface(&mut self.shell, id, spec.sizing);
        id
    }

    fn deliver(&mut self, id: SurfaceId, messages: Vec<ShellMessage>) {
        for message in messages {
            let _ = self.shell.update(id, message, self.session.now());
        }
    }

    fn tap(&mut self, role: SurfaceRole, key: &str) {
        let id = self.render(role);
        // Let it finish arriving, so it is where it is drawn.
        self.session.advance(TOAST_TIMEOUT / 8);
        self.render(role);
        let messages = self.session.tap_key(key).expect(key);
        self.deliver(id, messages);
    }

    /// Move the pointer onto a toast, or off every toast.
    fn hover(&mut self, key: &str, on: bool) {
        let id = self.render(SurfaceRole::Toasts);
        self.session.advance(TOAST_TIMEOUT / 8);
        self.render(SurfaceRole::Toasts);
        let messages = if on {
            self.session.hover_key(key).expect(key)
        } else {
            self.session
                .dispatch(&InputEvent::PointerMove { x: 0.0, y: 0.0 })
        };
        self.deliver(id, messages);
    }

    /// Let `for_` pass and fire the toast timer.
    fn wait(&mut self, for_: std::time::Duration) {
        self.session.advance(for_);
        let _ = self.shell.on_timer(TimerTag::Toasts, self.session.now());
    }

    fn toasts_up(&mut self) -> bool {
        // Twice: once to time out, once to drop what has left.
        self.wait(TOAST_TIMEOUT / 6);
        self.surface(SurfaceRole::Toasts).is_some()
    }

    fn msg(&mut self, command: IpcCommand) {
        let (reply, _) = std::sync::mpsc::channel();
        let event = ShellEvent::Ipc { command, reply };
        let _ = self.shell.handle_event(event, self.session.now());
    }
}

#[test]
fn a_toast_leaves_on_its_own_unless_hovered() {
    let mut rig = Rig::notified(1);
    rig.hover("note-1", true);
    rig.wait(TOAST_TIMEOUT * 3);
    assert!(rig.toasts_up(), "held while hovered");
    rig.hover("note-1", false);
    rig.wait(TOAST_TIMEOUT);
    assert!(!rig.toasts_up());
    assert_eq!(rig.shell.state().status().unread_notifications, 1, "kept");
}

#[test]
fn an_action_reaches_the_sender_and_finishes_it() {
    let mut rig = Rig::notified(4);
    let id = rig.render(SurfaceRole::Toasts);
    rig.deliver(
        id,
        vec![ShellMessage::Notify(triton::testing::NotifyMsg::Act(
            4,
            "open".to_owned(),
        ))],
    );
    assert!(
        rig.sent().is_empty(),
        "it waits for a token to send ahead of the action"
    );
    let now = rig.session.now();
    let _ = rig
        .shell
        .on_activation_token(4, Some("token".to_owned()), now);
    assert_eq!(
        rig.sent(),
        [
            Command::ActivationToken(4, "token".to_owned()),
            Command::InvokeAction(4, "open".to_owned()),
            Command::CloseNotification(4, CloseReason::Dismissed),
        ]
    );
}

#[test]
fn a_typed_reply_is_sent_with_enter() {
    let mut rig = Rig::notified(4);
    rig.tap(SurfaceRole::Toasts, "note-reply-4");
    let id = rig.render(SurfaceRole::Toasts);
    for (key, utf8) in [
        (Key::Char('o'), Some("o")),
        (Key::Char('k'), Some("k")),
        (Key::Enter, None),
    ] {
        let messages = rig.session.send_key(key, utf8);
        rig.deliver(id, messages);
        if rig.surface(SurfaceRole::Toasts).is_some() {
            rig.render(SurfaceRole::Toasts);
        }
    }
    assert_eq!(
        rig.sent().first(),
        Some(&Command::ReplyToNotification(4, "ok".to_owned()))
    );
}

#[test]
fn the_center_takes_over_from_the_toasts_and_dismisses_by_key() {
    let mut rig = Rig::notified(1);
    // A reply field that has not been clicked leaves the keys alone.
    rig.notify(4);
    rig.msg(IpcCommand::Panel {
        panel: PanelKind::Notifications,
        action: triton::testing::PanelCommand::Show,
        output: None,
    });
    assert!(!rig.toasts_up());
    assert_eq!(rig.shell.state().status().unread_notifications, 0);

    let id = rig.render(CENTER);
    for key in [Key::Down, Key::Down, Key::Delete] {
        let messages = rig.session.send_key(key, None);
        rig.deliver(id, messages);
        rig.render(CENTER);
    }
    assert_eq!(
        rig.sent(),
        [Command::CloseNotification(1, CloseReason::Dismissed)]
    );
    assert_eq!(rig.shell.state().inbox.history().count(), 1);
}

#[test]
fn do_not_disturb_keeps_all_but_critical_off_screen() {
    let mut rig = Rig::notified(1);
    rig.msg(IpcCommand::Dnd {
        action: triton::testing::SwitchCommand::On,
    });
    rig.wait(TOAST_TIMEOUT);
    assert!(!rig.toasts_up());
    rig.notify(2);
    assert!(rig.surface(SurfaceRole::Toasts).is_none());
    rig.notify(5);
    assert!(rig.surface(SurfaceRole::Toasts).is_some());
    assert!(rig.shell.state().status().do_not_disturb);
}

#[test]
fn a_new_notification_sounds_unless_do_not_disturb_keeps_it_quiet() {
    use triton::sounds::Sound;
    let mut rig = Rig::notified(1);
    assert_eq!(rig.shell.sounds_played(), [Sound::Notification]);
    rig.msg(IpcCommand::Dnd {
        action: triton::testing::SwitchCommand::On,
    });
    rig.notify(2);
    assert_eq!(rig.shell.sounds_played().len(), 1, "quiet while on");
    rig.notify(5);
    assert_eq!(rig.shell.sounds_played().last(), Some(&Sound::Urgent));
}

fn window(id: u64, urgent: bool, focused: bool) -> triton::state::WindowInfo {
    triton::state::WindowInfo {
        id,
        title: "Build log".to_owned(),
        app_id: Some("org.gnome.Ptyxis".to_owned()),
        workspace_id: Some(1),
        is_focused: focused,
        is_urgent: urgent,
        is_floating: false,
        covers_bar: true,
        focused_at: 0,
    }
}

#[test]
fn a_window_asking_for_attention_is_ready_until_looked_at() {
    let mut rig = Rig::notified(1);
    let now = rig.session.now();
    let windows = |w| ShellEvent::WindowsUpdated(vec![w]);
    let _ = rig.shell.handle_event(windows(window(9, true, false)), now);
    let note = rig
        .shell
        .state()
        .inbox
        .history()
        .find(|e| e.note.body.contains("is ready"))
        .map(|e| (e.note.id, e.note.body.clone()))
        .expect("a note");
    assert_eq!(note.1, "“Build log” is ready");
    // Still asking: no second note.
    let _ = rig.shell.handle_event(windows(window(9, true, false)), now);
    let asking = |rig: &Rig| {
        rig.shell
            .state()
            .inbox
            .history()
            .filter(|e| e.note.body.contains("is ready"))
            .count()
    };
    assert_eq!(asking(&rig), 1);
    // Clicked, it brings the window up, and the service never hears of it.
    let _ = rig.shell.update(
        rig.surface(SurfaceRole::Toasts).expect("toasts"),
        ShellMessage::Notify(triton::testing::NotifyMsg::Activate(note.0)),
        now,
    );
    assert_eq!(
        rig.shell.sent_actions().last(),
        Some(&triton::testing::NiriAction::FocusWindow(9))
    );
    assert!(
        !rig.shell
            .sent_commands()
            .iter()
            .any(|c| matches!(c, Command::CloseNotification(id, _) if *id == note.0))
    );
    // Asking again after being looked at, and then focused: gone.
    let _ = rig.shell.handle_event(windows(window(9, false, true)), now);
    let _ = rig.shell.handle_event(windows(window(9, true, false)), now);
    assert_eq!(asking(&rig), 1);
    let _ = rig.shell.handle_event(windows(window(9, false, true)), now);
    assert_eq!(asking(&rig), 0);
}

#[test]
fn an_app_turned_off_from_the_centre_goes_and_stays_quiet() {
    let mut rig = Rig::notified(1);
    let mut geary = rig
        .shell
        .state()
        .notice_apps
        .get("Geary")
        .cloned()
        .expect("seen");
    geary.enabled = false;
    let id = rig.surface(SurfaceRole::Toasts).expect("toasts");
    let _ = rig.shell.update(
        id,
        ShellMessage::Notify(triton::testing::NotifyMsg::AppChoice(geary)),
        rig.session.now(),
    );
    assert_eq!(rig.shell.state().inbox.history().count(), 0);
    rig.notify(2);
    assert_eq!(rig.shell.state().inbox.history().count(), 0);
}

#[test]
fn an_app_can_be_made_urgent_or_left_out_of_the_list() {
    let mut rig = Rig::notified(1);
    let mut geary = rig
        .shell
        .state()
        .notice_apps
        .get("Geary")
        .cloned()
        .expect("seen");
    geary.urgency = Some(triton_services::Urgency::Critical);
    geary.history = false;
    let id = rig.surface(SurfaceRole::Toasts).expect("toasts");
    let _ = rig.shell.update(
        id,
        ShellMessage::Notify(triton::testing::NotifyMsg::AppChoice(geary)),
        rig.session.now(),
    );
    rig.notify(2);
    let entry = rig.shell.state().inbox.get(2).expect("shown");
    assert_eq!(entry.note.urgency, triton_services::Urgency::Critical);
    assert!(entry.note.transient);
}

#[test]
fn a_toast_moved_down_by_a_newer_one_slides_there() {
    use triton_engine::NodeKey;
    let top = |rig: &Rig| {
        let key = NodeKey::named("note-1");
        let node = rig
            .session
            .frame()
            .nodes
            .iter()
            .find(|n| n.key == Some(key));
        node.expect("note-1 drawn").rect.y
    };
    let mut rig = Rig::notified(1);
    rig.render(SurfaceRole::Toasts);
    rig.session.advance(std::time::Duration::from_secs(1));
    rig.render(SurfaceRole::Toasts);
    let before = top(&rig);

    rig.notify(2);
    rig.render(SurfaceRole::Toasts);
    let moving = top(&rig);
    rig.session.advance(std::time::Duration::from_secs(1));
    rig.render(SurfaceRole::Toasts);
    let after = top(&rig);
    assert!(after > before + 40.0, "laid out under the newer one");
    assert!(
        moving < after - 20.0,
        "it starts from where it was, {moving} vs {after}"
    );
}

#[test]
fn the_center_holds_still_under_the_pointer_while_notes_arrive() {
    let mut rig = Rig::notified(1);
    rig.notify(4);
    rig.msg(IpcCommand::Panel {
        panel: PanelKind::Notifications,
        action: triton::testing::PanelCommand::Show,
        output: None,
    });
    let id = rig.render(CENTER);
    rig.session.advance(TOAST_TIMEOUT / 4);
    rig.render(CENTER);
    let messages = rig.session.hover_key("notes-panel").expect("panel");
    rig.deliver(id, messages);
    rig.render(CENTER);
    let place = |rig: &Rig, key: &str| {
        let key = triton_engine::NodeKey::named(key);
        rig.session.frame().node_by_key(key).map(|n| n.rect)
    };
    // A group is found by its heading.
    let heading = |rig: &Rig, app: &str| {
        rig.session
            .frame()
            .nodes
            .iter()
            .find(|n| matches!(&n.kind, triton_engine::ui::NodeKind::Text(t) if t == app))
            .map(|n| n.rect)
    };
    let before = heading(&rig, "Geary").expect("Geary listed");

    // A note from an application not yet listed would go on top.
    rig.notify(5);
    rig.session.advance(TOAST_TIMEOUT / 4);
    rig.render(CENTER);
    assert_eq!(heading(&rig, "Geary"), Some(before));
    assert!(heading(&rig, "System").is_none());
    assert!(place(&rig, "notes-new").is_some());

    // Asked for, it comes in.
    let messages = rig.session.tap_key("notes-new").expect("new");
    rig.deliver(id, messages);
    rig.session.advance(TOAST_TIMEOUT / 4);
    rig.render(CENTER);
    assert!(heading(&rig, "System").is_some());
    assert!(place(&rig, "notes-new").is_none());
}
