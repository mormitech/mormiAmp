//! The system's own media controls: Now Playing on macOS, the media flyout and lock screen on Windows,
//! MPRIS (GNOME, KDE, playerctl) on Linux. They show the current song, and their buttons and the
//! keyboard's media keys control the player, also when it is in the background.

use std::{
    path::PathBuf,
    sync::mpsc::{channel, Receiver},
    time::{Duration, Instant},
};

use souvlaki::{MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
use winit::{
    event_loop::{ActiveEventLoop, EventLoopProxy},
    window::Window,
};

use crate::{
    log,
    player::{Player, Status},
    App,
};

/// The systems move the position on by themselves; a difference above this is a seek or a stall
const DRIFT: f64 = 1.0;

/// How often the position is sent anyway. On Linux the desktops ask for it and get what was sent last;
/// Windows wants to hear it every few seconds.
const REFRESH: Option<Duration> = if cfg!(target_os = "macos") {
    None
} else if cfg!(windows) {
    Some(Duration::from_secs(5))
} else {
    Some(Duration::from_secs(1))
};

/// What the buttons for seeking without a distance do, like the arrow keys
const SEEK_STEP: f64 = 5.0;

#[derive(Clone, PartialEq, Debug)]
struct Song {
    path: PathBuf,
    title: String,
    artist: String,
    album: String,
    secs: Option<f64>,
}

impl Song {
    fn current(player: &Player) -> Option<Song> {
        let e = player.pl.entries.get(player.pl.current?)?;
        let m = e.meta.clone().unwrap_or_default();
        let (title, artist) = if m.title.is_empty() { (e.title(), String::new()) } else { (m.title, m.artist) };
        Some(Song { path: e.path.clone(), title, artist, album: m.album, secs: player.duration() })
    }
}

/// What the system was told last
struct Shown {
    song: Option<Song>,
    status: Status,
    position: f64,
    at: Instant,
}

impl Shown {
    fn outdated(&self, status: Status, position: f64) -> bool {
        let passed = self.at.elapsed();
        let playing = status == Status::Playing;
        let expected = if playing { self.position + passed.as_secs_f64() } else { self.position };
        status != self.status || (position - expected).abs() > DRIFT || (playing && REFRESH.is_some_and(|r| passed >= r))
    }
}

pub struct Media {
    controls: MediaControls,
    events: Receiver<MediaControlEvent>,
    shown: Shown,
    #[cfg(all(unix, not(target_os = "macos")))]
    volume: Option<f32>,
}

impl Media {
    /// None if the system has no media controls: the player works without them
    pub fn new(window: &Window, proxy: EventLoopProxy<()>) -> Option<Media> {
        #[cfg(windows)]
        let hwnd = {
            use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
            let RawWindowHandle::Win32(h) = window.window_handle().ok()?.as_raw() else { return None };
            Some(h.hwnd.get() as *mut std::ffi::c_void)
        };
        #[cfg(not(windows))]
        let hwnd = {
            let _ = window;
            None
        };
        // every running player needs a bus name of its own
        let dbus_name = format!("mormiamp.instance{}", std::process::id());
        let (tx, events) = channel();
        let controls = MediaControls::new(PlatformConfig { display_name: "mormiAmp", dbus_name: &dbus_name, hwnd }).and_then(|mut c| {
            c.attach(move |e| {
                let _ = tx.send(e);
                let _ = proxy.send_event(());
            })?;
            Ok(c)
        });
        match controls {
            Ok(controls) => Some(Media {
                controls,
                events,
                shown: Shown { song: None, status: Status::Stopped, position: 0.0, at: Instant::now() },
                #[cfg(all(unix, not(target_os = "macos")))]
                volume: None,
            }),
            Err(e) => {
                log::warning(format!("The system's media controls are not available: {e}"));
                None
            }
        }
    }

    /// Tells the system what changed. Call regularly.
    #[allow(unused_variables)]
    pub fn update(&mut self, player: &Player, volume: f32) {
        #[cfg(all(unix, not(target_os = "macos")))]
        if self.volume != Some(volume) {
            self.volume = Some(volume);
            let _ = self.controls.set_volume(volume as f64);
        }

        let status = player.status;
        if status == Status::Stopped && self.shown.status == Status::Stopped {
            // nothing was played yet, or not since the last stop: leave the place to other players
            return;
        }
        let position = player.position();
        let song = Song::current(player);
        let new_song = song != self.shown.song;
        if !new_song && !self.shown.outdated(status, position) {
            return;
        }
        if new_song {
            // Windows keeps the old text of a field that is left out
            let text = |s: &'_ str| (cfg!(windows) || !s.is_empty()).then(|| s.to_string());
            let (title, artist, album) = match &song {
                Some(s) => (text(&s.title), text(&s.artist), text(&s.album)),
                None => (text(""), text(""), text("")),
            };
            let _ = self.controls.set_metadata(MediaMetadata {
                title: title.as_deref(),
                artist: artist.as_deref(),
                album: album.as_deref(),
                duration: song.as_ref().and_then(|s| s.secs).and_then(|s| Duration::try_from_secs_f64(s).ok()),
                cover_url: None,
            });
        }
        // after the song: on macOS a new song forgets the position
        let progress = Duration::try_from_secs_f64(position).ok().map(MediaPosition);
        let _ = self.controls.set_playback(match status {
            Status::Playing => MediaPlayback::Playing { progress },
            Status::Paused => MediaPlayback::Paused { progress },
            Status::Stopped => MediaPlayback::Stopped,
        });
        self.shown = Shown { song, status, position, at: Instant::now() };
    }
}

impl App {
    /// Does what was asked for with the system's media controls or the media keys
    pub fn poll_media(&mut self, el: &ActiveEventLoop) {
        while let Some(e) = self.media.as_ref().and_then(|m| m.events.try_recv().ok()) {
            self.media_event(el, e);
        }
    }

    fn media_event(&mut self, el: &ActiveEventLoop, e: MediaControlEvent) {
        let p = &mut self.player;
        let step = |d: SeekDirection, secs: f64| if d == SeekDirection::Forward { secs } else { -secs };
        match e {
            // unlike the buttons of the player, these say what they want: play does not start the song
            // again, pause does not go on
            MediaControlEvent::Play if p.status != Status::Playing => p.play(),
            MediaControlEvent::Pause if p.status == Status::Playing => p.pause(),
            MediaControlEvent::Toggle if p.status == Status::Stopped => p.play(),
            MediaControlEvent::Toggle => p.pause(),
            MediaControlEvent::Stop => p.stop(),
            MediaControlEvent::Next => p.next(),
            MediaControlEvent::Previous => p.prev(),
            MediaControlEvent::Seek(d) => p.seek_secs(p.position() + step(d, SEEK_STEP)),
            MediaControlEvent::SeekBy(d, by) => p.seek_secs(p.position() + step(d, by.as_secs_f64())),
            MediaControlEvent::SetPosition(MediaPosition(to)) => p.seek_secs(to.as_secs_f64()),
            MediaControlEvent::SetVolume(v) => self.set_volume(v as f32),
            MediaControlEvent::Raise => {
                self.wins[0].window.set_minimized(false);
                self.wins[0].window.focus_window();
            }
            MediaControlEvent::Quit => {
                self.persist();
                el.exit();
            }
            _ => return,
        }
        self.mark_dirty();
        self.redraw_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::meta::Meta;

    fn shown(status: Status, position: f64, ago: f64) -> Shown {
        Shown { song: None, status, position, at: Instant::now() - Duration::from_secs_f64(ago) }
    }

    #[test]
    fn only_jumps_and_changes_are_news() {
        assert!(!shown(Status::Playing, 10.0, 0.5).outdated(Status::Playing, 10.5));
        assert!(shown(Status::Playing, 10.0, 0.5).outdated(Status::Playing, 60.0));
        assert!(shown(Status::Playing, 10.0, 0.5).outdated(Status::Paused, 10.5));
        // time passes while paused, the song does not
        assert!(!shown(Status::Paused, 10.0, 100.0).outdated(Status::Paused, 10.0));
        assert!(shown(Status::Paused, 10.0, 0.5).outdated(Status::Paused, 60.0));
    }

    #[test]
    fn a_song_without_tags_is_shown_by_its_file_name() {
        let mut p = Player::new();
        assert_eq!(Song::current(&p), None);
        p.add_known(vec!["/nonexistent/Some Song.mp3".into()]);
        p.pl.current = Some(0);
        assert_eq!(Song::current(&p).unwrap().title, "Some Song");
        let m = Meta { title: "Imagine".into(), artist: "Armin van Buuren".into(), secs: 566.0, ..Meta::default() };
        p.pl.entries[0].meta = Some(m);
        let s = Song::current(&p).unwrap();
        assert_eq!((s.title.as_str(), s.artist.as_str(), s.secs), ("Imagine", "Armin van Buuren", Some(566.0)));
    }
}
