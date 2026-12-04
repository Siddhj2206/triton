//! The signed-in user's details, followed while the shell runs.

// Fake D-Bus objects unwrap by design.
#![allow(
    clippy::unwrap_used,
    reason = "test helpers outside #[test] functions unwrap too"
)]

use crate::common;

use common::Bus;
use zbus::connection::Builder;
use zbus::{Connection, OwnedObjectPath, interface};

const USER_PATH: &str = "/org/freedesktop/Accounts/User1000";

struct Accounts;

#[interface(name = "org.freedesktop.Accounts")]
impl Accounts {
    fn find_user_by_id(&self, _uid: i64) -> OwnedObjectPath {
        OwnedObjectPath::try_from(USER_PATH).unwrap()
    }
}

struct User {
    name: String,
}

#[interface(name = "org.freedesktop.Accounts.User")]
impl User {
    #[zbus(property)]
    fn user_name(&self) -> String {
        "sid".to_owned()
    }
    #[zbus(property)]
    fn real_name(&self) -> String {
        self.name.clone()
    }
}

async fn accounts(address: &str) -> zbus::Result<Connection> {
    Builder::address(address)
        .serve_at("/org/freedesktop/Accounts", Accounts)
        .serve_at(
            USER_PATH,
            User {
                name: "Sid".to_owned(),
            },
        )
        .name("org.freedesktop.Accounts")
        .build()
        .await
}

#[test]
fn a_name_changed_elsewhere_is_seen() {
    let Some(bus) = Bus::start() else { return };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let service = runtime.block_on(accounts(&bus.address)).unwrap();
    let (_services, mut seen) = common::start(bus.config());
    seen.until("the account", |s| {
        s.account.as_ref().is_some_and(|a| a.name == "Sid")
    });

    // Another tool renames the user.
    runtime.block_on(async {
        let user = service
            .object_server()
            .interface::<_, User>(USER_PATH)
            .await
            .unwrap();
        "Sid H".clone_into(&mut user.get_mut().await.name);
        user.get()
            .await
            .real_name_changed(user.signal_emitter())
            .await
            .unwrap();
    });
    seen.until("the new name", |s| {
        s.account.as_ref().is_some_and(|a| a.name == "Sid H")
    });
}
