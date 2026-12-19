//! Tags and stream properties (lofty), and the background reader that fills
//! in playlist entries.

use std::{
    path::{Path, PathBuf},
    sync::mpsc::{channel, Receiver, Sender},
    thread,
};

use lofty::{
    config::WriteOptions,
    file::{AudioFile, TaggedFileExt},
    read_from_path,
    tag::{Accessor, Tag, TagExt},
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

/// Writes the editable tag fields back to the file.
pub fn write(path: &Path, m: &Meta) -> Result<(), String> {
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

/// One worker thread reading tags for playlist entries, results polled by the UI.
pub struct Loader {
    jobs: Sender<PathBuf>,
    results: Receiver<(PathBuf, Meta)>,
}

impl Loader {
    pub fn new() -> Loader {
        let (jobs, rx) = channel::<PathBuf>();
        let (tx, results) = channel();
        thread::spawn(move || {
            while let Ok(p) = rx.recv() {
                let m = read(&p);
                if tx.send((p, m)).is_err() {
                    break;
                }
            }
        });
        Loader { jobs, results }
    }

    pub fn request(&self, p: PathBuf) {
        let _ = self.jobs.send(p);
    }

    pub fn poll(&self) -> Vec<(PathBuf, Meta)> {
        self.results.try_iter().collect()
    }
}
