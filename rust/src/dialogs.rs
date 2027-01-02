//! Windows that are not skinned: the pop-up (context) menu with its submenus and
//! the File Info dialog with editable tags. Preferences live in `prefs`.

use std::{path::PathBuf, sync::Arc};

use softbuffer::Surface;
use winit::window::Window;

use crate::{draw::Canvas, font::Font, meta::Meta, prefs::Page, vis};

type Surf = Surface<Arc<Window>, Arc<Window>>;

/// Everything a menu item can ask the app to do
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cmd {
    OpenFiles,
    OpenFolder,
    ToggleEq,
    TogglePl,
    LoadSkin,
    BaseSkin,
    /// the skin file already in use (its row in the skin list)
    ReloadSkin,
    Skin(usize),
    Shade,
    TimeElapsed,
    TimeRemaining,
    DoubleSize,
    Repeat,
    Shuffle,
    VisBars,
    VisScope,
    VisOff,
    VisStyle(vis::Style),
    VisPeaks,
    VisThin(bool),
    VisScopeStyle(vis::Scope),
    VisRate(usize),
    VisFalloff(usize),
    VisPeakFalloff(usize),
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    EqOn,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    EqAuto,
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    Exit,
    Preset(usize),
    PresetFlat,
    SortTitle,
    SortReverse,
    SortRandom,
    FileInfo,
    CheckUpdates,
    AlwaysOnTop,
    Preferences,
    /// Preferences, opened on this page
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    PrefsPage(Page),
    Snap(i32),
    NewInstance,
    ShellMenu,
    ScrollTitle,
    TrackNumbers,
    FontSize(i32),
    McpServer,
    NewToken,
    TokenScope(u8),
    TokenLifeLess,
    TokenLifeMore,
    CreateToken,
    CancelToken,
    CopyToken(usize),
    RemoveToken(usize),
}

#[derive(Clone, PartialEq)]
pub struct Item {
    pub label: String,
    /// shortcut shown on the right
    pub hint: &'static str,
    pub checked: bool,
    pub cmd: Option<Cmd>,
    /// submenu; an item with neither a command nor a submenu is a separator
    pub sub: Vec<Item>,
}

impl Item {
    pub fn new(label: &str, cmd: Cmd) -> Item {
        Item { label: label.to_string(), hint: "", checked: false, cmd: Some(cmd), sub: Vec::new() }
    }

    pub fn checked(label: &str, cmd: Cmd, on: bool) -> Item {
        Item { label: label.to_string(), hint: "", checked: on, cmd: Some(cmd), sub: Vec::new() }
    }

    pub fn hint(mut self, h: &'static str) -> Item {
        self.hint = h;
        self
    }

    pub fn sep() -> Item {
        Item { label: String::new(), hint: "", checked: false, cmd: None, sub: Vec::new() }
    }

    pub fn submenu(label: &str, sub: Vec<Item>) -> Item {
        Item { label: label.to_string(), hint: "", checked: false, cmd: None, sub }
    }

    pub fn is_sep(&self) -> bool {
        self.cmd.is_none() && self.sub.is_empty()
    }

    fn height(&self) -> f32 {
        if self.is_sep() { SEP } else { ROW }
    }
}

const ROW: f32 = 18.0;
const SEP: f32 = 9.0;
const PAD: f32 = 4.0;
const TEXT_PX: f32 = 13.0;

pub struct Popup {
    pub window: Arc<Window>,
    pub surface: Surf,
    pub items: Vec<Item>,
    pub hover: Option<usize>,
    /// item whose submenu is open
    pub open: Option<usize>,
    pub opened: std::time::Instant,
}

impl Popup {
    /// Size of the menu in logical pixels
    pub fn measure(items: &[Item], font: Option<&mut Font>) -> (f32, f32) {
        let h: f32 = items.iter().map(Item::height).sum::<f32>() + PAD * 2.0;
        let w = match font {
            Some(f) => items.iter().map(|i| f.width(&i.label, TEXT_PX) + if i.hint.is_empty() { 0.0 } else { f.width(i.hint, TEXT_PX) + 24.0 }).fold(0.0, f32::max) + 52.0,
            None => 200.0,
        };
        (w.max(140.0), h)
    }

    /// Item under a point (logical pixels)
    pub fn item_at(&self, y: f64) -> Option<usize> {
        let mut top = PAD as f64;
        for (i, it) in self.items.iter().enumerate() {
            let h = it.height() as f64;
            if y >= top && y < top + h {
                return (!it.is_sep()).then_some(i);
            }
            top += h;
        }
        None
    }

    /// Top of an item's submenu relative to this menu (logical pixels), so that its first row lines up
    pub fn sub_top(&self, i: usize) -> f32 {
        self.items[..i].iter().map(Item::height).sum()
    }
}

/// Next item that can be chosen, wrapping around
pub fn step_item(items: &[Item], cur: Option<usize>, up: bool) -> Option<usize> {
    let n = items.len();
    let mut i = cur.unwrap_or(if up { 0 } else { n.wrapping_sub(1) });
    for _ in 0..n {
        i = if up { (i + n - 1) % n } else { (i + 1) % n };
        if !items[i].is_sep() {
            return Some(i);
        }
    }
    cur
}

pub fn draw_menu(items: &[Item], lit: Option<usize>, c: &mut Canvas, font: Option<&std::cell::RefCell<Font>>, colors: &Colors) {
    let mut guard = font.map(|f| f.borrow_mut());
    let z = c.zoom() as f32;
    let (w, h) = (c.w, c.h);
    fill_dev(c, 0, 0, w, h, colors.border);
    let b = z.round() as i32;
    let (iw, ih) = (w - 2 * b, h - 2 * b);
    // the fill helper works in skin pixels, so go through device units
    fill_dev(c, b, b, iw, ih, colors.bg);

    let mut top = PAD;
    for (i, it) in items.iter().enumerate() {
        if it.is_sep() {
            let y = ((top + SEP / 2.0) * z) as i32;
            fill_dev(c, (8.0 * z) as i32, y, w - (16.0 * z) as i32, (z.round() as i32).max(1), colors.border);
            top += SEP;
            continue;
        }
        let hot = lit == Some(i);
        if hot {
            fill_dev(c, b, (top * z) as i32, iw, (ROW * z) as i32, colors.hot_bg);
        }
        let fg = if hot { colors.hot_fg } else { colors.fg };
        if it.checked {
            // a small tick
            let (cx, cy) = ((10.0 * z) as i32, ((top + ROW / 2.0) * z) as i32);
            for (dx, dy) in [(0, 0), (1, 1), (2, 2), (3, 1), (4, 0), (5, -1), (6, -2)] {
                let s = (z.round() as i32).max(1);
                fill_dev(c, cx + dx * s, cy + dy * s, s, s, fg);
            }
        }
        if !it.sub.is_empty() {
            // a small triangle pointing right
            let s = (z.round() as i32).max(1);
            let (tx, cy) = (w - (14.0 * z) as i32, ((top + ROW / 2.0) * z) as i32);
            for i in 0..4 {
                fill_dev(c, tx + i * s, cy - (3 - i) * s, s, (7 - 2 * i) * s, fg);
            }
        }
        if let Some(f) = guard.as_deref_mut() {
            c.ttf(f, &it.label, 26.0 * z, (top + 13.0) * z, TEXT_PX * z, fg, w as f32 - 6.0 * z);
            if !it.hint.is_empty() {
                let hw = f.width(it.hint, TEXT_PX * z);
                c.ttf(f, it.hint, w as f32 - hw - 12.0 * z, (top + 13.0) * z, TEXT_PX * z, fg, w as f32);
            }
        }
        top += ROW;
    }
}

pub struct Colors {
    pub bg: u32,
    pub fg: u32,
    pub hot_bg: u32,
    pub hot_fg: u32,
    pub border: u32,
}

fn fill_dev(c: &mut Canvas, x: i32, y: i32, w: i32, h: i32, color: u32) {
    // Canvas::fill takes skin pixels; at zoom 1 they are device pixels. Use a unit-zoom view.
    c.fill_device(x, y, w, h, color);
}

// ---------------------------------------------------------------------------

pub const FIELDS: [&str; 7] = ["Title:", "Artist:", "Album:", "Year:", "Track #:", "Genre:", "Comment:"];

pub struct Info {
    pub window: Arc<Window>,
    pub surface: Surf,
    pub path: PathBuf,
    pub meta: Meta,
    pub values: [String; 7],
    pub focus: usize,
    /// caret as a character index into the focused value
    pub caret: usize,
    pub message: Option<String>,
}

pub const INFO_W: f32 = 400.0;
pub const INFO_H: f32 = 344.0;
const FIELD_X: f32 = 84.0;
const FIELD_W: f32 = INFO_W - FIELD_X - 16.0;
const FIELD_Y: f32 = 76.0;
const FIELD_H: f32 = 22.0;
const FIELD_GAP: f32 = 30.0;
const BTN_W: f32 = 84.0;
const BTN_H: f32 = 26.0;
const BTN_Y: f32 = INFO_H - 42.0;

pub enum InfoHit {
    Field(usize),
    Save,
    Cancel,
}

impl Info {
    pub fn new(window: Arc<Window>, surface: Surf, path: PathBuf, meta: Meta) -> Info {
        let values = [
            meta.title.clone(),
            meta.artist.clone(),
            meta.album.clone(),
            meta.year.clone(),
            meta.track.clone(),
            meta.genre.clone(),
            meta.comment.clone(),
        ];
        let caret = values[0].chars().count();
        Info { window, surface, path, meta, values, focus: 0, caret, message: None }
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<InfoHit> {
        let (x, y) = (x as f32, y as f32);
        for i in 0..FIELDS.len() {
            let fy = FIELD_Y + i as f32 * FIELD_GAP;
            if x >= FIELD_X && x < FIELD_X + FIELD_W && y >= fy && y < fy + FIELD_H {
                return Some(InfoHit::Field(i));
            }
        }
        let bx = INFO_W - 16.0 - BTN_W * 2.0 - 8.0;
        if y >= BTN_Y && y < BTN_Y + BTN_H {
            if x >= bx && x < bx + BTN_W {
                return Some(InfoHit::Save);
            }
            if x >= bx + BTN_W + 8.0 && x < bx + BTN_W * 2.0 + 8.0 {
                return Some(InfoHit::Cancel);
            }
        }
        None
    }

    pub fn set_focus(&mut self, i: usize) {
        self.focus = i;
        self.caret = self.values[i].chars().count();
    }

    /// Applies the edited values to `meta`
    pub fn collect(&self) -> Meta {
        let mut m = self.meta.clone();
        m.title = self.values[0].clone();
        m.artist = self.values[1].clone();
        m.album = self.values[2].clone();
        m.year = self.values[3].clone();
        m.track = self.values[4].clone();
        m.genre = self.values[5].clone();
        m.comment = self.values[6].clone();
        m
    }

    pub fn insert(&mut self, text: &str) {
        let v = &mut self.values[self.focus];
        let mut chars: Vec<char> = v.chars().collect();
        for ch in text.chars().filter(|c| !c.is_control()) {
            chars.insert(self.caret, ch);
            self.caret += 1;
        }
        *v = chars.into_iter().collect();
    }

    pub fn backspace(&mut self) {
        if self.caret == 0 {
            return;
        }
        let v = &mut self.values[self.focus];
        let mut chars: Vec<char> = v.chars().collect();
        chars.remove(self.caret - 1);
        self.caret -= 1;
        *v = chars.into_iter().collect();
    }

    pub fn delete(&mut self) {
        let v = &mut self.values[self.focus];
        let mut chars: Vec<char> = v.chars().collect();
        if self.caret < chars.len() {
            chars.remove(self.caret);
            *v = chars.into_iter().collect();
        }
    }

    pub fn move_caret(&mut self, delta: i32) {
        let len = self.values[self.focus].chars().count() as i32;
        self.caret = (self.caret as i32 + delta).clamp(0, len) as usize;
    }

    pub fn home_end(&mut self, end: bool) {
        self.caret = if end { self.values[self.focus].chars().count() } else { 0 };
    }

    pub fn draw(&self, c: &mut Canvas, font: Option<&std::cell::RefCell<Font>>, saving: bool) {
        let mut guard = font.map(|f| f.borrow_mut());
        let z = c.zoom() as f32;
        let d = |v: f32| (v * z).round() as i32;
        let (w, h) = (c.w, c.h);
        fill_dev(c, 0, 0, w, h, 0xECECEC);

        let Some(f) = guard.as_deref_mut() else { return };
        let text = |c: &mut Canvas, f: &mut Font, s: &str, x: f32, base: f32, px: f32, color: u32, max: f32| {
            c.ttf(f, s, x * z, base * z, px * z, color, max * z);
        };
        text(c, f, "File:", 16.0, 26.0, 12.0, 0x555555, INFO_W);
        let name = self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        text(c, f, &name, FIELD_X, 26.0, 12.0, 0x000000, INFO_W - 12.0);
        let dir = self.path.parent().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        text(c, f, &dir, FIELD_X, 42.0, 11.0, 0x777777, INFO_W - 12.0);
        let m = &self.meta;
        let mut spec = Vec::new();
        if !m.format.is_empty() {
            spec.push(m.format.clone());
        }
        if m.bitrate > 0 {
            spec.push(format!("{} kbps", m.bitrate));
        }
        if m.rate > 0 {
            spec.push(format!("{:.1} kHz", m.rate as f32 / 1000.0));
        }
        match m.channels {
            1 => spec.push("mono".to_string()),
            2 => spec.push("stereo".to_string()),
            _ => {}
        }
        if m.secs > 0.0 {
            spec.push(format!("{}:{:02}", m.secs as i64 / 60, m.secs as i64 % 60));
        }
        text(c, f, "Format:", 16.0, 60.0, 12.0, 0x555555, INFO_W);
        text(c, f, &spec.join(", "), FIELD_X, 60.0, 12.0, 0x000000, INFO_W - 12.0);

        for (i, label) in FIELDS.iter().enumerate() {
            let fy = FIELD_Y + i as f32 * FIELD_GAP;
            text(c, f, label, 16.0, fy + 15.0, 12.0, 0x333333, FIELD_X);
            let focused = self.focus == i;
            fill_dev(c, d(FIELD_X), d(fy), d(FIELD_W), d(FIELD_H), if focused { 0x2D6BE0 } else { 0x9A9A9A });
            fill_dev(c, d(FIELD_X) + 1, d(fy) + 1, d(FIELD_W) - 2, d(FIELD_H) - 2, 0xFFFFFF);
            let val = &self.values[i];
            let shown: String = val.clone();
            // keep the caret in view for long values
            let px = 12.0 * z;
            let max = (FIELD_W - 10.0) * z;
            let caret_x = f.width(&shown.chars().take(self.caret).collect::<String>(), px);
            let scroll = if focused && caret_x > max { caret_x - max } else { 0.0 };
            let saved_clip = c.set_clip(d(FIELD_X) + 2, d(FIELD_X + FIELD_W) - 2);
            c.ttf(f, &shown, d(FIELD_X + 5.0) as f32 - scroll, d(fy + 15.0) as f32, px, 0x000000, 1.0e9);
            if focused {
                let cx = d(FIELD_X + 5.0) + (caret_x - scroll) as i32;
                fill_dev(c, cx, d(fy + 4.0), (z.round() as i32).max(1), d(FIELD_H - 8.0), 0x000000);
            }
            c.restore_clip(saved_clip);
        }

        if let Some(msg) = &self.message {
            text(c, f, msg, 16.0, BTN_Y - 8.0, 11.0, 0xC02020, INFO_W - 12.0);
        }
        let bx = INFO_W - 16.0 - BTN_W * 2.0 - 8.0;
        for (i, label) in ["Save", "Cancel"].iter().enumerate() {
            let x = bx + i as f32 * (BTN_W + 8.0);
            let primary = i == 0;
            fill_dev(c, d(x), d(BTN_Y), d(BTN_W), d(BTN_H), if primary { 0x2D6BE0 } else { 0xA0A0A0 });
            fill_dev(c, d(x) + 1, d(BTN_Y) + 1, d(BTN_W) - 2, d(BTN_H) - 2, if primary { 0x3D7BF0 } else { 0xFAFAFA });
            let s = if saving && primary { "Saving..." } else { label };
            let tw = f.width(s, 12.0 * z) / z;
            text(c, f, s, x + (BTN_W - tw) / 2.0, BTN_Y + 17.0, 12.0, if primary { 0xFFFFFF } else { 0x000000 }, INFO_W);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_skip_separators_and_wrap() {
        let items = vec![
            Item::sep(),
            Item::new("a", Cmd::Play),
            Item::sep(),
            Item::submenu("b", vec![Item::new("c", Cmd::Stop)]),
        ];
        assert_eq!(step_item(&items, None, false), Some(1));
        assert_eq!(step_item(&items, Some(1), false), Some(3));
        assert_eq!(step_item(&items, Some(3), false), Some(1));
        assert_eq!(step_item(&items, None, true), Some(3));
        assert_eq!(step_item(&items, Some(1), true), Some(3));
        assert_eq!(step_item(&[Item::sep()], None, false), None);
    }
}
