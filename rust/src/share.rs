//! Network shares: which one a file came from, and connecting it again.
//!
//! A share is mounted by macOS, not by the app that opened it, and it goes away when it is ejected, the
//! server restarts or the Mac changes networks. The path alone does not say where the files were, so the
//! address is remembered while the share is there. Windows connects its shares again by itself when a file
//! is opened; on Linux the mount belongs to the desktop or the administrator.

use std::{
    net::{TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    thread,
    time::{Duration, Instant},
};

use crate::{audio::Failure, disk, log};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Share {
    /// where it was mounted, e.g. /Volumes/music
    pub mount: PathBuf,
    /// e.g. smb://me@nas.local/music, never with a password
    pub url: String,
}

impl Share {
    /// "music on nas"
    pub fn label(&self) -> String {
        let (_, host, path) = split(&self.url).unwrap_or_default();
        let name = self.mount.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(path);
        if host.is_empty() { name } else { format!("{name} on {host}") }
    }

    fn same(&self, url: &str) -> bool {
        match (split(&self.url), split(url)) {
            (Some(a), Some(b)) => (a.0, a.1.to_lowercase(), a.2.to_lowercase()) == (b.0, b.1.to_lowercase(), b.2.to_lowercase()),
            _ => false,
        }
    }
}

/// Protocol, short host name and path. The user is left out, and so is the domain: the same server is
/// "nas.local" when typed and "nas._smb._tcp.local" when picked in the Finder.
fn split(url: &str) -> Option<(String, String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = server.rsplit('@').next()?;
    let numeric = host.starts_with('[') || host.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ':');
    let host = if numeric { host } else { host.split('.').next()? };
    Some((scheme.into(), host.into(), path.trim_end_matches('/').into()))
}

/// The address of a mounted file system, from its type and source as the system lists them
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn address(kind: &str, from: &str) -> Option<String> {
    let url = match kind {
        "smbfs" => format!("smb:{from}"),
        "afpfs" => format!("afp:{from}"),
        "webdav" => from.to_string(),
        "nfs" => {
            let (host, path) = from.split_once(":/")?;
            format!("nfs://{host}/{path}")
        }
        _ => return None,
    };
    let (scheme, rest) = url.split_once("://")?;
    let (server, path) = rest.split_once('/').unwrap_or((rest, ""));
    Some(match server.rsplit_once('@') {
        // user:password@host is legal in an address; the password must not end up in our files
        Some((user, host)) => format!("{scheme}://{}@{host}/{path}", user.split(':').next()?),
        None => format!("{scheme}://{server}/{path}"),
    })
}

/// Host and port of a server we know how to connect to
fn server(url: &str) -> Option<(String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let port = match scheme {
        "smb" => 445,
        "afp" => 548,
        "nfs" => 2049,
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let host = rest.split('/').next()?.rsplit('@').next()?;
    match host.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') || h.ends_with(']') => Some((h.trim_matches(['[', ']']).into(), p.parse().ok()?)),
        _ => Some((host.trim_matches(['[', ']']).into(), port)),
    }
}

/// Waits a while for the server. Asked first because macOS shows an error window for a server that is not there.
fn answers(url: &str, cancel: &AtomicBool) -> bool {
    let Some((host, port)) = server(url) else { return false };
    // a service name from the Finder's network list, which only macOS can look up
    if host.contains("._tcp") {
        return true;
    }
    let end = Instant::now() + Duration::from_secs(20);
    log::info(format!("Checking whether the server {host} answers on port {port}"));
    while !cancel.load(Relaxed) && Instant::now() < end {
        let h = host.clone();
        let up = disk::within(Duration::from_secs(5), move || {
            (h.as_str(), port).to_socket_addrs().is_ok_and(|mut a| a.any(|a| TcpStream::connect_timeout(&a, Duration::from_secs(2)).is_ok()))
        });
        if up == Some(true) {
            log::info(format!("The server {host} answers"));
            return true;
        }
        log::debug(format!("The server {host} does not answer yet"));
        thread::sleep(Duration::from_secs(1));
    }
    if !cancel.load(Relaxed) {
        log::warning(format!("The server {host} did not answer on port {port} for 20 s"));
    }
    false
}

/// Makes a file readable again: waits for its disk, or connects its share if that is gone.
/// Returns where the share is now if that is another place than before.
pub fn recover(path: &Path, share: Option<&Share>, cancel: &AtomicBool) -> Result<Option<PathBuf>, Failure> {
    let Some(share) = share else { return disk::wait_for(path).map(|()| None) };
    let mount = match sys::mounted(share) {
        Some(m) => m,
        None => {
            let name = share.label();
            log::info(format!("The network share {name} is not connected"));
            if answers(&share.url, cancel) {
                log::info(format!("Connecting the network share {name}"));
                if let Err(e) = sys::connect(&share.url, cancel) {
                    log::warning(format!("Connecting the network share {name} failed: {e}"));
                }
            }
            let m = sys::mounted(share).ok_or(Failure::Stalled)?;
            log::info(format!("The network share {name} is connected at {}", m.display()));
            m
        }
    };
    let now = path.strip_prefix(&share.mount).map(|p| mount.join(p)).unwrap_or_else(|_| path.into());
    disk::wait_for(&now)?;
    Ok((mount != share.mount).then_some(mount))
}

pub use sys::{mounted, origin};

#[cfg(target_os = "macos")]
mod sys {
    use super::{address, Share};
    use std::{
        ffi::{CStr, CString, OsStr},
        os::unix::ffi::OsStrExt,
        path::{Path, PathBuf},
        process::{Command, Stdio},
        sync::atomic::{AtomicBool, Ordering::Relaxed},
        thread,
        time::{Duration, Instant},
    };

    fn share_of(fs: &libc::statfs) -> Option<Share> {
        // SAFETY: the system ends these fixed arrays with a zero
        let (kind, from, on) = unsafe {
            (CStr::from_ptr(fs.f_fstypename.as_ptr()), CStr::from_ptr(fs.f_mntfromname.as_ptr()), CStr::from_ptr(fs.f_mntonname.as_ptr()))
        };
        let url = address(kind.to_str().ok()?, from.to_str().ok()?)?;
        Some(Share { mount: PathBuf::from(OsStr::from_bytes(on.to_bytes())), url })
    }

    /// The share a file is on. Asks the file system, so it can block.
    pub fn origin(path: &Path) -> Option<Share> {
        let c = CString::new(path.as_os_str().as_bytes()).ok()?;
        // SAFETY: plain old data filled in by the call
        let mut fs: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(c.as_ptr(), &mut fs) } != 0 {
            return None;
        }
        share_of(&fs)
    }

    /// Where the share is mounted now. MNT_NOWAIT: this does not ask the servers.
    pub fn mounted(share: &Share) -> Option<PathBuf> {
        let n = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        let mut list: Vec<libc::statfs> = Vec::with_capacity(usize::try_from(n).ok()? + 8);
        let bytes = list.capacity() * std::mem::size_of::<libc::statfs>();
        // SAFETY: the buffer has room for `bytes`, and the call returns how many entries it wrote
        unsafe {
            let n = libc::getfsstat(list.as_mut_ptr(), bytes as libc::c_int, libc::MNT_NOWAIT);
            list.set_len(usize::try_from(n).ok()?.min(list.capacity()));
        }
        let found: Vec<Share> = list.iter().filter_map(share_of).filter(|s| share.same(&s.url)).collect();
        found.iter().find(|s| s.mount == share.mount).or(found.first()).map(|s| s.mount.clone())
    }

    /// Connects a share like the Finder's "Connect to Server". macOS takes the password from the keychain or
    /// asks for it. Runs as a separate program so it can be ended.
    pub fn connect(url: &str, cancel: &AtomicBool) -> Result<(), String> {
        let script = ["-e", "on run argv", "-e", "mount volume (item 1 of argv)", "-e", "end run"];
        let child = Command::new("/usr/bin/osascript").args(script).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn();
        let mut child = child.map_err(|e| e.to_string())?;
        // the user may be typing a password
        let end = Instant::now() + Duration::from_secs(120);
        while matches!(child.try_wait(), Ok(None)) {
            let cancelled = cancel.load(Relaxed);
            if cancelled || Instant::now() > end {
                let _ = child.kill();
                let _ = child.wait();
                return if cancelled { Ok(()) } else { Err("not connected within 2 minutes".into()) };
            }
            thread::sleep(Duration::from_millis(50));
        }
        let done = child.wait_with_output().map_err(|e| e.to_string())?;
        if done.status.success() {
            return Ok(());
        }
        // "34:56: execution error: ... (-1234)", and never the address: it has the user's name
        Err(String::from_utf8_lossy(&done.stderr).trim().replace(url, "the share"))
    }
}

#[cfg(not(target_os = "macos"))]
mod sys {
    use super::Share;
    use std::{
        path::{Path, PathBuf},
        sync::atomic::AtomicBool,
    };

    pub fn origin(_: &Path) -> Option<Share> {
        None
    }

    pub fn mounted(_: &Share) -> Option<PathBuf> {
        None
    }

    pub fn connect(_: &str, _: &AtomicBool) -> Result<(), String> {
        Err("only macOS lets a program do this".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_come_from_the_mount_table() {
        assert_eq!(address("smbfs", "//me@NAS.local/my%20music").unwrap(), "smb://me@NAS.local/my%20music");
        assert_eq!(address("smbfs", "//me:secret@nas/m").unwrap(), "smb://me@nas/m");
        assert_eq!(address("nfs", "nas:/export/m").unwrap(), "nfs://nas/export/m");
        assert_eq!(address("apfs", "/dev/disk3s1"), None);
    }

    #[test]
    fn servers_are_checked_on_the_right_port() {
        assert_eq!(server("smb://me@nas.local/music"), Some(("nas.local".into(), 445)));
        assert_eq!(server("http://nas:8080/dav"), Some(("nas".into(), 8080)));
        assert_eq!(server("smb://[fe80::1]/m"), Some(("fe80::1".into(), 445)));
        assert_eq!(server("file:///etc"), None);
        assert!(!answers("file:///etc", &AtomicBool::new(false)));
    }

    #[test]
    fn the_same_share_is_recognised() {
        let s = Share { mount: "/Volumes/music".into(), url: "smb://me@NAS.local/music".into() };
        assert!(s.same("smb://nas._smb._tcp.local/music"));
        assert!(!s.same("smb://nas.local/video") && !s.same("smb://other.local/music"));
        let ip = Share { url: "smb://10.0.0.2/music".into(), ..s.clone() };
        assert!(!ip.same("smb://10.0.0.3/music"));
        assert_eq!(s.label(), "music on NAS");
    }

    /// `MORMIAMP_TEST_FILE=<file on a share> cargo test live_share -- --ignored --nocapture`.
    /// With MORMIAMP_TEST_UNMOUNT=1 the share is disconnected first.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn live_share() {
        let file = PathBuf::from(std::env::var_os("MORMIAMP_TEST_FILE").expect("MORMIAMP_TEST_FILE"));
        let s = origin(&file).expect("not on a share");
        println!("{}: {} mounted at {:?}", s.label(), s.mount.display(), mounted(&s));
        assert_eq!(mounted(&s).as_ref(), Some(&s.mount));
        if std::env::var_os("MORMIAMP_TEST_UNMOUNT").is_some() {
            assert!(std::process::Command::new("umount").arg(&s.mount).status().unwrap().success());
            assert_eq!(mounted(&s), None);
        }
        let t = std::time::Instant::now();
        println!("recovered: {:?} in {:?}", recover(&file, Some(&s), &AtomicBool::new(false)).unwrap(), t.elapsed());
        assert!(mounted(&s).is_some());
    }
}
