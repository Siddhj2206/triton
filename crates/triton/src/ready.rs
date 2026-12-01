//! Telling systemd the shell is up, for `Type=notify` in `triton.service`.

use std::ffi::OsStr;
use std::io;
use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::net::{SocketAddr, UnixDatagram};

/// Send `READY=1` to the socket `$NOTIFY_SOCKET` names: a path, or an
/// abstract name behind `@`.
///
/// # Errors
/// When the socket cannot be written to.
pub fn notify(address: &OsStr) -> io::Result<()> {
    let socket = UnixDatagram::unbound()?;
    let state = b"READY=1";
    match address.as_bytes().strip_prefix(b"@") {
        Some(name) => socket.send_to_addr(state, &SocketAddr::from_abstract_name(name)?),
        None => socket.send_to(state, address),
    }
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_ready_to_a_path_and_to_an_abstract_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("notify");
        let by_path = UnixDatagram::bind(&path).expect("bind");
        let name = format!("triton-ready-{}", std::process::id());
        let abstract_address = SocketAddr::from_abstract_name(&name).expect("name");
        let by_name = UnixDatagram::bind_addr(&abstract_address).expect("bind");

        notify(path.as_os_str()).expect("path");
        notify(OsStr::new(&format!("@{name}"))).expect("abstract");

        for socket in [by_path, by_name] {
            let mut said = [0; 16];
            let length = socket.recv(&mut said).expect("receive");
            assert_eq!(&said[..length], b"READY=1");
        }
    }
}
