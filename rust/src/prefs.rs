//! The Preferences window: a page list on the left, the page's settings on the
//! right. Every change applies at once; there is nothing to save or cancel.

use std::{cell::RefCell, sync::Arc};

use softbuffer::Surface;
use winit::window::Window;

use crate::{dialogs::Cmd, draw::Canvas, font::Font, vis};

pub const W: f32 = 480.0;
pub const H: f32 = 340.0;
const SIDE: f32 = 116.0;
const LEFT: f32 = SIDE + 20.0;
const ROW: f32 = 24.0;
const PX: f32 = 12.0;
const BTN_H: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    General,
    Display,
    Playlist,
    Skins,
}

pub const PAGES: [(Page, &str); 4] =
    [(Page::General, "General"), (Page::Display, "Display"), (Page::Playlist, "Playlist"), (Page::Skins, "Skins")];

/// What the pages show: a copy of the app's current settings
pub struct Values {
    pub on_top: bool,
    pub doubled: bool,
    pub shaded: bool,
    pub remaining: bool,
    pub scroll_title: bool,
    pub vis: vis::Mode,
    pub repeat: bool,
    pub shuffle: bool,
    pub numbers: bool,
    pub font_px: i32,
    pub snap: i32,
    pub skin: Option<String>,
    pub version: &'static str,
    pub checking: bool,
    pub mcp: bool,
    /// its address, or why it is not running
    pub mcp_state: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Control {
    Heading,
    Text,
    Check(bool, Cmd),
    Radio(bool, Cmd),
    Button(Cmd),
    /// value, smaller, larger
    Stepper(String, Cmd, Cmd),
}

pub struct Widget {
    pub rect: Rect,
    pub label: String,
    pub control: Control,
}

impl Widget {
    fn interactive(&self) -> bool {
        !matches!(self.control, Control::Heading | Control::Text)
    }

    /// The minus and plus buttons of a stepper
    fn step_buttons(&self) -> (Rect, Rect) {
        let r = self.rect;
        let right = r.x + r.w;
        (Rect { x: right - 96.0, y: r.y + 1.0, w: 22.0, h: r.h - 4.0 }, Rect { x: right - 22.0, y: r.y + 1.0, w: 22.0, h: r.h - 4.0 })
    }
}

/// Lays out one page
pub fn widgets(page: Page, v: &Values) -> Vec<Widget> {
    let mut out: Vec<Widget> = Vec::new();
    let mut y = 16.0;
    let width = W - LEFT - 20.0;
    let mut add = |label: &str, control: Control| {
        let (w, h, gap) = match control {
            Control::Heading => (width, 22.0, 0.0),
            Control::Button(_) => (150.0, BTN_H, 8.0),
            _ => (width, ROW, 0.0),
        };
        if control == Control::Heading && y > 16.0 {
            y += 10.0;
        }
        if matches!(control, Control::Button(_)) {
            y += 4.0;
        }
        out.push(Widget { rect: Rect { x: LEFT, y, w, h }, label: label.to_string(), control });
        y += h + gap;
    };
    match page {
        Page::General => {
            add("Windows", Control::Heading);
            add("Always on top", Control::Check(v.on_top, Cmd::AlwaysOnTop));
            let snap = if v.snap == 0 { "Off".to_string() } else { format!("{} px", v.snap) };
            add("Snap distance", Control::Stepper(snap, Cmd::SnapLess, Cmd::SnapMore));
            add("Remote control", Control::Heading);
            add("MCP server on the local network", Control::Check(v.mcp, Cmd::McpServer));
            add(&v.mcp_state, Control::Text);
            add("Updates", Control::Heading);
            add(&format!("mormiAmp {}", v.version), Control::Text);
            add(if v.checking { "Checking..." } else { "Check for updates..." }, Control::Button(Cmd::CheckUpdates));
        }
        Page::Display => {
            add("Main window", Control::Heading);
            add("Double size", Control::Check(v.doubled, Cmd::DoubleSize));
            add("Windowshade mode", Control::Check(v.shaded, Cmd::Shade));
            add("Scroll the song title", Control::Check(v.scroll_title, Cmd::ScrollTitle));
            add("Time", Control::Heading);
            add("Elapsed", Control::Radio(!v.remaining, Cmd::TimeElapsed));
            add("Remaining", Control::Radio(v.remaining, Cmd::TimeRemaining));
            add("Visualization", Control::Heading);
            add("Spectrum analyzer", Control::Radio(v.vis == vis::Mode::Bars, Cmd::VisBars));
            add("Oscilloscope", Control::Radio(v.vis == vis::Mode::Scope, Cmd::VisScope));
            add("None", Control::Radio(v.vis == vis::Mode::Off, Cmd::VisOff));
        }
        Page::Playlist => {
            add("Playlist window", Control::Heading);
            add("Show track numbers", Control::Check(v.numbers, Cmd::TrackNumbers));
            add("Font size", Control::Stepper(format!("{} px", v.font_px), Cmd::FontSmaller, Cmd::FontLarger));
            add("Playback", Control::Heading);
            add("Repeat", Control::Check(v.repeat, Cmd::Repeat));
            add("Shuffle", Control::Check(v.shuffle, Cmd::Shuffle));
        }
        Page::Skins => {
            add("Skin", Control::Heading);
            for (label, on, cmd) in skins(v.skin.as_deref()) {
                add(&label, Control::Radio(on, cmd));
            }
            add("Load skin file...", Control::Button(Cmd::LoadSkin));
        }
    }
    out
}

/// The skin choices, shared with the Skins submenu: name, in use, command.
/// A skin loaded from a file is listed last.
pub fn skins(current: Option<&str>) -> Vec<(String, bool, Cmd)> {
    let mut v = vec![("mormiAmp (default)".to_string(), current.is_none(), Cmd::BaseSkin)];
    for (i, s) in crate::skin::BUILTIN.iter().enumerate() {
        v.push((s.0.to_string(), current == Some(&format!("builtin:{i}")), Cmd::Skin(i)));
    }
    if let Some(p) = current.filter(|c| !c.starts_with("builtin:")) {
        let name = std::path::Path::new(p).file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string());
        v.push((name, true, Cmd::ReloadSkin));
    }
    v
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit {
    Page(Page),
    Run(Cmd),
}

pub fn hit(page: Page, v: &Values, x: f32, y: f32) -> Option<Hit> {
    if x < SIDE {
        let i = (y - 12.0) / 26.0;
        return (i >= 0.0).then(|| PAGES.get(i as usize)).flatten().map(|p| Hit::Page(p.0));
    }
    let w = widgets(page, v).into_iter().find(|w| w.rect.contains(x, y))?;
    match &w.control {
        Control::Check(_, c) | Control::Radio(_, c) | Control::Button(c) => Some(Hit::Run(*c)),
        Control::Stepper(_, less, more) => {
            let (a, b) = w.step_buttons();
            if a.contains(x, y) {
                Some(Hit::Run(*less))
            } else if b.contains(x, y) {
                Some(Hit::Run(*more))
            } else {
                None
            }
        }
        Control::Heading | Control::Text => None,
    }
}

pub struct Prefs {
    pub window: Arc<Window>,
    pub surface: Surface<Arc<Window>, Arc<Window>>,
    pub page: Page,
    /// keyboard focus: index into the page's widgets
    pub focus: Option<usize>,
    /// cursor in physical pixels
    pub cursor: (f64, f64),
}

/// Next interactive widget after `cur`, wrapping around
pub fn next_focus(page: Page, v: &Values, cur: Option<usize>, back: bool) -> Option<usize> {
    let list: Vec<usize> = widgets(page, v).iter().enumerate().filter(|(_, w)| w.interactive()).map(|(i, _)| i).collect();
    let n = list.len();
    let at = cur.and_then(|c| list.iter().position(|i| *i == c));
    let i = match (at, back) {
        (Some(p), false) => (p + 1) % n,
        (Some(p), true) => (p + n - 1) % n,
        (None, false) => 0,
        (None, true) => n - 1,
    };
    list.get(i).copied()
}

pub fn next_page(page: Page, back: bool) -> Page {
    let n = PAGES.len();
    let i = PAGES.iter().position(|p| p.0 == page).unwrap_or(0);
    PAGES[if back { (i + n - 1) % n } else { (i + 1) % n }].0
}

/// Command for a key on the focused widget. `step`: `None` is space, `Some(true)` the right arrow.
pub fn key_cmd(page: Page, v: &Values, focus: Option<usize>, step: Option<bool>) -> Option<Cmd> {
    let list = widgets(page, v);
    match (&list.get(focus?)?.control, step) {
        (Control::Check(_, c) | Control::Radio(_, c) | Control::Button(c), None) => Some(*c),
        (Control::Stepper(_, less, more), Some(up)) => Some(if up { *more } else { *less }),
        _ => None,
    }
}

const BLUE: u32 = 0x2D6BE0;

pub fn draw(c: &mut Canvas, font: Option<&RefCell<Font>>, page: Page, focus: Option<usize>, v: &Values) {
    let mut guard = font.map(|f| f.borrow_mut());
    let z = c.zoom() as f32;
    let d = move |n: f32| (n * z).round() as i32;
    let fill = |c: &mut Canvas, r: Rect, color: u32| {
        let (x, y) = (d(r.x), d(r.y));
        c.fill_device(x, y, d(r.x + r.w) - x, d(r.y + r.h) - y, color);
    };
    let framed = |c: &mut Canvas, r: Rect, border: u32, inside: u32| {
        fill(c, r, border);
        fill(c, Rect { x: r.x + 1.0, y: r.y + 1.0, w: r.w - 2.0, h: r.h - 2.0 }, inside);
    };
    let (cw, ch) = (c.w, c.h);
    c.fill_device(0, 0, cw, ch, 0xECECEC);
    fill(c, Rect { x: 0.0, y: 0.0, w: SIDE, h: H }, 0xFFFFFF);
    fill(c, Rect { x: SIDE, y: 0.0, w: 1.0, h: H }, 0xC4C4C4);
    let mut text = |c: &mut Canvas, s: &str, x: f32, base: f32, color: u32, max: f32| {
        if let Some(f) = guard.as_deref_mut() {
            c.ttf(f, s, x * z, base * z, PX * z, color, max * z);
        }
    };

    for (i, (p, name)) in PAGES.iter().enumerate() {
        let y = 12.0 + i as f32 * 26.0;
        let on = *p == page;
        if on {
            fill(c, Rect { x: 6.0, y, w: SIDE - 12.0, h: 24.0 }, BLUE);
        }
        text(c, name, 16.0, y + 16.0, if on { 0xFFFFFF } else { 0x000000 }, SIDE);
    }

    for (i, w) in widgets(page, v).iter().enumerate() {
        let r = w.rect;
        let base = r.y + 16.0;
        if focus == Some(i) {
            framed(c, Rect { x: r.x - 5.0, y: r.y - 1.0, w: r.w + 10.0, h: r.h + 1.0 }, BLUE, 0xECECEC);
        }
        match &w.control {
            Control::Heading => {
                text(c, &w.label, r.x, base, 0x666666, W);
                fill(c, Rect { x: r.x, y: r.y + 21.0, w: r.w, h: 1.0 }, 0xD0D0D0);
            }
            Control::Text => text(c, &w.label, r.x, base, 0x000000, W),
            Control::Check(on, _) => {
                let b = Rect { x: r.x, y: r.y + 5.0, w: 14.0, h: 14.0 };
                framed(c, b, if *on { BLUE } else { 0x8A8A8A }, if *on { BLUE } else { 0xFFFFFF });
                if *on {
                    for (dx, dy) in [(3.0, 6.0), (4.0, 7.0), (5.0, 8.0), (6.0, 7.0), (7.0, 6.0), (8.0, 5.0), (9.0, 4.0)] {
                        fill(c, Rect { x: b.x + dx, y: b.y + dy, w: 1.5, h: 2.0 }, 0xFFFFFF);
                    }
                }
                text(c, &w.label, r.x + 22.0, base, 0x000000, r.x + r.w);
            }
            Control::Radio(on, _) => {
                let (cx, cy) = (r.x + 7.0, r.y + 12.0);
                disc(c, cx * z, cy * z, 7.0 * z, if *on { BLUE } else { 0x8A8A8A });
                disc(c, cx * z, cy * z, if *on { 2.5 } else { 6.0 } * z, 0xFFFFFF);
                text(c, &w.label, r.x + 22.0, base, 0x000000, r.x + r.w);
            }
            Control::Button(_) => {
                framed(c, r, 0xA0A0A0, 0xFAFAFA);
                text(c, &w.label, r.x + 12.0, base, 0x000000, r.x + r.w);
            }
            Control::Stepper(value, _, _) => {
                text(c, &w.label, r.x, base, 0x000000, r.x + r.w);
                let (a, b) = w.step_buttons();
                for (b, plus) in [(a, false), (b, true)] {
                    framed(c, b, 0xA0A0A0, 0xFAFAFA);
                    let (mx, my) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
                    fill(c, Rect { x: mx - 4.0, y: my - 0.5, w: 8.0, h: 1.0 }, 0x000000);
                    if plus {
                        fill(c, Rect { x: mx - 0.5, y: my - 4.0, w: 1.0, h: 8.0 }, 0x000000);
                    }
                }
                text(c, value, a.x + a.w + 10.0, base, 0x000000, b.x);
            }
        }
    }
}

fn disc(c: &mut Canvas, cx: f32, cy: f32, r: f32, color: u32) {
    for y in (cy - r).floor() as i32..=(cy + r).ceil() as i32 {
        let dy = y as f32 + 0.5 - cy;
        let half = (r * r - dy * dy).max(0.0).sqrt();
        let (x0, x1) = ((cx - half).round() as i32, (cx + half).round() as i32);
        c.fill_device(x0, y, x1 - x0, 1, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn values() -> Values {
        Values {
            on_top: true,
            doubled: false,
            shaded: false,
            remaining: false,
            scroll_title: true,
            vis: vis::Mode::Bars,
            repeat: false,
            shuffle: true,
            numbers: true,
            font_px: 8,
            snap: 15,
            // the longest skins page: a skin from a file adds a row
            skin: Some("/tmp/My Skin.wsz".into()),
            version: "1.2.3",
            checking: false,
            mcp: true,
            mcp_state: "http://192.168.1.2:47800/mcp".into(),
        }
    }

    #[test]
    fn widgets_fit_and_do_not_overlap() {
        for (page, _) in PAGES {
            let list = widgets(page, &values());
            for (i, w) in list.iter().enumerate() {
                assert!(w.rect.y + w.rect.h <= H, "{page:?}: {} is cut off", w.label);
                assert!(w.rect.x + w.rect.w <= W);
                if let Some(n) = list.get(i + 1) {
                    assert!(w.rect.y + w.rect.h <= n.rect.y, "{page:?}: {} overlaps {}", w.label, n.label);
                }
            }
        }
    }

    #[test]
    fn clicks_reach_their_control() {
        let v = values();
        for (page, _) in PAGES {
            for w in widgets(page, &v) {
                let r = w.rect;
                let at = |r: Rect| hit(page, &v, r.x + r.w / 2.0, r.y + r.h / 2.0);
                match &w.control {
                    Control::Check(_, c) | Control::Radio(_, c) | Control::Button(c) => assert_eq!(at(r), Some(Hit::Run(*c))),
                    Control::Stepper(_, less, more) => {
                        let (a, b) = w.step_buttons();
                        assert_eq!(at(a), Some(Hit::Run(*less)));
                        assert_eq!(at(b), Some(Hit::Run(*more)));
                    }
                    _ => assert_eq!(at(r), None),
                }
            }
        }
        for (i, (p, _)) in PAGES.iter().enumerate() {
            assert_eq!(hit(Page::General, &v, 30.0, 12.0 + i as f32 * 26.0 + 5.0), Some(Hit::Page(*p)));
        }
        assert_eq!(hit(Page::General, &v, 30.0, 5.0), None);
        assert_eq!(hit(Page::General, &v, 30.0, H - 5.0), None);
    }

    #[test]
    fn exactly_one_skin_is_in_use() {
        for cur in [None, Some("builtin:0"), Some("builtin:6"), Some("/tmp/x.wsz")] {
            assert_eq!(skins(cur).iter().filter(|s| s.1).count(), 1, "{cur:?}");
        }
    }
}
