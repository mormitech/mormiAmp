//! Placeholder graphics: rectangles and a tiny pixel font, drawn straight into
//! the softbuffer pixel buffer in logical (unscaled) coordinates. This only
//! hints at the Winamp 2.x look; real skins come later.

pub const TITLE_HEIGHT: u32 = 14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Main,
    Equalizer,
    Playlist,
}

impl Kind {
    /// Logical size in pixels (the classic Winamp window sizes).
    pub fn size(self) -> (u32, u32) {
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

    fn caption(self) -> &'static str {
        match self {
            Kind::Main => "WINAMP",
            Kind::Equalizer => "WINAMP EQUALIZER",
            Kind::Playlist => "WINAMP PLAYLIST",
        }
    }
}

// Colours as 0x00RRGGBB
const BODY: u32 = 0x3a3d56;
const BODY_LIGHT: u32 = 0x8b8fae;
const BODY_DARK: u32 = 0x15162a;
const TITLE_BG: u32 = 0x1d1e3a;
const GOLD: u32 = 0xc7a95b;
const GOLD_DIM: u32 = 0x6d6a78;
const BLACK: u32 = 0x000000;
const GREEN: u32 = 0x00e000;
const GREEN_DIM: u32 = 0x006000;
const BUTTON: u32 = 0x555a7a;
const GLYPH: u32 = 0xd0d4ea;
const SELECT: u32 = 0x0000c6;
const WHITE: u32 = 0xffffff;

pub struct Canvas<'a> {
    buf: &'a mut [u32],
    width: i32,
    height: i32,
    scale: i32,
}

impl<'a> Canvas<'a> {
    pub fn new(buf: &'a mut [u32], width: u32, height: u32, scale_factor: f64) -> Self {
        Canvas {
            buf,
            width: width as i32,
            height: height as i32,
            scale: scale_factor.round().max(1.0) as i32,
        }
    }

    /// Fills a rectangle given in logical pixels.
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let s = self.scale;
        let x0 = (x * s).clamp(0, self.width);
        let y0 = (y * s).clamp(0, self.height);
        let x1 = ((x + w) * s).clamp(0, self.width);
        let y1 = ((y + h) * s).clamp(0, self.height);
        for py in y0..y1 {
            let row = (py * self.width) as usize;
            self.buf[row + x0 as usize..row + x1 as usize].fill(color);
        }
    }

    /// A raised (or sunken) bevelled box.
    fn bevel(&mut self, x: i32, y: i32, w: i32, h: i32, face: u32, raised: bool) {
        let (light, dark) = if raised { (BODY_LIGHT, BODY_DARK) } else { (BODY_DARK, BODY_LIGHT) };
        self.fill(x, y, w, h, face);
        self.fill(x, y, w, 1, light);
        self.fill(x, y, 1, h, light);
        self.fill(x, y + h - 1, w, 1, dark);
        self.fill(x + w - 1, y, 1, h, dark);
    }

    fn button(&mut self, x: i32, y: i32, w: i32, h: i32) {
        self.bevel(x, y, w, h, BUTTON, true);
    }

    fn well(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        self.bevel(x, y, w, h, color, false);
    }

    fn text(&mut self, text: &str, x: i32, y: i32, color: u32) -> i32 {
        let mut cx = x;
        for c in text.chars() {
            if let Some(rows) = glyph(c) {
                for (ry, row) in rows.iter().enumerate() {
                    for (rx, bit) in row.bytes().enumerate() {
                        if bit == b'1' {
                            self.fill(cx + rx as i32, y + ry as i32, 1, 1, color);
                        }
                    }
                }
            }
            cx += 6;
        }
        cx - x
    }

    pub fn draw_window(&mut self, kind: Kind, focused: bool) {
        let (w, h) = (kind.size().0 as i32, kind.size().1 as i32);
        self.fill(0, 0, w, h, BODY);
        self.bevel(0, 0, w, h, BODY, true);
        self.title_bar(kind, w, focused);
        match kind {
            Kind::Main => self.main_body(w),
            Kind::Equalizer => self.equalizer_body(w),
            Kind::Playlist => self.playlist_body(w, h),
        }
    }

    fn title_bar(&mut self, kind: Kind, w: i32, focused: bool) {
        let th = TITLE_HEIGHT as i32;
        self.fill(1, 1, w - 2, th - 1, TITLE_BG);
        let stripe = if focused { GOLD } else { GOLD_DIM };
        let caption = kind.caption();
        let text_w = caption.chars().count() as i32 * 6;
        let tx = (w - text_w) / 2;
        // stripes either side of the caption
        for y in [4, 6, 8] {
            self.fill(4, y, tx - 8, 1, stripe);
            self.fill(tx + text_w + 4, y, w - 38 - (tx + text_w + 4), 1, stripe);
        }
        self.text(caption, tx, 4, if focused { WHITE } else { GLYPH });
        // minimise, shade, close
        self.button(w - 36, 3, 9, 9);
        self.button(w - 24, 3, 9, 9);
        self.button(w - 12, 3, 9, 9);
        self.fill(w - 34, 9, 5, 1, GLYPH);
        self.fill(w - 22, 6, 5, 1, GLYPH);
        for i in 0..5 {
            self.fill(w - 10 + i, 5 + i, 1, 1, GLYPH);
            self.fill(w - 6 - i, 5 + i, 1, 1, GLYPH);
        }
    }

    fn main_body(&mut self, w: i32) {
        // clock and spectrum
        self.well(11, 20, 66, 26, BLACK);
        for (i, x) in [16, 28, 46, 58].iter().enumerate() {
            let _ = i;
            self.well(*x, 25, 9, 15, BLACK);
            self.fill(*x + 1, 26, 7, 1, GREEN);
            self.fill(*x + 1, 38, 7, 1, GREEN);
            self.fill(*x + 1, 26, 1, 13, GREEN);
            self.fill(*x + 7, 26, 1, 13, GREEN);
        }
        self.fill(40, 29, 2, 2, GREEN);
        self.fill(40, 35, 2, 2, GREEN);
        self.well(11, 48, 66, 18, BLACK);
        for (i, hgt) in [5, 9, 12, 8, 14, 10, 6, 11, 7, 4, 9, 13].iter().enumerate() {
            self.fill(14 + i as i32 * 5, 64 - hgt, 3, *hgt, GREEN);
        }
        // title marquee, kbps, khz
        self.well(107, 20, w - 107 - 11, 13, BLACK);
        self.text("1. MORMIAMP LAYOUT SPIKE", 111, 24, GREEN);
        self.well(107, 36, 30, 10, BLACK);
        self.text("128", 113, 38, GREEN_DIM);
        self.well(150, 36, 22, 10, BLACK);
        self.text("44", 156, 38, GREEN_DIM);
        self.text("KBPS", 138, 38, GLYPH);
        self.text("KHZ", 174, 38, GLYPH);
        // volume + balance
        self.well(107, 56, 68, 10, BLACK);
        self.button(140, 55, 14, 12);
        self.well(178, 56, 38, 10, BLACK);
        self.button(190, 55, 14, 12);
        // EQ + PL toggles
        self.button(219, 56, 24, 12);
        self.button(244, 56, 24, 12);
        self.text("EQ", 225, 59, GREEN);
        self.text("PL", 250, 59, GREEN);
        // seek bar
        self.well(16, 72, 248, 10, BLACK);
        self.button(16, 72, 29, 10);
        // transport
        for x in [16, 39, 62, 85, 108] {
            self.button(x, 88, 23, 18);
        }
        self.fill(24, 93, 2, 8, GLYPH); // prev
        for i in 0..5 {
            self.fill(27 + i, 97 - i.min(4) - 0, 1, 1 + 2 * i, GLYPH);
        }
        for i in 0..5 {
            // play triangle
            self.fill(49 + i, 93 + i / 2, 1, 8 - i, GLYPH);
        }
        self.fill(70, 93, 3, 8, GLYPH); // pause
        self.fill(76, 93, 3, 8, GLYPH);
        self.fill(93, 93, 7, 8, GLYPH); // stop
        self.fill(114, 93, 2, 8, GLYPH); // next
        self.button(136, 89, 22, 16); // eject
        for i in 0..4 {
            self.fill(141 + 4 - i, 92 + i, 1 + 2 * i, 1, GLYPH);
        }
        self.fill(141, 99, 10, 2, GLYPH);
        self.button(164, 89, 47, 15);
        self.button(211, 89, 28, 15);
        self.text("SHUFFLE", 169, 94, GLYPH);
        self.button(w - 30, 88, 20, 20);
    }

    fn equalizer_body(&mut self, w: i32) {
        self.button(14, 18, 25, 12);
        self.button(40, 18, 32, 12);
        self.text("ON", 20, 21, GREEN);
        self.text("AUTO", 46, 21, GREEN);
        self.button(w - 58, 18, 44, 12);
        self.text("PRESETS", w - 54, 21, GLYPH);
        // response graph
        self.well(86, 17, 113, 19, BLACK);
        for x in 0..111 {
            let y = 26.0 + 5.0 * (x as f32 / 17.0).sin();
            self.fill(87 + x, y as i32, 1, 1, GREEN);
        }
        // preamp + 10 band sliders
        let thumbs = [30, 24, 20, 28, 36, 40, 34, 26, 22, 30, 32];
        for (i, t) in thumbs.iter().enumerate() {
            let x = if i == 0 { 21 } else { 78 + (i as i32 - 1) * 18 };
            self.well(x + 4, 38, 6, 64, BLACK);
            self.fill(x + 6, 40, 2, 60, BODY_DARK);
            self.button(x, 36 + t, 14, 11);
        }
        // label every other band so the text does not run together
        for (i, label) in ["60", "170", "310", "600", "1K", "3K", "6K", "12K", "14K", "16K"].iter().enumerate() {
            if i % 2 == 0 {
                self.text(label, 76 + i as i32 * 18, 104, GLYPH);
            }
        }
        self.text("PREAMP", 12, 104, GLYPH);
    }

    fn playlist_body(&mut self, w: i32, h: i32) {
        let list_h = h - 20 - 38;
        self.well(11, 20, w - 11 - 22, list_h, BLACK);
        let lines = ["1. DJ MIKE LLAMA - LLAMA WHIPPIN", "2. SOME ARTIST - SOME SONG", "3. ANOTHER ARTIST - ANOTHER SONG", "4. THIRD ARTIST - THIRD SONG"];
        for (i, line) in lines.iter().enumerate() {
            let y = 23 + i as i32 * 10;
            if i == 0 {
                self.fill(12, y - 2, w - 11 - 24, 10, SELECT);
            }
            self.text(line, 14, y, if i == 0 { WHITE } else { GREEN });
            self.text("3:58", w - 50, y, if i == 0 { WHITE } else { GREEN });
        }
        // scrollbar
        self.well(w - 20, 20, 8, list_h, BODY_DARK);
        self.button(w - 20, 22, 8, 18);
        // bottom bar
        let y = h - 30;
        for (i, label) in ["ADD", "REM", "SEL", "MISC"].iter().enumerate() {
            let x = 11 + i as i32 * 29;
            self.button(x, y, 25, 18);
            self.text(label, x + 3, y + 7, GLYPH);
        }
        self.well(w - 112, y, 66, 18, BLACK);
        self.text("0:00/3:58", w - 108, y + 7, GREEN);
        self.button(w - 38, y, 28, 18);
        self.text("LIST", w - 35, y + 7, GLYPH);
    }
}

/// 5x5 glyphs, one string per row.
fn glyph(c: char) -> Option<[&'static str; 5]> {
    Some(match c.to_ascii_uppercase() {
        'A' => ["01110", "10001", "11111", "10001", "10001"],
        'B' => ["11110", "10001", "11110", "10001", "11110"],
        'C' => ["01111", "10000", "10000", "10000", "01111"],
        'D' => ["11110", "10001", "10001", "10001", "11110"],
        'E' => ["11111", "10000", "11110", "10000", "11111"],
        'F' => ["11111", "10000", "11110", "10000", "10000"],
        'G' => ["01111", "10000", "10011", "10001", "01111"],
        'H' => ["10001", "10001", "11111", "10001", "10001"],
        'I' => ["11111", "00100", "00100", "00100", "11111"],
        'J' => ["00111", "00010", "00010", "10010", "01100"],
        'K' => ["10010", "10100", "11000", "10100", "10010"],
        'L' => ["10000", "10000", "10000", "10000", "11111"],
        'M' => ["10001", "11011", "10101", "10001", "10001"],
        'N' => ["10001", "11001", "10101", "10011", "10001"],
        'O' => ["01110", "10001", "10001", "10001", "01110"],
        'P' => ["11110", "10001", "11110", "10000", "10000"],
        'Q' => ["01110", "10001", "10101", "10010", "01101"],
        'R' => ["11110", "10001", "11110", "10010", "10001"],
        'S' => ["01111", "10000", "01110", "00001", "11110"],
        'T' => ["11111", "00100", "00100", "00100", "00100"],
        'U' => ["10001", "10001", "10001", "10001", "01110"],
        'V' => ["10001", "10001", "10001", "01010", "00100"],
        'W' => ["10001", "10001", "10101", "11011", "10001"],
        'X' => ["10001", "01010", "00100", "01010", "10001"],
        'Y' => ["10001", "01010", "00100", "00100", "00100"],
        'Z' => ["11111", "00010", "00100", "01000", "11111"],
        '0' => ["01110", "10011", "10101", "11001", "01110"],
        '1' => ["00100", "01100", "00100", "00100", "01110"],
        '2' => ["01110", "10001", "00110", "01000", "11111"],
        '3' => ["11110", "00001", "01110", "00001", "11110"],
        '4' => ["10010", "10010", "11111", "00010", "00010"],
        '5' => ["11111", "10000", "11110", "00001", "11110"],
        '6' => ["01110", "10000", "11110", "10001", "01110"],
        '7' => ["11111", "00010", "00100", "01000", "01000"],
        '8' => ["01110", "10001", "01110", "10001", "01110"],
        '9' => ["01110", "10001", "01111", "00001", "01110"],
        '.' => ["00000", "00000", "00000", "00000", "00100"],
        ':' => ["00000", "00100", "00000", "00100", "00000"],
        '/' => ["00001", "00010", "00100", "01000", "10000"],
        '-' => ["00000", "00000", "11111", "00000", "00000"],
        ' ' => ["00000", "00000", "00000", "00000", "00000"],
        _ => return None,
    })
}
