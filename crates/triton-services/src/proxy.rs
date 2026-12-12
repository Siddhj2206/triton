//! The proxy, kept where GNOME keeps it (`org.gnome.system.proxy`), which
//! GLib applications and libproxy read.

use crate::gsettings;
use crate::model::{Proxy, ProxyMode};

const SCHEMA: &str = "org.gnome.system.proxy";
/// The protocols set by hand, by their child schema.
const KINDS: [&str; 4] = ["http", "https", "ftp", "socks"];

/// A `GVariant` string as `gsettings` prints it, unquoted.
fn unquote(text: &str) -> String {
    let inner = text
        .strip_prefix('\'')
        .and_then(|t| t.strip_suffix('\''))
        .or_else(|| text.strip_prefix('"').and_then(|t| t.strip_suffix('"')))
        .unwrap_or(text);
    let mut out = String::with_capacity(inner.len());
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A string as `GVariant` text.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The items of an `as` as `gsettings` prints it, such as `['a', 'b']`.
fn list(text: &str) -> Vec<String> {
    let inner = text
        .trim()
        .trim_start_matches("@as ")
        .trim_start_matches('[')
        .trim_end_matches(']');
    inner
        .split(',')
        .map(|item| unquote(item.trim()))
        .filter(|item| !item.is_empty())
        .collect()
}

/// `host:port` from a host and a port; just the host without a port.
fn joined(host: &str, port: &str) -> String {
    match (host, port.trim()) {
        ("", _) => String::new(),
        (host, "0" | "") => host.to_owned(),
        (host, port) => format!("{host}:{port}"),
    }
}

/// The host and port of `host:port`.
fn split(address: &str) -> (String, u16) {
    let address = address.trim();
    match address.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') || host.starts_with('[') => {
            (host.to_owned(), port.parse().unwrap_or(0))
        }
        _ => (address.to_owned(), 0),
    }
}

/// What `gsettings list-recursively` says.
fn parse(listing: &str) -> Proxy {
    let mut proxy = Proxy::default();
    let mut hosts: [(String, String); 4] = Default::default();
    for line in listing.lines() {
        let mut parts = line.splitn(3, ' ');
        let (Some(schema), Some(key), Some(value)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        match (schema.strip_prefix(SCHEMA), key) {
            (Some(""), "mode") => {
                proxy.mode = match unquote(value).as_str() {
                    "manual" => ProxyMode::Manual,
                    "auto" => ProxyMode::Auto,
                    _ => ProxyMode::None,
                };
            }
            (Some(""), "autoconfig-url") => proxy.url = unquote(value),
            (Some(""), "ignore-hosts") => proxy.ignore = list(value),
            (Some(child), "host" | "port") => {
                let child = child.trim_start_matches('.');
                if let Some(at) = KINDS.iter().position(|k| *k == child) {
                    if key == "host" {
                        hosts[at].0 = unquote(value);
                    } else {
                        hosts[at].1 = value.trim().to_owned();
                    }
                }
            }
            _ => {}
        }
    }
    let [http, https, ftp, socks] = hosts.map(|(host, port)| joined(&host, &port));
    Proxy {
        http,
        https,
        ftp,
        socks,
        ..proxy
    }
}

/// Each `gsettings set` that makes the settings say `proxy`.
fn writes(proxy: &Proxy) -> Vec<[String; 3]> {
    let mode = match proxy.mode {
        ProxyMode::None => "none",
        ProxyMode::Manual => "manual",
        ProxyMode::Auto => "auto",
    };
    let ignore: Vec<String> = proxy.ignore.iter().map(|h| quote(h.trim())).collect();
    let mut sets = vec![
        [SCHEMA.to_owned(), "mode".to_owned(), quote(mode)],
        [
            SCHEMA.to_owned(),
            "autoconfig-url".to_owned(),
            quote(proxy.url.trim()),
        ],
        [
            SCHEMA.to_owned(),
            "ignore-hosts".to_owned(),
            format!("[{}]", ignore.join(", ")),
        ],
    ];
    for (kind, address) in KINDS
        .iter()
        .zip([&proxy.http, &proxy.https, &proxy.ftp, &proxy.socks])
    {
        let (host, port) = split(address);
        let schema = format!("{SCHEMA}.{kind}");
        sets.push([schema.clone(), "host".to_owned(), quote(&host)]);
        sets.push([schema, "port".to_owned(), port.to_string()]);
    }
    sets
}

pub(crate) async fn read() -> std::io::Result<Proxy> {
    gsettings::list(SCHEMA).await.map(|l| parse(&l))
}

fn changes(old: &Proxy, new: &Proxy) -> impl Iterator<Item = [String; 3]> {
    writes(new)
        .into_iter()
        .zip(writes(old))
        .filter_map(|(new, old)| (new != old).then_some(new))
}

pub(crate) async fn write(old: &Proxy, proxy: &Proxy) -> std::io::Result<()> {
    for [schema, key, value] in changes(old, proxy) {
        gsettings::write(&schema, &key, &value).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LISTING: &str = "\
org.gnome.system.proxy autoconfig-url ''
org.gnome.system.proxy ignore-hosts ['localhost', '127.0.0.0/8', '::1']
org.gnome.system.proxy mode 'manual'
org.gnome.system.proxy use-same-proxy true
org.gnome.system.proxy.ftp host ''
org.gnome.system.proxy.ftp port 0
org.gnome.system.proxy.http host 'proxy.example.com'
org.gnome.system.proxy.http port 8080
org.gnome.system.proxy.https host 'it\\'s.example'
org.gnome.system.proxy.https port 0
org.gnome.system.proxy.socks host ''
org.gnome.system.proxy.socks port 0
";

    #[test]
    fn changes_only_the_edited_port() {
        let old = parse(LISTING);
        assert_eq!(changes(&old, &old).count(), 0);
        let mut new = old.clone();
        new.http = "proxy.example.com:9000".into();
        assert_eq!(
            changes(&old, &new).collect::<Vec<_>>(),
            [["org.gnome.system.proxy.http", "port", "9000"]]
        );
    }
    #[test]
    fn reads_what_gnome_keeps() {
        let proxy = parse(LISTING);
        assert_eq!(proxy.mode, ProxyMode::Manual);
        assert_eq!(proxy.http, "proxy.example.com:8080");
        assert_eq!(proxy.https, "it's.example", "no port, no colon");
        assert_eq!(proxy.socks, "");
        assert_eq!(proxy.ignore, ["localhost", "127.0.0.0/8", "::1"]);
    }

    #[test]
    fn what_is_written_reads_back() {
        let proxy = Proxy {
            mode: ProxyMode::Auto,
            url: "http://wpad/wpad.dat".to_owned(),
            http: "proxy:3128".to_owned(),
            https: String::new(),
            ftp: String::new(),
            socks: "[::1]:1080".to_owned(),
            ignore: vec!["localhost".to_owned(), "*.lan".to_owned()],
        };
        let listing: String = writes(&proxy)
            .iter()
            .map(|[schema, key, value]| format!("{schema} {key} {value}\n"))
            .collect();
        assert_eq!(parse(&listing), proxy);
        assert_eq!(
            parse("org.gnome.system.proxy ignore-hosts @as []").ignore,
            Vec::<String>::new()
        );
    }
}
