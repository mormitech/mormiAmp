//! Playback logic: current track, play / pause / stop, next / previous,
//! shuffle and repeat, glue between the playlist and the audio engine.
//!
//! When a song stops because its disk or server went away, the player waits for it
//! (connecting a network share again if needed) and goes on from the same position. If it does not come back, the player says so
//! and moves on to songs on other disks.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc::{channel, Receiver, TryRecvError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use crate::{
    audio::{Engine, Failure},
    disk, log,
    meta::{Loader, Meta},
    playlist::{expand, Playlist},
    share::{self, Share},
    vis::Vis,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Playing,
    Paused,
}

/// How long a message replaces the title of a playing song
const NOTICE: Duration = Duration::from_secs(6);

/// Files being looked up on a disk before they enter the playlist
struct Adding {
    files: Receiver<Vec<PathBuf>>,
    play: bool,
    from: PathBuf,
    since: Instant,
    warned: bool,
}

/// Waiting for the current song's disk
struct Recovery {
    /// where the disk is now, if it moved
    result: Receiver<Result<Option<PathBuf>, Failure>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Recovery {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

fn clock(secs: f64) -> String {
    format!("{}:{:02}", secs as i64 / 60, secs as i64 % 60)
}

pub struct Player {
    pub engine: Engine,
    pub pl: Playlist,
    pub status: Status,
    pub shuffle: bool,
    pub repeat: bool,
    pub vis: Vis,
    /// the last tick changed the visualization
    pub vis_moved: bool,
    loader: Loader,
    /// Properties of the track being played (bitrate, sample rate...)
    pub info: Option<Meta>,
    rng: u64,
    history: Vec<usize>,
    recovery: Option<Recovery>,
    /// the network shares songs in the playlist are on
    pub shares: Vec<Share>,
    /// the current song was already waited for, and nothing was heard since
    recovered: bool,
    /// disks that did not come back, left out until the user plays something from them
    down: Vec<PathBuf>,
    /// songs that failed since the last one that played
    failures: usize,
    problem: Option<(String, Instant)>,
    /// shown instead of the title: how an update of the app goes
    pub notice: Option<String>,
    adding: Vec<Adding>,
    looking: Option<Receiver<Vec<PathBuf>>>,
    missing: Option<Vec<PathBuf>>,
    list_changed: bool,
}

impl Player {
    pub fn new() -> Player {
        Player {
            engine: Engine::new(),
            pl: Playlist::default(),
            status: Status::Stopped,
            shuffle: false,
            repeat: false,
            vis: Vis::new(),
            vis_moved: false,
            loader: Loader::new(),
            info: None,
            rng: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(1)
                | 1,
            history: Vec::new(),
            recovery: None,
            shares: Vec::new(),
            recovered: false,
            down: Vec::new(),
            failures: 0,
            problem: None,
            notice: None,
            adding: Vec::new(),
            looking: None,
            missing: None,
            list_changed: false,
        }
    }

    pub fn rand(&mut self) -> usize {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng as usize
    }

    /// Adds files and folders, and plays the first of them if asked to. They are looked up in the
    /// background and show up in a later `tick`.
    pub fn add(&mut self, paths: Vec<PathBuf>, play: bool) {
        let Some(from) = paths.first().cloned() else { return };
        let (tx, files) = channel();
        thread::spawn(move || {
            let _ = tx.send(expand(paths));
        });
        self.adding.push(Adding { files, play, from, since: Instant::now(), warned: false });
    }

    /// Adds files as they are, without looking whether they exist
    pub fn add_known(&mut self, files: Vec<PathBuf>) -> usize {
        for f in &files {
            self.loader.request(f.clone());
        }
        self.list_changed = true;
        log::info(format!("Added {} files to the playlist", files.len()));
        self.pl.add(files)
    }

    /// Empties the playlist, including what is still being added
    pub fn clear(&mut self) {
        if !self.pl.entries.is_empty() {
            log::info(format!("Emptied the playlist ({} tracks)", self.pl.entries.len()));
        }
        self.pl.clear();
        self.history.clear();
        self.adding.clear();
    }

    /// True once after the playlist got new entries
    pub fn take_list_changed(&mut self) -> bool {
        std::mem::take(&mut self.list_changed)
    }

    fn poll_adding(&mut self) {
        let mut i = 0;
        while i < self.adding.len() {
            match self.adding[i].files.try_recv() {
                Ok(files) => {
                    let Adding { play, from, .. } = self.adding.remove(i);
                    if files.is_empty() {
                        log::warning(format!("No audio files found in {}", from.display()));
                    } else {
                        let first = self.add_known(files);
                        if play {
                            self.play_index(first);
                        }
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.adding.remove(i);
                }
                Err(TryRecvError::Empty) => {
                    let a = &mut self.adding[i];
                    if !a.warned && a.since.elapsed() > Duration::from_secs(3) {
                        a.warned = true;
                        let m = format!("Waiting for {}...", disk::name_of(&a.from));
                        log::warning(format!("{m} (looking for the files of {})", a.from.display()));
                        self.report(m);
                    }
                    i += 1;
                }
            }
        }
    }

    /// Looks for playlist entries whose file is gone; `take_missing` has the answer later
    pub fn find_missing(&mut self) {
        let paths: Vec<PathBuf> = self.pl.entries.iter().map(|e| e.path.clone()).collect();
        let shares = self.shares.clone();
        let (tx, rx) = channel();
        thread::spawn(move || {
            // songs on a share that is not connected are not gone
            let away: Vec<Share> = shares.into_iter().filter(|s| share::mounted(s).is_none()).collect();
            let gone = |p: &PathBuf| !away.iter().any(|s| p.starts_with(&s.mount)) && matches!(disk::spelled(p).try_exists(), Ok(false));
            let _ = tx.send(paths.into_iter().filter(gone).collect());
        });
        self.looking = Some(rx);
    }

    pub fn take_missing(&mut self) -> Option<Vec<PathBuf>> {
        self.missing.take()
    }

    /// Plays an entry because the user wants it: whatever failed before gets another chance
    pub fn play_index(&mut self, i: usize) {
        self.down.clear();
        self.failures = 0;
        self.problem = None;
        self.start(i);
    }

    fn start(&mut self, i: usize) {
        self.recovery = None;
        self.recovered = false;
        let Some(e) = self.pl.entries.get(i) else { return };
        if let Some(c) = self.pl.current {
            if c != i {
                self.history.push(c);
            }
        }
        self.pl.current = Some(i);
        self.info = e.meta.clone();
        log::info(format!("Playing track {}: {} from {}{}", i + 1, e.title(), e.path.display(), self.origin(&e.path)));
        self.engine.load(e.path.clone(), 0.0);
        self.status = Status::Playing;
        // a freshly added entry may not have its tags yet
        if e.meta.is_none() {
            self.loader.request(e.path.clone());
        }
    }

    pub fn play(&mut self) {
        match self.status {
            Status::Paused => {
                log::info("Resumed");
                self.engine.set_paused(false);
                self.status = Status::Playing;
            }
            Status::Playing => {
                log::info("Started the track again");
                self.engine.seek(0.0)
            }
            Status::Stopped => {
                let i = self.pl.current.or_else(|| self.pl.selected.iter().next().copied()).unwrap_or(0);
                self.play_index(i);
            }
        }
    }

    pub fn pause(&mut self) {
        match self.status {
            Status::Playing => {
                log::info(format!("Paused at {}", clock(self.position())));
                self.engine.set_paused(true);
                self.status = Status::Paused;
            }
            Status::Paused => {
                log::info("Resumed");
                self.engine.set_paused(false);
                self.status = Status::Playing;
            }
            Status::Stopped => {}
        }
    }

    pub fn stop(&mut self) {
        self.problem = None;
        self.halt();
    }

    /// Stops, but keeps the message that says why
    fn halt(&mut self) {
        if self.status != Status::Stopped {
            log::info(format!("Stopped at {}", clock(self.position())));
        }
        self.recovery = None;
        self.engine.stop();
        self.status = Status::Stopped;
        self.vis.clear();
    }

    /// Which track comes `n` steps from now (webamp's getNextTrackId). None means "off the end".
    fn pick(&mut self, n: i32) -> Option<usize> {
        let count = self.pl.entries.len() as i32;
        if count == 0 {
            return None;
        }
        if self.shuffle {
            if count == 1 {
                return Some(0);
            }
            loop {
                let c = (self.rand() % count as usize) as i32;
                if Some(c as usize) != self.pl.current {
                    return Some(c as usize);
                }
            }
        }
        let cur = self.pl.current.map(|c| c as i32).unwrap_or(-1);
        let mut next = cur + n;
        if self.repeat {
            return Some(next.rem_euclid(count) as usize);
        }
        if (cur == count - 1 && n > 0) || (cur == 0 && n < 0) {
            return None;
        }
        next = next.clamp(0, count - 1);
        Some(next as usize)
    }

    pub fn next_n(&mut self, n: i32) {
        match self.pick(n) {
            Some(i) => self.play_index(i),
            // pressing previous on the first track starts it again, like Winamp
            None if n < 0 => {
                if let Some(c) = self.pl.current {
                    self.play_index(c)
                }
            }
            None => self.stop(),
        }
    }

    // --- songs that cannot be played ---

    fn report(&mut self, message: String) {
        self.problem = Some((message, Instant::now()));
    }

    fn share_of(&self, path: &Path) -> Option<&Share> {
        self.shares.iter().find(|s| path.starts_with(&s.mount))
    }

    fn disk_name(&self, path: &Path) -> String {
        self.share_of(path).map(Share::label).unwrap_or_else(|| disk::name_of(path))
    }

    /// For the log: the network share or the disk a file is on, if it is not the computer's own
    fn origin(&self, path: &Path) -> String {
        let root = disk::root_of(path);
        let network = root.to_string_lossy().starts_with(r"\\") || (root.starts_with("/run/user") && root.components().count() > 4);
        match self.share_of(path) {
            Some(s) => format!(" (network share {})", s.label()),
            None if network => format!(" (network share {})", root.display()),
            None if root.file_name().is_some() => format!(" (disk {})", disk::name_of(path)),
            None => String::new(),
        }
    }

    fn learn(&mut self, s: Share) {
        log::info(format!("{} is the network share {}", s.mount.display(), s.label()));
        self.shares.retain(|x| x.mount != s.mount);
        self.shares.push(s);
        // the saved playlist has it too
        self.list_changed = true;
    }

    fn on_failure(&mut self, f: Failure) {
        let Some(path) = self.pl.current.and_then(|c| self.pl.entries.get(c)).map(|e| e.path.clone()) else {
            return self.halt();
        };
        log::warning(format!(
            "{} at {}: {}{}",
            match f {
                Failure::NotFound => "File not found",
                Failure::Denied => "No permission to read the file",
                Failure::Unsupported => "Not a playable audio file",
                Failure::Read => "Read error",
                Failure::Stalled => "The disk or server does not answer",
            },
            clock(self.position()),
            path.display(),
            self.origin(&path)
        ));
        if self.recovered || !self.worth_waiting(&path, f) {
            return self.give_up(&path, f);
        }
        self.recovered = true;
        let share = self.share_of(&path).cloned();
        let what = if share.is_some() { "Reconnecting to" } else { "Waiting for" };
        let m = format!("{what} {}...", self.disk_name(&path));
        log::info(m.clone());
        self.report(m);
        let (tx, result) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.recovery = Some(Recovery { result, cancel: cancel.clone() });
        thread::spawn(move || {
            let _ = tx.send(share::recover(&path, share.as_ref(), &cancel));
        });
    }

    /// Can the song become playable by itself?
    fn worth_waiting(&self, path: &Path, f: Failure) -> bool {
        // the files of a share that is not connected are "not found"
        matches!(f, Failure::Read | Failure::Stalled) || (f == Failure::NotFound && self.share_of(path).is_some())
    }

    fn poll_recovery(&mut self) {
        let Some(r) = &self.recovery else { return };
        let result = match r.result.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(Failure::Read),
            Ok(r) => r,
        };
        self.recovery = None;
        let Some(mut path) = self.pl.current.and_then(|c| self.pl.entries.get(c)).map(|e| e.path.clone()) else {
            return self.halt();
        };
        match result {
            Ok(moved) => {
                self.problem = None;
                log::info(format!("{} is back, going on at {}", self.disk_name(&path), clock(self.engine.position())));
                if let (Some(to), Some(s)) = (moved, self.share_of(&path).cloned()) {
                    self.pl.move_disk(&s.mount, &to);
                    path = path.strip_prefix(&s.mount).map(|p| to.join(p)).unwrap_or(path);
                    self.shares.retain(|x| x.mount != s.mount);
                    self.learn(Share { mount: to, url: s.url });
                }
                self.engine.load(path.clone(), self.engine.position());
                self.engine.set_paused(self.status == Status::Paused);
                self.request_missing_tags();
            }
            Err(f) => self.give_up(&path, f),
        }
    }

    fn request_missing_tags(&mut self) {
        for e in self.pl.entries.iter().filter(|e| e.meta.is_none()) {
            self.loader.request(e.path.clone());
        }
    }

    /// Says why the current song does not play and goes on with the next one that may
    fn give_up(&mut self, path: &Path, f: Failure) {
        let failed = self.pl.current;
        let mut title = String::new();
        if let Some(e) = failed.and_then(|c| self.pl.entries.get_mut(c)) {
            e.failed = true;
            title = e.title();
        }
        let m = match f {
            Failure::NotFound => format!("File not found: {title}"),
            Failure::Denied => format!("No permission to read {title}"),
            Failure::Unsupported => format!("Cannot play {title}"),
            Failure::Read | Failure::Stalled => format!("Cannot reach {}", self.disk_name(path)),
        };
        log::error(format!("{m} ({})", path.display()));
        self.report(m);
        if matches!(f, Failure::Read | Failure::Stalled) {
            self.down.push(disk::root_of(path));
        }
        self.failures += 1;
        let n = self.pl.entries.len();
        if self.status == Status::Playing && self.failures < n {
            // shuffle picks at random, so it gets more attempts to find a disk that works
            for _ in 0..if self.shuffle { n * 4 } else { n } {
                let Some(i) = self.pick(1) else { break };
                if !self.down.contains(&disk::root_of(&self.pl.entries[i].path)) {
                    return self.start(i);
                }
                self.pl.current = Some(i);
            }
        }
        // Play tries the same song again
        self.pl.current = failed;
        self.halt();
    }

    pub fn next(&mut self) {
        self.next_n(1);
    }

    pub fn prev(&mut self) {
        if self.shuffle {
            if let Some(i) = self.history.pop() {
                self.pl.current = None;
                self.play_index(i);
                return;
            }
        }
        self.next_n(-1);
    }

    pub fn seek_frac(&mut self, frac: f32) {
        if let Some(d) = self.duration() {
            if self.status != Status::Stopped {
                let to = d * frac.clamp(0.0, 0.999) as f64;
                log::debug(format!("Moved to {}", clock(to)));
                self.engine.seek(to);
            }
        }
    }

    pub fn duration(&self) -> Option<f64> {
        self.info.as_ref().map(|m| m.secs).filter(|s| *s > 0.0).or_else(|| {
            self.pl.current.and_then(|c| self.pl.entries.get(c)).and_then(|e| e.secs())
        })
    }

    pub fn position(&self) -> f64 {
        if self.status == Status::Stopped {
            0.0
        } else {
            self.engine.position()
        }
    }

    /// Seeks to an absolute time
    pub fn seek_secs(&mut self, secs: f64) {
        if let Some(d) = self.duration() {
            if self.status != Status::Stopped {
                let to = secs.clamp(0.0, (d - 0.5).max(0.0));
                log::debug(format!("Moved to {}", clock(to)));
                self.engine.seek(to);
            }
        }
    }

    /// Call regularly. Returns true if something visible changed.
    pub fn tick(&mut self, doubled: bool) -> bool {
        let mut changed = false;
        self.poll_adding();
        if let Some(found) = self.looking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.looking = None;
            self.missing = Some(found);
        }
        if let Some(f) = self.engine.take_failure() {
            self.on_failure(f);
            changed = true;
        }
        if self.recovery.is_some() {
            self.poll_recovery();
            changed |= self.recovery.is_none();
        } else if self.status == Status::Playing && self.engine.sounding() {
            self.recovered = false;
            self.failures = 0;
            if let Some(e) = self.pl.current.and_then(|c| self.pl.entries.get_mut(c)).filter(|e| e.failed) {
                e.failed = false;
                changed = true;
            }
        }
        let read = self.loader.poll();
        for s in self.loader.take_shares() {
            if !self.shares.contains(&s) {
                self.learn(s);
            }
        }
        for (path, m) in read {
            self.pl.set_meta(&path, &m);
            if self.pl.current.and_then(|c| self.pl.entries.get(c)).map(|e| e.path == path).unwrap_or(false) {
                self.info = Some(m);
            }
            changed = true;
        }
        if self.engine.take_finished() {
            match self.pick(1) {
                Some(i) => self.start(i),
                None => {
                    log::info("The end of the playlist");
                    self.stop()
                }
            }
            changed = true;
        }
        self.vis_moved = self.status == Status::Playing && self.vis.due();
        if self.vis_moved {
            let samples = self.engine.snapshot();
            self.vis.update(&samples, doubled);
        }
        changed
    }

    /// What is wrong or being waited for, while it is shown instead of the title
    pub fn message(&self) -> Option<&str> {
        let (m, since) = self.problem.as_ref()?;
        (self.status == Status::Stopped || self.recovery.is_some() || since.elapsed() < NOTICE).then_some(m)
    }

    /// The title shown in the marquee
    pub fn display_title(&self) -> String {
        if let Some(n) = &self.notice {
            return n.clone();
        }
        if let Some(m) = self.message() {
            return m.to_string();
        }
        match self.pl.current.and_then(|c| self.pl.entries.get(c).map(|e| (c, e))) {
            Some((i, e)) if self.status != Status::Stopped => {
                let t = match self.duration() {
                    Some(d) => format!(" ({}:{:02})", d as i64 / 60, d as i64 % 60),
                    None => String::new(),
                };
                format!("{}. {}{}", i + 1, e.title(), t)
            }
            _ => "mormiAmp".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(files: &[&str]) -> Player {
        let mut p = Player::new();
        p.engine.set_volume(0.0);
        p.add_known(files.iter().map(PathBuf::from).collect());
        p
    }

    fn run(p: &mut Player, what: &str, ok: impl Fn(&Player) -> bool) {
        let t = Instant::now();
        while !ok(p) {
            assert!(t.elapsed() < Duration::from_secs(10), "timed out: {what}: {}", p.display_title());
            p.tick(false);
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_list_of_missing_files_stops_even_with_repeat() {
        for shuffle in [false, true] {
            let mut p = player(&["/nonexistent/a.mp3", "/nonexistent/b.mp3", "/nonexistent/c.mp3"]);
            (p.repeat, p.shuffle) = (true, shuffle);
            p.play_index(0);
            run(&mut p, "stops", |p| p.status == Status::Stopped);
            assert!(p.display_title().starts_with("File not found: "), "{}", p.display_title());
            assert!(p.pl.entries[0].failed);
        }
    }

    /// A share whose server does not exist: no address macOS could connect to, so nothing appears on the screen
    #[cfg(unix)]
    #[test]
    fn a_share_that_cannot_be_connected_is_named() {
        let mut p = player(&["/Volumes/mormiamp-test/a.mp3"]);
        p.shares.push(Share { mount: "/Volumes/mormiamp-test".into(), url: "invalid://nas.local/x".into() });
        p.play_index(0);
        run(&mut p, "tries", |p| p.recovery.is_some());
        assert_eq!(p.display_title(), "Reconnecting to mormiamp-test on nas...");
        run(&mut p, "gives up", |p| p.status == Status::Stopped);
        assert_eq!(p.display_title(), "Cannot reach mormiamp-test on nas");
    }

    /// Plays a file on a share (over 30 s long), disconnects the share and plays it again:
    /// `MORMIAMP_TEST_FILE=<file> cargo test live_reconnect -- --ignored --nocapture`
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore]
    fn live_reconnect() {
        let file = std::env::var("MORMIAMP_TEST_FILE").expect("MORMIAMP_TEST_FILE");
        let mut p = player(&[&file]);
        p.play_index(0);
        run(&mut p, "plays, share known", |p| p.position() > 0.5 && p.shares.len() == 1);
        let s = p.shares[0].clone();
        p.stop();
        thread::sleep(Duration::from_millis(500));
        assert!(std::process::Command::new("umount").arg(&s.mount).status().unwrap().success());
        assert_eq!(share::mounted(&s), None);
        println!("{} disconnected", s.label());
        let t = Instant::now();
        p.play_index(0);
        run(&mut p, "reconnecting", |p| p.recovery.is_some());
        println!("{}", p.display_title());
        while p.recovery.is_some() && t.elapsed() < Duration::from_secs(60) {
            p.tick(false);
            thread::sleep(Duration::from_millis(5));
        }
        run(&mut p, "plays again", |p| p.position() > 0.5);
        println!("playing again {:?} after the click, from {}", t.elapsed(), p.pl.entries[0].path.display());
        assert!(!p.pl.entries[0].failed);
    }

    #[test]
    fn added_songs_wait_for_their_turn() {
        let dir = std::env::temp_dir().join(format!("mormiamp-test-{}-added", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("new.mp3"), "x").unwrap();
        for shuffle in [false, true] {
            let mut p = player(&["/nonexistent/1.mp3", "/nonexistent/2.mp3"]);
            p.pl.current = Some(1);
            p.shuffle = shuffle;
            // paused: the engine must not give up on the made-up files meanwhile
            p.status = Status::Paused;
            p.add(vec![dir.clone()], false);
            run(&mut p, "added", |p| p.pl.entries.len() == 3);
            assert_eq!(p.pl.current, Some(1));
            assert!(p.status == Status::Paused);
            // the new song is reached by the normal order, or by chance
            assert!((0..1000).any(|_| p.pick(1) == Some(2)));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn songs_on_a_dead_disk_are_skipped_together() {
        let mut p = player(&["/Volumes/dead/a.mp3", "/Volumes/dead/b.mp3", "/Volumes/dead/c.mp3", "/nonexistent/d.mp3"]);
        p.pl.current = Some(0);
        p.status = Status::Playing;
        p.give_up(Path::new("/Volumes/dead/a.mp3"), Failure::Stalled);
        if cfg!(unix) {
            assert_eq!(p.pl.current, Some(3));
        }
    }

    #[test]
    fn a_dead_disk_with_nothing_else_stops_at_the_song_that_failed() {
        let mut p = player(&["/Volumes/dead/a.mp3", "/Volumes/dead/b.mp3"]);
        p.repeat = true;
        p.pl.current = Some(1);
        p.status = Status::Playing;
        p.give_up(Path::new("/Volumes/dead/b.mp3"), Failure::Stalled);
        assert!(p.status == Status::Stopped);
        assert_eq!(p.pl.current, Some(1));
        assert!(p.display_title().starts_with("Cannot reach "));
        p.stop();
        assert_eq!(p.display_title(), "mormiAmp");
    }
}
