//! Reading `/etc/passwd`: who is who.

/// One account line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    pub login: &'a str,
    pub uid: u32,
    /// The full name, else the login.
    pub name: &'a str,
    pub shell: &'a str,
}

/// Every well-formed line of `passwd`.
pub(crate) fn entries(passwd: &str) -> impl Iterator<Item = Entry<'_>> {
    passwd.lines().filter_map(|line| {
        let mut fields = line.split(':');
        let login = fields.next()?;
        let _password = fields.next()?;
        let uid = fields.next()?.parse().ok()?;
        let _group = fields.next()?;
        let full = fields.next()?.split(',').next().unwrap_or_default();
        let shell = fields.nth(1).unwrap_or_default();
        Some(Entry {
            login,
            uid,
            name: if full.is_empty() { login } else { full },
            shell,
        })
    })
}

/// Up to two initials of `name`, for an avatar.
pub(crate) fn initials(name: &str) -> String {
    name.split_whitespace()
        .filter_map(|word| word.chars().next())
        .take(2)
        .flat_map(char::to_uppercase)
        .collect()
}
