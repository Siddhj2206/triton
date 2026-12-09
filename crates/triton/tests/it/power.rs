//! The power menu, driven at the `TritonShell` seam: only a confirmed choice
//! reaches the session, and anything that ends it can be stopped first.

use triton::testing::{PanelCommand, PanelKind, PanelView, SurfaceRole};
use triton::{BackendMode, ShellEvent, ShellMessage, SurfaceId, TimerTag, TritonShell};
use triton_engine::{AppCommand, HeadlessSession, Key, Modifiers, ShellApp};
use triton_services::{Command, RestartInto, SessionAction};

/// What opening the menu reads: shutdown blockers, who else is signed in,
/// and where a restart can go.
const OPENING: [Command; 2] = [Command::Refresh, Command::ReadRestartTargets];

const ROLE: SurfaceRole = SurfaceRole::Panel(PanelKind::PowerMenu);

struct Rig {
    shell: TritonShell,
    session: HeadlessSession<ShellMessage>,
}

impl Rig {
    fn open() -> Self {
        let mut rig = Self {
            shell: TritonShell::new(BackendMode::Fake),
            session: HeadlessSession::new((1920.0, 1080.0), 1.0),
        };
        let now = rig.session.now();
        let _ = rig.shell.handle_event(
            ShellEvent::Panel {
                kind: PanelKind::PowerMenu,
                action: PanelCommand::Show,
                output: None,
            },
            now,
        );
        rig.render();
        rig
    }

    fn surface(&self) -> Option<SurfaceId> {
        self.shell
            .surfaces()
            .into_iter()
            .map(|(id, _)| id)
            .find(|id| id.role == ROLE)
    }

    fn render(&mut self) {
        if let Some(id) = self.surface() {
            let spec = self.shell.surfaces().into_iter().find(|(s, _)| *s == id);
            if let Some((_, spec)) = spec {
                self.session
                    .render_surface(&mut self.shell, id, spec.sizing);
            }
        }
    }

    /// A tap: down and up.
    fn press(&mut self, key: Key) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let mut commands = self.hold(key);
        let messages = self.session.send_key_up(key, Modifiers::default());
        commands.extend(self.deliver(messages));
        commands
    }

    /// Down only, held.
    fn hold(&mut self, key: Key) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let messages = self.session.send_key(key, None);
        self.deliver(messages)
    }

    fn deliver(&mut self, messages: Vec<ShellMessage>) -> Vec<AppCommand<SurfaceId, TimerTag>> {
        let mut commands = Vec::new();
        if let Some(id) = self.surface() {
            for message in messages {
                commands.extend(self.shell.update(id, message, self.session.now()));
            }
        }
        self.render();
        commands
    }

    fn elapse(&mut self) {
        let _ = self
            .shell
            .on_timer(TimerTag::PowerCountdown, self.session.now());
    }

    fn is_open(&self) -> bool {
        self.shell
            .state()
            .panel
            .as_ref()
            .is_some_and(triton::testing::Panel::is_open)
    }

    fn pending(&self) -> Option<SessionAction> {
        match &self.shell.state().panel.as_ref()?.view {
            PanelView::PowerMenu(view) => view.pending.map(|(action, _)| action),
            _ => None,
        }
    }
}

#[test]
fn shutting_down_waits_for_the_countdown() {
    let mut rig = Rig::open();
    rig.press(Key::Char('5'));
    assert_eq!(rig.pending(), None, "digits only move");
    let commands = rig.press(Key::Enter);
    assert!(commands.iter().any(|c| matches!(
        c,
        AppCommand::ScheduleTimer { tag, .. } if *tag == TimerTag::PowerCountdown
    )));
    assert_eq!(rig.pending(), Some(SessionAction::PowerOff));
    assert_eq!(rig.shell.sent_commands(), OPENING);
    rig.elapse();
    assert_eq!(
        rig.shell.sent_commands()[2..],
        [Command::Session(SessionAction::PowerOff)]
    );
    assert!(!rig.is_open());
}

#[test]
fn holding_shuts_down_without_the_countdown() {
    let mut rig = Rig::open();
    rig.press(Key::Char('5'));
    rig.hold(Key::Enter);
    // The key repeats while held; that is still the one hold.
    rig.hold(Key::Enter);
    assert_eq!(rig.pending(), None);
    rig.elapse();
    assert_eq!(
        rig.shell.sent_commands()[2..],
        [Command::Session(SessionAction::PowerOff)]
    );
    assert!(!rig.is_open());
}

#[test]
fn a_restart_can_go_to_another_system() {
    let mut rig = Rig::open();
    assert!(!rig.session.tree_json().contains("Restart into"));
    rig.press(Key::Char('4'));
    // This system, then firmware setup, then Windows.
    rig.press(Key::Down);
    rig.press(Key::Down);
    // Once the menu has come in.
    rig.session.advance(std::time::Duration::from_secs(1));
    rig.render();
    assert!(rig.session.tree_json().contains("Windows Boot Manager"));
    rig.press(Key::Enter);
    rig.elapse();
    assert_eq!(
        rig.shell.sent_commands()[2..],
        [Command::RestartInto(RestartInto::Efi("0002".to_owned()))]
    );
}

#[test]
fn any_key_stops_the_countdown() {
    let mut rig = Rig::open();
    rig.press(Key::Char('4'));
    rig.press(Key::Enter);
    rig.press(Key::Char('x'));
    assert_eq!(rig.pending(), None);
    assert!(rig.is_open());
    rig.elapse();
    assert_eq!(rig.shell.sent_commands(), OPENING);
    rig.press(Key::Escape);
    assert!(!rig.is_open());
}

#[test]
fn locking_needs_no_countdown() {
    let mut rig = Rig::open();
    rig.press(Key::Enter);
    assert_eq!(
        rig.shell.sent_commands()[2..],
        [Command::Session(SessionAction::Lock)]
    );
    assert!(!rig.is_open());
}

/// GNOME's Automatic Power Saver: held while the battery is low and not
/// charging, let go once it charges, and not at all when turned off.
#[test]
fn power_saver_is_held_while_the_battery_is_low() {
    use triton_services::{Battery, Event, Update};
    let mut shell = TritonShell::new(BackendMode::Fake);
    let now = std::time::Instant::now();
    let mut power = shell.state().system.power.clone();
    let mut reading = |shell: &mut TritonShell, percent: u8, charging: bool, held: bool| {
        power.battery = Some(Battery {
            percent,
            charging,
            seconds_left: None,
        });
        power.saver_held = held;
        let update = ShellEvent::Service(Event::Update(Update::Power(power.clone())));
        let _ = shell.handle_event(update, now);
    };
    let holds = |shell: &TritonShell| -> Vec<bool> {
        shell
            .sent_commands()
            .iter()
            .filter_map(|c| match c {
                Command::HoldPowerSaver(hold) => Some(*hold),
                _ => None,
            })
            .collect()
    };

    reading(&mut shell, 40, false, false);
    assert!(holds(&shell).is_empty(), "not low yet");
    reading(&mut shell, 19, false, false);
    assert_eq!(holds(&shell), [true]);
    reading(&mut shell, 18, false, false);
    assert_eq!(holds(&shell), [true], "asked once");
    reading(&mut shell, 18, false, true);
    reading(&mut shell, 18, true, true);
    assert_eq!(holds(&shell), [true, false], "let go on the charger");

    reading(&mut shell, 18, false, false);
    assert_eq!(holds(&shell), [true, false, true]);
    reading(&mut shell, 18, false, true);
    let id = shell.surfaces()[0].0;
    let off = triton::settings::SettingsMsg::LowBatterySaver(false);
    let _ = shell.update(id, ShellMessage::Settings(off), now);
    assert_eq!(holds(&shell), [true, false, true, false], "turned off");
}

#[test]
fn the_restart_targets_open_out_without_shifting_the_actions() {
    let mut rig = Rig::open();
    let rect_of = |rig: &Rig, name: &'static str| {
        rig.session.hit_rect(name).or_else(|| {
            let key = triton_engine::NodeKey::named(name);
            rig.session
                .frame()
                .nodes
                .iter()
                .find(|n| n.key == Some(key))
                .map(|n| n.rect)
        })
    };
    rig.session.advance(std::time::Duration::from_secs(1));
    rig.render();
    let before = rect_of(&rig, "power-actions").expect("the actions");
    assert!(
        rect_of(&rig, "power-into").is_none(),
        "targets stay hidden until Restart is focused"
    );
    rig.press(Key::Char('4'));
    let moving = rect_of(&rig, "power-actions").expect("the actions");
    rig.session.advance(std::time::Duration::from_secs(1));
    rig.render();
    let after = rect_of(&rig, "power-actions").expect("the actions");
    let targets = rect_of(&rig, "power-into").expect("the restart targets");
    assert!(
        (moving.y - before.y).abs() < 0.5 && (after.y - before.y).abs() < 0.5,
        "actions stay anchored: {}, {}, {}",
        before.y,
        moving.y,
        after.y
    );
    assert!(
        targets.y > after.y + after.h,
        "targets open below the actions: targets {} vs actions bottom {}",
        targets.y,
        after.y + after.h
    );
}
