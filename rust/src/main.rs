//! Layout spike: three borderless Winamp-style windows (main, equalizer,
//! playlist) with nothing in them but placeholder graphics. No player, no menu.
//!
//! - drag a window by its title bar (main moves the whole stack, the equalizer
//!   moves itself and the playlist below it, the playlist moves alone)
//! - the [x] button closes: main quits the app, the others just hide
//! - Esc quits

mod draw;

use std::{collections::HashMap, num::NonZeroU32, sync::Arc};

use softbuffer::{Context, Surface};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalPosition, LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Window, WindowAttributes, WindowId},
};

use draw::{Canvas, Kind, TITLE_HEIGHT};

mod platform;

type Surf = Surface<Arc<Window>, Arc<Window>>;

struct Win {
    kind: Kind,
    window: Arc<Window>,
    surface: Surf,
    focused: bool,
    visible: bool,
    /// Last cursor position inside the window, in physical pixels.
    cursor: (f64, f64),
}

struct Drag {
    /// Index of the window being dragged.
    index: usize,
    /// Cursor position inside that window when the drag started (physical px).
    grab: (f64, f64),
    /// Windows moved along with it, with their position when the drag started.
    group: Vec<(usize, PhysicalPosition<i32>)>,
    /// Where the dragged window was when the drag started.
    origin: PhysicalPosition<i32>,
}

#[derive(Default)]
struct App {
    context: Option<Context<Arc<Window>>>,
    wins: Vec<Win>,
    ids: HashMap<WindowId, usize>,
    drag: Option<Drag>,
}

impl App {
    fn create(&mut self, event_loop: &ActiveEventLoop, kind: Kind, x: f64, y: f64) {
        let (w, h) = kind.size();
        let attrs: WindowAttributes = Window::default_attributes()
            .with_title(kind.title())
            .with_inner_size(LogicalSize::new(w, h))
            .with_position(LogicalPosition::new(x, y))
            .with_decorations(false)
            .with_resizable(false);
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
            visible: true,
            cursor: (0.0, 0.0),
        });
    }

    fn redraw(&mut self, index: usize) {
        let win = &mut self.wins[index];
        let size = win.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        win.surface.resize(w, h).ok();
        let Ok(mut buffer) = win.surface.buffer_mut() else { return };
        let scale = win.window.scale_factor();
        let mut canvas = Canvas::new(&mut buffer, size.width, size.height, scale);
        canvas.draw_window(win.kind, win.focused);
        buffer.present().ok();
    }

    fn start_drag(&mut self, index: usize) {
        let origin = self.wins[index].window.outer_position().unwrap_or_default();
        // Main drags everything, the equalizer drags itself and the playlist.
        let members: &[usize] = match self.wins[index].kind {
            Kind::Main => &[0, 1, 2],
            Kind::Equalizer => &[1, 2],
            Kind::Playlist => &[2],
        };
        let group = members
            .iter()
            .filter(|&&i| self.wins[i].visible)
            .filter_map(|&i| self.wins[i].window.outer_position().ok().map(|p| (i, p)))
            .collect();
        self.drag = Some(Drag { index, grab: self.wins[index].cursor, group, origin });
    }

    fn drag_to(&mut self, index: usize, cursor: (f64, f64)) {
        let Some(drag) = &self.drag else { return };
        if drag.index != index {
            return;
        }
        // The window follows the cursor, so the cursor offset inside it stays `grab`.
        let dx = (cursor.0 - drag.grab.0).round() as i32;
        let dy = (cursor.1 - drag.grab.1).round() as i32;
        // The dragged window's own position may be stale; derive deltas from where it started.
        let current = self.wins[index].window.outer_position().unwrap_or(drag.origin);
        let moved_x = dx + (current.x - drag.origin.x);
        let moved_y = dy + (current.y - drag.origin.y);
        for &(i, start) in &drag.group {
            self.wins[i]
                .window
                .set_outer_position(PhysicalPosition::new(start.x + moved_x, start.y + moved_y));
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if !self.wins.is_empty() {
            return;
        }
        // Centre the stack on the primary monitor
        let (mw, mh, scale) = event_loop
            .primary_monitor()
            .map(|m| {
                let s = m.scale_factor();
                let size = m.size();
                (size.width as f64 / s, size.height as f64 / s, s)
            })
            .unwrap_or((1440.0, 900.0, 1.0));
        let _ = scale;
        let stack_h: f64 = [Kind::Main, Kind::Equalizer, Kind::Playlist].iter().map(|k| k.size().1 as f64).sum();
        let x = (mw - 275.0) / 2.0;
        let mut y = ((mh - stack_h) / 2.0).max(40.0);

        for kind in [Kind::Main, Kind::Equalizer, Kind::Playlist] {
            self.create(event_loop, kind, x, y);
            y += kind.size().1 as f64;
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(&index) = self.ids.get(&id) else { return };

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.redraw(index),
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.wins[index].window.request_redraw()
            }
            WindowEvent::Focused(focused) => {
                self.wins[index].focused = focused;
                self.wins[index].window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.wins[index].cursor = (position.x, position.y);
                self.drag_to(index, (position.x, position.y));
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } => match state {
                ElementState::Pressed => {
                    let win = &self.wins[index];
                    let scale = win.window.scale_factor();
                    let (x, y) = (win.cursor.0 / scale, win.cursor.1 / scale);
                    let (w, _) = win.kind.size();
                    if y < TITLE_HEIGHT as f64 {
                        if x >= (w - 12) as f64 {
                            // [x]
                            if win.kind == Kind::Main {
                                event_loop.exit();
                            } else {
                                win.window.set_visible(false);
                                self.wins[index].visible = false;
                            }
                        } else {
                            self.start_drag(index);
                        }
                    }
                }
                ElementState::Released => self.drag = None,
            },
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && matches!(event.logical_key, Key::Named(NamedKey::Escape)) =>
            {
                event_loop.exit()
            }
            _ => {}
        }
    }
}

fn main() {
    let event_loop = EventLoop::new().expect("event loop");
    event_loop.set_control_flow(ControlFlow::Wait);
    let mut app = App::default();
    event_loop.run_app(&mut app).expect("run");
}
