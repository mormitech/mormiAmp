//! "Open in mormiAmp" and "Add to mormiAmp playlist" in the right-click menu of audio files, M3U playlists and folders.
//!
//! - Windows: Explorer's menu, in the user's part of the registry.
//! - Linux: the menus of Dolphin (KDE), Nemo (Cinnamon) and Nautilus (GNOME, in its Scripts submenu), if installed.
//! - macOS: services in the app's Info.plist (`packaging/macos-app.sh`); `platform` receives them.

#![cfg_attr(target_os = "macos", allow(dead_code))]

use std::path::{Path, PathBuf};

use crate::log;

/// Whether this system's menus are set up here, and can be turned off in Preferences
pub const HERE: bool = cfg!(not(target_os = "macos"));

/// The types `packaging` offers mormiAmp for, and playlists
const TYPES: [&str; 14] = ["mp3", "flac", "ogg", "oga", "wav", "m4a", "aac", "opus", "aif", "aiff", "mka", "caf", "m3u", "m3u8"];
/// Name, label, option on the command line
const ENTRIES: [(&str, &str, &str); 2] = [("1open", "Open in mormiAmp", "--open"), ("2add", "Add to mormiAmp playlist", "--add")];

/// At the start: puts the entries there, unless another copy of mormiAmp has them
pub fn keep() {
    if HERE && !cfg!(debug_assertions) {
        std::thread::spawn(|| report(install(false)));
    }
}

pub fn set(on: bool) {
    report(if on { install(true) } else { remove() });
}

fn report(r: Result<bool, String>) {
    match r {
        Ok(true) => log::info("Changed mormiAmp's entries in the right-click menu of files and folders"),
        Ok(false) => {}
        Err(e) => log::error(format!("Right-click menu of files and folders: {e}")),
    }
}

fn exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

/// Whether the entries belong to another mormiAmp that is still there
fn others(command: &str, exe: &Path) -> bool {
    let theirs = command.split('"').nth(1).map(Path::new);
    theirs.is_some_and(|t| t != exe && t.exists())
}

// --- Windows ---

#[cfg(windows)]
mod registry {
    use std::ptr::null;
    use windows_sys::Win32::System::Registry::{RegDeleteTreeW, RegGetValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    /// An empty name is the key's default value
    pub fn get(key: &str, name: &str) -> Option<String> {
        let (key, name) = (wide(key), wide(name));
        let mut buf = vec![0u16; 2048];
        let mut bytes = buf.len() as u32 * 2;
        // SAFETY: zero-terminated names; the buffer has the size given.
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut bytes) };
        (r == 0).then(|| String::from_utf16_lossy(&buf[..(bytes as usize / 2).saturating_sub(1)]))
    }

    pub fn set(key: &str, name: &str, value: &str) -> Result<(), String> {
        let (k, n, v) = (wide(key), wide(name), wide(value));
        // SAFETY: zero-terminated strings; the size is that of the value with its zero.
        let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, k.as_ptr(), n.as_ptr(), REG_SZ, v.as_ptr().cast(), v.len() as u32 * 2) };
        if r == 0 { Ok(()) } else { Err(format!("cannot write {key}: {}", std::io::Error::from_raw_os_error(r as i32))) }
    }

    pub fn delete(key: &str) {
        let k = wide(key);
        // SAFETY: a zero-terminated name.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, k.as_ptr()) };
    }

    /// Explorer reads the menus again
    pub fn changed() {
        use windows_sys::Win32::UI::Shell::{SHChangeNotify, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
        // SAFETY: this event has no items.
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
    }
}

#[cfg(windows)]
fn keys() -> Vec<String> {
    let classes = TYPES.iter().map(|t| format!(r"SystemFileAssociations\.{t}")).chain(["Directory".into()]);
    classes.map(|c| format!(r"Software\Classes\{c}\shell")).collect()
}

/// True if something was changed
#[cfg(windows)]
fn install(take_over: bool) -> Result<bool, String> {
    let exe = exe()?;
    let path = exe.display().to_string();
    let mut changed = false;
    for key in keys() {
        for (name, label, option) in ENTRIES {
            let key = format!(r"{key}\mormiAmp.{name}");
            let sub = format!(r"{key}\command");
            if !take_over && registry::get(&sub, "").is_some_and(|c| others(&c, &exe)) {
                return Ok(changed);
            }
            let command = format!("\"{path}\" {option} \"%1\"");
            // without "Player" the entry disappears when more than 15 files are selected
            for (key, name, value) in [(&key, "", label), (&key, "Icon", &path), (&key, "MultiSelectModel", "Player"), (&sub, "", &command)] {
                if registry::get(key, name).as_deref() != Some(value) {
                    registry::set(key, name, value)?;
                    changed = true;
                }
            }
        }
    }
    if changed {
        registry::changed();
    }
    Ok(changed)
}

#[cfg(windows)]
fn remove() -> Result<bool, String> {
    for key in keys() {
        for (name, ..) in ENTRIES {
            registry::delete(&format!(r"{key}\mormiAmp.{name}"));
        }
    }
    registry::changed();
    Ok(true)
}

// --- Linux ---

const MIME: &str = "audio/mpeg;audio/flac;audio/x-flac;audio/ogg;audio/x-vorbis+ogg;audio/vorbis;audio/opus;audio/x-opus+ogg;audio/wav;audio/x-wav;\
                    audio/vnd.wave;audio/mp4;audio/x-m4a;audio/aac;audio/x-aiff;audio/aiff;audio/x-matroska;audio/x-caf;audio/x-mpegurl;inode/directory;";

/// The menu files of the file managers: program, place in the user's data folder, content, whether it must be executable
fn menu_files(exe: &str) -> Vec<(&'static str, String, String, bool)> {
    // in the Exec line of a desktop entry: quoted, and % doubled
    let quoted = |s: &str| {
        let escaped: String = s.chars().flat_map(|c| ['\\'].into_iter().filter(move |_| "\"`$\\".contains(c)).chain([c])).collect();
        format!("\"{}\"", escaped.replace('\\', r"\\").replace('%', "%%"))
    };
    let mut out = Vec::new();
    let names: Vec<String> = ENTRIES.iter().map(|e| format!("mormiamp-{}", e.0)).collect();
    let mut kde = format!("[Desktop Entry]\nType=Service\nMimeType={MIME}\nActions={};\nX-KDE-Priority=TopLevel\n", names.join(";"));
    for ((_, label, option), name) in ENTRIES.iter().zip(&names) {
        kde += &format!("\n[Desktop Action {name}]\nName={label}\nIcon=mormiamp\nExec={} {option} %F\n", quoted(exe));
        let nemo = format!(
            "[Nemo Action]\nName={label}\nComment={label}\nExec={} {option} %F\nIcon-Name=mormiamp\nSelection=notnone\nExtensions=dir;{};\nQuote=double\n",
            quoted(exe),
            TYPES.join(";")
        );
        out.push(("nemo", format!("nemo/actions/{name}.nemo_action"), nemo, false));
        let script = format!("#!/bin/sh\nexec '{}' {option} \"$@\"\n", exe.replace('\'', r"'\''"));
        out.push(("nautilus", format!("nautilus/scripts/{label}"), script, true));
    }
    out.push(("dolphin", "kio/servicemenus/mormiamp.desktop".into(), kde, true));
    out
}

#[cfg(all(unix, not(target_os = "macos")))]
fn data_dir() -> Result<PathBuf, String> {
    let given = std::env::var_os("XDG_DATA_HOME").filter(|d| !d.is_empty()).map(PathBuf::from);
    given.or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share"))).ok_or("there is no home folder".into())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn install(take_over: bool) -> Result<bool, String> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let (exe, dir) = (exe()?, data_dir()?);
    let Some(path) = exe.to_str() else { return Err("the path of mormiAmp is not UTF-8".into()) };
    let have = |program: &str| std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|d| d.join(program).is_file());
    let mut changed = false;
    for (program, place, text, executable) in menu_files(path) {
        let file = dir.join(place);
        let now = fs::read_to_string(&file).unwrap_or_default();
        // the program is the first quoted thing on the line that starts it
        let line = now.lines().find(|l| l.starts_with("Exec=") || l.starts_with("exec ")).unwrap_or("").replace('\'', "\"");
        if now == text || !have(program) || (!take_over && others(&line, &exe)) {
            continue;
        }
        let write = || {
            fs::create_dir_all(file.parent().unwrap_or(&dir))?;
            fs::write(&file, &text)?;
            fs::set_permissions(&file, fs::Permissions::from_mode(if executable { 0o755 } else { 0o644 }))
        };
        write().map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        changed = true;
    }
    Ok(changed)
}

#[cfg(all(unix, not(target_os = "macos")))]
fn remove() -> Result<bool, String> {
    let dir = data_dir()?;
    Ok(menu_files("").into_iter().filter(|(_, place, ..)| std::fs::remove_file(dir.join(place)).is_ok()).count() > 0)
}

#[cfg(target_os = "macos")]
fn install(_take_over: bool) -> Result<bool, String> {
    Ok(false)
}

#[cfg(target_os = "macos")]
fn remove() -> Result<bool, String> {
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_menu_files() {
        let all = menu_files("/opt/my $apps/100%/mormi'amp");
        assert_eq!(all.len(), 5);
        let kde = &all.iter().find(|f| f.0 == "dolphin").unwrap().2;
        assert!(kde.contains("\nExec=\"/opt/my \\\\$apps/100%%/mormi'amp\" --add %F\n"), "{kde}");
        assert!(kde.contains("Actions=mormiamp-1open;mormiamp-2add;"));
        let script = &all.iter().find(|f| f.0 == "nautilus").unwrap().2;
        assert_eq!(script, "#!/bin/sh\nexec '/opt/my $apps/100%/mormi'\\''amp' --open \"$@\"\n");
    }

    #[test]
    fn types_are_playable() {
        for t in &TYPES[..12] {
            assert!(crate::meta::AUDIO_EXT.contains(t), "{t}");
        }
    }

    #[test]
    fn entries_of_another_copy_stay() {
        let me = std::env::current_exe().unwrap();
        let line = |p: &Path| format!("\"{}\" --open \"%1\"", p.display());
        assert!(!others(&line(&me), &me));
        assert!(!others(&line(Path::new("/gone/mormiamp")), &me));
        assert!(others(&line(&me), Path::new("/else/mormiamp")));
        assert!(!others("", &me));
    }
}
