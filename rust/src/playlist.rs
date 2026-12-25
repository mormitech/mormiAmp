//! The playlist: entries, selection, scrolling, sorting and M3U files.

use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};

use crate::{
    meta::{self, Meta},
    share::Share,
};

pub struct Entry {
    pub path: PathBuf,
    pub meta: Option<Meta>,
    /// it could not be played the last time
    pub failed: bool,
}

impl Entry {
    pub fn title(&self) -> String {
        if let Some(m) = &self.meta {
            if !m.title.is_empty() {
                return if m.artist.is_empty() { m.title.clone() } else { format!("{} - {}", m.artist, m.title) };
            }
        }
        self.path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn secs(&self) -> Option<f64> {
        self.meta.as_ref().map(|m| m.secs).filter(|s| *s > 0.0)
    }
}

#[derive(Default)]
pub struct Playlist {
    pub entries: Vec<Entry>,
    pub selected: BTreeSet<usize>,
    pub current: Option<usize>,
    /// first visible row
    pub scroll: usize,
    /// last clicked row, for shift selection
    pub anchor: usize,
}

/// Expands folders and keeps only playable files, sorted within each folder.
pub fn expand(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    fn walk(p: &Path, out: &mut Vec<PathBuf>, depth: usize) {
        if p.is_dir() {
            if depth > 8 {
                return;
            }
            let mut kids: Vec<PathBuf> = fs::read_dir(p).map(|r| r.filter_map(|e| e.ok().map(|e| e.path())).collect()).unwrap_or_default();
            kids.sort_by_key(|k| k.to_string_lossy().to_lowercase());
            for k in kids {
                walk(&k, out, depth + 1);
            }
        } else if meta::is_audio(p) {
            out.push(p.to_path_buf());
        } else if p.extension().map(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8")).unwrap_or(false) {
            // files that are not there now stay in the list: their disk may only be disconnected
            out.extend(load_m3u(p).into_iter().filter(|q| meta::is_audio(q)));
        }
    }
    let mut out = Vec::new();
    for p in paths {
        walk(&p, &mut out, 0);
    }
    out
}

impl Playlist {
    pub fn add(&mut self, paths: Vec<PathBuf>) -> usize {
        let first = self.entries.len();
        for path in paths {
            self.entries.push(Entry { path, meta: None, failed: false });
        }
        first
    }

    pub fn clear(&mut self) {
        *self = Playlist::default();
    }

    pub fn remove_selected(&mut self) {
        let sel = std::mem::take(&mut self.selected);
        let cur_path = self.current.map(|c| self.entries[c].path.clone());
        let mut i = 0;
        self.entries.retain(|_| {
            let keep = !sel.contains(&i);
            i += 1;
            keep
        });
        // the playing entry may have been removed; its index shifts otherwise
        self.current = self.current.and_then(|c| {
            if sel.contains(&c) {
                None
            } else {
                Some(c - sel.iter().filter(|s| **s < c).count())
            }
        });
        let _ = cur_path;
        self.clamp_scroll(usize::MAX);
    }

    pub fn crop(&mut self) {
        let all: BTreeSet<usize> = (0..self.entries.len()).collect();
        self.selected = &all - &self.selected;
        self.remove_selected();
    }

    pub fn select_all(&mut self) {
        self.selected = (0..self.entries.len()).collect();
    }

    pub fn select_none(&mut self) {
        self.selected.clear();
    }

    pub fn invert(&mut self) {
        let all: BTreeSet<usize> = (0..self.entries.len()).collect();
        self.selected = &all - &self.selected;
    }

    pub fn sort(&mut self) {
        let cur = self.current.map(|c| self.entries[c].path.clone());
        self.entries.sort_by_key(|e| e.title().to_lowercase());
        self.current = cur.and_then(|p| self.entries.iter().position(|e| e.path == p));
        self.selected.clear();
    }

    pub fn reverse(&mut self) {
        let cur = self.current.map(|c| self.entries[c].path.clone());
        self.entries.reverse();
        self.current = cur.and_then(|p| self.entries.iter().position(|e| e.path == p));
        self.selected.clear();
    }

    pub fn randomize(&mut self, mut rng: u64) {
        let cur = self.current.map(|c| self.entries[c].path.clone());
        for i in (1..self.entries.len()).rev() {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            self.entries.swap(i, rng as usize % (i + 1));
        }
        self.current = cur.and_then(|p| self.entries.iter().position(|e| e.path == p));
        self.selected.clear();
    }

    /// Moves an entry to another place in the list
    pub fn move_entry(&mut self, from: usize, to: usize) {
        let e = self.entries.remove(from);
        self.entries.insert(to, e);
        self.current = self.current.map(|c| match c {
            c if c == from => to,
            c if from < c && c <= to => c - 1,
            c if to <= c && c < from => c + 1,
            c => c,
        });
        self.selected.clear();
    }

    pub fn clamp_scroll(&mut self, visible: usize) {
        let visible = visible.min(self.entries.len().max(1));
        let max = self.entries.len().saturating_sub(if visible == usize::MAX { 1 } else { visible });
        self.scroll = self.scroll.min(max);
    }

    /// Keeps `row` in view
    pub fn reveal(&mut self, row: usize, visible: usize) {
        if row < self.scroll {
            self.scroll = row;
        } else if row >= self.scroll + visible {
            self.scroll = row + 1 - visible;
        }
    }

    pub fn total_secs(&self) -> f64 {
        self.entries.iter().filter_map(|e| e.secs()).sum()
    }

    pub fn selected_secs(&self) -> f64 {
        self.selected.iter().filter_map(|&i| self.entries.get(i).and_then(|e| e.secs())).sum()
    }

    /// A disk is at another place now
    pub fn move_disk(&mut self, from: &Path, to: &Path) {
        for e in &mut self.entries {
            if let Ok(rest) = e.path.strip_prefix(from) {
                e.path = to.join(rest);
            }
        }
    }

    pub fn set_meta(&mut self, path: &Path, m: &Meta) {
        for e in self.entries.iter_mut().filter(|e| e.path == path) {
            e.meta = Some(m.clone());
        }
    }
}

/// The files a playlist names, whether they exist or not
pub fn load_m3u(p: &Path) -> Vec<PathBuf> {
    let dir = p.parent().map(Path::to_path_buf).unwrap_or_default();
    fs::read_to_string(p)
        .map(|t| {
            t.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains("://"))
                .map(|l| {
                    let q = PathBuf::from(l);
                    if q.is_absolute() { q } else { dir.join(q) }
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn save_m3u(p: &Path, entries: &[Entry]) -> std::io::Result<()> {
    fs::write(p, m3u(entries))
}

pub fn m3u(entries: &[Entry]) -> String {
    let mut s = String::from("#EXTM3U\n");
    for e in entries {
        s.push_str(&format!("#EXTINF:{},{}\n{}\n", e.secs().map(|v| v as i64).unwrap_or(-1), e.title(), e.path.display()));
    }
    s
}

const SHARE: &str = "#MORMIAMP-SHARE:";

/// The app's own playlist, remembered between runs: it also has the addresses of the shares the songs are on.
/// Playlists saved by the user do not, they may be given to others.
pub fn save_session(p: &Path, entries: &[Entry], shares: &[Share]) -> std::io::Result<()> {
    let mut s = m3u(entries);
    for x in shares.iter().filter(|x| entries.iter().any(|e| e.path.starts_with(&x.mount))) {
        s.push_str(&format!("{SHARE}{}\t{}\n", x.url, x.mount.display()));
    }
    fs::write(p, s)
}

pub fn load_shares(p: &Path) -> Vec<Share> {
    let text = fs::read_to_string(p).unwrap_or_default();
    text.lines()
        .filter_map(|l| l.strip_prefix(SHARE)?.split_once('\t'))
        .map(|(url, mount)| Share { mount: mount.into(), url: url.into() })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_song_stays_current_when_entries_move() {
        for from in 0..5 {
            for to in 0..5 {
                for cur in 0..5 {
                    let mut pl = Playlist::default();
                    pl.add((0..5).map(|i| PathBuf::from(i.to_string())).collect());
                    pl.current = Some(cur);
                    pl.move_entry(from, to);
                    assert_eq!(pl.entries[to].path, PathBuf::from(from.to_string()));
                    assert_eq!(pl.entries[pl.current.unwrap()].path, PathBuf::from(cur.to_string()), "{from} -> {to}");
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_session_keeps_files_that_are_not_there_and_their_share() {
        let f = std::env::temp_dir().join(format!("mormiamp-test-{}-session.m3u", std::process::id()));
        let mut pl = Playlist::default();
        pl.add(vec!["/Volumes/music/a b.mp3".into(), "/nonexistent/c.mp3".into()]);
        let music = Share { mount: "/Volumes/music".into(), url: "smb://me@nas.local/music".into() };
        let unused = Share { mount: "/Volumes/video".into(), url: "smb://me@nas.local/video".into() };
        save_session(&f, &pl.entries, &[music.clone(), unused]).unwrap();
        assert_eq!(load_m3u(&f), [PathBuf::from("/Volumes/music/a b.mp3"), PathBuf::from("/nonexistent/c.mp3")]);
        assert_eq!(load_shares(&f), [music]);
        save_m3u(&f, &pl.entries).unwrap();
        assert!(!fs::read_to_string(&f).unwrap().contains("smb:"));
        let _ = fs::remove_file(f);

        pl.move_disk(Path::new("/Volumes/music"), Path::new("/Volumes/music-1"));
        assert_eq!(pl.entries[0].path, Path::new("/Volumes/music-1/a b.mp3"));
        assert_eq!(pl.entries[1].path, Path::new("/nonexistent/c.mp3"));
    }
}
