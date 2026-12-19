//! Remembers the layout between runs: where the main window was, whether it was
//! doubled, and where the other windows sit relative to it. Plain text, no deps.

use std::{fs, path::PathBuf};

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

fn path() -> Option<PathBuf> {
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
    Some(base.join("mormiAmp").join("layout.txt"))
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

pub fn save(s: &Saved) {
    let Some(path) = path() else { return };
    if let Some(dir) = path.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let text = format!(
        "main {} {} {}\nequalizer {} {} {}\nplaylist {} {} {}\n",
        s.main.0, s.main.1, s.doubled as i32, s.eq.dx, s.eq.dy, s.eq.visible as i32, s.pl.dx, s.pl.dy, s.pl.visible as i32
    );
    let tmp = path.with_extension("tmp");
    if fs::write(&tmp, text).is_ok() {
        let _ = fs::rename(tmp, path);
    }
}
