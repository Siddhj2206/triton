//! Printers, through CUPS: read with `lpstat`, in the C locale so that its
//! words parse, and changed through cups-pk-helper, which asks polkit, as
//! GNOME's Printers page and dux-shell do. A printer is added driverless
//! (IPP Everywhere), which is how GNOME adds a network printer it finds.

use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::mpsc;
use tokio::time::MissedTickBehavior;
use tracing::{debug, warn};
use zbus::Connection;

use crate::dbus;
use crate::model::{Command, FoundPrinter, PrintJob, Printer, PrinterState, Printers, Update};
use crate::model::{Event, Failure};
use crate::runtime::Sink;

const HELPER: &str = "org.opensuse.CupsPkHelper.Mechanism";
const HELPER_PATH: &str = "/";
/// How often the list is read again while it is on screen.
const EVERY: Duration = Duration::from_secs(3);
/// How long a search for printers listens.
const SEARCH_SECONDS: i32 = 10;
/// CUPS's own test page.
const TEST_PAGE: &str = "/usr/share/cups/data/testprint";

/// The CUPS tools used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CupsTools {
    pub lpstat: PathBuf,
    pub lp: PathBuf,
}

impl Default for CupsTools {
    fn default() -> Self {
        Self {
            lpstat: PathBuf::from("lpstat"),
            lp: PathBuf::from("lp"),
        }
    }
}

impl CupsTools {
    async fn lpstat(&self, args: &[&str]) -> Option<String> {
        let out = tokio::process::Command::new(&self.lpstat)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .args(args)
            .env("LC_ALL", "C")
            .output()
            .await
            .inspect_err(|err| debug!(%err, "no lpstat"))
            .ok()?;
        // With no printers it fails, and says so.
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// `None` while CUPS is not running.
    async fn read(&self) -> Option<Vec<Printer>> {
        let running = self.lpstat(&["-r"]).await?;
        if !running.contains("scheduler is running") {
            return None;
        }
        let (default, accepting, printers, jobs) = tokio::join!(
            self.lpstat(&["-d"]),
            self.lpstat(&["-a"]),
            self.lpstat(&["-l", "-p"]),
            self.lpstat(&["-o"])
        );
        Some(parse(
            &printers.unwrap_or_default(),
            &default.unwrap_or_default(),
            &accepting.unwrap_or_default(),
            &jobs.unwrap_or_default(),
        ))
    }

    async fn test_page(&self, printer: &str) -> bool {
        let status = tokio::process::Command::new(&self.lp)
            .kill_on_drop(true)
            .stdin(std::process::Stdio::null())
            .args(["-d", printer, "-t", "Test page", TEST_PAGE])
            .env("LC_ALL", "C")
            .output()
            .await;
        status.is_ok_and(|out| out.status.success())
    }
}

/// The list as `lpstat` gives it: `-l -p`, `-d`, `-a` and `-o`.
pub(crate) fn parse(printers: &str, default: &str, accepting: &str, jobs: &str) -> Vec<Printer> {
    let default = default
        .lines()
        .find_map(|l| l.strip_prefix("system default destination: "))
        .map(str::trim);
    let mut list: Vec<Printer> = Vec::new();
    let mut reason_next = false;
    for line in printers.lines() {
        if let Some(rest) = line.strip_prefix("printer ") {
            let Some((name, state)) = rest.split_once(' ') else {
                continue;
            };
            let state_word = if state.starts_with("disabled") {
                PrinterState::Stopped
            } else if state.starts_with("now printing") {
                PrinterState::Printing
            } else {
                PrinterState::Idle
            };
            reason_next = state_word == PrinterState::Stopped;
            list.push(Printer {
                name: name.to_owned(),
                description: String::new(),
                location: String::new(),
                state: state_word,
                reason: None,
                default: Some(name) == default,
                accepting: true,
                jobs: Vec::new(),
            });
            continue;
        }
        let Some(printer) = list.last_mut() else {
            continue;
        };
        let line = line.trim();
        if reason_next {
            reason_next = false;
            if !line.contains(':') && !line.is_empty() {
                printer.reason = Some(line.to_owned());
                continue;
            }
        }
        if let Some(text) = line.strip_prefix("Description: ") {
            printer.description = text.trim().to_owned();
        } else if let Some(text) = line.strip_prefix("Location: ") {
            printer.location = text.trim().to_owned();
        }
    }
    for line in accepting.lines() {
        if let Some((name, rest)) = line.split_once(' ')
            && rest.starts_with("not accepting")
            && let Some(printer) = list.iter_mut().find(|p| p.name == name)
        {
            printer.accepting = false;
        }
    }
    for line in jobs.lines() {
        let mut words = line.split_whitespace();
        let (Some(job), Some(owner), Some(size)) = (words.next(), words.next(), words.next())
        else {
            continue;
        };
        let Some((name, id)) = job.rsplit_once('-') else {
            continue;
        };
        let (Ok(id), Some(printer)) = (id.parse(), list.iter_mut().find(|p| p.name == name)) else {
            continue;
        };
        printer.jobs.push(PrintJob {
            id,
            owner: owner.to_owned(),
            size: size.parse().unwrap_or(0),
        });
    }
    list
}

/// What `DevicesGet` found that can be added without a driver.
pub(crate) fn found(devices: &std::collections::HashMap<String, String>) -> Vec<FoundPrinter> {
    let mut list: Vec<FoundPrinter> = Vec::new();
    for (key, uri) in devices {
        let Some(n) = key.strip_prefix("device-uri:") else {
            continue;
        };
        let driverless = ["ipp://", "ipps://", "dnssd://"]
            .iter()
            .any(|scheme| uri.starts_with(scheme));
        if !driverless {
            continue;
        }
        let field = |name: &str| devices.get(&format!("{name}:{n}")).cloned();
        let info = field("device-info").unwrap_or_else(|| uri.clone());
        let model = field("device-make-and-model").filter(|m| m != "Unknown");
        // One of each printer: the IPP address over the discovered one.
        if let Some(have) = list.iter_mut().find(|f| f.info == info) {
            if have.uri.starts_with("dnssd://") {
                have.uri.clone_from(uri);
            }
            continue;
        }
        list.push(FoundPrinter {
            uri: uri.clone(),
            info,
            model,
        });
    }
    list.sort_by(|a, b| a.info.cmp(&b.info));
    list
}

/// A CUPS name from what a printer calls itself: letters, digits, `-` and
/// `_`, as `lpadmin` takes.
pub(crate) fn queue_name(info: &str, taken: &[Printer]) -> String {
    let mut base: String = info
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    base = base.trim_matches('_').chars().take(100).collect();
    if base.is_empty() {
        base = "Printer".to_owned();
    }
    let mut name = base.clone();
    let mut n = 2;
    while taken.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
        name = format!("{base}_{n}");
        n += 1;
    }
    name
}

/// cups-pk-helper answers with an error, empty when it went well.
async fn helper<B>(conn: &Connection, method: &str, body: &B) -> bool
where
    B: serde::Serialize + zbus::zvariant::DynamicType,
{
    let said: zbus::Result<String> =
        dbus::call(conn, HELPER, HELPER_PATH, HELPER, method, body).await;
    match said {
        Ok(error) if error.is_empty() => true,
        Ok(error) => {
            warn!(method, %error, "CUPS refused");
            false
        }
        Err(err) => {
            warn!(method, %err, "cannot reach cups-pk-helper");
            false
        }
    }
}

pub(crate) async fn run(
    conn: Connection,
    tools: CupsTools,
    mut commands: mpsc::Receiver<Command>,
    sink: Sink,
) {
    let mut state = Printers::default();
    let mut watching = false;
    let mut known = tools.read().await;
    let publish = |state: &Printers, known: &Option<Vec<Printer>>| {
        let printers = known.as_ref().map(|list| Printers {
            list: list.clone(),
            ..state.clone()
        });
        sink.update(Update::Printers(printers));
    };
    publish(&state, &known);
    let mut tick = tokio::time::interval(EVERY);
    // Ticks missed while nobody watched are not owed.
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let (search_tx, mut search_rx) = mpsc::channel::<Vec<FoundPrinter>>(1);
    loop {
        tokio::select! {
            _ = tick.tick(), if watching => {}
            found = search_rx.recv() => {
                state.searching = false;
                state.found = found;
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                let done = match command {
                    Command::WatchPrinters(on) => {
                        // The list is read below: the next tick is a full
                        // period away.
                        if on && !watching {
                            tick.reset();
                        }
                        watching = on;
                        if !on {
                            state.found = None;
                        }
                        true
                    }
                    Command::FindPrinters => {
                        state.searching = true;
                        let (conn, found_tx) = (conn.clone(), search_tx.clone());
                        // Listening takes its time; the list goes on meanwhile.
                        tokio::spawn(async move {
                            let none: Vec<String> = Vec::new();
                            let body = (SEARCH_SECONDS, -1_i32, none.clone(), none);
                            let devices: zbus::Result<(String, std::collections::HashMap<String, String>)> =
                                dbus::call(&conn, HELPER, HELPER_PATH, HELPER, "DevicesGet", &body).await;
                            let list = match devices {
                                Ok((_, devices)) => found(&devices),
                                Err(err) => {
                                    warn!(%err, "cannot look for printers");
                                    Vec::new()
                                }
                            };
                            let _ = found_tx.send(list).await;
                        });
                        true
                    }
                    Command::AddPrinter { uri, info } => {
                        let taken = known.as_deref().unwrap_or_default();
                        let name = queue_name(&info, taken);
                        let body = (name.as_str(), uri.as_str(), "everywhere", info.as_str(), "");
                        let added = helper(&conn, "PrinterAdd", &body).await;
                        // A new queue starts stopped and refusing jobs.
                        added
                            && helper(&conn, "PrinterSetEnabled", &(name.as_str(), true)).await
                            && helper(&conn, "PrinterSetAcceptJobs", &(name.as_str(), true, "")).await
                    }
                    Command::RemovePrinter(name) => helper(&conn, "PrinterDelete", &(name,)).await,
                    Command::SetDefaultPrinter(name) => {
                        helper(&conn, "PrinterSetDefault", &(name,)).await
                    }
                    Command::PausePrinter(name, paused) => {
                        helper(&conn, "PrinterSetEnabled", &(name, !paused)).await
                    }
                    Command::CancelPrintJob(id) => {
                        let id = i32::try_from(id).unwrap_or(i32::MAX);
                        helper(&conn, "JobCancelPurge", &(id, false)).await
                    }
                    Command::PrintTestPage(name) => tools.test_page(&name).await,
                    other => {
                        debug!(?other, "not a printer command");
                        true
                    }
                };
                if !done {
                    sink.event(Event::Failed(Failure::Printer));
                }
            }
        }
        known = tools.read().await;
        publish(&state, &known);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRINTERS: &str = "printer Office is idle.  enabled since Mon 01 Dec 2026 10:00:00 AM
\tForm mounted:
\tDescription: HP LaserJet Pro
\tAlerts: none
\tLocation: Upstairs
printer Lab now printing Lab-12.  enabled since Mon 01 Dec 2026 10:00:00 AM
\tDescription: Lab printer
printer Old disabled since Mon 01 Dec 2026 10:00:00 AM -
\tPaused
\tDescription: The old one
";
    const ACCEPTING: &str = "Office accepting requests since Mon 01 Dec 2026
Lab accepting requests since Mon 01 Dec 2026
Old not accepting requests since Mon 01 Dec 2026 -
\tRejecting Jobs
";
    const JOBS: &str = "Lab-12                  sid            102400   Mon 01 Dec 2026 10:00:00 AM
Lab-13                  sid              2048   Mon 01 Dec 2026 10:01:00 AM
";

    #[test]
    fn lpstat_reads_as_printers_with_their_jobs() {
        let list = parse(
            PRINTERS,
            "system default destination: Office\n",
            ACCEPTING,
            JOBS,
        );
        assert_eq!(list.len(), 3);
        let office = &list[0];
        assert_eq!(office.description, "HP LaserJet Pro");
        assert_eq!(office.location, "Upstairs");
        assert!(office.default && office.accepting);
        assert_eq!(office.state, PrinterState::Idle);
        let lab = &list[1];
        assert_eq!(lab.state, PrinterState::Printing);
        assert_eq!(lab.jobs.iter().map(|j| j.id).collect::<Vec<_>>(), [12, 13]);
        assert_eq!(lab.jobs[0].size, 102_400);
        let old = &list[2];
        assert_eq!(old.state, PrinterState::Stopped);
        assert_eq!(old.reason.as_deref(), Some("Paused"));
        assert!(!old.accepting);

        assert!(parse("", "no system default destination\n", "", "").is_empty());
    }

    #[test]
    fn found_printers_are_driverless_and_listed_once() {
        let devices = [
            ("device-uri:1", "dnssd://Brother._ipp._tcp.local/?uuid=1"),
            ("device-info:1", "Brother HL"),
            ("device-uri:2", "ipp://brother.local:631/ipp/print"),
            ("device-info:2", "Brother HL"),
            ("device-make-and-model:2", "Brother HL-L2350DW"),
            ("device-uri:3", "usb://Canon/LBP?serial=1"),
            ("device-info:3", "Canon LBP"),
        ]
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .into_iter()
        .collect();
        let list = found(&devices);
        assert_eq!(list.len(), 1, "{list:?}");
        assert_eq!(list[0].uri, "ipp://brother.local:631/ipp/print");
    }

    #[test]
    fn a_queue_is_named_as_lpadmin_takes_it() {
        assert_eq!(
            queue_name("Brother HL-L2350DW (1)", &[]),
            "Brother_HL-L2350DW__1"
        );
        let taken = parse("printer Office is idle.\n", "", "", "");
        assert_eq!(queue_name("office", &taken), "office_2");
        assert_eq!(queue_name("Ünïcödé", &[]), "n_c_d");
    }
}
