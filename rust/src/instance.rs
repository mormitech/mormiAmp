//! Running players find each other here, so that files opened from outside reach the player that is already
//! open instead of starting another one.
//!
//! Every player has a file in the `instances` folder next to the settings: where it listens on this computer, and
//! a secret only this user can read. It holds a lock on the file while it runs, so that what a crash left behind
//! is recognized. A mormiAmp started with files looks for a running player, hands the files over and ends.

use std::{
    fs::{self, File, TryLockError},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
    time::{Duration, Instant, SystemTime},
};

use serde_json::{json, Value};

use crate::config;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// replaces the playlist and plays
    Open,
    /// goes to the end of the playlist
    Add,
}

/// What the command line asks for
#[derive(PartialEq, Debug, Default)]
pub struct Args {
    pub add: bool,
    /// in a player of its own, whatever the setting says
    pub new: bool,
    pub paths: Vec<PathBuf>,
}

pub fn parse_args(args: impl Iterator<Item = std::ffi::OsString>) -> Args {
    let mut out = Args::default();
    for (i, a) in args.enumerate() {
        match a.to_str() {
            Some("--open") if i == 0 => {}
            Some("--add") if i == 0 => out.add = true,
            Some("--new") if i == 0 => out.new = true,
            // the other player has its own current folder
            _ => out.paths.push(std::path::absolute(&a).unwrap_or(a.into())),
        }
    }
    out
}

// --- files waiting for the app ---

/// Windows starts one mormiAmp for each of the selected files. What comes within this time of each other was
/// opened in one go: it goes to one player and one playlist.
const ONE_GO: Duration = Duration::from_millis(1000);
/// How long to wait for more of them before the playlist is replaced, so that they can be put in order
const QUIET: Duration = Duration::from_millis(if cfg!(windows) { 250 } else { 0 });
const MAX_REQUEST: u64 = 64 * 1024 * 1024;

struct Waiting {
    mode: Mode,
    /// came from the system (macOS) and not from another mormiAmp, which has looked at the setting already
    system: bool,
    paths: Vec<PathBuf>,
}

struct Queue {
    waiting: Vec<Waiting>,
    /// when files came last, and when the app last took some to open
    last: Option<Instant>,
    opened: Option<Instant>,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue::new());

/// Files opened from outside, for the app
#[derive(Debug, PartialEq, Default)]
pub struct Batch {
    pub open: Vec<PathBuf>,
    pub add: Vec<PathBuf>,
    /// the files to open belong to the ones opened a moment ago
    pub more: bool,
    pub system: bool,
}

impl Queue {
    const fn new() -> Queue {
        Queue { waiting: Vec::new(), last: None, opened: None }
    }

    /// `new`: the files want a player of their own. This one is only right if it was just opened for others of them.
    fn offer(&mut self, now: Instant, w: Waiting, new: bool) -> bool {
        if new && !self.last.is_some_and(|t| now - t < ONE_GO) {
            return false;
        }
        self.waiting.push(w);
        self.last = Some(now);
        true
    }

    fn take(&mut self, now: Instant, quiet: Duration) -> Option<Batch> {
        let last = self.last.filter(|t| !self.waiting.is_empty() && now - *t >= quiet)?;
        let mut b = Batch { system: self.waiting.iter().any(|w| w.system), ..Batch::default() };
        let several = self.waiting.len() > 1;
        for w in self.waiting.drain(..) {
            if w.mode == Mode::Open { &mut b.open } else { &mut b.add }.extend(w.paths);
        }
        if several {
            // they were started side by side and came in any order
            for l in [&mut b.open, &mut b.add] {
                l.sort_by_key(|p| p.to_string_lossy().to_lowercase());
            }
        }
        if !b.open.is_empty() {
            b.more = self.opened.is_some_and(|t| now - t < ONE_GO);
            self.opened = Some(last.max(now - quiet));
        }
        Some(b)
    }
}

/// Files the system asks this player to open
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn from_system(mode: Mode, paths: Vec<PathBuf>) {
    if let Ok(mut q) = QUEUE.lock() {
        q.offer(Instant::now(), Waiting { mode, system: true, paths }, false);
    }
}

pub fn take() -> Option<Batch> {
    QUEUE.lock().ok()?.take(Instant::now(), QUIET)
}

// --- finding each other ---

/// This player, for the others. They stop finding it when it is dropped.
pub struct Instance {
    path: PathBuf,
    file: File,
    /// how many others were running at the start
    pub others: usize,
}

impl Instance {
    fn register(dir: &Path, others: usize, accept: impl Fn(Waiting, bool) -> bool + Send + 'static) -> io::Result<Instance> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).map_err(|_| io::ErrorKind::Other)?;
        let secret: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let port = listener.local_addr()?.port();
        let path = dir.join(format!("{}-{port}", std::process::id()));
        let _ = fs::remove_file(&path);
        let mut options = fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&path)?;
        write!(file, "{} {port} {secret}", std::process::id())?;
        // shared: the others can read it, but cannot get the lock for themselves
        file.lock_shared()?;
        thread::spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(s) => drop(receive(s, &secret, &accept)),
                    Err(_) => thread::sleep(Duration::from_millis(100)),
                }
            }
        });
        Ok(Instance { path, file, others })
    }

    /// The user is at this one: it gets the next files
    pub fn touch(&self) {
        let _ = self.file.set_modified(SystemTime::now());
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn receive(stream: TcpStream, secret: &str, accept: &dyn Fn(Waiting, bool) -> bool) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut line = String::new();
    BufReader::new(&stream).take(MAX_REQUEST).read_line(&mut line)?;
    let v: Value = serde_json::from_str(&line)?;
    if v["secret"] != secret {
        return Ok(());
    }
    let paths: Vec<PathBuf> = v["paths"].as_array().into_iter().flatten().filter_map(Value::as_str).map(PathBuf::from).collect();
    let mode = if v["add"] == true { Mode::Add } else { Mode::Open };
    let ok = !paths.is_empty() && accept(Waiting { mode, system: false, paths }, v["new"] == true);
    (&stream).write_all(if ok { b"ok\n" } else { b"no\n" })
}

/// The running players, the one used last first. Removes what ended ones have left.
fn running(dir: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    for e in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        // "<process>-<port>"; the lock file is not one
        if !e.file_name().to_string_lossy().contains('-') {
            continue;
        }
        let Ok(f) = File::open(&path) else { continue };
        match f.try_lock() {
            Err(TryLockError::WouldBlock) => all.push((e.metadata().and_then(|m| m.modified()).ok(), path)),
            _ => {
                drop(f);
                let _ = fs::remove_file(&path);
            }
        }
    }
    all.sort();
    all.into_iter().rev().map(|a| a.1).collect()
}

/// Whether the player has taken the files
fn hand_over(to: &Path, args: &Args, new: bool) -> Option<()> {
    let text = fs::read_to_string(to).ok()?;
    let mut parts = text.split(' ');
    let (pid, port, secret) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?);
    let paths = args.paths.iter().map(|p| p.to_str()).collect::<Option<Vec<_>>>()?;
    let mut s = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    if !args.add {
        allow_foreground(pid);
    }
    s.write_all(format!("{}\n", json!({"secret": secret, "add": args.add, "new": new, "paths": paths})).as_bytes()).ok()?;
    let mut answer = String::new();
    BufReader::new(s).read_line(&mut answer).ok()?;
    (answer.trim() == "ok").then_some(())
}

/// Only the program the user has just started may bring a window to the front, or let another one do it
#[allow(unused_variables)]
fn allow_foreground(pid: u32) {
    #[cfg(windows)]
    // SAFETY: plain call without pointers.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(pid);
    }
}

fn start_in(dir: &Path, args: Args, own_player: bool, accept: impl Fn(Waiting, bool) -> bool + Clone + Send + 'static) -> Result<Option<Instance>, String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // of several started at once, one becomes the player and the others find it
    let lock = File::create(dir.join("lock")).map_err(|e| e.to_string())?;
    let _ = lock.lock();
    let others = running(dir);
    let new = args.new || (own_player && !args.add);
    if !args.paths.is_empty() && !args.new && others.iter().any(|o| hand_over(o, &args, new).is_some()) {
        return Ok(None);
    }
    let me = Instance::register(dir, others.len(), accept.clone()).map_err(|e| e.to_string());
    if !args.paths.is_empty() {
        accept(Waiting { mode: if args.add { Mode::Add } else { Mode::Open }, system: false, paths: args.paths }, false);
    }
    me.map(Some)
}

/// Hands the files over to a running player, as the setting says. True if one has taken them: this process is done.
/// Otherwise this is a player others can find (or why not), and it gets the files itself.
pub fn start(args: Args) -> (bool, Result<Instance, String>) {
    let accept = |w: Waiting, new: bool| QUEUE.lock().is_ok_and(|mut q| q.offer(Instant::now(), w, new));
    let started = match config::dir() {
        Some(d) => start_in(&d.join("instances"), args, config::load_settings().new_instance, accept),
        None => Err("there is no settings folder".into()),
    };
    match started {
        Ok(Some(me)) => (false, Ok(me)),
        Ok(None) => (true, Err("the files are in another one".into())),
        Err(e) => (false, Err(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn open(p: &str) -> Waiting {
        Waiting { mode: Mode::Open, system: false, paths: vec![p.into()] }
    }

    fn args(list: &[&str]) -> Args {
        parse_args(list.iter().map(|a| a.into()))
    }

    #[test]
    fn command_line() {
        let here = std::env::current_dir().unwrap();
        assert_eq!(args(&["a.mp3", "--add"]), Args { paths: vec![here.join("a.mp3"), here.join("--add")], ..Args::default() });
        assert_eq!(args(&["--add", "b"]), Args { add: true, paths: vec![here.join("b")], ..Args::default() });
        assert!(args(&["--new", "b"]).new && args(&["--open"]).paths.is_empty());
    }

    #[test]
    fn files_opened_in_one_go_stay_together() {
        let (mut q, t, ms) = (Queue::new(), Instant::now(), Duration::from_millis);
        assert!(!q.offer(t, open("z"), true), "nothing was opened here");
        assert!(q.offer(t, open("B"), false));
        assert!(q.offer(t + ms(100), open("a"), true));
        assert_eq!(q.take(t + ms(200), ms(250)), None);
        let b = q.take(t + ms(350), ms(250)).unwrap();
        assert_eq!((b.open, b.more), (vec!["a".into(), "B".into()], false));
        // a late one joins them, a later one replaces them
        assert!(q.offer(t + ms(600), open("c"), true));
        assert!(q.take(t + ms(850), ms(250)).unwrap().more);
        assert!(!q.offer(t + ms(3000), open("d"), true));
        assert!(q.offer(t + ms(3000), open("d"), false));
        assert!(!q.take(t + ms(3250), ms(250)).unwrap().more);
    }

    #[test]
    fn a_second_start_finds_the_first() {
        let dir = std::env::temp_dir().join(format!("mormiamp-instances-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let player = || {
            let got = Arc::new(Mutex::new(Vec::<(Mode, bool, PathBuf)>::new()));
            let g = got.clone();
            let accept = move |w: Waiting, new: bool| {
                g.lock().unwrap().push((w.mode, new, w.paths[0].clone()));
                !new
            };
            (got, accept)
        };
        let (got1, accept1) = player();
        let (got2, accept2) = player();
        fs::create_dir_all(&dir).unwrap();
        // left by a crash
        fs::write(dir.join("1-2"), "1 2 x").unwrap();
        let one = start_in(&dir, args(&[]), false, accept1).unwrap().unwrap();
        assert_eq!((one.others, dir.join("1-2").exists()), (0, false));
        assert!(start_in(&dir, args(&["/x y \u{e1}.mp3"]), false, accept2.clone()).unwrap().is_none());
        assert!(start_in(&dir, args(&["--add", "/b"]), true, accept2.clone()).unwrap().is_none());
        assert!(got2.lock().unwrap().is_empty());
        // in its own player: the first one is asked and does not want it
        let two = start_in(&dir, args(&["/c"]), true, accept2).unwrap().unwrap();
        assert_eq!(two.others, 1);
        assert_eq!(got2.lock().unwrap().len(), 1);
        let got: Vec<_> = got1.lock().unwrap().iter().map(|g| (g.0, g.1)).collect();
        assert_eq!(got, [(Mode::Open, false), (Mode::Add, false), (Mode::Open, true)]);
        // the one used last is asked first
        thread::sleep(Duration::from_millis(20));
        one.touch();
        assert_eq!(running(&dir)[0], one.path);
        drop(one);
        assert_eq!(running(&dir), [two.path.clone()]);
        drop(two);
        fs::remove_dir_all(&dir).unwrap();
    }
}
