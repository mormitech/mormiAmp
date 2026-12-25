//! Files on disks that may not answer. A call on a network share whose server is
//! gone can block for minutes and cannot be cancelled, so it runs on a thread of
//! its own that is left behind when it takes too long.

use std::{
    fs::File,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    sync::mpsc::channel,
    thread,
    time::{Duration, Instant},
};

use crate::audio::Failure;

/// How long to wait for a disk that does not answer (one that sleeps needs up to 15 s to spin up)
const PATIENCE: Duration = Duration::from_secs(30);

/// Runs `job` on another thread. None if it is not done in time.
pub fn within<T: Send + 'static>(limit: Duration, job: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let _ = tx.send(job());
    });
    rx.recv_timeout(limit).ok()
}

/// The top folder of the disk a path is on, judged by its name alone: asking the system could block.
pub fn root_of(path: &Path) -> PathBuf {
    let depth = |n: usize| path.components().take(n).collect::<PathBuf>();
    if cfg!(windows) {
        // C:\ or \\server\share\
        return path.components().take_while(|c| !matches!(c, Component::Normal(_))).collect();
    }
    let mut parts = path.components().skip(1).filter_map(|c| c.as_os_str().to_str());
    match (parts.next(), parts.next()) {
        (Some("Volumes" | "mnt"), Some(_)) => depth(3),
        (Some("media"), Some(_)) => depth(4),
        // /run/media/user/disk, /run/user/1000/gvfs/share
        (Some("run"), Some("media")) => depth(5),
        (Some("run"), Some("user")) => depth(6),
        _ => depth(1),
    }
}

/// What to call that disk in a message
pub fn name_of(path: &Path) -> String {
    let root = root_of(path);
    match root.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None if cfg!(windows) => root.display().to_string(),
        None => "the disk".into(),
    }
}

fn readable(path: &Path) -> io::Result<()> {
    File::open(path)?.read(&mut [0u8; 1]).map(|_| ())
}

/// Waits until the file can be read (again)
pub fn wait_for(path: &Path) -> Result<(), Failure> {
    let end = Instant::now() + PATIENCE;
    loop {
        let p = path.to_path_buf();
        let left = end.saturating_duration_since(Instant::now());
        match within(left, move || readable(&p)) {
            None => return Err(Failure::Stalled),
            Some(Ok(())) => return Ok(()),
            Some(Err(e)) => match Failure::from(&e) {
                Failure::Read if Instant::now() + Duration::from_secs(1) < end => thread::sleep(Duration::from_secs(1)),
                f => return Err(f),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_jobs_are_left_behind() {
        assert_eq!(within(Duration::from_secs(5), || 7), Some(7));
        assert_eq!(within(Duration::from_millis(20), || thread::sleep(Duration::from_millis(500))), None);
    }

    #[cfg(unix)]
    #[test]
    fn disks_are_recognised_by_path() {
        let root = |p: &str| root_of(Path::new(p)).display().to_string();
        assert_eq!(root("/Volumes/music/mp3/a.mp3"), "/Volumes/music");
        assert_eq!(root("/Users/me/a.mp3"), "/");
        assert_eq!(root("/run/media/me/usb/a.mp3"), "/run/media/me/usb");
        assert_eq!(name_of(Path::new("/Volumes/music/a.mp3")), "music");
    }
}
