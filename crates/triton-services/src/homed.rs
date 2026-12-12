//! Client for the systemd home manager and its JSON identity records.

use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt as _;
use zbus::proxy::{CacheProperties, MethodFlags};
use zbus::{Connection, DynamicType, OwnedObjectPath};

use crate::{Secret, dbus};

pub(crate) const SERVICE: &str = "org.freedesktop.home1";
const PATH: &str = "/org/freedesktop/home1";
const MANAGER: &str = "org.freedesktop.home1.Manager";
pub(crate) const IDENTITY_DIR: &str = "/var/lib/systemd/home";
const USERADD_DEFAULTS: &str = "/etc/default/useradd";
const FALLBACK_SHELL: &str = "/usr/bin/bash";

/// Default login shell from `/etc/default/useradd`, falling back to `/usr/bin/bash`.
pub fn default_user_shell() -> String {
    default_user_shell_from(Path::new(USERADD_DEFAULTS))
}

/// Default login shell from `path`, falling back to `/usr/bin/bash`.
fn default_user_shell_from(path: &Path) -> String {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|contents| parse_useradd_shell(&contents))
        .unwrap_or_else(|| FALLBACK_SHELL.to_owned())
}

fn parse_useradd_shell(contents: &str) -> Option<String> {
    contents.lines().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            return None;
        }
        let value = trimmed
            .strip_prefix("SHELL=")?
            .trim()
            .trim_matches(['"', '\'']);
        (value.starts_with('/') && !value.chars().any(char::is_whitespace))
            .then(|| value.to_owned())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomedUser {
    pub user_name: String,
    pub real_name: String,
    pub icon_name: Option<String>,
    pub uid: Option<u32>,
    pub storage: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateHomeRequest {
    pub user_name: String,
    pub real_name: String,
    pub password: Secret,
    pub icon_name: Option<String>,
    pub shell: Option<String>,
    pub storage: String,
    pub member_of: Vec<String>,
}

impl CreateHomeRequest {
    pub fn new(
        user_name: impl Into<String>,
        real_name: impl Into<String>,
        password: Secret,
    ) -> Self {
        Self {
            user_name: user_name.into(),
            real_name: real_name.into(),
            password,
            icon_name: None,
            shell: Some(default_user_shell()),
            storage: "subvolume".into(),
            member_of: vec!["wheel".into()],
        }
    }
}

/// Build the caller-supplied fields of a creation record. This value contains
/// the plaintext password and should only be used for the home manager request.
pub fn build_create_record(req: &CreateHomeRequest) -> Value {
    let mut record = password_record(&req.password);
    record["userName"] = json!(req.user_name);
    record["realName"] = json!(req.real_name);
    record["disposition"] = json!("regular");
    record["storage"] = json!(req.storage);
    record["memberOf"] = json!(req.member_of);
    if let Some(shell) = &req.shell {
        record["shell"] = json!(shell);
    }
    if let Some(icon_name) = &req.icon_name {
        record["iconName"] = json!(icon_name);
    }
    record
}

fn password_record(password: &Secret) -> Value {
    json!({ "secret": { "password": [password.expose()] } })
}

pub fn parse_user_record(json: &str) -> Option<HomedUser> {
    let record: Value = serde_json::from_str(json).ok()?;
    let user_name = record["userName"]
        .as_str()
        .filter(|name| !name.trim().is_empty())?;
    Some(HomedUser {
        user_name: user_name.to_owned(),
        real_name: record["realName"].as_str().unwrap_or_default().to_owned(),
        icon_name: record["iconName"].as_str().map(str::to_owned),
        uid: record["uid"]
            .as_u64()
            .and_then(|uid| u32::try_from(uid).ok()),
        storage: record["storage"].as_str().map(str::to_owned),
    })
}

/// Read local home identities, normally under `/var/lib/systemd/home`.
pub fn list_identity_files(dir: &Path) -> Vec<HomedUser> {
    let Ok(entries) = dir.read_dir() else {
        return Vec::new();
    };
    let mut users: Vec<_> = entries
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext == "identity")
                && entry.file_type().is_ok_and(|kind| kind.is_file())
        })
        .filter_map(|entry| parse_user_record(&std::fs::read_to_string(entry.path()).ok()?))
        .collect();
    users.sort_by(|a, b| a.user_name.cmp(&b.user_name));
    users
}

type HomeRow = (
    String,
    u32,
    String,
    u32,
    String,
    String,
    String,
    OwnedObjectPath,
);
type RecordReply = (String, bool, OwnedObjectPath);

async fn home_summaries(conn: &Connection) -> zbus::Result<Vec<HomedUser>> {
    let homes: Vec<HomeRow> = dbus::call(conn, SERVICE, PATH, MANAGER, "ListHomes", &()).await?;
    let mut users: Vec<_> = homes
        .into_iter()
        .map(|(user_name, uid, _, _, real_name, ..)| HomedUser {
            user_name,
            real_name,
            uid: Some(uid),
            icon_name: None,
            storage: None,
        })
        .collect();
    users.sort_by(|a, b| a.user_name.cmp(&b.user_name));
    Ok(users)
}

pub async fn list_homes(conn: &Connection) -> zbus::Result<Vec<HomedUser>> {
    let mut homes = home_summaries(conn).await?;
    for home in &mut homes {
        // An unfixated or recently removed home may have no readable record.
        if let Some(uid) = home.uid
            && let Ok(Some(record)) = get_user_by_uid(conn, uid).await
        {
            *home = record;
        }
    }
    Ok(homes)
}

/// Discover home names from a synchronous login screen. The public bus
/// listing works even when the identity files are readable only by root.
pub fn list_system_homes() -> Vec<HomedUser> {
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return Vec::new();
    };
    runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(1), async {
            home_summaries(&Connection::system().await?).await
        })
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
    })
}

pub async fn get_user_by_uid(conn: &Connection, uid: u32) -> zbus::Result<Option<HomedUser>> {
    let record: zbus::Result<RecordReply> =
        dbus::call(conn, SERVICE, PATH, MANAGER, "GetUserRecordByUID", &(uid,)).await;
    match record {
        Ok((record, _, _)) => {
            let mut user = parse_user_record(&record)
                .ok_or_else(|| zbus::Error::Failure("invalid home record".into()))?;
            user.uid = Some(uid);
            Ok(Some(user))
        }
        Err(zbus::Error::MethodError(name, _, _))
            if name.as_str() == "org.freedesktop.home1.NoSuchHome" =>
        {
            Ok(None)
        }
        Err(err) => Err(err),
    }
}

async fn change<B: serde::Serialize + DynamicType>(
    conn: &Connection,
    method: &str,
    body: &B,
) -> zbus::Result<()> {
    let proxy: zbus::Proxy<'_> = zbus::proxy::Builder::new(conn)
        .destination(SERVICE)
        .path(PATH)
        .interface(MANAGER)
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    proxy
        .call_with_flags::<_, _, ()>(method, MethodFlags::ALLOW_INTERACTIVE_AUTH, body)
        .await
        .map(drop)
}

async fn hash_password(password: &Secret) -> zbus::Result<String> {
    let invalid = || {
        zbus::Error::Failure("password must be a nonempty single line of at most 255 bytes".into())
    };
    let password = password.expose();
    if password.is_empty() || password.len() > 255 || password.contains(['\n', '\r', '\0']) {
        return Err(invalid());
    }

    // homed needs a crypt(3) hash in privileged.hashedPassword as well as
    // the plaintext secret. Use a system tool and keep the secret off argv.
    let failed = || {
        zbus::Error::Failure("could not generate a password hash with mkpasswd or openssl".into())
    };
    let spawn = |tool: &str, args: &[&str]| {
        tokio::process::Command::new(tool)
            .env("LC_ALL", "C")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
    };
    let mut child = spawn("mkpasswd", &["--method=yescrypt", "--stdin"])
        .or_else(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                spawn("openssl", &["passwd", "-6", "-stdin"])
            } else {
                Err(err)
            }
        })
        .map_err(|_| failed())?;
    let mut stdin = child.stdin.take().ok_or_else(failed)?;
    stdin
        .write_all(password.as_bytes())
        .await
        .map_err(|_| failed())?;
    stdin.write_all(b"\n").await.map_err(|_| failed())?;
    drop(stdin);
    let output = child.wait_with_output().await.map_err(|_| failed())?;
    let hash = String::from_utf8(output.stdout).map_err(|_| failed())?;
    let hash = hash.trim_end();
    if output.status.success()
        && !hash.contains(char::is_whitespace)
        && (hash.starts_with("$y$") || hash.starts_with("$6$"))
    {
        Ok(hash.to_owned())
    } else {
        Err(failed())
    }
}

pub async fn create_home(conn: &Connection, req: &CreateHomeRequest) -> zbus::Result<()> {
    let mut record = build_create_record(req);
    record["privileged"] = json!({ "hashedPassword": [hash_password(&req.password).await?] });
    change(conn, "CreateHome", &(record.to_string(),)).await
}

/// Run [`create_home`] on the shared setup runtime.
pub fn create_home_blocking(req: &CreateHomeRequest) -> zbus::Result<()> {
    crate::runtime::block_on(async {
        let conn = Connection::system().await?;
        create_home(&conn, req).await
    })
    .map_err(|err| zbus::Error::Failure(err.to_string()))?
}

pub async fn update_profile(
    conn: &Connection,
    user_name: &str,
    real_name: Option<&str>,
    icon_name: Option<Option<&str>>,
) -> zbus::Result<()> {
    if real_name.is_none() && icon_name.is_none() {
        return Ok(());
    }
    let (record, incomplete, _): RecordReply = dbus::call(
        conn,
        SERVICE,
        PATH,
        MANAGER,
        "GetUserRecordByName",
        &(user_name,),
    )
    .await?;
    if incomplete {
        return Err(zbus::Error::Failure(
            "cannot update an incomplete home record".into(),
        ));
    }
    let mut record: serde_json::Map<String, Value> = serde_json::from_str(&record)
        .map_err(|_| zbus::Error::Failure("invalid home record".into()))?;
    for key in ["signature", "binding", "status", "secret"] {
        record.remove(key);
    }
    if let Some(name) = real_name {
        record.insert("realName".into(), json!(name));
    }
    if let Some(icon_name) = icon_name {
        match icon_name {
            Some(icon) => {
                record.insert("iconName".into(), json!(icon));
            }
            None => {
                record.remove("iconName");
            }
        }
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| u64::try_from(elapsed.as_micros()).ok())
        .ok_or_else(|| zbus::Error::Failure("invalid clock for home record update".into()))?;
    if record
        .get("lastChangeUSec")
        .and_then(Value::as_u64)
        .is_some_and(|previous| previous >= now)
    {
        return Err(zbus::Error::Failure(
            "home record timestamp is ahead of the clock".into(),
        ));
    }
    record.insert("lastChangeUSec".into(), json!(now));
    let record = Value::Object(record).to_string();
    let result = change(conn, "UpdateHome", &(&record,)).await;
    if matches!(
        &result,
        Err(zbus::Error::MethodError(name, _, _))
            if matches!(name.as_str(), "org.freedesktop.home1.BadPassword" | "org.freedesktop.home1.BadPasswordAndNoToken")
    ) {
        // An online update needs a cached unlock credential to rewrite the
        // embedded record. Offline updates still use homed's polkit checks,
        // and the home picks up the newer metadata on its next activation.
        const UPDATE_OFFLINE: u64 = 1;
        let blobs = std::collections::HashMap::<&str, zbus::Fd<'_>>::new();
        change(conn, "UpdateHomeEx", &(&record, blobs, UPDATE_OFFLINE)).await
    } else {
        result
    }
}

pub async fn change_password(
    conn: &Connection,
    user_name: &str,
    old: &Secret,
    new: &Secret,
) -> zbus::Result<()> {
    change(
        conn,
        "ChangePasswordHome",
        &(
            user_name,
            password_record(new).to_string(),
            password_record(old).to_string(),
        ),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_regular_subvolume_record_with_wheel_membership() {
        let req = CreateHomeRequest::new("ada", "Ada Lovelace", Secret::new("a\"b"));
        assert_eq!(
            build_create_record(&req),
            json!({
                "userName": "ada",
                "realName": "Ada Lovelace",
                "disposition": "regular",
                "storage": "subvolume",
                "memberOf": ["wheel"],
                "shell": default_user_shell(),
                "secret": { "password": ["a\"b"] },
            })
        );
    }

    #[test]
    fn reads_default_shell_from_useradd_with_fallback() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = dir.path().join("missing");
        assert_eq!(default_user_shell_from(&missing), FALLBACK_SHELL);

        let fish = dir.path().join("useradd-fish");
        std::fs::write(
            &fish,
            "# comment\n\nGROUP=100\nSHELL=/usr/bin/fish\nSKEL=/etc/skel\n",
        )
        .expect("write");
        assert_eq!(default_user_shell_from(&fish), "/usr/bin/fish");

        let quoted = dir.path().join("useradd-quoted");
        std::fs::write(&quoted, "SHELL=\"/usr/bin/zsh\"\n").expect("write");
        assert_eq!(default_user_shell_from(&quoted), "/usr/bin/zsh");

        let invalid = dir.path().join("useradd-invalid");
        std::fs::write(&invalid, "SHELL=fish\n").expect("write");
        assert_eq!(default_user_shell_from(&invalid), FALLBACK_SHELL);

        let empty = dir.path().join("useradd-empty");
        std::fs::write(&empty, "SHELL=\n").expect("write");
        assert_eq!(default_user_shell_from(&empty), FALLBACK_SHELL);
    }

    #[test]
    fn builds_record_with_custom_settings_and_no_shell_override() {
        let mut req = CreateHomeRequest::new("ada", "Ada Lovelace", Secret::new("password"));
        req.icon_name = Some("avatar-default".into());
        req.shell = None;
        req.storage = "luks".into();
        req.member_of = vec!["audio".into(), "video".into()];
        let record = build_create_record(&req);
        assert_eq!(record["iconName"], "avatar-default");
        assert_eq!(record["storage"], "luks");
        assert_eq!(record["memberOf"], json!(["audio", "video"]));
        assert!(record.get("shell").is_none());
    }

    #[test]
    fn parses_public_fields_and_ignores_other_record_sections() {
        assert_eq!(
            parse_user_record(
                r#"{
                "userName":"ada","realName":"Ada Lovelace","iconName":"avatar-default",
                "uid":60001,"storage":"subvolume","status":{"example":{}},"secret":{}
            }"#
            ),
            Some(HomedUser {
                user_name: "ada".into(),
                real_name: "Ada Lovelace".into(),
                icon_name: Some("avatar-default".into()),
                uid: Some(60001),
                storage: Some("subvolume".into()),
            }),
        );
    }

    #[test]
    fn requires_a_login_and_tolerates_missing_or_invalid_optional_fields() {
        for bad in [
            "invalid JSON",
            "[]",
            "{}",
            r#"{"userName":42}"#,
            r#"{"userName":" "}"#,
        ] {
            assert_eq!(parse_user_record(bad), None);
        }
        for record in [
            r#"{"userName":"ada"}"#,
            r#"{"userName":"ada","uid":-1}"#,
            r#"{"userName":"ada","uid":4294967296,"iconName":false,"realName":42}"#,
        ] {
            assert_eq!(
                parse_user_record(record),
                Some(HomedUser {
                    user_name: "ada".into(),
                    real_name: String::new(),
                    icon_name: None,
                    uid: None,
                    storage: None,
                })
            );
        }
    }

    #[test]
    fn scans_regular_identity_files_in_login_order() {
        let dir = tempfile::tempdir().expect("identity directory");
        for (file, contents) in [
            ("first.identity", r#"{"userName":"grace"}"#),
            ("last.identity", r#"{"userName":"ada"}"#),
            ("broken.identity", "{"),
            ("empty.identity", "{}"),
            ("unrelated.json", r#"{"userName":"alan"}"#),
        ] {
            std::fs::write(dir.path().join(file), contents).expect("write test identity");
        }
        std::fs::create_dir(dir.path().join("directory.identity")).expect("test directory");
        std::os::unix::fs::symlink("missing", dir.path().join("missing.identity"))
            .expect("broken symlink");
        let users = list_identity_files(dir.path());
        assert_eq!(
            users
                .iter()
                .map(|user| user.user_name.as_str())
                .collect::<Vec<_>>(),
            ["ada", "grace"]
        );
        assert!(list_identity_files(&dir.path().join("missing")).is_empty());
    }
}
