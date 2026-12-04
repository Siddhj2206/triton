//! Who can sign in.

use std::fs;

use crate::session::passwd;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub login: String,
    pub name: String,
}

impl Person {
    /// What to call them: their full name, or their login when the account
    /// has none.
    pub fn shown_name(&self) -> &str {
        if self.name.trim().is_empty() {
            &self.login
        } else {
            &self.name
        }
    }

    /// Their first letters, for the avatar.
    pub fn initials(&self) -> String {
        passwd::initials(self.shown_name())
    }
}

/// People, as opposed to system accounts: an ordinary uid and a shell.
pub fn in_passwd(passwd: &str) -> Vec<Person> {
    passwd::entries(passwd)
        .filter(|entry| {
            let barred = entry.shell.ends_with("nologin") || entry.shell.ends_with("false");
            (1000..60_000).contains(&entry.uid) && !entry.shell.is_empty() && !barred
        })
        .map(|entry| Person {
            login: entry.login.to_owned(),
            name: entry.name.to_owned(),
        })
        .collect()
}

pub(super) fn on_this_machine() -> Vec<Person> {
    in_passwd(&fs::read_to_string("/etc/passwd").unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_have_ordinary_ids_and_a_shell() {
        let found = in_passwd(
            "root:x:0:0:root:/root:/bin/bash\n\
             greetd:x:985:985::/var/lib/greetd:/bin/sh\n\
             ada:x:1000:1000:Ada Lovelace,,,:/home/ada:/bin/zsh\n\
             svc:x:1001:1001::/srv:/usr/sbin/nologin\n\
             mk:x:1002:1002::/home/mk:/bin/bash\n\
             nobody:x:65534:65534::/:/bin/sh\n",
        );
        let names: Vec<&str> = found.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Ada Lovelace", "mk"]);
        assert_eq!(found[0].initials(), "AL");
    }
}
