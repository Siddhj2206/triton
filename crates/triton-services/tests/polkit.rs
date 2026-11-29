//! The polkit agent against a stand-in authority and a stand-in helper. No
//! real password is ever involved.

// Fake D-Bus objects take `self` and unwrap by design.
#![allow(
    clippy::unused_self,
    clippy::unwrap_used,
    clippy::needless_pass_by_value,
    clippy::used_underscore_binding
)]

mod common;

use std::collections::HashMap;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::Path;
use std::sync::{Arc, Mutex};

use common::{Bus, eventually};
use triton_services::{Command, PolkitHelper, Secret};
use zbus::connection::Builder;
use zbus::{Connection, OwnedVariant, Variant, interface};

type Agent = Arc<Mutex<Option<(String, String)>>>;

struct Authority {
    agent: Agent,
}

#[interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Authority {
    fn register_authentication_agent(
        &self,
        _subject: (String, HashMap<String, OwnedVariant>),
        _locale: String,
        path: String,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) {
        let sender = header.sender().unwrap().to_string();
        *self.agent.lock().unwrap() = Some((sender, path));
    }
}

/// Reads the cookie, asks for a password and accepts "open sesame".
fn helper(dir: &Path) -> PolkitHelper {
    let program = dir.join("helper.sh");
    std::fs::write(
        &program,
        "#!/bin/sh\nread -r cookie\n[ \"$cookie\" = jar ] || { echo FAILURE; exit; }\n\
         echo 'PAM_PROMPT_ECHO_OFF Password: '\nread -r password\n\
         if [ \"$password\" = 'open sesame' ]; then echo SUCCESS; else echo FAILURE; fi\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    PolkitHelper {
        socket: None,
        program,
    }
}

/// Ask the agent to authenticate, as polkit would.
async fn begin(conn: &Connection, agent: &(String, String)) -> zbus::Result<()> {
    let uid = std::fs::metadata("/proc/self").unwrap().uid();
    let details = HashMap::from([("uid", Variant::from(uid))]);
    let body = (
        "org.example.action",
        "Authentication is required.",
        "",
        HashMap::<&str, &str>::new(),
        "jar",
        vec![("unix-user", details)],
    );
    conn.call_method(
        Some(agent.0.as_str()),
        agent.1.as_str(),
        Some("org.freedesktop.PolicyKit1.AuthenticationAgent"),
        "BeginAuthentication",
        &body,
    )
    .await
    .map(drop)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_wrong_password_asks_again_and_the_right_one_closes_the_prompt() {
    let Some(bus) = Bus::start() else { return };
    let agent = Agent::default();
    let authority = Builder::address(bus.address.as_str())
        .name("org.freedesktop.PolicyKit1")
        .serve_at(
            "/org/freedesktop/PolicyKit1/Authority",
            Authority {
                agent: agent.clone(),
            },
        )
        .build()
        .await
        .unwrap();

    let mut config = bus.config();
    config.polkit = Some(helper(bus.dir.path()));
    let (services, mut collector) = common::start(config);
    eventually("registration", || agent.lock().unwrap().is_some());
    let registered = agent.lock().unwrap().clone().unwrap();

    // Someone who is not polkit cannot raise a prompt.
    let stranger = Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap();
    assert!(begin(&stranger, &registered).await.is_err());

    let call = tokio::spawn(async move { begin(&authority, &registered).await });
    tokio::task::block_in_place(|| {
        collector.until("the question", |s| {
            s.auth
                .as_ref()
                .is_some_and(|a| !a.busy && a.prompt == "Password")
        });
        let serial = collector.state.auth.as_ref().unwrap().serial;
        services.send(Command::AuthRespond(serial, Secret::new("guess")));
        collector.until("the second go", |s| {
            s.auth.as_ref().is_some_and(|a| !a.busy && a.failures == 1)
        });
        services.send(Command::AuthRespond(serial, Secret::new("open sesame")));
        collector.until("the prompt closing", |s| s.auth.is_none());
    });
    call.await.unwrap().unwrap();
}
