//! What is on each window: sizes, button and slider rectangles, widget state.
//! All coordinates are in skin pixels (logical, before any scaling).

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Main,
    Equalizer,
    Playlist,
}

impl Kind {
    /// Classic Winamp window sizes
    pub fn size(self) -> (i32, i32) {
        match self {
            Kind::Main | Kind::Equalizer => (275, 116),
            Kind::Playlist => (275, 232),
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
    PlScroll,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Slider {
    Volume,
    Balance,
    Seek,
    /// 0 = preamp, 1..=10 = bands
    Eq(usize),
}

pub fn buttons(kind: Kind) -> Vec<(Btn, Rect)> {
    match kind {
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
                (Btn::PlScroll, Rect::new(w - 15, 22, 8, 18)),
            ]
        }
    }
}

pub fn sliders(kind: Kind) -> Vec<(Slider, Rect)> {
    match kind {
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
        Kind::Playlist => vec![],
    }
}

/// Widget state shared by all windows (nothing here drives audio yet).
#[derive(Clone)]
pub struct State {
    pub shuffle: bool,
    pub repeat: bool,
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
}

impl Default for State {
    fn default() -> Self {
        State {
            shuffle: false,
            repeat: false,
            eq_on: true,
            eq_auto: false,
            volume: 0.78,
            balance: 0.5,
            seek: 0.0,
            eq: [0.5; 11],
            eq_visible: true,
            pl_visible: true,
            doubled: false,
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
