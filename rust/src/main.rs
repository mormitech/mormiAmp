#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

//! mormiAmp: a native Winamp-style player.
//!
//! Three skinned windows (main, equalizer, playlist) that dock and snap to each
//! other, drawn from classic .wsz skins. Playback is symphonia + cpal; the
//! equaliser, volume/balance handling, spectrum and key bindings follow webamp.

mod audio;
mod config;
mod control;
mod dialogs;
mod disk;
mod draw;
mod font;
mod geom;
mod instance;
mod log;
mod mcp;
mod media;
#[cfg(target_os = "macos")]
mod menubar;
mod meta;
mod platform;
mod player;
mod playlist;
mod prefs;
mod share;
mod shell_menu;
mod skin;
mod spline;
mod tokens;
mod ui;
mod updater;
mod vis;

use std::{
    cell::RefCell,
    collections::HashMap,
    num::NonZeroU32,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use softbuffer::{Context, Surface};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey},
    window::{Window, WindowId, WindowLevel},
};

use config::{Saved, Settings, Sub};
use dialogs::{Cmd, Colors, Info, InfoHit, Item, Popup, INFO_H, INFO_W};
use draw::{rows, Canvas, View};
use geom::{adjacent, snap, R};
use player::{Player, Status};
use skin::Skin;
use ui::{buttons, sliders, Act, Btn, Kind, Menu, Slider, State, Touch};

type Surf = Surface<Arc<Window>, Arc<Window>>;

/// How long the mouse rests on a menu item before its submenu opens (or another one closes)
const SUBMENU_DELAY: Duration = Duration::from_millis(180);
/// A menu closes when none of its windows has had the focus for this long
const BLUR_DELAY: Duration = Duration::from_millis(150);
const MARQUEE_MAX_LENGTH: usize = 31;
const MARQUEE_SEPARATOR: &str = " *** ";

struct Win {
    kind: Kind,
    window: Arc<Window>,
    surface: Surf,
    focused: bool,
    visible: bool,
    /// Cursor inside the window, physical pixels
    cursor: (f64, f64),
    touch: Touch,
}

struct Drag {
    index: usize,
    /// Dragged window position and cursor offset in it when the drag began
    origin: PhysicalPosition<i32>,
    grab: (f64, f64),
    /// Windows moving together, with their start rectangles
    group: Vec<(usize, R)>,
    others: Vec<R>,
    screen: Option<R>,
}

#[derive(Clone, Copy)]
enum Target {
    Skin(usize),
    Popup,
    Info,
    Prefs,
}

struct App {
    context: Option<Context<Arc<Window>>>,
    wins: Vec<Win>,
    ids: HashMap<WindowId, Target>,
    drag: Option<Drag>,
    skin: Skin,
    /// which skin is loaded: `None` is the built-in classic one, `builtin:N` a bundled skin, else a file
    skin_path: Option<String>,
    st: State,
    mods: ModifiersState,
    /// Sub windows hidden while main is minimised
    minimised: Vec<usize>,
    player: Player,
    font: Option<RefCell<font::Font>>,
    /// the open pop-up menu and its open submenus, outermost first
    popups: Vec<Popup>,
    /// a submenu change waiting for the mouse to rest: menu level, item, when
    submenu_at: Option<(usize, usize, Instant)>,
    /// when the last menu window lost the focus, unless another one got it
    menu_blur: Option<Instant>,
    prefs: Option<prefs::Prefs>,
    info: Option<Info>,
    /// open playlist menu, highlighted item, and whether the mouse has moved since it opened
    menu: Option<(Menu, Option<usize>, bool)>,
    /// how far the title has moved to the left, in skin pixels
    marquee_px: i32,
    /// the title is being dragged: where the mouse was and `marquee_px` then
    title_drag: Option<(f64, i32)>,
    marquee_title: String,
    next_marquee: Instant,
    next_tick: Instant,
    last_click: Option<(Instant, usize)>,
    last_sec: i64,
    /// dropped files and the window they fell on
    dropped: Vec<(Kind, PathBuf)>,
    dirty: bool,
    last_save: Instant,
    /// what the settings, layout and playlist files had when they were last read or written here
    known_settings: Settings,
    known_layout: String,
    known_list: String,
    info_cursor: (f64, f64),
    update_rx: Option<std::sync::mpsc::Receiver<updater::Msg>>,
    /// an installed update waits for this process to end, a moment after saying so
    restart_at: Option<Instant>,
    /// an answer about an update, told a moment after the title was drawn without the notice
    update_msg: Option<(updater::Msg, Instant)>,
    /// a system dialog is open; there is only one at a time
    asking: bool,
    on_top: bool,
    /// snap distance in logical pixels, 0 is off
    snap: i32,
    /// files opened from outside get a player of their own
    new_instance: bool,
    shell_menu: bool,
    /// how other mormiAmps find this one
    instance: Option<instance::Instance>,
    started: Instant,
    /// files were opened here from outside
    used: bool,
    /// how far this player was put beside the ones already open, in logical pixels; not part of the saved layout
    aside: i32,
    scroll_title: bool,
    track_numbers: bool,
    /// playlist resize in progress: window index and the offset from the cursor to the bottom-right corner
    resize: Option<(usize, (f64, f64))>,
    /// the MCP server: whether it is wanted, its port, and the running server or why there is none
    mcp_on: bool,
    mcp_port: u16,
    /// tokens for MCP clients outside the local network
    mcp_tokens: Vec<tokens::Token>,
    /// the token being put together in Preferences
    token_form: Option<tokens::Form>,
    token_note: Option<&'static str>,
    /// kept: on Linux what was copied goes away with it
    clipboard: Option<arboard::Clipboard>,
    mcp: Result<mcp::Server, String>,
    /// how MCP requests reach the app, and the ones waiting
    remote: mcp::Remote,
    jobs: std::sync::mpsc::Receiver<mcp::Job>,
    /// the system's media controls, once there is a window
    media: Option<media::Media>,
    #[cfg(target_os = "macos")]
    menubar: Option<menubar::MenuBar>,
    proxy: EventLoopProxy<()>,
}

impl App {
    fn new(proxy: EventLoopProxy<()>, instance: Option<instance::Instance>) -> Self {
        let (remote, jobs) = mcp::Remote::new(proxy.clone());
        let settings = config::load_settings();
        let skin_path = settings.skin.clone();
        let skin = match skin_path.as_deref().and_then(Self::skin_bytes) {
            Some(bytes) => Skin::load(Some(&bytes)),
            None => {
                if let Some(p) = &skin_path {
                    log::warning(format!("Cannot load the skin {p}, using the default one"));
                }
                Skin::load(None)
            }
        };
        ui::set_pl_units(settings.pl_size.0, settings.pl_size.1);
        ui::set_main_shaded(settings.shaded);
        ui::set_pl_font(settings.pl_font);
        let mut player = Player::new();
        player.shuffle = settings.shuffle;
        player.repeat = settings.repeat;
        player.vis.opt = settings.vis_options;
        player.vis.mode = match settings.vis {
            1 => vis::Mode::Scope,
            2 => vis::Mode::Off,
            _ => vis::Mode::Bars,
        };
        let mut known_list = String::new();
        if let Some(list) = config::playlist_path() {
            known_list = std::fs::read_to_string(&list).unwrap_or_default();
            let files = playlist::load_m3u(&list);
            // not checked: a disk that is not connected now must not empty the saved list
            player.add_known(files);
            player.shares = playlist::load_shares(&list);
        }
        if let Some(c) = settings.current.filter(|c| *c < player.pl.entries.len()) {
            player.pl.current = Some(c);
            player.pl.reveal(c, rows());
        }
        let known_settings = settings.clone();
        let st = State {
            eq_on: settings.eq_on,
            eq_auto: settings.eq_auto,
            volume: settings.volume,
            balance: settings.balance,
            eq: settings.eq,
            remaining: settings.remaining,
            ..State::default()
        };
        let mut app = App {
            context: None,
            wins: Vec::new(),
            ids: HashMap::new(),
            drag: None,
            skin,
            skin_path,
            st,
            mods: ModifiersState::default(),
            minimised: Vec::new(),
            player,
            font: font::Font::load().map(RefCell::new),
            popups: Vec::new(),
            submenu_at: None,
            menu_blur: None,
            prefs: None,
            info: None,
            menu: None,
            marquee_px: 0,
            title_drag: None,
            marquee_title: String::new(),
            next_marquee: Instant::now(),
            next_tick: Instant::now(),
            last_click: None,
            last_sec: -1,
            dropped: Vec::new(),
            dirty: false,
            last_save: Instant::now(),
            known_settings,
            known_layout: config::layout_text(),
            known_list,
            info_cursor: (0.0, 0.0),
            update_rx: None,
            restart_at: None,
            update_msg: None,
            asking: false,
            on_top: settings.on_top,
            snap: settings.snap,
            new_instance: settings.new_instance,
            shell_menu: settings.shell_menu,
            started: Instant::now(),
            used: false,
            aside: instance.as_ref().map_or(0, |i| (i.others.min(8) * 30) as i32),
            instance,
            scroll_title: settings.scroll_title,
            track_numbers: settings.track_numbers,
            resize: None,
            mcp_on: settings.mcp,
            mcp_port: settings.mcp_port,
            mcp_tokens: tokens::load(),
            token_form: None,
            token_note: None,
            clipboard: None,
            mcp: Err(String::new()),
            remote,
            jobs,
            media: None,
            #[cfg(target_os = "macos")]
            menubar: None,
            proxy,
        };
        app.start_mcp();
        app.apply_audio();
        app
    }

    fn apply_audio(&self) {
        self.player.engine.set_volume(self.st.volume);
        // webamp: a balance within 25% of the middle snaps to it
        self.player.engine.set_balance(self.st.balance);
        self.player.engine.set_eq(self.st.eq_on, &self.st.eq);
    }

    fn settings(&self) -> Settings {
        Settings {
            volume: self.st.volume,
            balance: self.st.balance,
            eq_on: self.st.eq_on,
            eq_auto: self.st.eq_auto,
            eq: self.st.eq,
            shuffle: self.player.shuffle,
            repeat: self.player.repeat,
            remaining: self.st.remaining,
            vis: match self.player.vis.mode {
                vis::Mode::Bars => 0,
                vis::Mode::Scope => 1,
                vis::Mode::Off => 2,
            },
            vis_options: self.player.vis.opt,
            skin: self.skin_path.clone(),
            on_top: self.on_top,
            shaded: ui::main_shaded(),
            pl_size: ui::pl_units(),
            snap: self.snap,
            new_instance: self.new_instance,
            shell_menu: self.shell_menu,
            scroll_title: self.scroll_title,
            track_numbers: self.track_numbers,
            pl_font: ui::pl_font(),
            mcp: self.mcp_on,
            mcp_port: self.mcp_port,
            current: self.player.pl.current,
        }
    }

    /// Writes settings and the playlist to disk
    fn persist(&mut self) {
        let now = self.settings();
        config::save_settings(&now, &self.known_settings);
        self.known_settings = now;
        if let Some(p) = config::playlist_path() {
            let list = playlist::session(&self.player.pl.entries, &self.player.shares);
            // when only titles were read, a playlist another mormiAmp has saved meanwhile stays
            let songs = |s: &str| s.lines().filter(|l| !l.starts_with('#')).map(String::from).collect::<Vec<_>>();
            let ours = songs(&list) != songs(&self.known_list) || std::fs::read_to_string(&p).map_or(true, |f| f == self.known_list);
            if ours && list != self.known_list {
                match std::fs::write(&p, &list) {
                    Ok(()) => self.known_list = list,
                    Err(e) => log::error(format!("Cannot save the playlist: {e}")),
                }
            }
        }
        if !self.wins.is_empty() {
            self.save_layout();
        }
        self.dirty = false;
        self.last_save = Instant::now();
    }

    fn logical_size(&self, kind: Kind) -> (i32, i32) {
        let (w, h) = kind.size();
        if kind == Kind::Main && self.st.doubled {
            (w * 2, h * 2)
        } else {
            (w, h)
        }
    }

    fn zoom(&self, i: usize) -> f64 {
        let w = &self.wins[i];
        w.window.scale_factor() * if w.kind == Kind::Main && self.st.doubled { 2.0 } else { 1.0 }
    }

    fn create(&mut self, event_loop: &ActiveEventLoop, kind: Kind, x: f64, y: f64, visible: bool) {
        let (w, h) = self.logical_size(kind);
        let attrs = Window::default_attributes()
            .with_title(kind.title())
            .with_inner_size(LogicalSize::new(w, h))
            .with_position(LogicalPosition::new(x, y))
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(visible)
            .with_window_level(if self.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
        // Only the main window is a "real" application window; the others are
        // auxiliary and must not show up separately in the window switcher.
        let attrs = platform::auxiliary_attributes(attrs, kind, self.wins.first().map(|w| &*w.window));
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        platform::after_create(&window, kind);

        if self.context.is_none() {
            self.context = Some(Context::new(window.clone()).expect("softbuffer context"));
        }
        let surface = Surface::new(self.context.as_ref().unwrap(), window.clone()).expect("surface");

        self.ids.insert(window.id(), Target::Skin(self.wins.len()));
        self.wins.push(Win {
            kind,
            window,
            surface,
            focused: false,
            visible,
            cursor: (0.0, 0.0),
            touch: Touch::default(),
        });
    }

    /// Whether the title does not fit its place
    fn title_is_long(&self) -> bool {
        self.marquee_title.chars().count() >= if ui::main_shaded() { 8 } else { MARQUEE_MAX_LENGTH }
    }

    fn marquee_offset(&self) -> i32 {
        if !self.title_is_long() {
            return 0;
        }
        let cycle = (self.marquee_title.chars().count() + MARQUEE_SEPARATOR.len()) * 5;
        self.marquee_px.rem_euclid(cycle as i32)
    }

    fn redraw(&mut self, index: usize) {
        let active = self.wins.iter().any(|w| w.focused);
        let zoom = self.zoom(index);
        let marquee = self.marquee_offset();
        let menu = self.menu.map(|(m, h, _)| (m, h));
        let numbers = self.track_numbers;
        let App { wins, skin, st, player, font, .. } = self;
        let win = &mut wins[index];
        let size = win.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        win.surface.resize(w, h).ok();
        let Ok(mut buffer) = win.surface.buffer_mut() else { return };
        let mut canvas = Canvas::new(&mut buffer, size.width, size.height, zoom);
        let view = View {
            st,
            p: player,
            touch: &win.touch,
            active,
            menu: if win.kind == Kind::Playlist { menu } else { None },
            marquee,
            numbers,
            font: font.as_ref(),
        };
        draw::draw(win.kind, &mut canvas, skin, &view);
        buffer.present().ok();
    }

    fn redraw_all(&self) {
        for w in &self.wins {
            w.window.request_redraw();
        }
        if let Some(p) = &self.prefs {
            p.window.request_redraw();
        }
    }

    // --- geometry ---

    fn rect_of(&self, i: usize) -> Option<R> {
        let w = &self.wins[i];
        if !w.visible {
            return None;
        }
        let p = w.window.outer_position().ok()?;
        let s = w.window.inner_size();
        Some(R { l: p.x, t: p.y, r: p.x + s.width as i32, b: p.y + s.height as i32 })
    }

    fn tol(&self) -> i32 {
        (3.0 * self.wins[0].window.scale_factor()).round() as i32
    }

    /// Windows docked (transitively) to `index`. A sub window does not drag main along.
    fn docked_with(&self, index: usize) -> Vec<usize> {
        let rects: Vec<Option<R>> = (0..self.wins.len()).map(|i| self.rect_of(i)).collect();
        let tol = self.tol();
        let mut seen = vec![index];
        let mut i = 0;
        while i < seen.len() {
            let cur = seen[i];
            for j in 0..self.wins.len() {
                if seen.contains(&j) || (index != 0 && j == 0) {
                    continue;
                }
                if let (Some(a), Some(b)) = (rects[cur], rects[j]) {
                    if adjacent(a, b, tol) {
                        seen.push(j);
                    }
                }
            }
            i += 1;
        }
        seen
    }

    fn start_drag(&mut self, index: usize) {
        let Ok(origin) = self.wins[index].window.outer_position() else { return };
        let members = self.docked_with(index);
        let group: Vec<(usize, R)> = members.iter().filter_map(|&i| self.rect_of(i).map(|r| (i, r))).collect();
        let others = (0..self.wins.len())
            .filter(|i| !members.contains(i))
            .filter_map(|i| self.rect_of(i))
            .collect();
        let screen = self.wins[index].window.current_monitor().map(|m| {
            let p = m.position();
            let s = m.size();
            R { l: p.x, t: p.y, r: p.x + s.width as i32, b: p.y + s.height as i32 }
        });
        self.aside = 0;
        self.drag = Some(Drag { index, origin, grab: self.wins[index].cursor, group, others, screen });
    }

    fn drag_to(&mut self, index: usize) {
        let Some(d) = &self.drag else { return };
        if d.index != index {
            return;
        }
        let Ok(now) = self.wins[index].window.outer_position() else { return };
        let cursor = self.wins[index].cursor;
        // Cursor in screen space now, versus where it was grabbed
        let sx = (now.x as f64 + cursor.0 - (d.origin.x as f64 + d.grab.0)).round() as i32;
        let sy = (now.y as f64 + cursor.1 - (d.origin.y as f64 + d.grab.1)).round() as i32;

        let moved: Vec<R> = d.group.iter().map(|(_, r)| r.shift(sx, sy)).collect();
        let thr = (self.snap as f64 * self.wins[0].window.scale_factor()).round() as i32;
        let (ax, ay) = snap(&moved, &d.others, d.screen, thr);
        for (i, r) in &d.group {
            self.wins[*i]
                .window
                .set_outer_position(PhysicalPosition::new(r.l + sx + ax, r.t + sy + ay));
        }
    }

    // --- layout persistence ---

    fn save_layout(&mut self) {
        if self.wins[0].window.is_minimized().unwrap_or(false) {
            // Windows parks minimised windows far off the screen
            return;
        }
        let Some(m) = self.wins[0].window.outer_position().ok() else { return };
        let s = self.wins[0].window.scale_factor();
        let sub = |i: usize| {
            let p = self.wins[i].window.outer_position().unwrap_or(m);
            Sub {
                dx: ((p.x - m.x) as f64 / s).round() as i32,
                dy: ((p.y - m.y) as f64 / s).round() as i32,
                visible: self.wins[i].visible,
            }
        };
        let layout = Saved {
            main: ((m.x as f64 / s).round() as i32 - self.aside, (m.y as f64 / s).round() as i32 - self.aside),
            doubled: self.st.doubled,
            eq: sub(1),
            pl: sub(2),
        };
        config::save(&layout, &mut self.known_layout);
    }

    // --- actions ---

    fn set_visible(&mut self, i: usize, visible: bool) {
        if self.wins[i].visible != visible {
            log::debug(format!("{} the {:?} window", if visible { "Showed" } else { "Hid" }, self.wins[i].kind));
        }
        self.wins[i].visible = visible;
        self.wins[i].window.set_visible(visible);
        self.st.eq_visible = self.wins[1].visible;
        self.st.pl_visible = self.wins[2].visible;
        self.redraw_all();
        self.save_layout();
    }

    /// Ctrl+D: main window at 1x / 2x, pushing docked neighbours out of the way.
    fn toggle_double(&mut self) {
        self.resize_main(|s| s.st.doubled = !s.st.doubled);
    }

    /// Windowshade: the main window collapses to its title bar (Winamp: Ctrl+W, double-click the title bar).
    fn toggle_shade(&mut self) {
        self.resize_main(|_| ui::set_main_shaded(!ui::main_shaded()));
        self.mark_dirty();
    }

    /// Changes the main window's size with `change`, moving docked neighbours with it.
    fn resize_main(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self.rect_of(0);
        let old = self.logical_size(Kind::Main);
        change(self);
        let new = self.logical_size(Kind::Main);
        let s = self.wins[0].window.scale_factor();
        let (dx, dy) = (((new.0 - old.0) as f64 * s).round() as i32, ((new.1 - old.1) as f64 * s).round() as i32);

        // Who hangs below / to the right of main, before it changes size
        let mut shifts: Vec<(usize, i32, i32)> = Vec::new();
        if let Some(m) = before {
            let tol = self.tol();
            for i in 1..self.wins.len() {
                let Some(r) = self.rect_of(i) else { continue };
                let below = (r.t - m.b).abs() <= tol && r.l < m.r && m.l < r.r;
                let right = (r.l - m.r).abs() <= tol && r.t < m.b && m.t < r.b;
                if below || right {
                    for j in self.component_without_main(i) {
                        if !shifts.iter().any(|(k, _, _)| *k == j) {
                            shifts.push((j, if right { dx } else { 0 }, if below { dy } else { 0 }));
                        }
                    }
                }
            }
        }
        let moves: Vec<(usize, PhysicalPosition<i32>)> = shifts
            .iter()
            .filter_map(|&(i, sx, sy)| {
                self.wins[i].window.outer_position().ok().map(|p| (i, PhysicalPosition::new(p.x + sx, p.y + sy)))
            })
            .collect();

        let _ = self.wins[0].window.request_inner_size(LogicalSize::new(new.0, new.1));
        for (i, p) in moves {
            self.wins[i].window.set_outer_position(p);
        }
        self.redraw_all();
        self.save_layout();
    }

    /// The playlist window's size, in steps of 25 x 29 above the smallest
    fn resize_playlist(&mut self, columns: i32, lines: i32) {
        if (columns, lines) == ui::pl_units() {
            return;
        }
        ui::set_pl_units(columns, lines);
        let (w, h) = Kind::Playlist.size();
        let _ = self.wins[2].window.request_inner_size(LogicalSize::new(w, h));
        self.player.pl.clamp_scroll(rows());
        self.mark_dirty();
        self.redraw_all();
    }

    fn component_without_main(&self, start: usize) -> Vec<usize> {
        let rects: Vec<Option<R>> = (0..self.wins.len()).map(|i| self.rect_of(i)).collect();
        let tol = self.tol();
        let mut seen = vec![start];
        let mut i = 0;
        while i < seen.len() {
            for j in 1..self.wins.len() {
                if seen.contains(&j) {
                    continue;
                }
                if let (Some(a), Some(b)) = (rects[seen[i]], rects[j]) {
                    if adjacent(a, b, tol) {
                        seen.push(j);
                    }
                }
            }
            i += 1;
        }
        seen
    }



    // --- player actions ---

    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Shows a system dialog with `show`, and goes on with `then` when it is answered.
    ///
    /// A dialog must not run inside the event loop on Windows: winit cannot draw meanwhile and asks for a new
    /// WM_PAINT for every one it gets, so a window with something to draw keeps the thread busy for good and the
    /// dialog itself never appears. macOS wants its dialogs on this thread, and draws without that problem.
    fn ask<T: Send + 'static>(
        &mut self,
        el: &ActiveEventLoop,
        show: impl FnOnce() -> T + Send + 'static,
        then: impl FnOnce(&mut App, &ActiveEventLoop, T) + Send + 'static,
    ) {
        if self.asking {
            return;
        }
        self.asking = true;
        let answered = move |app: &mut App, el: &ActiveEventLoop, answer: T| {
            app.asking = false;
            app.release_input();
            then(app, el, answer);
            app.redraw_all();
        };
        if cfg!(target_os = "macos") {
            let answer = show();
            return answered(self, el, answer);
        }
        let remote = self.remote.clone();
        std::thread::spawn(move || {
            let answer = show();
            remote.later(move |app, el| answered(app, el, answer));
        });
    }

    /// On Windows the dialog belongs to the player: in front of it, also when that is always on top
    fn file_dialog(&self, title: &str) -> rfd::FileDialog {
        let d = rfd::FileDialog::new().set_title(title);
        if cfg!(windows) { d.set_parent(&*self.wins[0].window) } else { d }
    }

    fn pick_files(&mut self, el: &ActiveEventLoop, then: fn(&mut App, Vec<PathBuf>)) {
        let d = self.file_dialog("Open audio files").add_filter("Audio", meta::AUDIO_EXT).add_filter("Playlists", &["m3u", "m3u8"]);
        self.ask(el, move || d.pick_files(), move |app, _, f| then(app, f.unwrap_or_default()));
    }

    fn pick_folder(&mut self, el: &ActiveEventLoop, title: &str, then: fn(&mut App, Vec<PathBuf>)) {
        let d = self.file_dialog(title);
        self.ask(el, move || d.pick_folder(), move |app, _, f| then(app, f.into_iter().collect()));
    }

    /// Loads files and starts playing the first new one
    fn play_files(&mut self, paths: Vec<PathBuf>) {
        self.player.add(paths, true);
    }

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        self.player.add(paths, false);
    }

    /// Files from a file manager or the command line
    fn open_from_outside(&mut self, b: instance::Batch) {
        for (what, files) in [("Opened", &b.open), ("Added", &b.add)] {
            if let Some(f) = files.first() {
                log::info(format!("{what} from outside: {} files or folders, the first is {}", files.len(), f.display()));
            }
        }
        if !b.open.is_empty() {
            // macOS gives everything to the player that runs; if it was started just for these files, they are right here
            let fresh = !self.used && self.started.elapsed() < Duration::from_secs(3);
            if b.system && self.new_instance && !fresh {
                let args: Vec<_> = std::iter::once("--new".into()).chain(b.open.iter().map(|p| p.clone().into_os_string())).collect();
                match platform::start_player(&args, true) {
                    Ok(()) => return self.add_files(b.add),
                    Err(e) => log::error(format!("Cannot start another mormiAmp: {e}")),
                }
            }
            if b.more {
                self.add_files(b.open);
            } else {
                self.player.clear();
                self.play_files(b.open);
            }
            self.restore();
            self.wins[0].window.focus_window();
        }
        self.add_files(b.add);
        self.used = true;
    }

    fn after_list_change(&mut self) {
        let n = self.player.pl.entries.len();
        self.player.pl.clamp_scroll(rows());
        let _ = n;
        self.mark_dirty();
        self.redraw_all();
    }

    fn release_input(&mut self) {
        // modal dialogs swallow the mouse release
        for w in &mut self.wins {
            w.touch = Touch::default();
        }
        self.drag = None;
        self.title_drag = None;
    }

    fn skin_bytes(id: &str) -> Option<Vec<u8>> {
        match id.strip_prefix("builtin:") {
            Some(n) => skin::BUILTIN.get(n.parse::<usize>().ok()?).map(|s| s.1.to_vec()),
            None => std::fs::read(id).ok(),
        }
    }

    fn load_skin(&mut self, id: Option<String>) {
        match id {
            Some(id) => match Self::skin_bytes(&id) {
                Some(bytes) => {
                    self.skin = Skin::load(Some(&bytes));
                    self.skin_path = Some(id);
                }
                None => return log::error(format!("Cannot load the skin {id}")),
            },
            None => {
                self.skin = Skin::load(None);
                self.skin_path = None;
            }
        }
        self.mark_dirty();
        self.redraw_all();
    }

    fn is_skin(p: &std::path::Path) -> bool {
        p.extension().map(|e| e.eq_ignore_ascii_case("wsz") || e.eq_ignore_ascii_case("zip")).unwrap_or(false)
    }

    fn toggle_win(&mut self, i: usize) {
        let v = !self.wins[i].visible;
        self.set_visible(i, v);
    }

    fn set_time_mode(&mut self, remaining: bool) {
        self.st.remaining = remaining;
        self.mark_dirty();
        self.redraw_all();
    }

    fn set_volume(&mut self, v: f32) {
        self.st.volume = v.clamp(0.0, 1.0);
        self.player.engine.set_volume(self.st.volume);
        self.mark_dirty();
        self.wins[0].window.request_redraw();
    }

    fn apply_preset(&mut self, i: usize) {
        let p = ui::PRESETS[i].1;
        let snapped = |v: f32| if (v - 0.5).abs() < 0.05 { 0.5 } else { v };
        for (k, b) in p.iter().enumerate() {
            self.st.eq[k] = snapped(ui::eqf_to_slider(*b));
        }
        self.player.engine.set_eq(self.st.eq_on, &self.st.eq);
        self.mark_dirty();
        self.redraw_all();
    }

    fn run_cmd(&mut self, el: &ActiveEventLoop, cmd: Cmd) {
        match cmd {
            Cmd::OpenFiles => {
                self.pick_files(el, App::play_files);
            }
            Cmd::OpenFolder => self.pick_folder(el, "Open folder", App::play_files),
            Cmd::ToggleEq => self.toggle_win(1),
            Cmd::TogglePl => self.toggle_win(2),
            Cmd::LoadSkin => {
                let d = self.file_dialog("Load skin").add_filter("Winamp skin", &["wsz", "zip"]);
                self.ask(el, move || d.pick_file(), |app, _, f| {
                    if let Some(f) = f {
                        app.load_skin(Some(f.display().to_string()));
                    }
                });
            }
            Cmd::BaseSkin => self.load_skin(None),
            Cmd::ReloadSkin => self.load_skin(self.skin_path.clone()),
            Cmd::Skin(i) => self.load_skin(Some(format!("builtin:{i}"))),
            Cmd::TimeElapsed => self.set_time_mode(false),
            Cmd::TimeRemaining => self.set_time_mode(true),
            Cmd::DoubleSize => self.toggle_double(),
            Cmd::Shade => self.toggle_shade(),
            Cmd::Repeat => {
                self.player.repeat = !self.player.repeat;
                self.mark_dirty();
                self.redraw_all();
            }
            Cmd::Shuffle => {
                self.player.shuffle = !self.player.shuffle;
                self.mark_dirty();
                self.redraw_all();
            }
            Cmd::VisBars => self.set_vis(vis::Mode::Bars),
            Cmd::VisScope => self.set_vis(vis::Mode::Scope),
            Cmd::VisOff => self.set_vis(vis::Mode::Off),
            Cmd::VisStyle(s) => self.player.vis.opt.style = s,
            Cmd::VisPeaks => self.player.vis.opt.peaks = !self.player.vis.opt.peaks,
            Cmd::VisThin(thin) => self.player.vis.opt.thin = thin,
            Cmd::VisScopeStyle(s) => self.player.vis.opt.scope = s,
            Cmd::VisRate(i) => self.player.vis.opt.rate = i,
            Cmd::VisFalloff(i) => self.player.vis.opt.falloff = i,
            Cmd::VisPeakFalloff(i) => self.player.vis.opt.peak_falloff = i,
            Cmd::EqOn => self.activate(el, 1, Btn::EqOn),
            Cmd::EqAuto => self.activate(el, 1, Btn::EqAuto),
            Cmd::Prev => self.player.prev(),
            Cmd::Play => self.player.play(),
            Cmd::Pause => self.player.pause(),
            Cmd::Stop => self.player.stop(),
            Cmd::Next => self.player.next(),
            Cmd::Exit => {
                self.persist();
                el.exit();
            }
            Cmd::Preset(i) => self.apply_preset(i),
            Cmd::PresetFlat => {
                self.st.eq = [0.5; 11];
                self.player.engine.set_eq(self.st.eq_on, &self.st.eq);
                self.mark_dirty();
            }
            Cmd::FileInfo => self.open_info_current(el),
            Cmd::AlwaysOnTop => {
                self.on_top = !self.on_top;
                let level = if self.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal };
                for w in &self.wins {
                    w.window.set_window_level(level);
                }
                for w in self.dialogs() {
                    w.set_window_level(level);
                }
                self.mark_dirty();
            }
            Cmd::Preferences => self.open_prefs(el),
            Cmd::PrefsPage(page) => {
                self.open_prefs(el);
                if let Some(p) = &mut self.prefs {
                    (p.page, p.focus) = (page, None);
                }
            }
            Cmd::Snap(px) => self.snap = px.clamp(0, config::SNAP_MAX),
            Cmd::NewInstance => {
                self.new_instance = !self.new_instance;
                // the next mormiAmp that is started reads it
                self.persist();
            }
            Cmd::ShellMenu if shell_menu::HERE => {
                self.shell_menu = !self.shell_menu;
                shell_menu::set(self.shell_menu);
            }
            Cmd::ShellMenu => {}
            Cmd::ScrollTitle => {
                self.scroll_title = !self.scroll_title;
                self.marquee_px = 0;
            }
            Cmd::TrackNumbers => self.track_numbers = !self.track_numbers,
            Cmd::FontSize(px) => {
                ui::set_pl_font(px);
                self.player.pl.clamp_scroll(rows());
            }
            Cmd::McpServer => {
                self.mcp_on = !self.mcp_on;
                self.start_mcp();
            }
            Cmd::NewToken => {
                self.token_note = None;
                self.token_form = Some(tokens::Form::default());
            }
            Cmd::CancelToken => self.token_form = None,
            Cmd::TokenScope(bits) => {
                if let Some(f) = &mut self.token_form {
                    // "Everything" has all the bits: it fills in what is missing before it clears
                    f.scopes = if f.scopes & bits == bits { f.scopes & !bits } else { f.scopes | bits };
                }
            }
            Cmd::TokenLifeLess | Cmd::TokenLifeMore => {
                if let Some(f) = &mut self.token_form {
                    f.life = if cmd == Cmd::TokenLifeMore { (f.life + 1).min(tokens::LIFETIMES.len() - 1) } else { f.life.saturating_sub(1) };
                }
            }
            Cmd::CreateToken => {
                if let Some(f) = self.token_form.take().filter(|_| self.mcp_tokens.len() < prefs::MAX_TOKENS) {
                    if let Some(t) = f.create() {
                        self.mcp_tokens.push(t);
                        self.tokens_changed(el);
                        self.copy_token(self.mcp_tokens.len() - 1);
                    }
                }
            }
            Cmd::CopyToken(i) => self.copy_token(i),
            Cmd::RemoveToken(i) => {
                let sure = "Remove this token? Assistants that use it from outside the local network can no longer connect.";
                let Some(t) = self.mcp_tokens.get(i).cloned() else { return };
                self.message(el, rfd::MessageLevel::Warning, sure, rfd::MessageButtons::YesNo, move |app, el, yes| {
                    if yes {
                        app.mcp_tokens.retain(|x| *x != t);
                        app.token_note = Some("Removed");
                        app.tokens_changed(el);
                    }
                });
            }
            Cmd::CheckUpdates => {
                if self.update_rx.is_none() && self.restart_at.is_none() && !self.asking {
                    let (tx, rx) = std::sync::mpsc::channel();
                    updater::check(tx);
                    self.set_notice(Some("Checking for updates..."));
                    self.update_rx = Some(rx);
                }
            }
            Cmd::SortTitle => {
                self.player.pl.sort();
                self.after_list_change();
            }
            Cmd::SortReverse => {
                self.player.pl.reverse();
                self.after_list_change();
            }
            Cmd::SortRandom => {
                let r = self.player.rand() as u64 | 1;
                self.player.pl.randomize(r);
                self.after_list_change();
            }
        }
        self.mark_dirty();
        self.redraw_all();
    }

    fn tokens_changed(&mut self, el: &ActiveEventLoop) {
        let mut failed = None;
        if let Err(e) = tokens::save(&self.mcp_tokens) {
            // what the file has is what counts after a restart
            self.mcp_tokens = tokens::load();
            log::error(format!("Could not save the tokens: {e}"));
            failed = Some(format!("Could not save the tokens: {e}"));
        }
        self.start_mcp();
        if let Some(e) = failed {
            self.message(el, rfd::MessageLevel::Error, &e, rfd::MessageButtons::Ok, |_, _, _| {});
        }
    }

    fn copy_token(&mut self, i: usize) {
        let Some(t) = self.mcp_tokens.get(i).cloned() else { return };
        let t = t.secret;
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        let copied = self.clipboard.as_mut().is_some_and(|c| c.set_text(t).is_ok());
        self.token_note = Some(if copied { "The token is on the clipboard" } else { "Could not copy; it is in mcp-tokens.txt in the settings folder" });
    }

    fn set_vis(&mut self, m: vis::Mode) {
        self.player.vis.mode = m;
        self.player.vis.clear();
    }

    /// Playlist menu items
    fn do_act(&mut self, el: &ActiveEventLoop, act: Act) {
        match act {
            Act::AddUrl => {}
            Act::AddDir => self.pick_folder(el, "Add folder", App::add_files),
            Act::AddFile => self.pick_files(el, App::add_files),
            Act::RemAll | Act::NewList => {
                self.player.stop();
                self.player.clear();
                self.after_list_change();
            }
            Act::Crop => {
                self.player.pl.crop();
                self.after_list_change();
            }
            Act::RemSel => self.remove_selected(),
            Act::RemMisc => {
                self.player.find_missing();
            }
            Act::InvSel => self.player.pl.invert(),
            Act::SelZero => self.player.pl.select_none(),
            Act::SelAll => self.player.pl.select_all(),
            Act::Sort => {
                let at = self.playlist_screen_point(Menu::Misc.rect().x as f64, Menu::Misc.rect().y as f64);
                self.open_popup(
                    el,
                    vec![
                        Item::new("Sort list by title", Cmd::SortTitle),
                        Item::new("Reverse list", Cmd::SortReverse),
                        Item::new("Randomize list", Cmd::SortRandom),
                    ],
                    at,
                );
            }
            Act::FileInfo => self.open_info(el),
            Act::Skin => self.run_cmd(el, Cmd::LoadSkin),
            Act::SaveList => {
                let d = self.file_dialog("Save playlist").add_filter("M3U playlist", &["m3u"]).set_file_name("playlist.m3u");
                self.ask(el, move || d.save_file(), |app, _, f| {
                    let Some(f) = f else { return };
                    match playlist::save_m3u(&f, &app.player.pl.entries) {
                        Ok(()) => log::info(format!("Saved the playlist to {}", f.display())),
                        Err(e) => log::error(format!("Cannot save the playlist to {}: {e}", f.display())),
                    }
                });
            }
            Act::LoadList => {
                let d = self.file_dialog("Load playlist").add_filter("M3U playlist", &["m3u", "m3u8"]);
                self.ask(el, move || d.pick_file(), |app, _, f| app.add_files(f.into_iter().collect()));
            }
        }
        self.redraw_all();
    }

    fn remove_selected(&mut self) {
        let removing_current = self.player.pl.current.map(|c| self.player.pl.selected.contains(&c)).unwrap_or(false);
        log::info(format!("Removed {} tracks from the playlist", self.player.pl.selected.len()));
        self.player.pl.remove_selected();
        if removing_current {
            self.player.stop();
        }
        self.after_list_change();
    }

    /// Screen position (physical) of a point in the playlist window given in skin pixels
    fn playlist_screen_point(&self, x: f64, y: f64) -> PhysicalPosition<i32> {
        let w = &self.wins[2];
        let p = w.window.outer_position().unwrap_or_default();
        let s = w.window.scale_factor();
        PhysicalPosition::new(p.x + (x * s) as i32, p.y + (y * s) as i32)
    }

    // --- pop-up and dialog windows ---

    fn close_popup(&mut self) {
        self.close_popups_from(0);
    }

    /// Closes the menus from `level` inwards
    fn close_popups_from(&mut self, level: usize) {
        while self.popups.len() > level {
            if let Some(p) = self.popups.pop() {
                self.ids.remove(&p.window.id());
            }
        }
        if let Some(p) = self.popups.last_mut() {
            p.open = None;
            p.window.request_redraw();
        }
        self.submenu_at = None;
        if self.popups.is_empty() {
            self.menu_blur = None;
        }
    }

    /// `at` is where the menu goes; `flip_x` is its right edge when it does not fit there (submenus).
    fn popup_window(&mut self, el: &ActiveEventLoop, items: Vec<Item>, at: PhysicalPosition<i32>, flip_x: Option<i32>) {
        let mut g = self.font.as_ref().map(|f| f.borrow_mut());
        let (w, h) = Popup::measure(&items, g.as_deref_mut());
        drop(g);
        let main = &self.wins[0].window;
        let parent = self.popups.last().map(|p| &p.window).unwrap_or(main);
        let s = parent.scale_factor();
        let mut pos = at;
        if let Some(m) = parent.current_monitor() {
            let (mp, ms) = (m.position(), m.size());
            let (pw, ph) = ((w as f64 * s) as i32, (h as f64 * s) as i32);
            let (right, bottom) = (mp.x + ms.width as i32, mp.y + ms.height as i32);
            if pos.x + pw > right {
                pos.x = flip_x.unwrap_or(right) - pw;
            }
            if pos.y + ph > bottom {
                pos.y = if flip_x.is_some() { bottom - ph } else { at.y - ph }.max(mp.y);
            }
        }
        let attrs = Window::default_attributes()
            .with_title("")
            .with_inner_size(LogicalSize::new(w as f64, h as f64))
            .with_position(pos)
            .with_decorations(false)
            .with_resizable(false)
            // a submenu leaves the keyboard with its parent until the mouse enters it
            .with_active(self.popups.is_empty())
            .with_window_level(WindowLevel::AlwaysOnTop);
        let attrs = platform::auxiliary_attributes(attrs, Kind::Equalizer, Some(&**main));
        let window = match el.create_window(attrs) {
            Ok(w) => w,
            Err(e) => {
                log::error(format!("A menu window cannot be opened: {e}"));
                return;
            }
        };
        let window = Arc::new(window);
        platform::after_create(&window, Kind::Equalizer);
        let Some(ctx) = self.context.as_ref() else { return };
        let Ok(surface) = Surface::new(ctx, window.clone()) else { return };
        if self.popups.is_empty() {
            window.focus_window();
        }
        self.ids.insert(window.id(), Target::Popup);
        self.popups.push(Popup { window, surface, items, hover: None, open: None, opened: Instant::now() });
    }

    fn open_popup(&mut self, el: &ActiveEventLoop, items: Vec<Item>, at: PhysicalPosition<i32>) {
        self.close_popup();
        self.popup_window(el, items, at, None);
    }

    /// Shows the submenu of item `i` of the menu at `level`, closing what was open there.
    /// An item without a submenu only closes.
    fn open_submenu(&mut self, el: &ActiveEventLoop, level: usize, i: usize) {
        self.close_popups_from(level + 1);
        let Some(p) = self.popups.get(level) else { return };
        let sub = p.items[i].sub.clone();
        if sub.is_empty() {
            return;
        }
        let s = p.window.scale_factor();
        let at = p.window.outer_position().unwrap_or_default();
        let overlap = (3.0 * s) as i32;
        let right = at.x + p.window.inner_size().width as i32 - overlap;
        let top = at.y + (p.sub_top(i) as f64 * s) as i32;
        self.popup_window(el, sub, PhysicalPosition::new(right, top), Some(at.x + overlap));
        if self.popups.len() == level + 2 {
            self.popups[level].open = Some(i);
            self.popups[level].window.request_redraw();
        }
    }

    /// Menu timers: delayed submenus, and closing once the focus has gone elsewhere
    fn poll_menus(&mut self, el: &ActiveEventLoop) {
        let now = Instant::now();
        if self.menu_blur.is_some_and(|t| now >= t + BLUR_DELAY) {
            self.menu_blur = None;
            // a new submenu window reports a lost focus it never had
            if !self.popups.iter().any(|p| p.window.has_focus()) {
                self.close_popup();
            }
        }
        if let Some((level, i, at)) = self.submenu_at {
            if now >= at {
                self.submenu_at = None;
                self.open_submenu(el, level, i);
            }
        }
    }

    /// Winamp's visualization menu: right-click the display, or Visualization in the main menu
    fn vis_menu(&self) -> Vec<Item> {
        let (mode, o) = (self.player.vis.mode, self.player.vis.opt);
        let mut analyzer: Vec<Item> = vis::STYLES.iter().map(|(s, n)| Item::checked(&format!("{n} style"), Cmd::VisStyle(*s), o.style == *s)).collect();
        analyzer.extend([
            Item::sep(),
            Item::checked("Peaks", Cmd::VisPeaks, o.peaks),
            Item::sep(),
            Item::checked("Thin bands", Cmd::VisThin(true), o.thin),
            Item::checked("Thick bands", Cmd::VisThin(false), !o.thin),
        ]);
        let list = |names: &[&str], at: usize, cmd: fn(usize) -> Cmd| names.iter().enumerate().map(|(i, n)| Item::checked(n, cmd(i), i == at)).collect();
        vec![
            Item::submenu(
                "Visualization mode",
                vec![
                    Item::checked("Spectrum analyzer", Cmd::VisBars, mode == vis::Mode::Bars),
                    Item::checked("Oscilloscope", Cmd::VisScope, mode == vis::Mode::Scope),
                    Item::checked("Off", Cmd::VisOff, mode == vis::Mode::Off),
                ],
            ),
            Item::submenu("Spectrum analyzer options", analyzer),
            Item::submenu(
                "Oscilloscope options",
                vis::SCOPES.iter().map(|(s, n)| Item::checked(&format!("{n} scope"), Cmd::VisScopeStyle(*s), o.scope == *s)).collect(),
            ),
            Item::submenu("Refresh rate", list(&vis::RATES, o.rate, Cmd::VisRate)),
            Item::submenu("Analyzer falloff", list(&vis::SPEEDS, o.falloff, Cmd::VisFalloff)),
            Item::submenu("Peaks falloff", list(&vis::SPEEDS, o.peak_falloff, Cmd::VisPeakFalloff)),
        ]
    }

    fn playback_menu() -> Vec<Item> {
        vec![
            Item::new("Previous", Cmd::Prev).hint("Z"),
            Item::new("Play", Cmd::Play).hint("X"),
            Item::new("Pause", Cmd::Pause).hint("C"),
            Item::new("Stop", Cmd::Stop).hint("V"),
            Item::new("Next", Cmd::Next).hint("B"),
        ]
    }

    fn skin_menu(&self) -> Vec<Item> {
        let mut skins = vec![Item::new("Load skin file...", Cmd::LoadSkin), Item::sep()];
        skins.extend(prefs::skins(self.skin_path.as_deref()).into_iter().map(|(name, on, cmd)| Item::checked(&name, cmd, on)));
        skins
    }

    /// The macOS menu bar, right of the app's own menu: every setting there is, also those of
    /// Preferences (except the sliders and the tokens)
    #[cfg(target_os = "macos")]
    fn menu_bar(&self) -> Vec<(&'static str, Vec<Item>)> {
        let mut playback = Self::playback_menu();
        playback.extend([
            Item::sep(),
            Item::checked("Repeat", Cmd::Repeat, self.player.repeat),
            Item::checked("Shuffle", Cmd::Shuffle, self.player.shuffle),
        ]);
        let mut presets: Vec<Item> = ui::PRESETS.iter().enumerate().map(|(i, p)| Item::new(p.0, Cmd::Preset(i))).collect();
        presets.extend([Item::sep(), Item::new("Reset to flat", Cmd::PresetFlat)]);
        let snap = (0..=config::SNAP_MAX / config::SNAP_STEP)
            .map(|i| i * config::SNAP_STEP)
            .map(|px| Item::checked(&if px == 0 { "Off".into() } else { format!("{px} px") }, Cmd::Snap(px), px == self.snap))
            .collect();
        let font = (config::FONT_MIN..=config::FONT_MAX).map(|px| Item::checked(&format!("{px} px"), Cmd::FontSize(px), px == ui::pl_font())).collect();
        vec![
            (
                "File",
                vec![
                    Item::new("Play file...", Cmd::OpenFiles),
                    Item::new("Play folder...", Cmd::OpenFolder),
                    Item::sep(),
                    Item::new("File info...", Cmd::FileInfo),
                ],
            ),
            ("Playback", playback),
            (
                "Options",
                vec![
                    Item::checked("Time elapsed", Cmd::TimeElapsed, !self.st.remaining),
                    Item::checked("Time remaining", Cmd::TimeRemaining, self.st.remaining),
                    Item::sep(),
                    Item::checked("Double size", Cmd::DoubleSize, self.st.doubled).hint("Ctrl+D"),
                    Item::checked("Windowshade mode", Cmd::Shade, ui::main_shaded()).hint("Ctrl+W"),
                    Item::checked("Always on top", Cmd::AlwaysOnTop, self.on_top),
                    Item::checked("Open files in a new instance", Cmd::NewInstance, self.new_instance),
                    Item::checked("Scroll the song title", Cmd::ScrollTitle, self.scroll_title),
                    Item::submenu("Snap distance", snap),
                    Item::sep(),
                    Item::checked("Playlist editor", Cmd::TogglePl, self.st.pl_visible),
                    Item::checked("Show track numbers", Cmd::TrackNumbers, self.track_numbers),
                    Item::submenu("Playlist font size", font),
                    Item::sep(),
                    Item::checked("Let AI assistants control mormiAmp", Cmd::McpServer, self.mcp_on),
                    Item::new("Remote control tokens...", Cmd::PrefsPage(prefs::Page::Remote)),
                    Item::sep(),
                    Item::new("Preferences...", Cmd::Preferences).hint("Ctrl+P"),
                ],
            ),
            (
                "Equalizer",
                vec![
                    Item::checked("Show equalizer", Cmd::ToggleEq, self.st.eq_visible),
                    Item::sep(),
                    Item::checked("On", Cmd::EqOn, self.st.eq_on),
                    Item::checked("Auto", Cmd::EqAuto, self.st.eq_auto),
                    Item::submenu("Presets", presets),
                ],
            ),
            ("Visualization", self.vis_menu()),
            ("Skins", self.skin_menu()),
        ]
    }

    #[cfg(target_os = "macos")]
    fn poll_menu_bar(&mut self, el: &ActiveEventLoop) {
        for (cmd, by_key) in menubar::take_chosen() {
            // while tags are edited, shortcuts are not for the player
            if !by_key || !self.info.as_ref().is_some_and(|i| i.window.has_focus()) {
                self.close_popup();
                self.run_cmd(el, cmd);
            }
        }
        let menus = self.menu_bar();
        if let Some(m) = &mut self.menubar {
            m.update(menus);
        }
    }

    /// The right-click menu, grouped like Winamp's; settings that are rarely changed are in Preferences.
    fn main_menu(&self) -> Vec<Item> {
        let pl = &self.player;
        let options = vec![
            Item::checked("Time elapsed", Cmd::TimeElapsed, !self.st.remaining).hint("Ctrl+T toggles"),
            Item::checked("Time remaining", Cmd::TimeRemaining, self.st.remaining).hint("Ctrl+T toggles"),
            Item::sep(),
            Item::checked("Double size", Cmd::DoubleSize, self.st.doubled).hint("Ctrl+D"),
            Item::checked("Windowshade mode", Cmd::Shade, ui::main_shaded()).hint("Ctrl+W"),
            Item::sep(),
            Item::checked("Repeat", Cmd::Repeat, pl.repeat).hint("R"),
            Item::checked("Shuffle", Cmd::Shuffle, pl.shuffle).hint("S"),
        ];
        vec![
            Item::new("Play file...", Cmd::OpenFiles).hint("L"),
            Item::new("Play folder...", Cmd::OpenFolder),
            Item::new("File info...", Cmd::FileInfo).hint("Alt+3"),
            Item::sep(),
            Item::checked("Equalizer", Cmd::ToggleEq, self.st.eq_visible).hint("Alt+G"),
            Item::checked("Playlist editor", Cmd::TogglePl, self.st.pl_visible).hint("Alt+E"),
            Item::sep(),
            Item::checked("Always on top", Cmd::AlwaysOnTop, self.on_top),
            Item::submenu("Options", options),
            Item::submenu("Playback", Self::playback_menu()),
            Item::submenu("Visualization", self.vis_menu()),
            Item::submenu("Skins", self.skin_menu()),
            Item::sep(),
            Item::new("Preferences...", Cmd::Preferences).hint("Ctrl+P"),
            Item::new("Check for updates...", Cmd::CheckUpdates),
            Item::sep(),
            Item::new("Exit", Cmd::Exit),
        ]
    }

    /// The open dialog windows
    fn dialogs(&self) -> impl Iterator<Item = &Arc<Window>> {
        self.info.iter().map(|i| &i.window).chain(self.prefs.iter().map(|p| &p.window))
    }

    /// A titled, fixed-size window near the player
    fn dialog_window(&self, el: &ActiveEventLoop, title: &str, w: f32, h: f32) -> Option<(Arc<Window>, Surf)> {
        let main = &self.wins[0].window;
        let at = main.outer_position().unwrap_or_default();
        let s = main.scale_factor();
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_inner_size(LogicalSize::new(w as f64, h as f64))
            .with_position(PhysicalPosition::new(at.x + (30.0 * s) as i32, at.y + (30.0 * s) as i32))
            .with_resizable(false)
            .with_window_level(if self.on_top { WindowLevel::AlwaysOnTop } else { WindowLevel::Normal });
        let window = Arc::new(el.create_window(platform::dialog_attributes(attrs, main)).ok()?);
        let surface = Surface::new(self.context.as_ref()?, window.clone()).ok()?;
        window.focus_window();
        Some((window, surface))
    }

    fn open_prefs(&mut self, el: &ActiveEventLoop) {
        if let Some(p) = &self.prefs {
            p.window.focus_window();
            return;
        }
        self.token_note = None;
        self.token_form = None;
        let Some((window, surface)) = self.dialog_window(el, "mormiAmp Preferences", prefs::W, prefs::H) else { return };
        self.ids.insert(window.id(), Target::Prefs);
        self.prefs = Some(prefs::Prefs { window, surface, page: prefs::Page::General, focus: None, cursor: (0.0, 0.0) });
    }

    fn close_prefs(&mut self) {
        if let Some(p) = self.prefs.take() {
            self.ids.remove(&p.window.id());
        }
    }

    fn pref_values(&self) -> prefs::Values {
        prefs::Values {
            on_top: self.on_top,
            doubled: self.st.doubled,
            shaded: ui::main_shaded(),
            remaining: self.st.remaining,
            new_instance: self.new_instance,
            shell_menu: shell_menu::HERE.then_some(self.shell_menu),
            scroll_title: self.scroll_title,
            vis: self.player.vis.mode,
            vis_options: self.player.vis.opt,
            repeat: self.player.repeat,
            shuffle: self.player.shuffle,
            numbers: self.track_numbers,
            font_px: ui::pl_font(),
            snap: self.snap,
            skin: self.skin_path.clone(),
            version: updater::VERSION,
            checking: self.update_rx.is_some(),
            mcp: self.mcp_on,
            tokens: self.mcp_tokens.iter().map(|t| t.describe(tokens::now())).collect(),
            form: self.token_form,
            token_note: self.token_note,
            mcp_state: self.mcp.as_ref().map_or_else(|e| e.clone(), |s| s.url()),
        }
    }

    fn prefs_event(&mut self, el: &ActiveEventLoop, event: WindowEvent) {
        let values = self.pref_values();
        let Some(p) = &mut self.prefs else { return };
        let mut run = None;
        match event {
            WindowEvent::CloseRequested => return self.close_prefs(),
            WindowEvent::RedrawRequested => {
                let (page, focus) = (p.page, p.focus);
                let font = self.font.as_ref();
                return present(&p.window, &mut p.surface, |c| prefs::draw(c, font, page, focus, &values));
            }
            WindowEvent::CursorMoved { position, .. } => {
                p.cursor = (position.x, position.y);
                return;
            }
            WindowEvent::ModifiersChanged(m) => {
                self.mods = m.state();
                return;
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                let s = p.window.scale_factor();
                p.focus = None;
                match prefs::hit(p.page, &values, (p.cursor.0 / s) as f32, (p.cursor.1 / s) as f32) {
                    Some(prefs::Hit::Page(page)) => p.page = page,
                    Some(prefs::Hit::Run(cmd)) => run = Some(cmd),
                    None => {}
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => match event.logical_key {
                Key::Named(NamedKey::Escape) => return self.close_prefs(),
                Key::Named(NamedKey::Tab) => p.focus = prefs::next_focus(p.page, &values, p.focus, self.mods.shift_key()),
                Key::Named(k @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) => {
                    p.page = prefs::next_page(p.page, k == NamedKey::ArrowUp);
                    p.focus = None;
                }
                Key::Named(k @ (NamedKey::ArrowLeft | NamedKey::ArrowRight)) => {
                    run = prefs::key_cmd(p.page, &values, p.focus, Some(k == NamedKey::ArrowRight));
                }
                Key::Named(NamedKey::Delete | NamedKey::Backspace) => run = prefs::delete_cmd(p.page, &values, p.focus),
                Key::Named(NamedKey::Space | NamedKey::Enter) if !event.repeat => run = prefs::key_cmd(p.page, &values, p.focus, None),
                _ => return,
            },
            _ => return,
        }
        p.window.request_redraw();
        if matches!(run, Some(Cmd::NewToken | Cmd::CreateToken | Cmd::CancelToken | Cmd::RemoveToken(_))) {
            // the page is about to have other controls
            p.focus = None;
        }
        if let Some(cmd) = run {
            self.run_cmd(el, cmd);
        }
    }

    /// A message box; `then` learns whether the answer was yes (or OK)
    fn message(
        &mut self,
        el: &ActiveEventLoop,
        level: rfd::MessageLevel,
        text: &str,
        buttons: rfd::MessageButtons,
        then: impl FnOnce(&mut App, &ActiveEventLoop, bool) + Send + 'static,
    ) {
        let mut d = rfd::MessageDialog::new().set_level(level).set_title("mormiAmp").set_description(text).set_buttons(buttons);
        if cfg!(windows) {
            d = d.set_parent(&*self.wins[0].window);
        }
        self.ask(el, move || matches!(d.show(), rfd::MessageDialogResult::Yes | rfd::MessageDialogResult::Ok), then);
    }

    /// Says how an update goes, in the player's title and in the window's (taskbar, window list)
    fn set_notice(&mut self, text: Option<&str>) {
        self.player.notice = text.map(String::from);
        self.wins[0].window.set_title(&text.map_or("mormiAmp".into(), |t| format!("mormiAmp - {t}")));
        self.redraw_all();
    }

    /// Handles answers of the background update check / download (user-initiated only).
    fn poll_updates(&mut self, el: &ActiveEventLoop) {
        if self.restart_at.is_some_and(|t| Instant::now() >= t) {
            self.restart_at = None;
            self.persist();
            return el.exit();
        }
        // another dialog is open: the answer waits
        if !self.asking && self.update_msg.as_ref().is_some_and(|(_, t)| Instant::now() >= *t) {
            if let Some((msg, _)) = self.update_msg.take() {
                self.update_rx = None;
                self.tell_update(el, msg);
            }
            return;
        }
        if self.update_msg.is_some() {
            return;
        }
        let msg = loop {
            match self.update_rx.as_ref().map(|rx| rx.try_recv()) {
                Some(Ok(updater::Msg::Progress(text))) => self.set_notice(Some(&text)),
                Some(Ok(msg)) => break msg,
                _ => return,
            }
        };
        self.set_notice(None);
        self.update_msg = Some((msg, Instant::now() + Duration::from_millis(100)));
    }

    fn tell_update(&mut self, el: &ActiveEventLoop, msg: updater::Msg) {
        match &msg {
            updater::Msg::UpToDate => log::info("Update check: this is the latest version"),
            updater::Msg::Available(r) => log::info(format!("Update check: mormiAmp {} is available", r.version)),
            updater::Msg::Installed => log::info("The update is ready, mormiAmp restarts"),
            updater::Msg::Progress(_) => {}
            updater::Msg::Failed(e) => log::error(format!("Update failed: {e}")),
        }
        use rfd::{MessageButtons as B, MessageLevel as L};
        match msg {
            updater::Msg::UpToDate => {
                self.message(el, L::Info, &format!("mormiAmp {} is the latest version.", updater::VERSION), B::Ok, |_, _, _| {});
            }
            updater::Msg::Failed(e) => {
                self.message(el, L::Error, &format!("Update failed: {e}"), B::Ok, |_, _, _| {});
            }
            updater::Msg::Available(rel) => {
                let notes: String = rel.notes.trim().chars().take(1200).collect();
                let head = format!("mormiAmp {} is available (you have {}).\n\n{notes}\n\n", rel.version, updater::VERSION);
                if rel.asset.is_some() && rel.sums_url.is_some() && updater::can_install() {
                    self.message(el, L::Info, &format!("{head}Download and install it now? The app restarts."), B::YesNo, move |app, _, yes| {
                        if yes {
                            let (tx, rx) = std::sync::mpsc::channel();
                            updater::update(&rel, tx);
                            app.update_rx = Some(rx);
                        }
                    });
                } else {
                    self.message(el, L::Info, &format!("{head}Open the release page to download it?"), B::YesNo, move |_, _, yes| {
                        if yes {
                            updater::open_page(&rel.page);
                        }
                    });
                }
            }
            updater::Msg::Installed => {
                self.set_notice(Some("Restarting..."));
                self.restart_at = Some(Instant::now() + Duration::from_millis(800));
            }
            updater::Msg::Progress(_) => {}
        }
    }

    fn open_info(&mut self, el: &ActiveEventLoop) {
        let pl = &self.player.pl;
        let idx = pl.selected.iter().next().copied().or(pl.current);
        let Some(path) = idx.and_then(|i| pl.entries.get(i)).map(|e| e.path.clone()) else { return };
        if let Some(i) = self.info.take() {
            self.ids.remove(&i.window.id());
        }
        let p = path.clone();
        let m = disk::within(Duration::from_secs(3), move || meta::read(&p)).unwrap_or_default();
        let Some((window, surface)) = self.dialog_window(el, "File Info", INFO_W, INFO_H) else { return };
        self.ids.insert(window.id(), Target::Info);
        self.info = Some(Info::new(window, surface, path, m));
    }

    fn close_info(&mut self) {
        if let Some(i) = self.info.take() {
            self.ids.remove(&i.window.id());
        }
    }

    fn tags_saved(&mut self, path: &std::path::Path, fresh: meta::Meta) {
        log::info(format!("Saved the tags of {}", path.display()));
        self.player.pl.set_meta(path, &fresh);
        if self.player.pl.current.and_then(|c| self.player.pl.entries.get(c)).map(|e| e.path == path).unwrap_or(false) {
            self.player.info = Some(fresh);
        }
        self.redraw_all();
    }

    fn save_info(&mut self) {
        let Some(info) = &mut self.info else { return };
        let m = info.collect();
        let path = info.path.clone();
        let saved = disk::within(Duration::from_secs(10), move || meta::write(&path, &m).map(|()| meta::read(&path)));
        match saved.unwrap_or_else(|| Err("the disk does not answer".into())) {
            Ok(fresh) => {
                let path = info.path.clone();
                self.tags_saved(&path, fresh);
                self.close_info();
            }
            Err(e) => {
                log::error(format!("Cannot save the tags of {}: {e}", info.path.display()));
                info.message = Some(format!("Could not save: {e}"))
            }
        }
    }

    // --- buttons and sliders ---

    fn activate(&mut self, event_loop: &ActiveEventLoop, index: usize, b: Btn) {
        let kind = self.wins[index].kind;
        match b {
            Btn::Close if kind == Kind::Main => {
                self.persist();
                event_loop.exit()
            }
            Btn::Shade if kind == Kind::Main => self.toggle_shade(),
            Btn::Close => self.set_visible(index, false),
            Btn::Minimize => {
                self.minimised = (1..self.wins.len()).filter(|&i| self.wins[i].visible).collect();
                for i in self.minimised.clone() {
                    self.wins[i].window.set_visible(false);
                }
                self.wins[0].window.set_minimized(true);
            }
            Btn::Prev => self.player.prev(),
            Btn::Play => self.player.play(),
            Btn::Pause => self.player.pause(),
            Btn::Stop => self.player.stop(),
            Btn::Next => self.player.next(),
            Btn::Eject => self.run_cmd(event_loop, Cmd::OpenFiles),
            Btn::Shuffle => {
                self.player.shuffle = !self.player.shuffle;
            }
            Btn::Repeat => {
                self.player.repeat = !self.player.repeat;
            }
            Btn::EqOn => {
                self.st.eq_on = !self.st.eq_on;
                self.player.engine.set_eq(self.st.eq_on, &self.st.eq);
            }
            Btn::EqAuto => self.st.eq_auto = !self.st.eq_auto,
            Btn::EqPresets => {
                let mut items: Vec<Item> = ui::PRESETS.iter().enumerate().map(|(i, p)| Item::new(p.0, Cmd::Preset(i))).collect();
                items.push(Item::sep());
                items.push(Item::new("Reset to flat", Cmd::PresetFlat));
                let r = buttons(Kind::Equalizer).into_iter().find(|(k, _)| *k == Btn::EqPresets).map(|(_, r)| r).unwrap();
                let p = self.wins[index].window.outer_position().unwrap_or_default();
                let s = self.wins[index].window.scale_factor();
                let at = PhysicalPosition::new(p.x + (r.x as f64 * s) as i32, p.y + ((r.y + r.h) as f64 * s) as i32);
                self.open_popup(event_loop, items, at);
            }
            Btn::EqToggle => self.toggle_win(1),
            Btn::PlToggle => self.toggle_win(2),
            _ => {}
        }
        self.mark_dirty();
        self.redraw_all();
    }

    fn set_slider(&mut self, s: Slider, x: f64, y: f64) {
        let kind = match s {
            Slider::Eq(_) => Kind::Equalizer,
            Slider::PlScroll => Kind::Playlist,
            _ => Kind::Main,
        };
        let rect = sliders(kind).into_iter().find(|(k, _)| *k == s).map(|(_, r)| r);
        let Some(r) = rect else { return };
        let along = |pos: f64, start: i32, len: i32, thumb: i32| {
            (((pos - start as f64) - thumb as f64 / 2.0) / (len - thumb) as f64).clamp(0.0, 1.0) as f32
        };
        match s {
            Slider::Volume => {
                let v = along(x, r.x, r.w, 14);
                self.set_volume(v);
            }
            Slider::Balance => {
                let signed = (along(x, r.x, r.w, 14) - 0.5) * 2.0;
                // webamp: the balance clips to the centre
                self.st.balance = if signed.abs() < 0.25 { 0.5 } else { signed / 2.0 + 0.5 };
                self.player.engine.set_balance(self.st.balance);
                self.mark_dirty();
            }
            Slider::Seek => self.st.seek = along(x, r.x, r.w, 29),
            Slider::Eq(i) => {
                let v = 1.0 - along(y, r.y, r.h, 11);
                // webamp snaps bands within 5% of the middle to 0 dB
                self.st.eq[i] = if (v - 0.5).abs() < 0.05 { 0.5 } else { v };
                self.player.engine.set_eq(self.st.eq_on, &self.st.eq);
                self.mark_dirty();
            }
            Slider::PlScroll => {
                let max = self.player.pl.entries.len().saturating_sub(rows());
                let f = along(y, r.y, r.h, 18);
                self.player.pl.scroll = (f * max as f32).round() as usize;
            }
        }
    }

    // --- playlist window clicks ---

    fn playlist_row(&self, x: f64, y: f64) -> Option<usize> {
        let (w, _) = Kind::Playlist.size();
        if x < 12.0 || x >= (w - 20) as f64 || y < 20.0 {
            return None;
        }
        let row = ((y - 20.0) / ui::pl_row_height() as f64) as usize;
        if row >= rows() {
            return None;
        }
        let i = self.player.pl.scroll + row;
        (i < self.player.pl.entries.len()).then_some(i)
    }

    fn click_row(&mut self, i: usize) {
        let pl = &mut self.player.pl;
        if self.mods.shift_key() {
            let (a, b) = (i.min(pl.anchor), i.max(pl.anchor));
            pl.selected = (a..=b).collect();
        } else if self.mods.control_key() || self.mods.super_key() {
            if !pl.selected.remove(&i) {
                pl.selected.insert(i);
            }
            pl.anchor = i;
        } else {
            if !pl.selected.contains(&i) {
                pl.selected.clear();
                pl.selected.insert(i);
            }
            pl.anchor = i;
        }
    }

    // --- keyboard ---

    fn key(&mut self, el: &ActiveEventLoop, ev: &winit::event::KeyEvent) {
        if ev.state != ElementState::Pressed {
            return;
        }
        let ctrl = self.mods.control_key() || self.mods.super_key();
        let code = match ev.physical_key {
            PhysicalKey::Code(c) => Some(c),
            _ => None,
        };
        if ctrl {
            if ev.repeat {
                return;
            }
            match code {
                Some(KeyCode::KeyP) => self.open_prefs(el),
                Some(KeyCode::KeyD) => self.toggle_double(),
                Some(KeyCode::KeyW) => self.toggle_shade(),
                Some(KeyCode::KeyT) => self.set_time_mode(!self.st.remaining),
                Some(KeyCode::KeyR) => {
                    self.player.pl.reverse();
                    self.after_list_change();
                }
                Some(KeyCode::KeyA) => {
                    self.player.pl.select_all();
                    self.redraw_all();
                }
                _ => {}
            }
            return;
        }
        if self.mods.alt_key() {
            match code {
                Some(KeyCode::KeyW) => {}
                Some(KeyCode::KeyE) => self.toggle_win(2),
                Some(KeyCode::KeyG) => self.toggle_win(1),
                Some(KeyCode::Digit3) => self.open_info(el),
                Some(KeyCode::KeyF) => {
                    // Winamp's shortcut for the main menu
                    let at = self.wins[0].window.outer_position().unwrap_or_default();
                    let items = self.main_menu();
                    self.open_popup(el, items, at);
                }
                _ => {}
            }
            return;
        }

        // named keys
        match &ev.logical_key {
            Key::Named(NamedKey::ArrowLeft) => {
                let p = self.player.position();
                self.player.seek_secs(p - 5.0);
                return;
            }
            Key::Named(NamedKey::ArrowRight) => {
                let p = self.player.position();
                self.player.seek_secs(p + 5.0);
                return;
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.set_volume(self.st.volume + 0.01);
                return;
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.set_volume(self.st.volume - 0.01);
                return;
            }
            Key::Named(NamedKey::Delete) | Key::Named(NamedKey::Backspace) => {
                self.remove_selected();
                return;
            }
            Key::Named(NamedKey::Enter) => {
                if let Some(i) = self.player.pl.selected.iter().next().copied() {
                    self.player.play_index(i);
                    self.redraw_all();
                }
                return;
            }
            _ => {}
        }
        if ev.repeat {
            return;
        }
        match code {
            Some(KeyCode::Numpad1) => self.player.next_n(-10),
            Some(KeyCode::Numpad3) => self.player.next_n(10),
            Some(KeyCode::Numpad0) => self.run_cmd(el, Cmd::OpenFiles),
            _ => {
                if let Key::Character(c) = &ev.logical_key {
                    match c.to_ascii_lowercase().as_str() {
                        "z" => self.player.prev(),
                        "x" => self.player.play(),
                        "c" => self.player.pause(),
                        "v" => self.player.stop(),
                        "b" => self.player.next(),
                        "r" => self.player.repeat = !self.player.repeat,
                        "s" => self.player.shuffle = !self.player.shuffle,
                        "l" => self.run_cmd(el, Cmd::OpenFiles),
                        _ => return,
                    }
                }
            }
        }
        self.mark_dirty();
        self.redraw_all();
    }

    fn process_dropped(&mut self) {
        if self.dropped.is_empty() {
            return;
        }
        let all = std::mem::take(&mut self.dropped);
        if let Some((_, skin)) = all.iter().find(|(_, p)| Self::is_skin(p)) {
            self.load_skin(Some(skin.display().to_string()));
        }
        // like Winamp: the playlist window only takes the files in, the others play them
        let songs = all.into_iter().filter(|(_, p)| !Self::is_skin(p));
        let (add, play): (Vec<_>, Vec<_>) = songs.partition(|(kind, _)| *kind == Kind::Playlist);
        let paths = |v: Vec<(Kind, PathBuf)>| v.into_iter().map(|(_, p)| p).collect();
        self.add_files(paths(add));
        self.play_files(paths(play));
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.wins.is_empty() {
            return;
        }
        let saved = config::load();
        if let Some(s) = &saved {
            self.st.doubled = s.doubled;
        }

        // Is a point (logical) on any attached monitor?
        let on_screen = |x: f64, y: f64| {
            event_loop.available_monitors().any(|m| {
                let s = m.scale_factor();
                let (p, z) = (m.position(), m.size());
                let (l, t) = (p.x as f64 / s, p.y as f64 / s);
                x >= l && y >= t && x < l + z.width as f64 / s && y < t + z.height as f64 / s
            })
        };

        let (mw, mh) = self.logical_size(Kind::Main);
        let (origin, eq, pl) = match saved {
            Some(s) if on_screen(s.main.0 as f64 + 40.0, s.main.1 as f64 + 10.0) => ((s.main.0 as f64, s.main.1 as f64), s.eq, s.pl),
            _ => {
                let (sw, sh) = event_loop
                    .primary_monitor()
                    .map(|m| {
                        let s = m.scale_factor();
                        (m.size().width as f64 / s, m.size().height as f64 / s)
                    })
                    .unwrap_or((1440.0, 900.0));
                let stack = (mh + 116 + 232) as f64;
                let x = ((sw - mw as f64) / 2.0).round();
                let y = ((sh - stack) / 2.0).max(40.0).round();
                ((x, y), Sub { dx: 0, dy: mh, visible: true }, Sub { dx: 0, dy: mh + 116, visible: true })
            }
        };

        let origin = (origin.0 + self.aside as f64, origin.1 + self.aside as f64);
        self.create(event_loop, Kind::Main, origin.0, origin.1, true);
        self.create(event_loop, Kind::Equalizer, origin.0 + eq.dx as f64, origin.1 + eq.dy as f64, eq.visible);
        self.create(event_loop, Kind::Playlist, origin.0 + pl.dx as f64, origin.1 + pl.dy as f64, pl.visible);
        self.st.eq_visible = eq.visible;
        self.st.pl_visible = pl.visible;
        self.media = media::Media::new(&self.wins[0].window, self.proxy.clone());
        #[cfg(target_os = "macos")]
        {
            self.menubar = menubar::MenuBar::new();
            platform::provide_services();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.wins.is_empty() {
            return;
        }
        while let Ok(job) = self.jobs.try_recv() {
            job(self, event_loop);
        }
        self.poll_media(event_loop);
        self.poll_updates(event_loop);
        self.poll_menus(event_loop);
        #[cfg(target_os = "macos")]
        if Instant::now() >= self.next_tick {
            self.poll_menu_bar(event_loop);
        }
        if let Some(b) = instance::take() {
            self.open_from_outside(b);
        }
        self.process_dropped();
        let now = Instant::now();
        let playing = self.player.status == Status::Playing;
        if now >= self.next_tick {
            // on time on average, so that the visualization has its full rate
            self.next_tick = (self.next_tick + Duration::from_millis(if playing { 14 } else { 100 })).max(now);
            let mut redraw = !playing;
            let before = self.player.pl.current;
            let changed = self.player.tick(self.st.doubled);
            if let Some(missing) = self.player.take_missing() {
                let gone = |e: &playlist::Entry| missing.contains(&e.path);
                self.player.pl.selected = (0..self.player.pl.entries.len()).filter(|&i| gone(&self.player.pl.entries[i])).collect();
                self.remove_selected();
            }
            if self.player.take_list_changed() {
                self.after_list_change();
            }
            if before != self.player.pl.current {
                self.mark_dirty();
                if let Some(c) = self.player.pl.current {
                    self.player.pl.reveal(c, rows());
                }
            }

            if let Some(m) = &mut self.media {
                m.update(&self.player, self.st.volume);
            }

            // marquee: webamp moves it one character every 220 ms
            let title = self.player.display_title();
            if title != self.marquee_title {
                self.marquee_title = title;
                self.marquee_px = 0;
                self.title_drag = None;
                self.next_marquee = now + Duration::from_millis(220);
                redraw = true;
            } else if self.title_drag.is_none() && now >= self.next_marquee {
                if self.scroll_title {
                    self.marquee_px = self.marquee_offset() + 5;
                    redraw = true;
                }
                self.next_marquee = now + Duration::from_millis(220);
            }

            if self.player.status != Status::Stopped && !self.wins[0].touch.slider.is_some_and(|s| s == Slider::Seek) {
                if let Some(d) = self.player.duration() {
                    self.st.seek = (self.player.position() / d).clamp(0.0, 1.0) as f32;
                }
            }
            let sec = self.player.position() as i64;
            redraw |= self.player.vis_moved || sec != self.last_sec;
            if redraw {
                self.wins[0].window.request_redraw();
            }
            if changed || sec != self.last_sec {
                self.last_sec = sec;
                self.wins[2].window.request_redraw();
            }
            if changed {
                self.redraw_all();
            }
            if self.dirty && now.duration_since(self.last_save) > Duration::from_secs(2) {
                self.persist();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_tick));
    }

    /// Also when macOS ends the app (Cmd+Q, log out): then `run_app` does not return
    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.persist();
        log::closed();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(&target) = self.ids.get(&id) else { return };
        match target {
            Target::Popup => return self.popup_event(event_loop, id, event),
            Target::Info => return self.info_event(event),
            Target::Prefs => return self.prefs_event(event_loop, event),
            Target::Skin(_) => {}
        }
        let Target::Skin(index) = target else { return };

        match event {
            WindowEvent::CloseRequested => {
                self.persist();
                event_loop.exit()
            }
            WindowEvent::RedrawRequested => self.redraw(index),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.wins[index].window.request_redraw(),
            WindowEvent::DroppedFile(p) => {
                log::info(format!("Dropped on the player: {}", p.display()));
                self.dropped.push((self.wins[index].kind, p))
            }
            WindowEvent::Focused(focused) => {
                self.wins[index].focused = focused;
                if focused {
                    if let Some(i) = &self.instance {
                        i.touch();
                    }
                    // the whole player comes forward together, not just the clicked window
                    for (i, w) in self.wins.iter().enumerate() {
                        if i != index && w.visible {
                            platform::raise(&w.window);
                        }
                    }
                    // and its dialogs stay in front of it
                    for w in self.dialogs() {
                        platform::raise(w);
                    }
                }
                if focused && index == 0 && !self.minimised.is_empty() {
                    for i in std::mem::take(&mut self.minimised) {
                        self.wins[i].window.set_visible(true);
                    }
                }
                self.redraw_all();
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => self.key(event_loop, &event),
            WindowEvent::MouseWheel { delta, .. } => {
                let steps = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64 * 3.0,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 6.0).clamp(-5.0, 5.0),
                };
                match self.wins[index].kind {
                    Kind::Playlist => {
                        let max = self.player.pl.entries.len().saturating_sub(rows()) as i64;
                        let s = self.player.pl.scroll as i64 - (steps.round() as i64);
                        self.player.pl.scroll = s.clamp(0, max) as usize;
                        self.wins[index].window.request_redraw();
                    }
                    _ => {
                        // fingers (or wheel) up is always louder, whatever the scroll direction setting
                        let steps = if platform::scroll_inverted() { -steps } else { steps };
                        self.set_volume(self.st.volume + steps as f32 / 100.0)
                    }
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.wins[index].cursor = (position.x, position.y);
                let z = self.zoom(index);
                let (x, y) = (position.x / z, position.y / z);
                let kind = self.wins[index].kind;

                if let Some((ri, (gx, gy))) = self.resize {
                    if ri == index {
                        let (wu, hu) = ((x + gx - 275.0) / 25.0, (y + gy - 116.0) / 29.0);
                        let (wu, hu) = (wu.round().max(0.0) as i32, hu.round().max(0.0) as i32);
                        self.resize_playlist(wu, hu);
                    }
                } else if let Some((from, px)) = self.title_drag.filter(|_| index == 0) {
                    let moved = (x - from).round() as i32;
                    self.marquee_px = px - moved;
                    if moved.abs() > 2 {
                        // not the first half of a double-click
                        self.last_click = None;
                    }
                    self.wins[0].window.request_redraw();
                } else if self.drag.is_some() {
                    self.drag_to(index);
                } else if let Some(s) = self.wins[index].touch.slider {
                    self.set_slider(s, x, y);
                    self.wins[index].window.request_redraw();
                } else if let Some(b) = self.wins[index].touch.btn {
                    let inside = buttons(kind).iter().any(|(k, r)| *k == b && r.contains(x, y));
                    if inside != self.wins[index].touch.inside {
                        self.wins[index].touch.inside = inside;
                        self.wins[index].window.request_redraw();
                    }
                }
                if kind == Kind::Playlist {
                    if let Some((m, hover, _)) = self.menu {
                        let r = m.rect();
                        let h = if r.contains(x, y) { Some(((y - r.y as f64) / 18.0) as usize) } else { None };
                        if h != hover {
                            self.menu = Some((m, h, true));
                            self.wins[index].window.request_redraw();
                        } else {
                            self.menu = Some((m, hover, true));
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state, button: MouseButton::Right, .. } if state == ElementState::Pressed => {
                self.close_popup();
                let w = &self.wins[index];
                let p = w.window.outer_position().unwrap_or_default();
                let at = PhysicalPosition::new(p.x + w.cursor.0 as i32, p.y + w.cursor.1 as i32);
                let z = self.zoom(index);
                let on_vis = on_vis_display(self.wins[index].kind, self.wins[index].cursor.0 / z, self.wins[index].cursor.1 / z);
                let items = if on_vis { self.vis_menu() } else { self.main_menu() };
                self.open_popup(event_loop, items, at);
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => match state {
                ElementState::Pressed => self.left_press(event_loop, index),
                ElementState::Released => self.left_release(event_loop, index),
            },
            _ => {}
        }
    }
}

impl App {
    fn left_press(&mut self, event_loop: &ActiveEventLoop, index: usize) {
        self.close_popup();
        let z = self.zoom(index);
        let cur = self.wins[index].cursor;
        let (x, y) = (cur.0 / z, cur.1 / z);
        let kind = self.wins[index].kind;

        // an open playlist menu takes the click first
        if kind == Kind::Playlist {
            if let Some((m, _, _)) = self.menu {
                let r = m.rect();
                if r.contains(x, y) {
                    let i = ((y - r.y as f64) / 18.0) as usize;
                    self.menu = None;
                    if let Some((act, _, _)) = m.items().get(i).copied() {
                        self.do_act(event_loop, act);
                    }
                    self.wins[index].window.request_redraw();
                    return;
                }
                self.menu = None;
                self.wins[index].window.request_redraw();
            }
        }

        if let Some((b, _)) = buttons(kind).into_iter().find(|(_, r)| r.contains(x, y)) {
            self.wins[index].touch = Touch { btn: Some(b), inside: true, slider: None };
            if let Some(m) = Menu::from_button(b) {
                self.menu = Some((m, None, false));
            }
            self.wins[index].window.request_redraw();
        } else if let Some((s, _)) = sliders(kind).into_iter().find(|(_, r)| r.contains(x, y)) {
            if s == Slider::Seek && self.player.status == Status::Stopped {
                return;
            }
            self.wins[index].touch = Touch { btn: None, inside: false, slider: Some(s) };
            self.set_slider(s, x, y);
            self.wins[index].window.request_redraw();
        } else if kind == Kind::Main && y >= 26.0 && y < 39.0 && x >= 36.0 && x < 100.0 {
            // clicking the clock flips elapsed / remaining
            self.set_time_mode(!self.st.remaining);
        } else if on_vis_display(kind, x, y) {
            self.player.vis.cycle();
            self.player.vis.clear();
            self.mark_dirty();
            self.redraw_all();
        } else if kind == Kind::Playlist && {
            let (w, h) = kind.size();
            x >= (w - 20) as f64 && y >= (h - 20) as f64
        } {
            // bottom-right handle: resize in steps of 25 x 29
            let (w, h) = kind.size();
            self.resize = Some((index, ((w as f64 - x), (h as f64 - y))));
        } else if kind == Kind::Playlist && self.playlist_row(x, y).is_some() {
            let i = self.playlist_row(x, y).unwrap();
            self.click_row(i);
            let now = Instant::now();
            if let Some((t, row)) = self.last_click {
                if row == i && now.duration_since(t) < Duration::from_millis(400) {
                    self.player.play_index(i);
                    self.last_click = None;
                    self.mark_dirty();
                    self.redraw_all();
                    return;
                }
            }
            self.last_click = Some((now, i));
            self.wins[index].window.request_redraw();
        } else if kind == Kind::Main && x >= 111.0 && x < 265.0 && y >= 24.0 && y < 36.0 {
            // double-click on the song title: file info with all the details
            if self.last_click.map(|(t, r)| r == usize::MAX && t.elapsed() < Duration::from_millis(400)).unwrap_or(false) {
                self.last_click = None;
                self.open_info_current(event_loop);
                return;
            }
            self.last_click = Some((Instant::now(), usize::MAX));
            if self.title_is_long() {
                // like Winamp: a title that does not fit is dragged to read the rest
                self.title_drag = Some((x, self.marquee_offset()));
            } else {
                self.start_drag(index);
            }
        } else if kind == Kind::Main && y < 14.0 {
            // double-click on the title bar: windowshade
            let key = usize::MAX - 1;
            if self.last_click.map(|(t, r)| r == key && t.elapsed() < Duration::from_millis(400)).unwrap_or(false) {
                self.last_click = None;
                self.toggle_shade();
                return;
            }
            self.last_click = Some((Instant::now(), key));
            self.start_drag(index);
        } else if kind == Kind::Main || y < kind.title_height() as f64 {
            // the whole player surface drags the window, as in Winamp
            self.start_drag(index);
        }
    }

    fn open_info_current(&mut self, el: &ActiveEventLoop) {
        if self.player.pl.selected.is_empty() {
            if let Some(c) = self.player.pl.current {
                self.player.pl.selected.insert(c);
            }
        }
        self.open_info(el);
    }

    fn left_release(&mut self, event_loop: &ActiveEventLoop, index: usize) {
        if self.resize.take().is_some() {
            self.save_layout();
        }
        if self.drag.take().is_some() {
            self.save_layout();
        }
        if self.title_drag.take().is_some() {
            // stays a second where it was left (webamp)
            self.next_marquee = Instant::now() + Duration::from_secs(1);
        }
        let touch = std::mem::take(&mut self.wins[index].touch);
        if touch.slider == Some(Slider::Seek) {
            let f = self.st.seek;
            self.player.seek_frac(f);
        }
        if let (Some(b), true) = (touch.btn, touch.inside) {
            if Menu::from_button(b).is_none() {
                self.activate(event_loop, index, b);
            }
        }
        // press-drag-release over a menu entry picks it
        if let Some((m, Some(h), true)) = self.menu {
            if self.wins[index].kind == Kind::Playlist {
                self.menu = None;
                if let Some((act, _, _)) = m.items().get(h).copied() {
                    self.do_act(event_loop, act);
                }
            }
        }
        self.wins[index].window.request_redraw();
        if touch.btn.is_some() {
            self.redraw_all();
        }
    }

    /// Moves the highlight of the menu at `level`, and lets a submenu follow after a short rest
    fn hover_item(&mut self, level: usize, hit: Option<usize>) {
        // inside a submenu: the menus around it keep showing the way here
        for p in &mut self.popups[..level] {
            if p.hover != p.open {
                p.hover = p.open;
                p.window.request_redraw();
            }
        }
        if self.submenu_at.is_some_and(|(l, _, _)| l < level) {
            self.submenu_at = None;
        }
        let p = &mut self.popups[level];
        if hit == p.hover {
            return;
        }
        p.hover = hit;
        p.window.request_redraw();
        self.submenu_at = match hit {
            Some(i) if p.open != Some(i) && (p.open.is_some() || !p.items[i].sub.is_empty()) => Some((level, i, Instant::now() + SUBMENU_DELAY)),
            _ => None,
        };
    }

    fn choose_item(&mut self, el: &ActiveEventLoop, level: usize, i: usize) {
        let p = &self.popups[level];
        if let Some(cmd) = p.items[i].cmd {
            self.close_popup();
            self.run_cmd(el, cmd);
        } else if p.open != Some(i) {
            self.open_submenu(el, level, i);
        }
    }

    fn popup_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(level) = self.popups.iter().position(|p| p.window.id() == id) else { return };
        match event {
            // the system hands focus back and forth while the pop-up opens: ignore that
            WindowEvent::Focused(false) if self.popups[0].opened.elapsed() < Duration::from_millis(400) => {}
            // it may only have moved to another of the menu's windows
            WindowEvent::Focused(false) => self.menu_blur = Some(Instant::now()),
            WindowEvent::Focused(true) => self.menu_blur = None,
            WindowEvent::CloseRequested => self.close_popup(),
            WindowEvent::RedrawRequested => {
                let colors = Colors {
                    bg: 0xFFFFFF,
                    fg: 0x000000,
                    hot_bg: 0x2A6FDB,
                    hot_fg: 0xFFFFFF,
                    border: 0x808080,
                };
                let font = self.font.as_ref();
                let Popup { window, surface, items, hover, open, .. } = &mut self.popups[level];
                present(window, surface, |c| dialogs::draw_menu(items, hover.or(*open), c, font, &colors));
            }
            // macOS sends mouse moves only to the focused window
            WindowEvent::CursorEntered { .. } => self.popups[level].window.focus_window(),
            WindowEvent::CursorLeft { .. } => self.hover_item(level, None),
            WindowEvent::CursorMoved { position, .. } => {
                let p = &self.popups[level];
                let hit = p.item_at(position.y / p.window.scale_factor());
                self.hover_item(level, hit);
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                if let Some(i) = self.popups[level].hover {
                    self.choose_item(el, level, i);
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                // keys go to the innermost menu that has a highlight, whichever window has the focus
                let level = self.popups.iter().rposition(|p| p.hover.is_some() && p.open.is_none()).unwrap_or(self.popups.len() - 1);
                let p = &self.popups[level];
                match event.logical_key {
                    Key::Named(NamedKey::Escape) => self.close_popup(),
                    Key::Named(k @ (NamedKey::ArrowDown | NamedKey::ArrowUp)) => {
                        let next = dialogs::step_item(&p.items, p.hover, k == NamedKey::ArrowUp);
                        self.hover_item(level, next);
                        // unlike the mouse, the arrow keys open a submenu only on request
                        self.submenu_at = None;
                    }
                    Key::Named(NamedKey::ArrowRight) => {
                        if let Some(i) = p.hover.filter(|&i| !p.items[i].sub.is_empty()) {
                            self.enter_submenu(el, level, i);
                        }
                    }
                    Key::Named(NamedKey::ArrowLeft) if level > 0 => {
                        self.close_popups_from(level);
                        self.popups[level - 1].window.focus_window();
                    }
                    Key::Named(NamedKey::Enter) => {
                        if let Some(i) = p.hover {
                            if p.items[i].sub.is_empty() {
                                self.choose_item(el, level, i);
                            } else {
                                self.enter_submenu(el, level, i);
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Opens a submenu from the keyboard, with its first item highlighted
    fn enter_submenu(&mut self, el: &ActiveEventLoop, level: usize, i: usize) {
        self.open_submenu(el, level, i);
        if let Some(p) = self.popups.get_mut(level + 1) {
            p.hover = dialogs::step_item(&p.items, None, false);
            p.window.request_redraw();
        }
    }

    fn info_event(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.close_info(),
            WindowEvent::RedrawRequested => {
                let App { info, font, .. } = self;
                let Some(i) = info else { return };
                let size = i.window.inner_size();
                let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
                i.surface.resize(w, h).ok();
                let mut pixels = vec![0u32; (w.get() * h.get()) as usize];
                let mut canvas = Canvas::new(&mut pixels, size.width, size.height, i.window.scale_factor());
                i.draw(&mut canvas, font.as_ref(), false);
                let Ok(mut buffer) = i.surface.buffer_mut() else { return };
                buffer.copy_from_slice(&pixels);
                buffer.present().ok();
            }
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Left, .. } => {
                let Some(i) = &mut self.info else { return };
                let s = i.window.scale_factor();
                let cur = self.info_cursor;
                match i.hit(cur.0 / s, cur.1 / s) {
                    Some(InfoHit::Field(f)) => {
                        i.set_focus(f);
                        i.window.request_redraw();
                    }
                    Some(InfoHit::Save) => self.save_info(),
                    Some(InfoHit::Cancel) => self.close_info(),
                    None => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => self.info_cursor = (position.x, position.y),
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let ctrl = self.mods.control_key() || self.mods.super_key();
                let shift = self.mods.shift_key();
                let Some(i) = &mut self.info else { return };
                let n = dialogs::FIELDS.len();
                match &event.logical_key {
                    Key::Named(NamedKey::Escape) => return self.close_info(),
                    Key::Named(NamedKey::Enter) => return self.save_info(),
                    Key::Named(NamedKey::Tab) | Key::Named(NamedKey::ArrowDown) | Key::Named(NamedKey::ArrowUp) => {
                        let back = shift || matches!(event.logical_key, Key::Named(NamedKey::ArrowUp));
                        let f = if back { (i.focus + n - 1) % n } else { (i.focus + 1) % n };
                        i.set_focus(f);
                    }
                    Key::Named(NamedKey::Backspace) => i.backspace(),
                    Key::Named(NamedKey::Delete) => i.delete(),
                    Key::Named(NamedKey::ArrowLeft) => i.move_caret(-1),
                    Key::Named(NamedKey::ArrowRight) => i.move_caret(1),
                    Key::Named(NamedKey::Home) => i.home_end(false),
                    Key::Named(NamedKey::End) => i.home_end(true),
                    _ => {
                        if !ctrl {
                            if let Some(t) = &event.text {
                                i.insert(t);
                            }
                        }
                    }
                }
                i.message = None;
                i.window.request_redraw();
            }
            _ => {}
        }
    }
}

/// Whether a point of a window (in skin pixels) is on the visualization
fn on_vis_display(kind: Kind, x: f64, y: f64) -> bool {
    kind == Kind::Main && !ui::main_shaded() && (24.0..100.0).contains(&x) && (43.0..59.0).contains(&y)
}

/// Draws an unskinned window's contents and shows them
fn present(window: &Window, surface: &mut Surf, draw: impl FnOnce(&mut Canvas)) {
    let size = window.inner_size();
    let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
    surface.resize(w, h).ok();
    let mut pixels = vec![0u32; (w.get() * h.get()) as usize];
    draw(&mut Canvas::new(&mut pixels, size.width, size.height, window.scale_factor()));
    let Ok(mut buffer) = surface.buffer_mut() else { return };
    buffer.copy_from_slice(&pixels);
    buffer.present().ok();
}

fn main() {
    if std::env::args_os().nth(1).is_some_and(|a| a == "mcp") {
        return mcp::stdio();
    }
    match std::env::args_os().nth(1).as_ref().and_then(|a| a.to_str()) {
        Some("--version") => return println!("mormiAmp {}", updater::VERSION),
        Some("--update-test") => match updater::update_test() {
            Ok(v) => {
                println!("installing {v}");
                return updater::restart();
            }
            Err(e) => {
                println!("{e}");
                std::process::exit(1);
            }
        },
        // the installer, which has no window to show
        Some("--file-menu") => {
            let on = std::env::args_os().nth(2).is_some_and(|a| a == "on");
            return if on && config::load_settings().shell_menu { shell_menu::set(true) } else { shell_menu::set(false) };
        }
        _ => {}
    }
    updater::clean_up();
    let (done, instance) = instance::start(instance::parse_args(std::env::args_os().skip(1)));
    if done {
        return;
    }
    log::start();
    if let Err(e) = &instance {
        log::warning(format!("Files opened later will start another mormiAmp: {e}"));
    }
    updater::report_last();
    let event_loop = EventLoop::new().expect("event loop");
    event_loop.set_control_flow(ControlFlow::Wait);
    platform::install_open_handler();
    let mut app = App::new(event_loop.create_proxy(), instance.ok());
    if app.shell_menu {
        shell_menu::keep();
    }
    event_loop.run_app(&mut app).expect("run");
    // the settings are saved by now
    updater::restart();
}
