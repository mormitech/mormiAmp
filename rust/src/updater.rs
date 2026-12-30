//! "Check for updates", started only by the user (the app never contacts GitHub on its own).
//! Looks for the newest `v*` release of the repository, downloads the package for this
//! platform, verifies it against SHA256SUMS.txt and swaps the app: with a small helper script, on Windows by itself.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{mpsc::Sender, Mutex},
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::log;

const REPO: &str = "mormitech/mormiAmp";
const TAG_PREFIX: &str = "v";
pub const PAGE: &str = "https://github.com/mormitech/mormiAmp/releases";

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub struct Release {
    pub version: String,
    pub notes: String,
    pub page: String,
    /// download url and size of the package for this platform, if the release has one
    pub asset: Option<(String, String, u64)>,
    pub sums_url: Option<String>,
}

pub enum Msg {
    /// a step of the update, shown instead of the song's title
    Progress(String),
    UpToDate,
    Available(Release),
    /// the new version starts when this process ends
    Installed,
    Failed(String),
}

/// File name of the package for this platform (matches the CI workflow).
pub fn asset_name() -> Option<&'static str> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("mormiAmp-macos-arm64.zip")
    } else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("mormiAmp-windows-x64.zip")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("mormiAmp-linux-x64.tar.gz")
    } else {
        None
    }
}

fn parse_version(v: &str) -> Option<[u64; 3]> {
    let v = v.trim().trim_start_matches('v');
    let core = v.split(['-', '+']).next()?;
    let mut it = core.split('.').map(|p| p.parse::<u64>());
    Some([it.next()?.ok()?, it.next()?.ok()?, it.next()?.ok()?])
}

pub fn newer(a: &str, b: &str) -> bool {
    matches!((parse_version(a), parse_version(b)), (Some(x), Some(y)) if x > y)
}

fn allowed(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', ':']).next().unwrap_or("");
    host == "api.github.com" || host == "github.com" || host.ends_with(".githubusercontent.com")
}

/// GET restricted to GitHub hosts; redirects are followed by hand so every hop is checked.
fn get(url: &str) -> Result<Box<dyn Read + Send + Sync>, String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .build();
    let mut current = url.to_string();
    for _ in 0..6 {
        if !allowed(&current) {
            return Err(format!("Refusing to fetch {current}"));
        }
        let res = agent
            .get(&current)
            .set("User-Agent", &format!("mormiAmp/{VERSION}"))
            .set("Accept", "application/vnd.github+json")
            .call();
        match res {
            Ok(r) if (300..400).contains(&r.status()) => match r.header("location") {
                Some(l) => current = l.to_string(),
                None => return Err("Bad redirect".into()),
            },
            Ok(r) => return Ok(r.into_reader()),
            Err(ureq::Error::Status(c, r)) if (300..400).contains(&c) => match r.header("location") {
                Some(l) => current = l.to_string(),
                None => return Err("Bad redirect".into()),
            },
            Err(ureq::Error::Status(c, _)) => return Err(format!("GitHub answered HTTP {c}")),
            Err(e) => return Err(format!("Could not reach GitHub: {e}")),
        }
    }
    Err("Too many redirects".into())
}

fn latest() -> Result<Option<Release>, String> {
    let mut body = String::new();
    get(&format!("https://api.github.com/repos/{REPO}/releases?per_page=30"))?
        .read_to_string(&mut body)
        .map_err(|e| e.to_string())?;
    let list: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let mut best: Option<(String, &Value)> = None;
    for r in list.as_array().ok_or("Unexpected answer from GitHub")? {
        if r["draft"].as_bool() == Some(true) {
            continue;
        }
        let Some(tag) = r["tag_name"].as_str().and_then(|t| t.strip_prefix(TAG_PREFIX)) else { continue };
        if parse_version(tag).is_none() {
            continue;
        }
        if best.as_ref().map_or(true, |(v, _)| newer(tag, v)) {
            best = Some((tag.to_string(), r));
        }
    }
    let Some((version, r)) = best else { return Ok(None) };
    let assets = r["assets"].as_array().cloned().unwrap_or_default();
    let find = |name: &str| {
        assets.iter().find(|a| a["name"].as_str() == Some(name)).and_then(|a| {
            Some((a["name"].as_str()?.to_string(), a["browser_download_url"].as_str()?.to_string(), a["size"].as_u64().unwrap_or(0)))
        })
    };
    Ok(Some(Release {
        version,
        notes: r["body"].as_str().unwrap_or("").to_string(),
        page: r["html_url"].as_str().unwrap_or(PAGE).to_string(),
        asset: asset_name().and_then(find).map(|(n, u, s)| (n, u, s)),
        sums_url: find("SHA256SUMS.txt").map(|a| a.1),
    }))
}

/// The newest release if it is newer than this app. Blocks.
pub fn find_update() -> Result<Option<Release>, String> {
    Ok(latest()?.filter(|r| newer(&r.version, VERSION)))
}

pub fn check(tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let msg = match find_update() {
            Ok(Some(r)) => Msg::Available(r),
            Ok(None) => Msg::UpToDate,
            Err(e) => Msg::Failed(e),
        };
        let _ = tx.send(msg);
    });
}

/// `progress` gets the bytes so far
fn download_verified(asset: &(String, String, u64), sums_url: &str, progress: &mut dyn FnMut(u64)) -> Result<PathBuf, String> {
    let mut sums = String::new();
    get(sums_url)?.read_to_string(&mut sums).map_err(|e| e.to_string())?;
    let expected = sums
        .lines()
        .filter_map(|l| {
            let (h, n) = l.trim().split_once(char::is_whitespace)?;
            (n.trim().trim_start_matches('*') == asset.0).then(|| h.to_lowercase())
        })
        .next()
        .ok_or("The release has no checksum for this package")?;

    let dir = std::env::temp_dir().join(format!("mormiamp-update-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dest = dir.join(Path::new(&asset.0).file_name().ok_or("Bad file name")?);
    let mut out = fs::File::create(&dest).map_err(|e| e.to_string())?;
    let mut rd = get(&asset.1)?;
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut done = 0;
    loop {
        let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done);
    }
    drop(out);
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != expected {
        let _ = fs::remove_file(&dest);
        return Err("Checksum mismatch, the download was discarded".into());
    }
    Ok(dest)
}

/// Downloads the package and installs it
pub fn update(release: &Release, tx: Sender<Msg>) {
    let (Some(asset), Some(sums)) = (release.asset.clone(), release.sums_url.clone()) else {
        let _ = tx.send(Msg::Failed("No package for this platform".into()));
        return;
    };
    std::thread::spawn(move || {
        let mut last = progress_text(0, asset.2);
        let _ = tx.send(Msg::Progress(last.clone()));
        let pkg = download_verified(&asset, &sums, &mut |done| {
            let text = progress_text(done, asset.2);
            if text != last {
                last = text.clone();
                let _ = tx.send(Msg::Progress(text));
            }
        });
        let done = pkg.and_then(|p| {
            log::info("The update is downloaded and its checksum is right");
            let _ = tx.send(Msg::Progress("Installing the update...".into()));
            install(&p)
        });
        let _ = tx.send(match done {
            Ok(()) => Msg::Installed,
            Err(e) => Msg::Failed(e),
        });
    });
}

fn progress_text(done: u64, total: u64) -> String {
    match (done * 100).checked_div(total) {
        Some(p) => format!("Downloading update: {}%", p.min(100)),
        None => format!("Downloading update: {} MB", done >> 20),
    }
}

/// `--update-test`: downloads the newest release and installs it over this copy, without a window.
/// `packaging/update-test.sh` uses it.
pub fn update_test() -> Result<String, String> {
    let r = latest()?.ok_or("No release found")?;
    let (Some(asset), Some(sums)) = (r.asset, r.sums_url) else {
        return Err(format!("Release {} has no package or checksum file for this system", r.version));
    };
    install(&download_verified(&asset, &sums, &mut |_| {})?)?;
    // whatever comes next has to wait for this process, as for a real player
    std::thread::sleep(Duration::from_secs(3));
    Ok(r.version)
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Where the running app lives and whether we may replace it.
fn target() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    // started through a link, the app is where the link points
    let exe = plain_path(fs::canonicalize(&exe).unwrap_or(exe));
    let root = if cfg!(target_os = "macos") {
        // .../mormiAmp.app/Contents/MacOS/mormiamp
        let app = exe.ancestors().nth(3).ok_or("Unexpected app location")?.to_path_buf();
        if app.extension().and_then(|e| e.to_str()) != Some("app") {
            return Err("Not running from an .app bundle (development build)".into());
        }
        app
    } else {
        exe
    };
    let parent = root.parent().ok_or("Unexpected app location")?;
    let probe = parent.join(".mormiamp-write-test");
    fs::File::create(&probe).map_err(|_| format!("The folder {} is not writable", parent.display()))?;
    let _ = fs::remove_file(probe);
    Ok(root)
}

/// True when this build can replace itself.
pub fn can_install() -> bool {
    asset_name().is_some() && target().is_ok()
}

/// Swaps the app for the downloaded package; the caller must exit right after. On macOS and Linux a detached
/// helper does it once this process is gone, on Windows it is done here and `restart` starts the new version.
pub fn install(pkg: &Path) -> Result<(), String> {
    let current = target()?;
    let parent = current.parent().ok_or("Unexpected app location")?;
    let stage = parent.join(format!(".mormiamp-update-{}", std::process::id()));
    fs::create_dir_all(&stage).map_err(|e| e.to_string())?;
    let pid = std::process::id();
    let cur = current.display().to_string();
    let stg = stage.display().to_string();

    if cfg!(target_os = "macos") {
        let ok = Command::new("/usr/bin/ditto").args(["-x", "-k"]).arg(pkg).arg(&stage).status().map_err(|e| e.to_string())?;
        let app = fs::read_dir(&stage)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().and_then(|e| e.to_str()) == Some("app"));
        let Some(app) = app.filter(|a| ok.success() && a.join("Contents/Info.plist").exists()) else {
            let _ = fs::remove_dir_all(&stage);
            return Err("The downloaded archive does not contain an app".into());
        };
        let _ = Command::new("/usr/bin/xattr").args(["-dr", "com.apple.quarantine"]).arg(&app).status();
        let new = app.display().to_string();
        let old = format!("{cur}.old");
        run_helper(&format!(
            "while kill -0 {pid} 2>/dev/null; do sleep 0.2; done\n\
             mv {c} {o} || {{ open {c}; exit 1; }}\n\
             if mv {n} {c}; then rm -rf {o}; else mv {o} {c}; fi\n\
             rm -rf {s}\nopen {c}\n",
            c = sh_quote(&cur), o = sh_quote(&old), n = sh_quote(&new), s = sh_quote(&stg)
        ))
    } else if cfg!(target_os = "linux") {
        let ok = Command::new("tar").arg("-xzf").arg(pkg).arg("-C").arg(&stage).status().map_err(|e| e.to_string())?;
        let new = stage.join("mormiamp");
        if !ok.success() || !new.exists() {
            let _ = fs::remove_dir_all(&stage);
            return Err("The downloaded archive does not contain the app".into());
        }
        run_helper(&format!(
            "while kill -0 {pid} 2>/dev/null; do sleep 0.2; done\n\
             chmod +x {n}\nmv -f {n} {c} || cp -f {n} {c}\nrm -rf {s}\nnohup {c} >/dev/null 2>&1 &\n",
            c = sh_quote(&cur), n = sh_quote(&new.display().to_string()), s = sh_quote(&stg)
        ))
    } else {
        let done = unpack_exe(pkg, &stage.join("mormiamp.exe")).and_then(|new| swap(&current, &new));
        let _ = fs::remove_dir_all(&stage);
        done?;
        *RESTART.lock().unwrap() = Some(current);
        Ok(())
    }
}

fn unpack_exe(pkg: &Path, to: &Path) -> Result<PathBuf, String> {
    let mut z = zip::ZipArchive::new(fs::File::open(pkg).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut f = z.by_name("mormiamp.exe").map_err(|_| "The downloaded archive does not contain the app".to_string())?;
    std::io::copy(&mut f, &mut fs::File::create(to).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(to.to_path_buf())
}

/// The updated exe, to be started when this process ends (Windows)
static RESTART: Mutex<Option<PathBuf>> = Mutex::new(None);
/// Tells the new version that the old one is just ending
const AFTER_UPDATE: &str = "MORMIAMP_AFTER_UPDATE";

fn old_exe(exe: &Path) -> PathBuf {
    let mut p = exe.as_os_str().to_owned();
    p.push(".old");
    p.into()
}

/// Puts `new` in place of `cur`, which may be running: Windows does not let a running exe be deleted or written,
/// but it can be renamed. So no script has to wait for the end of this process, and no console is involved.
/// If the new one cannot be put there, the old one is moved back.
fn swap(cur: &Path, new: &Path) -> Result<(), String> {
    let old = old_exe(cur);
    patiently(|| fs::rename(cur, &old)).map_err(|e| format!("Could not move the old version away: {e}"))?;
    patiently(|| fs::rename(new, cur)).map_err(|e| match patiently(|| fs::rename(&old, cur)) {
        Ok(()) => format!("Could not put the new version in place: {e}"),
        Err(b) => format!("Could not put the new version in place: {e}. The old one is now {}: {b}", old.display()),
    })
}

/// A virus scanner may hold a new file for a moment
fn patiently(f: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut left = 25;
    loop {
        match f() {
            Err(e) if left > 0 && e.kind() != std::io::ErrorKind::NotFound => left -= 1,
            r => return r,
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Starts the version `install` has put in place, if it has. The last thing this process does.
pub fn restart() {
    if let Some(exe) = RESTART.lock().unwrap().take() {
        if let Err(e) = spawn_detached(Command::new(&exe).env(AFTER_UPDATE, "1")) {
            log::error(format!("Could not start the new version: {e}"));
        }
    }
}

/// Deletes the exe the last update has replaced (Windows). Right after the update it waits for the old version
/// to end, which still has the MCP port and the settings: its exe can be deleted only then.
pub fn clean_up() {
    let after_update = std::env::var_os(AFTER_UPDATE).is_some();
    std::env::remove_var(AFTER_UPDATE);
    let Some(old) = std::env::current_exe().ok().filter(|_| cfg!(windows)).map(|e| old_exe(&e)) else { return };
    let tries = if after_update { 100 } else { 1 };
    for _ in 0..tries {
        if !old.exists() || fs::remove_file(&old).is_ok() {
            return;
        }
        if after_update {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn helper_log() -> PathBuf {
    std::env::temp_dir().join("mormiamp-update.log")
}

/// Puts what the helper script of an update from 0.13.1 (Windows) wrote into the log, once
pub fn report_last() {
    let path = helper_log();
    let Ok(text) = fs::read(&path) else { return };
    let text = String::from_utf8_lossy(&text);
    let failed = text.contains("FAILED");
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let m = format!("Update helper: {}", l.trim());
        if failed { log::error(m) } else { log::info(m) }
    }
    let _ = fs::rename(&path, path.with_extension("last.log"));
}

/// Windows' canonical paths start with \\?\ (\\?\C:\..., \\?\UNC\server\...), which its command line tools refuse
fn plain_path(p: PathBuf) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        p
    }
}

fn run_helper(script: &str) -> Result<(), String> {
    let path = std::env::temp_dir().join(format!("mormiamp-update-{}.sh", std::process::id()));
    fs::write(&path, format!("#!/bin/sh\n{script}")).map_err(|e| e.to_string())?;
    spawn_detached(Command::new("/bin/sh").arg(&path))
}

pub fn spawn_detached(cmd: &mut Command) -> Result<(), String> {
    use std::process::Stdio;
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP
        cmd.creation_flags(0x08000000 | 0x00000200);
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn open_page(url: &str) {
    let url = if allowed(url) { url } else { PAGE };
    let _ = if cfg!(target_os = "macos") {
        Command::new("open").arg(url).spawn()
    } else if cfg!(windows) {
        return drop(spawn_detached(Command::new("rundll32").args(["url.dll,FileProtocolHandler", url])));
    } else {
        Command::new("xdg-open").arg(url).spawn()
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert!(newer("0.5.1", "0.5.0"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(!newer("0.5.0", "0.5.0"));
        assert!(!newer("dev", "0.5.0"));
        assert!(newer("0.10.0", "0.9.0"));
    }
    #[test]
    fn swaps_or_rolls_back() {
        let dir = std::env::temp_dir().join(format!("mormiamp-swap-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (cur, new) = (dir.join("a & \u{e1}.exe"), dir.join("new.exe"));
        fs::write(&cur, "1").unwrap();
        fs::write(&new, "2").unwrap();
        swap(&cur, &new).unwrap();
        assert_eq!(fs::read(&cur).unwrap(), b"2");
        assert_eq!(fs::read(old_exe(&cur)).unwrap(), b"1");
        // there is no new one any more: the current one comes back
        assert!(swap(&cur, &new).is_err());
        assert_eq!(fs::read(&cur).unwrap(), b"2");
        assert!(!old_exe(&cur).exists());
        fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn plain_paths() {
        assert_eq!(plain_path(r"\\?\C:\Users\me\a.exe".into()), PathBuf::from(r"C:\Users\me\a.exe"));
        assert_eq!(plain_path(r"\\?\UNC\srv\share\a.exe".into()), PathBuf::from(r"\\srv\share\a.exe"));
        assert_eq!(plain_path("/Applications/mormiAmp.app".into()), PathBuf::from("/Applications/mormiAmp.app"));
    }
    #[test]
    fn progress() {
        assert_eq!(progress_text(21, 50), "Downloading update: 42%");
        assert_eq!(progress_text(3 << 20, 0), "Downloading update: 3 MB");
    }
    #[test]
    fn hosts() {
        assert!(allowed("https://github.com/x"));
        assert!(allowed("https://objects.githubusercontent.com/a?b=c"));
        assert!(!allowed("http://github.com/x"));
        assert!(!allowed("https://github.com.evil.com/x"));
        assert!(!allowed("https://evilgithub.com/x"));
    }
}

#[cfg(test)]
mod net {
    #[test]
    #[ignore]
    fn live_lookup() {
        let r = super::latest().unwrap();
        println!("latest release: {:?}", r.map(|r| r.version));
    }
}
