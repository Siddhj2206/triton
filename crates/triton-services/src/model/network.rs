//! Network selection, address validation and sharing.

use super::*;

impl WifiShare {
    /// The `WIFI:` text phones read from a QR code.
    pub fn qr_text(&self) -> String {
        let escape = |text: &str| {
            text.chars().fold(String::new(), |mut out, c| {
                if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                    out.push('\\');
                }
                out.push(c);
                out
            })
        };
        let password = self
            .password
            .as_ref()
            .map_or_else(String::new, |p| format!("P:{};", escape(p.expose())));
        format!("WIFI:T:{};S:{};{password};", self.kind, escape(&self.ssid))
    }
}

impl LinkSettings {
    /// What is wrong with it, if it cannot be saved as it is.
    pub fn problem(&self) -> Option<IpProblem> {
        self.ipv4
            .problem(Family::V4)
            .or_else(|| self.ipv6.problem(Family::V6))
    }
}

fn is_ip(text: &str, family: Family) -> bool {
    match family {
        Family::V4 => text.parse::<std::net::Ipv4Addr>().is_ok(),
        Family::V6 => text.parse::<std::net::Ipv6Addr>().is_ok(),
    }
}

impl IpConfig {
    /// What is wrong with it, if anything.
    pub fn problem(&self, family: Family) -> Option<IpProblem> {
        let bits = match family {
            Family::V4 => 32,
            Family::V6 => 128,
        };
        if self.method == IpMethod::Manual {
            let (address, prefix) = self.address.split_once('/').unwrap_or((&self.address, ""));
            let prefix_ok = prefix
                .trim()
                .parse::<u8>()
                .is_ok_and(|p| (1..=bits).contains(&p));
            if !is_ip(address.trim(), family) || !prefix_ok {
                return Some(IpProblem::Address(family));
            }
            let gateway = self.gateway.trim();
            if !gateway.is_empty() && !is_ip(gateway, family) {
                return Some(IpProblem::Gateway(family));
            }
        }
        if self.method != IpMethod::Disabled && self.dns.iter().any(|d| !is_ip(d, family)) {
            return Some(IpProblem::NameServer(family));
        }
        None
    }
}

impl Network {
    /// The Wi-Fi network currently connected or connecting.
    pub fn active_wifi(&self) -> Option<&AccessPoint> {
        self.access_points
            .iter()
            .find(|ap| ap.state != LinkState::Idle)
    }

    /// `true` when any link carries traffic.
    pub fn online(&self) -> bool {
        self.wired_connected
            || self
                .access_points
                .iter()
                .any(|ap| ap.state == LinkState::Connected)
    }

    /// Order networks the way they are listed.
    pub fn sort(&mut self) {
        self.access_points.sort_by(|a, b| {
            (b.state != LinkState::Idle)
                .cmp(&(a.state != LinkState::Idle))
                .then(b.saved.cmp(&a.saved))
                .then(b.strength.cmp(&a.strength))
                .then_with(|| a.ssid.cmp(&b.ssid))
        });
    }
}
