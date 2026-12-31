//! What is on each window: sizes, button and slider rectangles, widget state.
//! All coordinates are in skin pixels (logical, before any scaling).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Main,
    Equalizer,
    Playlist,
}

static MAIN_SHADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static PL_WU: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
static PL_HU: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(4);

static PL_FONT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(8);

/// Playlist font size in skin pixels; a row is one pixel taller
pub fn pl_font() -> i32 {
    PL_FONT.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_pl_font(px: i32) {
    PL_FONT.store(px.clamp(crate::config::FONT_MIN, crate::config::FONT_MAX), std::sync::atomic::Ordering::Relaxed);
}

pub fn pl_row_height() -> i32 {
    pl_font() + 1
}

pub fn main_shaded() -> bool {
    MAIN_SHADED.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_main_shaded(v: bool) {
    MAIN_SHADED.store(v, std::sync::atomic::Ordering::Relaxed);
}

/// Most steps the playlist window can grow by, each way
pub const PL_UNITS_MAX: i32 = 40;

/// The playlist grows in steps of 25 x 29 pixels (webamp)
pub fn pl_units() -> (i32, i32) {
    use std::sync::atomic::Ordering::Relaxed;
    (PL_WU.load(Relaxed), PL_HU.load(Relaxed))
}

pub fn set_pl_units(w: i32, h: i32) {
    use std::sync::atomic::Ordering::Relaxed;
    PL_WU.store(w.clamp(0, PL_UNITS_MAX), Relaxed);
    PL_HU.store(h.clamp(0, PL_UNITS_MAX), Relaxed);
}

impl Kind {
    /// Classic Winamp window sizes
    pub fn size(self) -> (i32, i32) {
        match self {
            Kind::Main if main_shaded() => (275, 14),
            Kind::Main | Kind::Equalizer => (275, 116),
            Kind::Playlist => {
                let (wu, hu) = pl_units();
                (275 + 25 * wu, 116 + 29 * hu)
            }
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Kind::Main => "mormiAmp",
            Kind::Equalizer => "mormiAmp Equalizer",
            Kind::Playlist => "mormiAmp Playlist",
        }
    }

    pub fn title_height(self) -> i32 {
        match self {
            Kind::Playlist => 20,
            _ => 14,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64 && y >= self.y as f64 && x < (self.x + self.w) as f64 && y < (self.y + self.h) as f64
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Btn {
    Minimize,
    Shade,
    Close,
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    Eject,
    Shuffle,
    Repeat,
    EqToggle,
    PlToggle,
    EqOn,
    EqAuto,
    EqPresets,
    PlAdd,
    PlRem,
    PlSel,
    PlMisc,
    PlList,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slider {
    Volume,
    Balance,
    Seek,
    PlScroll,
    /// 0 = preamp, 1..=10 = bands
    Eq(usize),
}

pub fn buttons(kind: Kind) -> Vec<(Btn, Rect)> {
    match kind {
        Kind::Main if main_shaded() => vec![
            (Btn::Minimize, Rect::new(244, 3, 9, 9)),
            (Btn::Shade, Rect::new(254, 3, 9, 9)),
            (Btn::Close, Rect::new(264, 3, 9, 9)),
        ],
        Kind::Main => vec![
            (Btn::Minimize, Rect::new(244, 3, 9, 9)),
            (Btn::Shade, Rect::new(254, 3, 9, 9)),
            (Btn::Close, Rect::new(264, 3, 9, 9)),
            (Btn::Prev, Rect::new(16, 88, 23, 18)),
            (Btn::Play, Rect::new(39, 88, 23, 18)),
            (Btn::Pause, Rect::new(62, 88, 23, 18)),
            (Btn::Stop, Rect::new(85, 88, 23, 18)),
            (Btn::Next, Rect::new(108, 88, 22, 18)),
            (Btn::Eject, Rect::new(136, 89, 22, 16)),
            (Btn::Shuffle, Rect::new(164, 89, 47, 15)),
            (Btn::Repeat, Rect::new(210, 89, 28, 15)),
            (Btn::EqToggle, Rect::new(219, 58, 23, 12)),
            (Btn::PlToggle, Rect::new(242, 58, 23, 12)),
        ],
        Kind::Equalizer => vec![
            (Btn::Shade, Rect::new(254, 3, 9, 9)),
            (Btn::Close, Rect::new(264, 3, 9, 9)),
            (Btn::EqOn, Rect::new(14, 18, 26, 12)),
            (Btn::EqAuto, Rect::new(39, 18, 32, 12)),
            (Btn::EqPresets, Rect::new(217, 18, 44, 12)),
        ],
        Kind::Playlist => {
            let h = Kind::Playlist.size().1;
            let w = Kind::Playlist.size().0;
            vec![
                (Btn::Shade, Rect::new(w - 21, 3, 9, 9)),
                (Btn::Close, Rect::new(w - 11, 3, 9, 9)),
                (Btn::PlAdd, Rect::new(11, h - 30, 25, 18)),
                (Btn::PlRem, Rect::new(40, h - 30, 25, 18)),
                (Btn::PlSel, Rect::new(69, h - 30, 25, 18)),
                (Btn::PlMisc, Rect::new(98, h - 30, 25, 18)),
                (Btn::PlList, Rect::new(w - 46, h - 30, 23, 18)),
                // the little transport row (webamp: 10x10 each, left 3 top 22 in the bottom-right part)
                (Btn::Prev, Rect::new(w - 150 + 3, h - 38 + 22, 10, 10)),
                (Btn::Play, Rect::new(w - 150 + 13, h - 38 + 22, 10, 10)),
                (Btn::Pause, Rect::new(w - 150 + 23, h - 38 + 22, 10, 10)),
                (Btn::Stop, Rect::new(w - 150 + 33, h - 38 + 22, 10, 10)),
                (Btn::Next, Rect::new(w - 150 + 43, h - 38 + 22, 10, 10)),
                (Btn::Eject, Rect::new(w - 150 + 53, h - 38 + 22, 10, 10)),
            ]
        }
    }
}

pub fn sliders(kind: Kind) -> Vec<(Slider, Rect)> {
    match kind {
        Kind::Main if main_shaded() => vec![],
        Kind::Main => vec![
            (Slider::Volume, Rect::new(107, 57, 68, 13)),
            (Slider::Balance, Rect::new(177, 57, 38, 13)),
            (Slider::Seek, Rect::new(16, 72, 248, 10)),
        ],
        Kind::Equalizer => {
            let mut v = vec![(Slider::Eq(0), Rect::new(21, 38, 14, 63))];
            for i in 0..10 {
                v.push((Slider::Eq(i + 1), Rect::new(78 + 18 * i as i32, 38, 14, 63)));
            }
            v
        }
        Kind::Playlist => vec![(Slider::PlScroll, Rect::new(Kind::Playlist.size().0 - 15, 20, 8, Kind::Playlist.size().1 - 58))],
    }
}

/// Widget state shared by all windows (nothing here drives audio yet).
#[derive(Clone)]
pub struct State {
    pub eq_on: bool,
    pub eq_auto: bool,
    pub volume: f32,
    pub balance: f32,
    pub seek: f32,
    /// preamp + 10 bands, 0.0 (-12 dB) ..= 1.0 (+12 dB)
    pub eq: [f32; 11],
    pub eq_visible: bool,
    pub pl_visible: bool,
    pub doubled: bool,
    /// show remaining time instead of elapsed
    pub remaining: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            eq_on: true,
            eq_auto: false,
            volume: 0.78,
            balance: 0.5,
            seek: 0.0,
            eq: [0.5; 11],
            eq_visible: true,
            pl_visible: true,
            doubled: false,
            remaining: false,
        }
    }
}

/// What the mouse is currently holding down in one window.
#[derive(Clone, Copy, Default)]
pub struct Touch {
    pub btn: Option<Btn>,
    /// Pointer is still over the pressed button (releasing then activates it)
    pub inside: bool,
    pub slider: Option<Slider>,
}

/// Playlist pop-up menus (the sprites live in pledit.bmp, one column per menu).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Menu {
    Add,
    Rem,
    Sel,
    Misc,
    List,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Act {
    AddUrl,
    AddDir,
    AddFile,
    RemAll,
    Crop,
    RemSel,
    RemMisc,
    InvSel,
    SelZero,
    SelAll,
    Sort,
    FileInfo,
    Skin,
    NewList,
    SaveList,
    LoadList,
}

impl Menu {
    /// Items top to bottom with the sprite's position in pledit.bmp (selected one is 23 px to the right)
    pub fn items(self) -> Vec<(Act, i32, i32)> {
        match self {
            Menu::Add => vec![(Act::AddUrl, 0, 111), (Act::AddDir, 0, 130), (Act::AddFile, 0, 149)],
            Menu::Rem => vec![(Act::RemMisc, 54, 168), (Act::RemAll, 54, 111), (Act::Crop, 54, 130), (Act::RemSel, 54, 149)],
            Menu::Sel => vec![(Act::InvSel, 104, 111), (Act::SelZero, 104, 130), (Act::SelAll, 104, 149)],
            Menu::Misc => vec![(Act::Sort, 154, 111), (Act::FileInfo, 154, 130), (Act::Skin, 154, 149)],
            Menu::List => vec![(Act::NewList, 204, 111), (Act::SaveList, 204, 130), (Act::LoadList, 204, 149)],
        }
    }

    /// The button that opens it
    pub fn button(self) -> Btn {
        match self {
            Menu::Add => Btn::PlAdd,
            Menu::Rem => Btn::PlRem,
            Menu::Sel => Btn::PlSel,
            Menu::Misc => Btn::PlMisc,
            Menu::List => Btn::PlList,
        }
    }

    pub fn from_button(b: Btn) -> Option<Menu> {
        Some(match b {
            Btn::PlAdd => Menu::Add,
            Btn::PlRem => Menu::Rem,
            Btn::PlSel => Menu::Sel,
            Btn::PlMisc => Menu::Misc,
            Btn::PlList => Menu::List,
            _ => return None,
        })
    }

    /// Pop-up rectangle in playlist window coordinates, growing up from the button
    pub fn rect(self) -> Rect {
        let b = buttons(Kind::Playlist).into_iter().find(|(k, _)| *k == self.button()).map(|(_, r)| r).unwrap();
        let n = self.items().len() as i32;
        Rect::new(b.x, b.y + b.h - n * 18, 22, n * 18)
    }
}


/// Winamp's built-in equaliser presets (webamp's presets/builtin.json): .eqf bytes, 1 (min) ..= 64 (max), 33 is flat
pub const PRESETS: &[(&str, [u8; 11])] = &[
    ("Classical", [33, 33, 33, 33, 33, 33, 33, 20, 20, 20, 16]),
    ("Club", [33, 33, 33, 38, 42, 42, 42, 38, 33, 33, 33]),
    ("Dance", [33, 48, 44, 36, 32, 32, 22, 20, 20, 32, 32]),
    ("Laptop speakers/headphones", [33, 40, 50, 41, 26, 28, 35, 40, 48, 53, 56]),
    ("Large hall", [33, 49, 49, 42, 42, 33, 24, 24, 24, 33, 33]),
    ("Party", [33, 44, 44, 33, 33, 33, 33, 33, 33, 44, 44]),
    ("Pop", [33, 29, 40, 44, 45, 41, 30, 28, 28, 29, 29]),
    ("Reggae", [33, 33, 33, 31, 22, 33, 43, 43, 33, 33, 33]),
    ("Rock", [33, 45, 40, 23, 19, 26, 39, 47, 50, 50, 50]),
    ("Soft", [33, 40, 35, 30, 28, 30, 39, 46, 48, 50, 52]),
    ("Ska", [33, 28, 24, 25, 31, 39, 42, 47, 48, 50, 48]),
    ("Full Bass", [33, 48, 48, 48, 42, 35, 25, 18, 15, 14, 14]),
    ("Soft Rock", [33, 39, 39, 36, 31, 25, 23, 26, 31, 37, 47]),
    ("Full Treble", [33, 16, 16, 16, 25, 37, 50, 58, 58, 58, 60]),
    ("Full Bass & Treble", [33, 44, 42, 33, 20, 24, 35, 46, 50, 52, 52]),
    ("Live", [33, 24, 33, 39, 41, 42, 42, 39, 37, 37, 36]),
    ("Techno", [33, 45, 42, 33, 23, 24, 33, 45, 48, 48, 47]),
];

/// An .eqf value as a 0..=1 slider position, like webamp's normalizeEqBand
pub fn eqf_to_slider(v: u8) -> f32 {
    (v as f32 - 1.0) / 63.0
}
