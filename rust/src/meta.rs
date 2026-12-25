//! Tags and stream properties (lofty), and the background reader that fills
//! in playlist entries.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

use lofty::{
    config::WriteOptions,
    file::{AudioFile, TaggedFileExt},
    read_from_path,
    tag::{Accessor, Tag, TagExt},
};

use crate::{
    audio::STALL,
    disk::{root_of, spelled},
    share::{self, Share},
};

#[derive(Clone, Default, Debug)]
pub struct Meta {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub year: String,
    pub track: String,
    pub genre: String,
    pub comment: String,
    pub secs: f64,
    /// kbit/s
    pub bitrate: u32,
    /// Hz
    pub rate: u32,
    pub channels: u8,
    /// e.g. "MP3", "FLAC"
    pub format: String,
}

pub const AUDIO_EXT: &[&str] = &["mp3", "flac", "ogg", "oga", "wav", "m4a", "aac", "mp4", "opus", "aif", "aiff", "mka", "caf"];

pub fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| AUDIO_EXT.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn read(path: &Path) -> Meta {
    let path = &spelled(path);
    let mut m = Meta::default();
    let Ok(file) = read_from_path(path) else {
        // the tag reader does not know this file: ask the decoder for the basics
        if let Some((secs, rate, ch)) = crate::audio::probe(path) {
            m.secs = secs;
            m.rate = rate;
            m.channels = ch;
        }
        return m;
    };
    let p = file.properties();
    m.secs = p.duration().as_secs_f64();
    m.bitrate = p.audio_bitrate().unwrap_or(0);
    m.rate = p.sample_rate().unwrap_or(0);
    m.channels = p.channels().unwrap_or(0);
    m.format = format!("{:?}", file.file_type()).to_uppercase();
    if let Some(t) = file.primary_tag().or_else(|| file.first_tag()) {
        let s = |v: Option<std::borrow::Cow<str>>| v.map(|c| c.trim().to_string()).unwrap_or_default();
        m.title = s(t.title());
        m.artist = s(t.artist());
        m.album = s(t.album());
        m.genre = s(t.genre());
        m.comment = s(t.comment());
        m.year = t.year().map(|y| y.to_string()).unwrap_or_default();
        m.track = t.track().map(|y| y.to_string()).unwrap_or_default();
    }
    m
}

/// Every text field of the file's tags by name, and whether there is a cover picture
pub fn all_tags(path: &Path) -> Result<(BTreeMap<String, String>, bool), String> {
    let file = read_from_path(spelled(path)).map_err(|e| e.to_string())?;
    let mut out = BTreeMap::new();
    let mut cover = false;
    for tag in file.tags() {
        cover |= !tag.pictures().is_empty();
        for item in tag.items() {
            if let Some(v) = item.value().text() {
                // lyrics can be long, embedded junk longer
                out.entry(format!("{:?}", item.key())).or_insert_with(|| v.chars().take(10_000).collect());
            }
        }
    }
    Ok((out, cover))
}

/// Writes the editable tag fields back to the file.
pub fn write(path: &Path, m: &Meta) -> Result<(), String> {
    let path = &spelled(path);
    let mut file = read_from_path(path).map_err(|e| e.to_string())?;
    if file.primary_tag().is_none() {
        let kind = file.primary_tag_type();
        file.insert_tag(Tag::new(kind));
    }
    let tag = file.primary_tag_mut().ok_or("no tag")?;
    let set = |tag: &mut Tag, v: &str, set: fn(&mut Tag, String), remove: fn(&mut Tag)| {
        if v.trim().is_empty() {
            remove(tag)
        } else {
            set(tag, v.trim().to_string())
        }
    };
    set(tag, &m.title, |t, v| t.set_title(v), |t| t.remove_title());
    set(tag, &m.artist, |t, v| t.set_artist(v), |t| t.remove_artist());
    set(tag, &m.album, |t, v| t.set_album(v), |t| t.remove_album());
    set(tag, &m.genre, |t, v| t.set_genre(v), |t| t.remove_genre());
    set(tag, &m.comment, |t, v| t.set_comment(v), |t| t.remove_comment());
    match m.year.trim().parse::<u32>() {
        Ok(y) => tag.set_year(y),
        Err(_) => tag.remove_year(),
    }
    match m.track.trim().parse::<u32>() {
        Ok(y) => tag.set_track(y),
        Err(_) => tag.remove_track(),
    }
    tag.save_to_path(path, WriteOptions::default()).map_err(|e| e.to_string())
}

/// None if the file cannot be opened now: that says nothing about its tags.
fn read_if_there(path: &Path) -> Option<Meta> {
    std::fs::File::open(spelled(path)).ok()?;
    Some(read(path))
}

/// Reads tags for playlist entries in the background, results polled by the UI. One thread at a time, with
/// the files of one disk; when that disk does not answer, the thread is left behind and another disk gets its turn.
pub struct Loader {
    queue: Vec<PathBuf>,
    busy: Option<Job>,
    stuck: Vec<Job>,
    reader: fn(&Path) -> Option<Meta>,
    limit: Duration,
    /// shares the files read so far came from
    shares: Vec<Share>,
}

struct Job {
    root: PathBuf,
    /// when the last file was done
    since: Instant,
    results: Receiver<(PathBuf, Option<Meta>, Option<Share>)>,
}

impl Job {
    /// Collects what is ready. False when the job is done.
    fn poll(&mut self, out: &mut Vec<(PathBuf, Meta)>, shares: &mut Vec<Share>) -> bool {
        loop {
            match self.results.try_recv() {
                Ok((p, m, share)) => {
                    shares.extend(share);
                    self.since = Instant::now();
                    out.extend(m.map(|m| (p, m)));
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }
}

impl Loader {
    pub fn new() -> Loader {
        Loader { queue: Vec::new(), busy: None, stuck: Vec::new(), reader: read_if_there, limit: STALL, shares: Vec::new() }
    }

    pub fn request(&mut self, p: PathBuf) {
        self.queue.push(p);
    }

    pub fn poll(&mut self) -> Vec<(PathBuf, Meta)> {
        let mut out = Vec::new();
        self.stuck.retain_mut(|j| j.poll(&mut out, &mut self.shares));
        if self.busy.as_mut().is_some_and(|j| !j.poll(&mut out, &mut self.shares)) {
            self.busy = None;
        }
        if self.busy.as_ref().is_some_and(|j| j.since.elapsed() > self.limit) {
            self.stuck.extend(self.busy.take());
        }
        if self.busy.is_none() {
            let free = |p: &PathBuf| self.stuck.iter().all(|j| j.root != root_of(p));
            if let Some(root) = self.queue.iter().find(|p| free(p)).map(|p| root_of(p)) {
                let (files, rest) = std::mem::take(&mut self.queue).into_iter().partition(|p| root_of(p) == root);
                self.queue = rest;
                self.busy = Some(self.start(root, files));
            }
        }
        out
    }

    /// Shares noticed since the last call
    pub fn take_shares(&mut self) -> Vec<Share> {
        std::mem::take(&mut self.shares)
    }

    fn start(&self, root: PathBuf, files: Vec<PathBuf>) -> Job {
        let (tx, results) = channel();
        let reader = self.reader;
        thread::spawn(move || {
            let mut asked = false;
            for p in files {
                let m = reader(&p);
                // all files of a job are on one disk
                let share = if m.is_some() && !asked { share::origin(&spelled(&p)) } else { None };
                asked |= m.is_some();
                if tx.send((p, m, share)).is_err() {
                    break;
                }
            }
        });
        Job { root, since: Instant::now(), results }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_dead_disk_does_not_hold_up_the_others() {
        fn reader(p: &Path) -> Option<Meta> {
            if p.starts_with("/Volumes/dead") {
                thread::sleep(Duration::from_millis(300));
            }
            Some(Meta::default())
        }
        let mut l = Loader { reader, limit: Duration::from_millis(50), ..Loader::new() };
        for p in ["/Volumes/dead/1.mp3", "/Volumes/dead/2.mp3", "/a.mp3", "/b.mp3"] {
            l.request(p.into());
        }
        let mut order = Vec::new();
        let end = Instant::now() + Duration::from_secs(5);
        while order.len() < 4 && Instant::now() < end {
            order.extend(l.poll().into_iter().map(|(p, _)| p.display().to_string()));
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(order, ["/a.mp3", "/b.mp3", "/Volumes/dead/1.mp3", "/Volumes/dead/2.mp3"]);
    }

    #[test]
    fn a_missing_file_has_no_tags_to_remember() {
        assert!(read_if_there(Path::new("/nonexistent/x.mp3")).is_none());
    }
}
