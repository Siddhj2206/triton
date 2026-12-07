//! System locale and keyboard defaults through systemd-localed.

use zbus::Connection;

use crate::dbus::{self, Props};

const SERVICE: &str = "org.freedesktop.locale1";
const PATH: &str = "/org/freedesktop/locale1";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LocaleState {
    pub layout: String,
    pub variant: String,
    pub options: String,
    pub locales: Vec<String>,
}

pub async fn read(conn: &Connection) -> zbus::Result<LocaleState> {
    dbus::get_all(conn, SERVICE, PATH, SERVICE)
        .await
        .map(|props| parse_properties(&props))
}

fn parse_properties(props: &Props) -> LocaleState {
    LocaleState {
        layout: dbus::string(props, "X11Layout").unwrap_or_default(),
        variant: dbus::string(props, "X11Variant").unwrap_or_default(),
        options: dbus::string(props, "X11Options").unwrap_or_default(),
        locales: props
            .get("Locale")
            .and_then(|value| value.try_clone().ok())
            .and_then(|value| Vec::<String>::try_from(value).ok())
            .unwrap_or_default(),
    }
}

pub async fn set_x11_keyboard(
    conn: &Connection,
    layout: &str,
    model: &str,
    variant: &str,
    options: &str,
    convert: bool,
    interactive: bool,
) -> zbus::Result<()> {
    dbus::call(
        conn,
        SERVICE,
        PATH,
        SERVICE,
        "SetX11Keyboard",
        &(layout, model, variant, options, convert, interactive),
    )
    .await
}

/// Run [`set_x11_keyboard`] on a temporary single-threaded Tokio runtime.
pub fn set_x11_keyboard_blocking(
    layout: &str,
    model: &str,
    variant: &str,
    options: &str,
    convert: bool,
    interactive: bool,
) -> zbus::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| zbus::Error::Failure(err.to_string()))?;
    rt.block_on(async {
        let conn = Connection::system().await?;
        set_x11_keyboard(&conn, layout, model, variant, options, convert, interactive).await
    })
}

pub async fn set_locale(
    conn: &Connection,
    locales: &[String],
    interactive: bool,
) -> zbus::Result<()> {
    dbus::call(
        conn,
        SERVICE,
        PATH,
        SERVICE,
        "SetLocale",
        &(locales, interactive),
    )
    .await
}

/// Run [`set_locale`] on a temporary single-threaded Tokio runtime.
pub fn set_locale_blocking(locales: &[String], interactive: bool) -> zbus::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| zbus::Error::Failure(err.to_string()))?;
    rt.block_on(async {
        let conn = Connection::system().await?;
        set_locale(&conn, locales, interactive).await
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use zbus::{OwnedVariant, Variant};

    #[test]
    fn reads_locale_assignments_and_x11_settings() {
        let prop = |value| OwnedVariant::try_from(value).expect("owned property");
        let props = Props::from([
            ("X11Layout".into(), prop(Variant::from("us,de"))),
            ("X11Variant".into(), prop(Variant::from("intl,"))),
            (
                "X11Options".into(),
                prop(Variant::from("grp:alt_shift_toggle")),
            ),
            (
                "Locale".into(),
                prop(Variant::from(vec![
                    "LANG=en_US.UTF-8",
                    "LC_TIME=de_DE.UTF-8",
                ])),
            ),
        ]);
        assert_eq!(
            parse_properties(&props),
            LocaleState {
                layout: "us,de".into(),
                variant: "intl,".into(),
                options: "grp:alt_shift_toggle".into(),
                locales: vec!["LANG=en_US.UTF-8".into(), "LC_TIME=de_DE.UTF-8".into()],
            }
        );
    }

    #[test]
    fn missing_or_invalid_properties_default_to_empty() {
        let props = Props::from([
            ("X11Layout".into(), OwnedVariant::from(42u32)),
            ("Locale".into(), OwnedVariant::from(false)),
        ]);
        assert_eq!(parse_properties(&props), LocaleState::default());
    }
}
