//! Layout spike: three borderless Winamp windows (main, equalizer, playlist)
//! drawn from a real classic skin. No player, no menus: this is about how the
//! windows look and behave.
//!
//! - drag a window by its title bar; windows dock to each other and the screen edge
//! - dragging main moves everything docked to it, a sub window moves itself and
//!   what hangs off it
//! - buttons and sliders have pressed states; EQ / PL / [x] show and hide windows
//! - Ctrl+D toggles double size for the main window
//! - the layout is remembered between runs

mod config;
mod draw;
mod geom;
mod platform;
mod skin;
mod ui;

use std::{collections::HashMap, num::NonZeroU32, sync::Arc};

use softbuffer::{Context, Surface};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{KeyCode, ModifiersState, PhysicalKey},
    window::{Window, WindowId},
};

use config::{Saved, Sub};
use draw::Canvas;
use geom::{adjacent, snap, R};
use skin::Skin;
use ui::{buttons, sliders, Btn, Kind, Slider, State, Touch};

type Surf = Surface<Arc<Window>, Arc<Window>>;

/// Snap distance in logical pixels
const SNAP: f64 = 10.0;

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

struct App {
    context: Option<Context<Arc<Window>>>,
    wins: Vec<Win>,
    ids: HashMap<WindowId, usize>,
    drag: Option<Drag>,
    skin: Skin,
    st: State,
    mods: ModifiersState,
    /// Sub windows hidden while main is minimised
    minimised: Vec<usize>,
}

impl App {
    fn new() -> Self {
        App {
            context: None,
            wins: Vec::new(),
            ids: HashMap::new(),
            drag: None,
            skin: Skin::load(include_bytes!("../assets/base-2.91.wsz")),
            st: State::default(),
            mods: ModifiersState::default(),
            minimised: Vec::new(),
        }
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
            .with_visible(visible);
        // Only the main window is a "real" application window; the others are
        // auxiliary and must not show up separately in the window switcher.
        let attrs = platform::auxiliary_attributes(attrs, kind, self.wins.first().map(|w| &*w.window));
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        platform::after_create(&window, kind);

        if self.context.is_none() {
            self.context = Some(Context::new(window.clone()).expect("softbuffer context"));
        }
        let surface = Surface::new(self.context.as_ref().unwrap(), window.clone()).expect("surface");

        self.ids.insert(window.id(), self.wins.len());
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

    fn redraw(&mut self, index: usize) {
        let active = self.wins.iter().any(|w| w.focused);
        let zoom = self.zoom(index);
        let win = &mut self.wins[index];
        let size = win.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        win.surface.resize(w, h).ok();
        let Ok(mut buffer) = win.surface.buffer_mut() else { return };
        let mut canvas = Canvas::new(&mut buffer, size.width, size.height, zoom);
        draw::draw(win.kind, &mut canvas, &self.skin, &self.st, &win.touch, active);
        buffer.present().ok();
    }

    fn redraw_all(&self) {
        for w in &self.wins {
            w.window.request_redraw();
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
        let thr = (SNAP * self.wins[0].window.scale_factor()).round() as i32;
        let (ax, ay) = snap(&moved, &d.others, d.screen, thr);
        for (i, r) in &d.group {
            self.wins[*i]
                .window
                .set_outer_position(PhysicalPosition::new(r.l + sx + ax, r.t + sy + ay));
        }
    }

    // --- layout persistence ---

    fn save_layout(&self) {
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
        config::save(&Saved {
            main: ((m.x as f64 / s).round() as i32, (m.y as f64 / s).round() as i32),
            doubled: self.st.doubled,
            eq: sub(1),
            pl: sub(2),
        });
    }

    // --- actions ---

    fn set_visible(&mut self, i: usize, visible: bool) {
        self.wins[i].visible = visible;
        self.wins[i].window.set_visible(visible);
        self.st.eq_visible = self.wins[1].visible;
        self.st.pl_visible = self.wins[2].visible;
        self.redraw_all();
        self.save_layout();
    }

    /// Ctrl+D: main window at 1x / 2x, pushing docked neighbours out of the way.
    fn toggle_double(&mut self) {
        let before = self.rect_of(0);
        let old = self.logical_size(Kind::Main);
        self.st.doubled = !self.st.doubled;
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

    fn activate(&mut self, event_loop: &ActiveEventLoop, index: usize, b: Btn) {
        let kind = self.wins[index].kind;
        match b {
            Btn::Close if kind == Kind::Main => event_loop.exit(),
            Btn::Close => self.set_visible(index, false),
            Btn::Minimize => {
                self.minimised = (1..self.wins.len()).filter(|&i| self.wins[i].visible).collect();
                for i in self.minimised.clone() {
                    self.wins[i].window.set_visible(false);
                }
                self.wins[0].window.set_minimized(true);
            }
            Btn::Shuffle => self.st.shuffle = !self.st.shuffle,
            Btn::Repeat => self.st.repeat = !self.st.repeat,
            Btn::EqOn => self.st.eq_on = !self.st.eq_on,
            Btn::EqAuto => self.st.eq_auto = !self.st.eq_auto,
            Btn::EqToggle => {
                let v = !self.wins[1].visible;
                self.set_visible(1, v);
            }
            Btn::PlToggle => {
                let v = !self.wins[2].visible;
                self.set_visible(2, v);
            }
            _ => {}
        }
    }

    fn set_slider(&mut self, s: Slider, x: f64, y: f64) {
        let rect = sliders(match s {
            Slider::Eq(_) => Kind::Equalizer,
            _ => Kind::Main,
        })
        .into_iter()
        .find(|(k, _)| *k == s)
        .map(|(_, r)| r);
        let Some(r) = rect else { return };
        let along = |pos: f64, start: i32, len: i32, thumb: i32| {
            (((pos - start as f64) - thumb as f64 / 2.0) / (len - thumb) as f64).clamp(0.0, 1.0) as f32
        };
        match s {
            Slider::Volume => self.st.volume = along(x, r.x, r.w, 14),
            Slider::Balance => {
                let v = along(x, r.x, r.w, 14);
                // snap to the centre like Winamp does
                self.st.balance = if (v - 0.5).abs() < 0.06 { 0.5 } else { v };
            }
            Slider::Seek => self.st.seek = along(x, r.x, r.w, 29),
            Slider::Eq(i) => self.st.eq[i] = 1.0 - along(y, r.y, r.h, 11),
        }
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
            Some(s) if on_screen(s.main.0 as f64 + 40.0, s.main.1 as f64 + 10.0) => (
                (s.main.0 as f64, s.main.1 as f64),
                s.eq,
                s.pl,
            ),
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
                (
                    (x, y),
                    Sub { dx: 0, dy: mh, visible: true },
                    Sub { dx: 0, dy: mh + 116, visible: true },
                )
            }
        };

        self.create(event_loop, Kind::Main, origin.0, origin.1, true);
        self.create(event_loop, Kind::Equalizer, origin.0 + eq.dx as f64, origin.1 + eq.dy as f64, eq.visible);
        self.create(event_loop, Kind::Playlist, origin.0 + pl.dx as f64, origin.1 + pl.dy as f64, pl.visible);
        self.st.eq_visible = eq.visible;
        self.st.pl_visible = pl.visible;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(&index) = self.ids.get(&id) else { return };

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.redraw(index),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => self.wins[index].window.request_redraw(),
            WindowEvent::Focused(focused) => {
                self.wins[index].focused = focused;
                if focused && index == 0 && !self.minimised.is_empty() {
                    for i in std::mem::take(&mut self.minimised) {
                        self.wins[i].window.set_visible(true);
                    }
                }
                self.redraw_all();
            }
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed
                    && !event.repeat
                    && self.mods.control_key()
                    && event.physical_key == PhysicalKey::Code(KeyCode::KeyD)
                {
                    self.toggle_double();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.wins[index].cursor = (position.x, position.y);
                let z = self.zoom(index);
                let (x, y) = (position.x / z, position.y / z);
                let kind = self.wins[index].kind;

                if self.drag.is_some() {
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
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => match state {
                ElementState::Pressed => {
                    let z = self.zoom(index);
                    let cur = self.wins[index].cursor;
                    let (x, y) = (cur.0 / z, cur.1 / z);
                    let kind = self.wins[index].kind;
                    if let Some((b, _)) = buttons(kind).into_iter().find(|(_, r)| r.contains(x, y)) {
                        self.wins[index].touch = Touch { btn: Some(b), inside: true, slider: None };
                        self.wins[index].window.request_redraw();
                    } else if let Some((s, _)) = sliders(kind).into_iter().find(|(_, r)| r.contains(x, y)) {
                        self.wins[index].touch = Touch { btn: None, inside: false, slider: Some(s) };
                        self.set_slider(s, x, y);
                        self.wins[index].window.request_redraw();
                    } else if y < kind.title_height() as f64 {
                        self.start_drag(index);
                    }
                }
                ElementState::Released => {
                    if self.drag.take().is_some() {
                        self.save_layout();
                    }
                    let touch = std::mem::take(&mut self.wins[index].touch);
                    if let (Some(b), true) = (touch.btn, touch.inside) {
                        self.activate(event_loop, index, b);
                    }
                    self.wins[index].window.request_redraw();
                    if touch.btn.is_some() {
                        self.redraw_all();
                    }
                }
            },
            _ => {}
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().expect("event loop");
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App::new();
    event_loop.run_app(&mut app).expect("run");
}
