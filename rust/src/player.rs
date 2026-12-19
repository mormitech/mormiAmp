//! Playback logic: current track, play / pause / stop, next / previous,
//! shuffle and repeat, glue between the playlist and the audio engine.

use std::path::PathBuf;

use crate::{
    audio::Engine,
    meta::{Loader, Meta},
    playlist::{expand, Playlist},
    vis::Vis,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Stopped,
    Playing,
    Paused,
}

pub struct Player {
    pub engine: Engine,
    pub pl: Playlist,
    pub status: Status,
    pub shuffle: bool,
    pub repeat: bool,
    pub vis: Vis,
    loader: Loader,
    /// Properties of the track being played (bitrate, sample rate...)
    pub info: Option<Meta>,
    rng: u64,
    history: Vec<usize>,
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
            loader: Loader::new(),
            info: None,
            rng: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(1)
                | 1,
            history: Vec::new(),
        }
    }

    pub fn rand(&mut self) -> usize {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng as usize
    }

    /// Adds files and folders; returns the index of the first new entry
    pub fn add(&mut self, paths: Vec<PathBuf>) -> Option<usize> {
        let files = expand(paths);
        if files.is_empty() {
            return None;
        }
        for f in &files {
            self.loader.request(f.clone());
        }
        Some(self.pl.add(files))
    }

    pub fn play_index(&mut self, i: usize) {
        let Some(e) = self.pl.entries.get(i) else { return };
        if let Some(c) = self.pl.current {
            if c != i {
                self.history.push(c);
            }
        }
        self.pl.current = Some(i);
        self.info = e.meta.clone();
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
                self.engine.set_paused(false);
                self.status = Status::Playing;
            }
            Status::Playing => self.engine.seek(0.0),
            Status::Stopped => {
                let i = self.pl.current.or_else(|| self.pl.selected.iter().next().copied()).unwrap_or(0);
                self.play_index(i);
            }
        }
    }

    pub fn pause(&mut self) {
        match self.status {
            Status::Playing => {
                self.engine.set_paused(true);
                self.status = Status::Paused;
            }
            Status::Paused => {
                self.engine.set_paused(false);
                self.status = Status::Playing;
            }
            Status::Stopped => {}
        }
    }

    pub fn stop(&mut self) {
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
                self.engine.seek(d * frac.clamp(0.0, 0.999) as f64);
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
                self.engine.seek(secs.clamp(0.0, d - 0.5));
            }
        }
    }

    /// Call regularly. Returns true if something visible changed.
    pub fn tick(&mut self, doubled: bool) -> bool {
        let mut changed = false;
        for (path, m) in self.loader.poll() {
            self.pl.set_meta(&path, &m);
            if self.pl.current.and_then(|c| self.pl.entries.get(c)).map(|e| e.path == path).unwrap_or(false) {
                self.info = Some(m);
            }
            changed = true;
        }
        if self.engine.take_finished() {
            self.next_n(1);
            changed = true;
        }
        if self.status == Status::Playing {
            let samples = self.engine.snapshot();
            self.vis.update(&samples, doubled);
        }
        changed
    }

    /// The title shown in the marquee
    pub fn display_title(&self) -> String {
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
