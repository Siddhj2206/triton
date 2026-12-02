//! A connection's addressing and data limit, read from and written to
//! `NetworkManager`'s settings as GNOME's connection editor does: save the
//! connection, then reapply it to its device without dropping it.

use std::collections::HashMap;

use zbus::{Connection, ObjectPath, OwnedVariant, Variant};

use crate::dbus::{self, Props};
use crate::model::{IpConfig, IpMethod, LinkSettings, Metered};

const SERVICE: &str = "org.freedesktop.NetworkManager";
const SETTINGS_CONNECTION: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const DEVICE: &str = "org.freedesktop.NetworkManager.Device";
pub(crate) const IP4_CONFIG: &str = "org.freedesktop.NetworkManager.IP4Config";
pub(crate) const IP6_CONFIG: &str = "org.freedesktop.NetworkManager.IP6Config";

/// What `GetSettings` answers: setting name to its properties.
pub(crate) type SettingsMap = HashMap<String, HashMap<String, OwnedVariant>>;

/// The settings that hold secrets `GetSettings` leaves out.
const SECRET_SETTINGS: [&str; 2] = ["802-11-wireless-security", "802-1x"];

// `NM_METERED_*`.
const METERED_YES: i32 = 1;
const METERED_NO: i32 = 2;

fn owned<'a>(value: impl Into<Variant<'a>>) -> OwnedVariant {
    value
        .into()
        .try_to_owned()
        .expect("plain values hold no file descriptors")
}

fn text(props: &HashMap<String, OwnedVariant>, key: &str) -> String {
    dbus::string(props, key).unwrap_or_default()
}

/// The `address/prefix` pairs of an `address-data` or `AddressData` list.
pub(crate) fn addresses(props: &Props, key: &str) -> Vec<String> {
    let Some(Ok(list)) = props.get(key).map(OwnedVariant::try_clone) else {
        return Vec::new();
    };
    let Ok(list) = Vec::<HashMap<String, OwnedVariant>>::try_from(list) else {
        return Vec::new();
    };
    list.iter()
        .filter_map(|entry| {
            let address = dbus::string(entry, "address")?;
            let prefix = dbus::unsigned(entry, "prefix")?;
            Some(format!("{address}/{prefix}"))
        })
        .collect()
}

fn strings(props: &Props, key: &str) -> Vec<String> {
    props
        .get(key)
        .and_then(|v| v.try_clone().ok())
        .and_then(|v| Vec::<String>::try_from(v).ok())
        .unwrap_or_default()
}

fn ip_config(props: Option<&HashMap<String, OwnedVariant>>) -> IpConfig {
    let Some(props) = props else {
        return IpConfig::default();
    };
    let method = match text(props, "method").as_str() {
        "manual" => IpMethod::Manual,
        "disabled" | "ignore" => IpMethod::Disabled,
        _ => IpMethod::Auto,
    };
    IpConfig {
        method,
        address: addresses(props, "address-data")
            .into_iter()
            .next()
            .unwrap_or_default(),
        gateway: text(props, "gateway"),
        dns: strings(props, "dns-data"),
        auto_dns: !dbus::boolean(props, "ignore-auto-dns"),
    }
}

/// What a saved connection says about itself.
pub(crate) fn read(settings: &SettingsMap) -> LinkSettings {
    let metered = settings
        .get("connection")
        .and_then(|c| c.get("metered"))
        .and_then(|v| v.downcast_ref::<i32>().ok());
    LinkSettings {
        metered: match metered {
            Some(METERED_YES) => Metered::Yes,
            Some(METERED_NO) => Metered::No,
            _ => Metered::Auto,
        },
        ipv4: ip_config(settings.get("ipv4")),
        ipv6: ip_config(settings.get("ipv6")),
    }
}

fn write_ip(props: &mut HashMap<String, OwnedVariant>, config: &IpConfig, v6: bool) {
    let method = match (config.method, v6) {
        (IpMethod::Auto, _) => "auto",
        (IpMethod::Manual, _) => "manual",
        (IpMethod::Disabled, false) => "disabled",
        (IpMethod::Disabled, true) => "disabled",
    };
    // The older spellings would be read alongside the new ones.
    for old in ["addresses", "dns", "gateway", "address-data", "dns-data"] {
        props.remove(old);
    }
    props.insert("method".to_owned(), owned(method));
    if config.method == IpMethod::Manual
        && let Some((address, prefix)) = config.address.split_once('/')
        && let Ok(prefix) = prefix.trim().parse::<u32>()
    {
        let entry = HashMap::from([
            ("address".to_owned(), owned(address.trim().to_owned())),
            ("prefix".to_owned(), owned(prefix)),
        ]);
        props.insert("address-data".to_owned(), owned(vec![entry]));
        let gateway = config.gateway.trim();
        if !gateway.is_empty() {
            props.insert("gateway".to_owned(), owned(gateway.to_owned()));
        }
    }
    if config.method != IpMethod::Disabled {
        props.insert("dns-data".to_owned(), owned(config.dns.clone()));
        props.insert("ignore-auto-dns".to_owned(), owned(!config.auto_dns));
    } else {
        props.remove("ignore-auto-dns");
    }
}

/// `settings` changed to say what `wanted` does, leaving the rest alone.
pub(crate) fn write(settings: &mut SettingsMap, wanted: &LinkSettings) {
    let metered = match wanted.metered {
        Metered::Auto => 0_i32,
        Metered::Yes => METERED_YES,
        Metered::No => METERED_NO,
    };
    settings
        .entry("connection".to_owned())
        .or_default()
        .insert("metered".to_owned(), owned(metered));
    write_ip(
        settings.entry("ipv4".to_owned()).or_default(),
        &wanted.ipv4,
        false,
    );
    write_ip(
        settings.entry("ipv6".to_owned()).or_default(),
        &wanted.ipv6,
        true,
    );
}

/// Change the saved connection at `profile`, keeping its secrets.
pub(crate) async fn edit(
    conn: &Connection,
    profile: &str,
    change: impl FnOnce(&mut SettingsMap),
) -> zbus::Result<()> {
    let mut settings: SettingsMap = dbus::call(
        conn,
        SERVICE,
        profile,
        SETTINGS_CONNECTION,
        "GetSettings",
        &(),
    )
    .await?;
    // Update replaces the whole connection: carry its secrets over.
    for name in SECRET_SETTINGS {
        if !settings.contains_key(name) {
            continue;
        }
        let secrets: zbus::Result<SettingsMap> = dbus::call(
            conn,
            SERVICE,
            profile,
            SETTINGS_CONNECTION,
            "GetSecrets",
            &(name,),
        )
        .await;
        for (setting, values) in secrets.into_iter().flatten() {
            settings.entry(setting).or_default().extend(values);
        }
    }
    change(&mut settings);
    conn.call_method(
        Some(SERVICE),
        profile,
        Some(SETTINGS_CONNECTION),
        "Update",
        &(&settings,),
    )
    .await
    .map(drop)
}

/// Whether a saved connection joins by itself.
pub(crate) fn set_autoconnect(settings: &mut SettingsMap, on: bool) {
    settings
        .entry("connection".to_owned())
        .or_default()
        .insert("autoconnect".to_owned(), owned(on));
}

/// Save `wanted` into the connection at `profile` and put it in force on
/// `device`.
pub(crate) async fn apply(
    conn: &Connection,
    profile: &str,
    device: Option<&str>,
    wanted: &LinkSettings,
) -> zbus::Result<()> {
    edit(conn, profile, |settings| write(settings, wanted)).await?;
    let Some(device) = device else {
        return Ok(());
    };
    let none: SettingsMap = HashMap::new();
    let reapplied = conn
        .call_method(
            Some(SERVICE),
            device,
            Some(DEVICE),
            "Reapply",
            &(none, 0_u64, 0_u32),
        )
        .await;
    if reapplied.is_ok() {
        return Ok(());
    }
    // Some changes cannot be reapplied; connecting again takes them.
    let profile = ObjectPath::try_from(profile)?;
    let device = ObjectPath::try_from(device)?;
    let any = ObjectPath::try_from("/")?;
    conn.call_method(
        Some(SERVICE),
        "/org/freedesktop/NetworkManager",
        Some(SERVICE),
        "ActivateConnection",
        &(&profile, &device, &any),
    )
    .await
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Family;

    fn section(pairs: Vec<(&str, OwnedVariant)>) -> HashMap<String, OwnedVariant> {
        pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()
    }

    #[test]
    fn settings_written_read_back_and_keep_the_rest() {
        let mut settings: SettingsMap = HashMap::from([
            (
                "connection".to_owned(),
                section(vec![("id", owned("Home")), ("metered", owned(0_i32))]),
            ),
            (
                "ipv4".to_owned(),
                section(vec![
                    ("method", owned("auto")),
                    ("dns", owned(vec![16_843_009_u32])),
                ]),
            ),
        ]);
        assert_eq!(read(&settings), LinkSettings::default());

        let wanted = LinkSettings {
            metered: Metered::Yes,
            ipv4: IpConfig {
                method: IpMethod::Manual,
                address: "192.168.1.20/24".to_owned(),
                gateway: "192.168.1.1".to_owned(),
                dns: vec!["1.1.1.1".to_owned()],
                auto_dns: false,
            },
            ipv6: IpConfig {
                method: IpMethod::Disabled,
                ..IpConfig::default()
            },
        };
        assert_eq!(wanted.problem(), None);
        write(&mut settings, &wanted);
        let back = read(&settings);
        assert_eq!(back.metered, Metered::Yes);
        assert_eq!(back.ipv4, wanted.ipv4);
        assert_eq!(back.ipv6.method, IpMethod::Disabled);
        assert!(
            !settings["ipv4"].contains_key("dns"),
            "the old spelling goes"
        );
        assert_eq!(text(&settings["connection"], "id"), "Home");

        write(&mut settings, &LinkSettings::default());
        let back = read(&settings);
        assert_eq!(back, LinkSettings::default(), "automatic again, no address");
    }

    #[test]
    fn only_settings_that_make_sense_can_be_saved() {
        let manual = |address: &str, gateway: &str| IpConfig {
            method: IpMethod::Manual,
            address: address.to_owned(),
            gateway: gateway.to_owned(),
            ..IpConfig::default()
        };
        assert!(
            manual("192.168.1.20", "").problem(Family::V4).is_some(),
            "no prefix"
        );
        assert!(manual("192.168.1.20/33", "").problem(Family::V4).is_some());
        assert!(
            manual("192.168.1.20/24", "gate")
                .problem(Family::V4)
                .is_some()
        );
        assert_eq!(manual("10.0.0.2/8", "10.0.0.1").problem(Family::V4), None);
        assert_eq!(manual("fd00::2/64", "").problem(Family::V6), None);
        assert!(manual("fd00::2/64", "").problem(Family::V4).is_some());
        let dns = IpConfig {
            dns: vec!["one.one".to_owned()],
            ..IpConfig::default()
        };
        assert!(dns.problem(Family::V4).is_some());
    }
}
