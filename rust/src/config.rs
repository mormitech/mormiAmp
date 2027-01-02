//! Remembers the layout between runs: where the main window was, whether it was
//! doubled, and where the other windows sit relative to it. Plain text, no deps.

use std::{fs, path::PathBuf};

use crate::{log, vis};

/// Position of a sub window relative to the main window, in logical pixels.
#[derive(Clone, Copy, Debug)]
pub struct Sub {
    pub dx: i32,
    pub dy: i32,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Saved {
    pub main: (i32, i32),
    pub doubled: bool,
    pub eq: Sub,
    pub pl: Sub,
}

pub fn dir() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") {
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support")
    } else if cfg!(target_os = "windows") {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        match std::env::var_os("XDG_CONFIG_HOME") {
            Some(x) if !x.is_empty() => PathBuf::from(x),
            _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
        }
    };
    Some(base.join("mormiAmp"))
}

fn path() -> Option<PathBuf> {
    Some(dir()?.join("layout.txt"))
}

pub fn playlist_path() -> Option<PathBuf> {
    Some(dir()?.join("playlist.m3u"))
}

/// Player settings: volume, balance, equaliser, modes, skin. Plain `key value` lines.
#[derive(Clone, Debug)]
pub struct Settings {
    pub volume: f32,
    pub balance: f32,
    pub eq_on: bool,
    pub eq_auto: bool,
    pub eq: [f32; 11],
    pub shuffle: bool,
    pub repeat: bool,
    pub remaining: bool,
    pub vis: u8,
    pub vis_options: vis::Options,
    pub skin: Option<String>,
    pub current: Option<usize>,
    pub on_top: bool,
    pub shaded: bool,
    pub pl_size: (i32, i32),
    /// snap distance in logical pixels, 0 is off
    pub snap: i32,
    /// files opened from outside get a player of their own instead of the one that is open
    pub new_instance: bool,
    /// mormiAmp is in the right-click menu of files and folders (Windows, Linux)
    pub shell_menu: bool,
    pub scroll_title: bool,
    pub track_numbers: bool,
    /// playlist font size in pixels
    pub pl_font: i32,
    /// MCP server for the local network, and its port
    pub mcp: bool,
    pub mcp_port: u16,
}

/// Snap distance (webamp uses 15) and playlist font size: limits and steps in Preferences
pub const SNAP_MAX: i32 = 40;
pub const SNAP_STEP: i32 = 5;
pub const FONT_MIN: i32 = 8;
pub const FONT_MAX: i32 = 20;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            volume: 0.78,
            balance: 0.5,
            eq_on: true,
            eq_auto: false,
            eq: [0.5; 11],
            shuffle: false,
            repeat: false,
            remaining: false,
            vis: 0,
            vis_options: vis::Options::default(),
            skin: None,
            current: None,
            on_top: false,
            shaded: false,
            pl_size: (0, 4),
            snap: 15,
            new_instance: false,
            shell_menu: true,
            scroll_title: true,
            track_numbers: true,
            pl_font: 8,
            mcp: true,
            mcp_port: 47800,
        }
    }
}

pub fn load_settings() -> Settings {
    match dir().and_then(|d| fs::read_to_string(d.join("settings.txt")).ok()) {
        Some(text) => parse_settings(&text),
        None => Settings::default(),
    }
}

fn parse_settings(text: &str) -> Settings {
    let mut s = Settings::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(' ') else { continue };
        let v = v.trim();
        match k {
            "volume" => s.volume = v.parse().unwrap_or(s.volume),
            "balance" => s.balance = v.parse().unwrap_or(s.balance),
            "eq_on" => s.eq_on = v == "1",
            "eq_auto" => s.eq_auto = v == "1",
            "eq" => {
                let vals: Vec<f32> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                if vals.len() == 11 {
                    s.eq.copy_from_slice(&vals);
                }
            }
            "shuffle" => s.shuffle = v == "1",
            "repeat" => s.repeat = v == "1",
            "remaining" => s.remaining = v == "1",
            "vis" => s.vis = v.parse().unwrap_or(0),
            "vis_options" => s.vis_options = vis::Options::parse(v).unwrap_or_default(),
            "skin" if !v.is_empty() => s.skin = Some(v.to_string()),
            "current" => s.current = v.parse().ok(),
            "on_top" => s.on_top = v == "1",
            "shaded" => s.shaded = v == "1",
            "pl_size" => {
                if let Some((a, b)) = v.split_once(',') {
                    s.pl_size = (a.parse().unwrap_or(0), b.parse().unwrap_or(4));
                }
            }
            "snap" => s.snap = v.parse().unwrap_or(s.snap).clamp(0, SNAP_MAX),
            "new_instance" => s.new_instance = v == "1",
            "shell_menu" => s.shell_menu = v == "1",
            "scroll_title" => s.scroll_title = v == "1",
            "track_numbers" => s.track_numbers = v == "1",
            "pl_font" => s.pl_font = v.parse().unwrap_or(s.pl_font).clamp(FONT_MIN, FONT_MAX),
            "mcp" => s.mcp = v == "1",
            "mcp_port" => s.mcp_port = v.parse().ok().filter(|p| *p > 0).unwrap_or(s.mcp_port),
            _ => {}
        }
    }
    s
}

/// Writes what changed since `known`, the settings this mormiAmp last read or wrote. The rest stays
/// as it is in the file: another running mormiAmp may have changed it.
pub fn save_settings(s: &Settings, known: &Settings) {
    let Some(dir) = dir() else { return };
    let _ = fs::create_dir_all(&dir);
    let tmp = dir.join("settings.tmp");
    match fs::write(&tmp, merge(&load_settings(), known, s)).and_then(|()| fs::rename(tmp, dir.join("settings.txt"))) {
        Ok(()) => {
            let changed = changes(known, s);
            if !changed.is_empty() {
                log::info(format!("Settings saved: {}", changed.join(", ")));
            }
        }
        Err(e) => log::error(format!("Cannot save the settings: {e}")),
    }
}

/// For the log: "volume 0.500 -> 0.600". The current track is left out, it changes with every song.
fn changes(known: &Settings, now: &Settings) -> Vec<String> {
    let (known, now) = (format_settings(known), format_settings(now));
    let changed = known.lines().zip(now.lines()).filter(|(k, n)| k != n && !n.starts_with("current "));
    changed.map(|(k, n)| format!("{k} -> {}", n.split_once(' ').map_or("", |x| x.1))).collect()
}

fn merge(file: &Settings, known: &Settings, now: &Settings) -> String {
    // the same keys in the same order in all three
    let (file, known, now) = (format_settings(file), format_settings(known), format_settings(now));
    file.lines().zip(known.lines()).zip(now.lines()).map(|((f, k), n)| format!("{}\n", if n == k { f } else { n })).collect()
}

fn format_settings(s: &Settings) -> String {
    let eq: Vec<String> = s.eq.iter().map(|v| format!("{v:.3}")).collect();
    format!(
        "volume {:.3}\nbalance {:.3}\neq_on {}\neq_auto {}\neq {}\nshuffle {}\nrepeat {}\nremaining {}\nvis {}\nvis_options {}\nskin {}\ncurrent {}\non_top {}\nshaded {}\npl_size {},{}\nsnap {}\nnew_instance {}\nshell_menu {}\nscroll_title {}\ntrack_numbers {}\npl_font {}\nmcp {}\nmcp_port {}\n",
        s.volume,
        s.balance,
        s.eq_on as i32,
        s.eq_auto as i32,
        eq.join(","),
        s.shuffle as i32,
        s.repeat as i32,
        s.remaining as i32,
        s.vis,
        s.vis_options.format(),
        s.skin.clone().unwrap_or_default(),
        s.current.map(|c| c.to_string()).unwrap_or_default(),
        s.on_top as i32,
        s.shaded as i32,
        s.pl_size.0,
        s.pl_size.1,
        s.snap,
        s.new_instance as i32,
        s.shell_menu as i32,
        s.scroll_title as i32,
        s.track_numbers as i32,
        s.pl_font,
        s.mcp as i32,
        s.mcp_port,
    )
}

pub fn load() -> Option<Saved> {
    let text = fs::read_to_string(path()?).ok()?;
    let (mut main, mut doubled, mut eq, mut pl) = (None, false, None, None);
    for line in text.lines() {
        let mut it = line.split_whitespace();
        let key = it.next()?;
        let n: Vec<i32> = it.filter_map(|v| v.parse().ok()).collect();
        match (key, n.as_slice()) {
            ("main", [x, y, d]) => {
                main = Some((*x, *y));
                doubled = *d != 0;
            }
            ("equalizer", [dx, dy, v]) => eq = Some(Sub { dx: *dx, dy: *dy, visible: *v != 0 }),
            ("playlist", [dx, dy, v]) => pl = Some(Sub { dx: *dx, dy: *dy, visible: *v != 0 }),
            _ => {}
        }
    }
    Some(Saved { main: main?, doubled, eq: eq?, pl: pl? })
}

/// What the layout file says now
pub fn layout_text() -> String {
    path().and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default()
}

/// Writes the layout unless it is still `known`, what this mormiAmp last read or wrote
pub fn save(s: &Saved, known: &mut String) {
    let Some(path) = path() else { return };
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let text = format!(
        "main {} {} {}\nequalizer {} {} {}\nplaylist {} {} {}\n",
        s.main.0, s.main.1, s.doubled as i32, s.eq.dx, s.eq.dy, s.eq.visible as i32, s.pl.dx, s.pl.dy, s.pl.visible as i32
    );
    if text == *known {
        return;
    }
    let tmp = path.with_extension("tmp");
    match fs::write(&tmp, &text).and_then(|()| fs::rename(tmp, path)) {
        Ok(()) => *known = text,
        Err(e) => log::error(format!("Cannot save the window layout: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_round_trip() {
        let vis_options = vis::Options { thin: true, rate: 2, ..Default::default() };
        let s = Settings { snap: 0, new_instance: true, shell_menu: false, scroll_title: false, track_numbers: false, pl_font: 14, on_top: true, mcp: false, mcp_port: 5000, vis_options, ..Settings::default() };
        let back = parse_settings(&format_settings(&s));
        assert_eq!(format!("{s:?}"), format!("{back:?}"));
    }

    #[test]
    fn two_players_keep_each_others_changes() {
        let start = Settings::default();
        let theirs = Settings { pl_font: 14, skin: Some("builtin:2".into()), ..start.clone() };
        let ours = Settings { volume: 0.3, ..start.clone() };
        let both = parse_settings(&merge(&theirs, &start, &ours));
        assert_eq!((both.pl_font, both.skin.as_deref(), both.volume), (14, Some("builtin:2"), 0.3));
        assert_eq!(changes(&start, &ours), ["volume 0.780 -> 0.300"]);
        // changing something back counts as a change
        assert_eq!(parse_settings(&merge(&theirs, &theirs, &start)).pl_font, 8);
    }

    #[test]
    fn old_and_bad_settings_get_sane_values() {
        let s = parse_settings("volume 0.5\n");
        assert!(!s.new_instance && s.shell_menu && s.scroll_title && s.track_numbers && s.mcp);
        assert_eq!((s.snap, s.pl_font), (15, 8));
        let s = parse_settings("snap 9999\npl_font 0\n");
        assert_eq!((s.snap, s.pl_font), (SNAP_MAX, FONT_MIN));
    }
}
