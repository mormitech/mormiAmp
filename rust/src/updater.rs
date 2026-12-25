//! "Check for updates", started only by the user (the app never contacts GitHub on its own).
//! Looks for the newest `v*` release of the repository, downloads the package for this
//! platform, verifies it against SHA256SUMS.txt and swaps the app with a small helper script.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::Sender,
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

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
    UpToDate,
    Available(Release),
    Downloaded(PathBuf),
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

fn download_verified(asset: &(String, String, u64), sums_url: &str) -> Result<PathBuf, String> {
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
    loop {
        let n = rd.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
    }
    drop(out);
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != expected {
        let _ = fs::remove_file(&dest);
        return Err("Checksum mismatch, the download was discarded".into());
    }
    Ok(dest)
}

pub fn download(release: &Release, tx: Sender<Msg>) {
    let (Some(asset), Some(sums)) = (release.asset.clone(), release.sums_url.clone()) else {
        let _ = tx.send(Msg::Failed("No package for this platform".into()));
        return;
    };
    std::thread::spawn(move || {
        let _ = tx.send(match download_verified(&asset, &sums) {
            Ok(p) => Msg::Downloaded(p),
            Err(e) => Msg::Failed(e),
        });
    });
}

fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Where the running app lives and whether we may replace it.
fn target() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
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

/// Swaps the app for the downloaded package with a detached helper; the caller must exit right after.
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
        // Windows: unpack mormiamp.exe from the zip, then swap once this process is gone
        let mut z = zip::ZipArchive::new(fs::File::open(pkg).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let mut f = z.by_name("mormiamp.exe").map_err(|_| "The downloaded archive does not contain the app".to_string())?;
        let new = stage.join("mormiamp.exe");
        std::io::copy(&mut f, &mut fs::File::create(&new).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        let cmd = stage.join("update.cmd");
        fs::write(&cmd, windows_script(pid, &cur, &new.display().to_string())).map_err(|e| e.to_string())?;
        spawn_detached(Command::new("cmd.exe").arg("/c").arg(&cmd))
    }
}

/// Batch file that waits for `pid`, puts `new` in place of `cur` and starts the app again.
/// The old exe is deleted only after the copy worked; otherwise it is moved back.
/// Waits with `ping`, because `timeout` refuses to run without a console input.
fn windows_script(pid: u32, cur: &str, new: &str) -> String {
    format!(
        r#"@echo off
set tries=0
:wait
tasklist /FI "PID eq {pid}" 2>nul | find "{pid}" >nul || goto swap
ping -n 2 127.0.0.1 >nul
goto wait
:swap
move /y "{cur}" "{cur}.old" >nul 2>nul && goto copy
set /a tries+=1
if %tries% geq 10 goto start
ping -n 2 127.0.0.1 >nul
goto swap
:copy
copy /y "{new}" "{cur}" >nul 2>nul || goto rollback
del "{cur}.old" >nul 2>nul
goto start
:rollback
del "{cur}" >nul 2>nul
move /y "{cur}.old" "{cur}" >nul 2>nul
:start
start "" "{cur}"
"#
    )
    .replace('\n', "\r\n")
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
        cmd.creation_flags(0x08000000 | 0x00000008); // no window, detached
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

pub fn open_page(url: &str) {
    let url = if allowed(url) { url } else { PAGE };
    let _ = if cfg!(target_os = "macos") {
        Command::new("open").arg(url).spawn()
    } else if cfg!(windows) {
        Command::new("cmd").args(["/c", "start", "", url]).spawn()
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
    fn windows_script_rolls_back() {
        let s = windows_script(42, r"C:\a b\app.exe", r"C:\a b\stage\app.exe");
        assert!(!s.replace("\r\n", "").contains('\n'));
        let at = |l: &str| s.lines().position(|x| x == l).unwrap_or_else(|| panic!("missing line: {l}"));
        let copy = at(r#"copy /y "C:\a b\stage\app.exe" "C:\a b\app.exe" >nul 2>nul || goto rollback"#);
        let del_old = at(r#"del "C:\a b\app.exe.old" >nul 2>nul"#);
        let rollback = at(":rollback");
        let restore = at(r#"move /y "C:\a b\app.exe.old" "C:\a b\app.exe" >nul 2>nul"#);
        assert!(copy < del_old && del_old < rollback && rollback < restore && restore < at(":start"));
        assert_eq!(s.lines().nth(rollback - 1), Some("goto start"));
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
