//! The machine's name and what it is (`systemd-hostnamed`): the name shown,
//! the model, and the firmware and kernel versions, as GNOME's About.

use tokio::sync::mpsc;
use tracing::{debug, warn};
use zbus::Connection;

use crate::dbus::{self, Changes};
use crate::model::{Command, Host, Update};
use crate::model::{Event, Failure};
use crate::runtime::{Shown, Sink};

const HOSTNAME: &str = "org.freedesktop.hostname1";
const PATH: &str = "/org/freedesktop/hostname1";

/// `start`: start hostnamed if it has exited, as it does when idle.
async fn read(conn: &Connection, start: bool) -> Option<Host> {
    let props = if start {
        dbus::get_all(conn, HOSTNAME, PATH, HOSTNAME).await
    } else {
        dbus::get_all_running(conn, HOSTNAME, PATH, HOSTNAME).await
    };
    let props = props
        .inspect_err(|err| debug!(%err, "hostnamed unavailable"))
        .ok()?;
    let text = |name| dbus::string(&props, name).filter(|s| !s.is_empty());
    let hostname = text("Hostname").unwrap_or_default();
    // Empty means fall back, as GNOME does.
    let name = text("PrettyHostname")
        .or_else(|| text("StaticHostname"))
        .unwrap_or_else(|| hostname.clone());
    let model = match (text("HardwareVendor"), text("HardwareModel")) {
        (Some(vendor), Some(model)) => Some(format!("{vendor} {model}")),
        _ => None,
    };
    let kernel = match (text("KernelName"), text("KernelRelease")) {
        (Some(name), Some(release)) => Some(format!("{name} {release}")),
        _ => None,
    };
    Some(Host {
        name,
        hostname,
        model,
        firmware: text("FirmwareVersion"),
        kernel,
        system: text("OperatingSystemPrettyName"),
    })
}

pub(crate) async fn device_name(conn: &Connection) -> Option<String> {
    read(conn, true)
        .await
        .map(|host| host.name)
        .filter(|name| !name.trim().is_empty())
}

/// GNOME's `pretty_hostname_to_static`: a valid host name is kept as it is;
/// anything else becomes lower-case letters, digits and single dashes.
pub(crate) fn static_name(pretty: &str) -> String {
    if valid_fqdn(pretty) {
        return pretty.to_owned();
    }
    let mut out = String::new();
    for c in pretty.chars().filter(|c| !matches!(c, '\'' | '’')) {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut out = out.trim_end_matches('-').to_owned();
    out.truncate(64);
    out.trim_end_matches('-').to_owned()
}

fn valid_fqdn(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
}

async fn rename(conn: &Connection, pretty: &str) -> zbus::Result<()> {
    // The last argument lets polkit ask.
    dbus::call::<_, ()>(
        conn,
        HOSTNAME,
        PATH,
        HOSTNAME,
        "SetPrettyHostname",
        &(pretty, true),
    )
    .await?;
    let fixed = static_name(pretty);
    dbus::call(
        conn,
        HOSTNAME,
        PATH,
        HOSTNAME,
        "SetStaticHostname",
        &(fixed, true),
    )
    .await
}

pub(crate) async fn run(conn: Connection, mut commands: mpsc::Receiver<Command>, sink: Sink) {
    let mut changes = match Changes::on_demand(&conn, HOSTNAME).await {
        Ok(changes) => changes,
        Err(err) => {
            warn!(%err, "cannot watch hostnamed");
            return;
        }
    };
    let mut shown = Shown::new(sink.clone(), Update::Host);
    shown.show(read(&conn, true).await);
    loop {
        let asked = tokio::select! {
            more = changes.next() => {
                if !more {
                    return;
                }
                false
            }
            command = commands.recv() => {
                let Some(command) = command else { return };
                let Command::SetDeviceName(name) = command else {
                    debug!(?command, "not a host command");
                    continue;
                };
                if let Err(err) = rename(&conn, name.trim()).await {
                    warn!(%err, "cannot rename the device");
                    sink.event(Event::Failed(Failure::DeviceName));
                }
                true
            }
        };
        // A change seen from hostnamed means it is running; reading it gone
        // keeps what it last said.
        match read(&conn, asked).await {
            Some(host) => shown.show(Some(host)),
            None if asked => shown.show(None),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pretty_name_becomes_a_host_name_as_gnome_makes_it() {
        assert_eq!(static_name("Sid's Zenbook"), "sids-zenbook");
        assert_eq!(static_name("  --Work  laptop!! "), "work-laptop");
        assert_eq!(static_name("box.example.org"), "box.example.org");
        assert_eq!(static_name("Zenbook"), "Zenbook", "already valid, kept");
    }
}
