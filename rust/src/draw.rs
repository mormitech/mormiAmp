//! Draws the three windows from the skin's sprite sheets.

use crate::{
    player::{Player, Status},
    skin::{Sheet, Skin},
    ui::{Btn, Kind, Menu, Slider, State, Touch},
    vis::{Mode, Style, HEIGHT, WIDTH},
};

/// Everything a window needs to draw itself
pub struct View<'a> {
    pub st: &'a State,
    pub p: &'a Player,
    pub touch: &'a Touch,
    pub active: bool,
    /// open playlist menu and the highlighted item
    pub menu: Option<(Menu, Option<usize>)>,
    /// marquee scroll offset in skin pixels
    pub marquee: i32,
    /// number the songs in the playlist
    pub numbers: bool,
    pub font: Option<&'a std::cell::RefCell<crate::font::Font>>,
}

/// Visible playlist rows
pub fn rows() -> usize {
    ((Kind::Playlist.size().1 - 58) / crate::ui::pl_row_height()).max(1) as usize
}

pub struct Canvas<'a> {
    buf: &'a mut [u32],
    pub w: i32,
    pub h: i32,
    /// device pixels per skin pixel
    zoom: f64,
    /// horizontal clip in device pixels
    clip: (i32, i32),
}

/// The skin font has no accents: fall back to the base letter
fn fold(ch: char) -> char {
    match ch {
        'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'Á' | 'À' | 'Â' | 'Ä' | 'Ã' | 'Å' | 'ą' | 'ă' => 'a',
        'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' | 'ę' | 'ě' => 'e',
        'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
        'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ő' | 'ø' | 'Ó' | 'Ò' | 'Ô' | 'Ö' | 'Õ' | 'Ő' | 'Ø' => 'o',
        'ú' | 'ù' | 'û' | 'ü' | 'ű' | 'Ú' | 'Ù' | 'Û' | 'Ü' | 'Ű' => 'u',
        'ç' | 'č' | 'ć' | 'Ç' | 'Č' | 'Ć' => 'c',
        'ñ' | 'ń' | 'ň' | 'Ñ' => 'n',
        'ý' | 'ÿ' | 'Ý' => 'y',
        'ß' | 'š' | 'ś' | 'Š' => 's',
        'ž' | 'ź' | 'ż' | 'Ž' => 'z',
        'ř' | 'Ř' => 'r',
        'ł' | 'Ł' => 'l',
        'đ' | 'ď' | 'Đ' => 'd',
        'ť' => 't',
        '“' | '”' => '"',
        '‘' | '’' => '\'',
        '–' | '—' => '-',
        _ => ch,
    }
}

fn glyph(ch: char) -> Option<(i32, i32)> {
    let c = fold(ch).to_ascii_lowercase();
    Some(match c {
        'a'..='z' => (c as i32 - 'a' as i32, 0),
        '"' => (26, 0),
        '@' => (27, 0),
        '0'..='9' => (c as i32 - '0' as i32, 1),
        '.' => (11, 1),
        ':' => (12, 1),
        '(' => (13, 1),
        ')' => (14, 1),
        '-' => (15, 1),
        '\'' => (16, 1),
        '!' => (17, 1),
        '_' => (18, 1),
        '+' => (19, 1),
        '\\' => (20, 1),
        '/' => (21, 1),
        '[' => (22, 1),
        ']' => (23, 1),
        '^' => (24, 1),
        '&' => (25, 1),
        '%' => (26, 1),
        ',' => (27, 1),
        '=' => (28, 1),
        '$' => (29, 1),
        '#' => (30, 1),
        '?' => (3, 2),
        '*' => (4, 2),
        _ => return None,
    })
}

impl<'a> Canvas<'a> {
    pub fn new(buf: &'a mut [u32], w: u32, h: u32, zoom: f64) -> Self {
        Canvas { buf, w: w as i32, h: h as i32, zoom, clip: (0, w as i32) }
    }

    pub fn zoom(&self) -> f64 {
        self.zoom
    }

    pub fn d(&self, v: i32) -> i32 {
        (v as f64 * self.zoom).round() as i32
    }

    /// Copies a sprite (sx, sy, sw, sh) from a sheet to (dx, dy), scaled by the zoom factor.
    /// With `tint`, only the bright pixels are drawn, in that colour.
    #[allow(clippy::too_many_arguments)]
    fn blit_t(&mut self, sheet: &Sheet, sx: i32, sy: i32, sw: i32, sh: i32, dx: i32, dy: i32, tint: Option<u32>) {
        let (x0, x1, y0, y1) = (self.d(dx), self.d(dx + sw), self.d(dy), self.d(dy + sh));
        for py in y0.max(0)..y1.min(self.h) {
            let fy = (((py - y0) as f64 / self.zoom) as i32).min(sh - 1);
            let row = (py * self.w) as usize;
            for px in x0.max(0).max(self.clip.0)..x1.min(self.w).min(self.clip.1) {
                let fx = (((px - x0) as f64 / self.zoom) as i32).min(sw - 1);
                let c = sheet.get(sx + fx, sy + fy);
                match tint {
                    None => self.buf[row + px as usize] = c,
                    Some(t) => {
                        let lum = ((c >> 16) & 0xff) + ((c >> 8) & 0xff) + (c & 0xff);
                        if lum > 150 {
                            self.buf[row + px as usize] = t;
                        }
                    }
                }
            }
        }
    }

    fn blit(&mut self, sheet: &Sheet, sx: i32, sy: i32, sw: i32, sh: i32, dx: i32, dy: i32) {
        self.blit_t(sheet, sx, sy, sw, sh, dx, dy, None);
    }

    /// Fill in device pixels, ignoring the zoom
    pub fn fill_device(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let (x0, x1, y0, y1) = (x.max(0), (x + w).min(self.w), y.max(0), (y + h).min(self.h));
        for py in y0..y1 {
            let row = (py * self.w) as usize;
            if x0 < x1 {
                self.buf[row + x0 as usize..row + x1 as usize].fill(color);
            }
        }
    }

    pub fn set_clip(&mut self, x0: i32, x1: i32) -> (i32, i32) {
        let old = self.clip;
        self.clip = (x0.max(0), x1.min(self.w));
        old
    }

    pub fn restore_clip(&mut self, old: (i32, i32)) {
        self.clip = old;
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
        let (x0, x1, y0, y1) = (self.d(x).max(0), self.d(x + w).min(self.w), self.d(y).max(0), self.d(y + h).min(self.h));
        for py in y0..y1 {
            let row = (py * self.w) as usize;
            if x0 < x1 {
                self.buf[row + x0 as usize..row + x1 as usize].fill(color);
            }
        }
    }

    /// Darkens a rectangle: the "pressed" look for buttons the skin has no pressed sprite for.
    fn darken(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let (x0, x1, y0, y1) = (self.d(x).max(0), self.d(x + w).min(self.w), self.d(y).max(0), self.d(y + h).min(self.h));
        for py in y0..y1 {
            let row = (py * self.w) as usize;
            for px in x0..x1 {
                let c = self.buf[row + px as usize];
                let (r, g, b) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
                self.buf[row + px as usize] = (r * 6 / 10) << 16 | (g * 6 / 10) << 8 | (b * 6 / 10);
            }
        }
    }

    /// Skin bitmap font, 5x6 per character. Returns the width drawn.
    fn text(&mut self, skin: &Skin, s: &str, x: i32, y: i32, max_w: i32, tint: Option<u32>) -> i32 {
        let mut cx = 0;
        for ch in s.chars() {
            if cx + 5 > max_w {
                break;
            }
            if let Some((col, row)) = glyph(ch) {
                self.blit_t(&skin.text, col * 5, row * 6, 5, 6, x + cx, y, tint);
            }
            cx += 5;
        }
        cx
    }
}

fn is_down(t: &Touch, b: Btn) -> bool {
    t.btn == Some(b) && t.inside
}

fn dragging(t: &Touch, s: Slider) -> bool {
    t.slider == Some(s)
}

impl<'a> Canvas<'a> {
    /// Anti-aliased text in the system font. Everything is in device pixels;
    /// `base` is the baseline. Text stops at `max_x`. Returns the pen position.
    #[allow(clippy::too_many_arguments)]
    pub fn ttf(&mut self, font: &mut crate::font::Font, s: &str, x: f32, base: f32, px: f32, color: u32, max_x: f32) -> f32 {
        let mut pen = x;
        for ch in s.chars() {
            let (m, bmp) = font.glyph(ch, px).clone();
            if pen + m.advance_width > max_x + 0.5 {
                break;
            }
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (base - m.ymin as f32 - m.height as f32).round() as i32;
            for row in 0..m.height as i32 {
                let py = gy + row;
                if py < 0 || py >= self.h {
                    continue;
                }
                for col in 0..m.width as i32 {
                    let px_ = gx + col;
                    if px_ < 0 || px_ >= self.w || px_ < self.clip.0 || px_ >= self.clip.1 {
                        continue;
                    }
                    let a = bmp[(row as usize) * m.width + col as usize] as u32;
                    if a == 0 {
                        continue;
                    }
                    let idx = (py * self.w + px_) as usize;
                    let d = self.buf[idx];
                    let mix = |sh: u32| {
                        let (c, b) = ((color >> sh) & 0xff, (d >> sh) & 0xff);
                        (c * a + b * (255 - a)) / 255
                    };
                    self.buf[idx] = mix(16) << 16 | mix(8) << 8 | mix(0);
                }
            }
            pen += m.advance_width;
        }
        pen
    }

    /// Text that scrolls inside a window of `w` skin pixels
    fn marquee(&mut self, skin: &Skin, s: &str, x: i32, y: i32, w: i32, off: i32) {
        let tw = s.chars().count() as i32 * 5;
        let saved = self.clip;
        self.clip = (self.d(x).max(saved.0), self.d(x + w).min(saved.1));
        if tw <= w {
            self.text(skin, s, x, y, w, None);
        } else {
            let cycle = tw + 25;
            let o = off % cycle;
            self.text_at(skin, s, x - o, y, None);
            self.text_at(skin, s, x - o + cycle, y, None);
        }
        self.clip = saved;
    }

    fn text_at(&mut self, skin: &Skin, s: &str, x: i32, y: i32, tint: Option<u32>) {
        let mut cx = 0;
        for ch in s.chars() {
            if let Some((col, row)) = glyph(ch) {
                self.blit_t(&skin.text, col * 5, row * 6, 5, 6, x + cx, y, tint);
            }
            cx += 5;
        }
    }
}

pub fn draw(kind: Kind, c: &mut Canvas, k: &Skin, v: &View) {
    match kind {
        Kind::Main => main(c, k, v),
        Kind::Equalizer => equalizer(c, k, v),
        Kind::Playlist => playlist(c, k, v),
    }
}

fn clock(c: &mut Canvas, k: &Skin, secs: i64, minus: bool) {
    let (m, s) = (secs / 60, secs % 60);
    let d = |n: i64| ((n % 10) * 9) as i32;
    c.blit(&k.numbers, d(m / 10), 0, 9, 13, 48, 26);
    c.blit(&k.numbers, d(m), 0, 9, 13, 60, 26);
    c.blit(&k.numbers, d(s / 10), 0, 9, 13, 78, 26);
    c.blit(&k.numbers, d(s), 0, 9, 13, 90, 26);
    // Winamp has the sign in a digit cell of its own at x 36
    if k.has_minus {
        c.blit(&k.numbers, if minus { 99 } else { 90 }, 0, 9, 13, 36, 26);
    } else if minus {
        // the middle of the "2"
        c.blit(&k.numbers, 20, 6, 5, 1, 38, 32);
    }
}

/// Windowshade: just the title bar, with the song title and the time
fn main_shaded(c: &mut Canvas, k: &Skin, v: &View) {
    let (t, p) = (v.touch, v.p);
    c.blit(&k.titlebar, 27, if v.active { 29 } else { 42 }, 275, 14, 0, 0);
    // minimise, restore (the shade button) and close
    c.blit(&k.titlebar, if is_down(t, Btn::Minimize) { 9 } else { 0 }, 0, 9, 9, 244, 3);
    c.blit(&k.titlebar, if is_down(t, Btn::Shade) { 9 } else { 0 }, 27, 9, 9, 254, 3);
    c.blit(&k.titlebar, 18, if is_down(t, Btn::Close) { 9 } else { 0 }, 9, 9, 264, 3);
    let pos = p.position() as i64;
    let (m, sec) = if p.status == Status::Stopped { (0, 0) } else { ((pos / 60).min(99), pos % 60) };
    // the sprite has two black wells: the title (x 78..117) and the time (x 125..157, its colon is pre-drawn)
    for (i, ch) in format!("{:02}", m).chars().enumerate() {
        c.text(k, &ch.to_string(), 134 + 5 * i as i32, 4, 5, None);
    }
    for (i, ch) in format!("{:02}", sec).chars().enumerate() {
        c.text(k, &ch.to_string(), 147 + 5 * i as i32, 4, 5, None);
    }
    c.marquee(k, &p.display_title(), 79, 4, 38, v.marquee);
}

fn main(c: &mut Canvas, k: &Skin, v: &View) {
    if crate::ui::main_shaded() {
        return main_shaded(c, k, v);
    }
    let (st, t, p) = (v.st, v.touch, v.p);
    c.blit(&k.main, 0, 0, 275, 116, 0, 0);
    c.blit(&k.titlebar, 27, if v.active { 0 } else { 15 }, 275, 14, 0, 0);
    if is_down(t, Btn::Minimize) {
        c.blit(&k.titlebar, 9, 9, 9, 9, 244, 3);
    }
    if is_down(t, Btn::Shade) {
        c.blit(&k.titlebar, 9, 18, 9, 9, 254, 3);
    }
    if is_down(t, Btn::Close) {
        c.blit(&k.titlebar, 18, 9, 9, 9, 264, 3);
    }

    // play state and clock
    let sx = match p.status {
        Status::Playing => 0,
        Status::Paused => 9,
        Status::Stopped => 18,
    };
    c.blit(&k.playpaus, sx, 0, 9, 9, 24, 28);
    let pos = p.position();
    if p.status == Status::Stopped {
        clock(c, k, 0, false);
    } else if st.remaining {
        let left = p.duration().map(|d| (d - pos).max(0.0)).unwrap_or(0.0);
        clock(c, k, left.ceil() as i64, true);
    } else {
        clock(c, k, pos as i64, false);
    }

    // title, bitrate, sample rate, channels
    c.marquee(k, &p.display_title(), 111, 27, 154, v.marquee);
    let playing = p.status != Status::Stopped;
    let info = p.info.as_ref().filter(|_| playing);
    if let Some(m) = info {
        if m.bitrate > 0 {
            let b = format!("{:>3}", m.bitrate.min(999));
            c.text(k, &b, 111, 43, 15, None);
        }
        if m.rate > 0 {
            c.text(k, &format!("{:>2}", (m.rate / 1000).min(99)), 156, 43, 10, None);
        }
    }
    let ch = info.map(|m| m.channels).unwrap_or(0);
    c.blit(&k.monoster, 29, if ch == 1 { 0 } else { 12 }, 27, 12, 212, 41);
    c.blit(&k.monoster, 0, if ch >= 2 { 0 } else { 12 }, 29, 12, 239, 41);

    // spectrum / scope (ported from webamp's VisPainter)
    if playing {
        let push = crate::vis::push_down(st.doubled);
        let opt = p.vis.opt;
        match p.vis.mode {
            Mode::Bars => {
                for x in 0..WIDTH {
                    if x % 4 == 3 && !opt.thin {
                        continue;
                    }
                    let top = (HEIGHT - p.vis.bar[x]).max(0);
                    for row in top..HEIGHT {
                        let shade = match opt.style {
                            Style::Normal => row,
                            Style::Fire => row - top,
                            Style::Line => top,
                        };
                        let ci = (2 - push + shade).clamp(0, 23) as usize;
                        c.fill(24 + x as i32, 43 + row, 1, 1, k.vis[ci]);
                    }
                    let py = HEIGHT - p.vis.peak[x];
                    if opt.peaks && p.vis.peak[x] > 0 && (0..HEIGHT).contains(&py) {
                        c.fill(24 + x as i32, 43 + py, 1, 1, k.vis[23]);
                    }
                }
            }
            Mode::Scope => {
                for x in 0..WIDTH {
                    let (top, bottom, ci) = p.vis.scope[x];
                    for y in top..=bottom {
                        c.fill(24 + x as i32, 43 + y + push, 1, 1, k.vis[18 + ci]);
                    }
                }
            }
            Mode::Off => {}
        }
    }

    // volume and balance
    let frame = ((st.volume * 28.0).round() as i32 - 1).max(0);
    c.blit(&k.volume, 0, frame * 15, 68, 13, 107, 57);
    let tx = 107 + (st.volume * 54.0).round() as i32;
    c.blit(&k.volume, if dragging(t, Slider::Volume) { 0 } else { 15 }, 422, 14, 11, tx, 58);
    let frame = ((st.balance - 0.5).abs() * 2.0 * 27.0).floor() as i32;
    c.blit(&k.balance, 9, frame * 15, 38, 13, 177, 57);
    let tx = 177 + (st.balance * 24.0).round() as i32;
    c.blit(&k.balance, if dragging(t, Slider::Balance) { 0 } else { 15 }, 422, 14, 11, tx, 58);

    // EQ / PL toggles
    for (b, sx, x, on) in [(Btn::EqToggle, 0, 219, st.eq_visible), (Btn::PlToggle, 23, 242, st.pl_visible)] {
        let sx = if is_down(t, b) { sx + 46 } else { sx };
        c.blit(&k.shufrep, sx, if on { 73 } else { 61 }, 23, 12, x, 58);
    }

    // seek bar (hidden while stopped, like Winamp)
    if playing {
        c.blit(&k.posbar, 0, 0, 248, 10, 16, 72);
        let tx = 16 + (st.seek * 219.0).round() as i32;
        c.blit(&k.posbar, if dragging(t, Slider::Seek) { 278 } else { 248 }, 0, 29, 10, tx, 72);
    }

    // transport
    for (b, sx, x, w) in [
        (Btn::Prev, 0, 16, 23),
        (Btn::Play, 23, 39, 23),
        (Btn::Pause, 46, 62, 23),
        (Btn::Stop, 69, 85, 23),
        (Btn::Next, 92, 108, 22),
    ] {
        c.blit(&k.cbuttons, sx, if is_down(t, b) { 18 } else { 0 }, w, 18, x, 88);
    }
    c.blit(&k.cbuttons, 114, if is_down(t, Btn::Eject) { 16 } else { 0 }, 22, 16, 136, 89);

    // shuffle / repeat
    let row = |on: bool, down: bool| match (on, down) {
        (false, false) => 0,
        (false, true) => 15,
        (true, false) => 30,
        (true, true) => 45,
    };
    c.blit(&k.shufrep, 28, row(p.shuffle, is_down(t, Btn::Shuffle)), 47, 15, 164, 89);
    c.blit(&k.shufrep, 0, row(p.repeat, is_down(t, Btn::Repeat)), 28, 15, 210, 89);
}

fn equalizer(c: &mut Canvas, k: &Skin, v: &View) {
    let (st, t) = (v.st, v.touch);
    c.blit(&k.eqmain, 0, 0, 275, 116, 0, 0);
    c.blit(&k.eqmain, 0, if v.active { 134 } else { 149 }, 275, 14, 0, 0);
    if is_down(t, Btn::Close) {
        c.blit(&k.eqmain, 0, 116, 9, 9, 264, 3);
    }

    let pick = |on: bool, down: bool, base: i32| match (on, down) {
        (false, false) => base,
        (true, false) => base + 59,
        (false, true) => base + 118,
        (true, true) => base + 177,
    };
    c.blit(&k.eqmain, pick(st.eq_on, is_down(t, Btn::EqOn), 10), 119, 26, 12, 14, 18);
    c.blit(&k.eqmain, pick(st.eq_auto, is_down(t, Btn::EqAuto), 36), 119, 32, 12, 39, 18);
    c.blit(&k.eqmain, 224, if is_down(t, Btn::EqPresets) { 176 } else { 164 }, 44, 12, 217, 18);

    // response graph
    c.blit(&k.eqmain, 0, 294, 113, 19, 86, 17);
    let pre_y = ((1.0 - st.eq[0]) * 18.0).round() as i32;
    c.blit(&k.eqmain, 0, 314, 113, 1, 86, 17 + pre_y);
    // curve: a spline through the ten bands, 12 px apart (webamp's EqGraph)
    let xs: Vec<f32> = (0..10).map(|i| i as f32 * 12.0).collect();
    let ys: Vec<f32> = (0..10).map(|i| (1.0 - st.eq[i + 1]) * 18.0).collect();
    let all = crate::spline::spline(&xs, &ys);
    let mut last = ys[0].round() as i32;
    for (x, v) in all.iter().enumerate() {
        let y = (v.round() as i32).clamp(0, 18);
        let top = y.min(last);
        for yy in top..top + 1 + (last - y).abs() {
            c.fill(86 + 2 + x as i32, 17 + yy, 1, 1, k.eqmain.get(115, 294 + yy.min(18)));
        }
        last = y;
    }

    // sliders
    for (i, (s, r)) in crate::ui::sliders(Kind::Equalizer).into_iter().enumerate() {
        let val = st.eq[i];
        let frame = (val * 27.0).round() as i32;
        c.blit(&k.eqmain, 13 + (frame % 14) * 15, 164 + (frame / 14) * 65, 14, 63, r.x, r.y);
        let ty = r.y + ((1.0 - val) * 52.0).round() as i32;
        c.blit(&k.eqmain, 0, if dragging(t, s) { 176 } else { 164 }, 11, 11, r.x + 1, ty);
    }

}

fn mmss(s: f64) -> String {
    let s = s as i64;
    format!("{}:{:02}", s / 60, s % 60)
}

fn playlist(c: &mut Canvas, k: &Skin, v: &View) {
    let (w, h) = Kind::Playlist.size();
    let (t, p) = (v.touch, v.p);
    let y = if v.active { 0 } else { 21 };
    let pe = &k.pledit;

    // frame: tiled top, title, corners, sides, bottom
    let mut x = 0;
    while x < w {
        c.blit(pe, 127, y, 25, 20, x, 0);
        x += 25;
    }
    c.blit(pe, 26, y, 100, 20, (w - 100) / 2, 0);
    c.blit(pe, 0, y, 25, 20, 0, 0);
    c.blit(pe, 153, y, 25, 20, w - 25, 0);
    let mut yy = 20;
    while yy < h - 38 {
        let th = 29.min(h - 38 - yy);
        c.blit(pe, 0, 42, 12, th, 0, yy);
        c.blit(pe, 31, 42, 20, th, w - 20, yy);
        yy += 29;
    }
    let mut bx = 125;
    while bx < w - 150 {
        c.blit(pe, 179, 0, 25, 38, bx, h - 38);
        bx += 25;
    }
    c.blit(pe, 0, 72, 125, 38, 0, h - 38);
    c.blit(pe, 126, 72, 150, 38, w - 150, h - 38);

    // list
    c.fill(12, 20, w - 32, h - 58, k.pl_normal_bg);
    let list = &p.pl;
    let rh = crate::ui::pl_row_height();
    for r in 0..rows() {
        let i = list.scroll + r;
        let Some(e) = list.entries.get(i) else { break };
        let ry = 20 + r as i32 * rh;
        if list.selected.contains(&i) {
            c.fill(12, ry, w - 32, rh, k.pl_selected_bg);
        }
        let color = if list.current == Some(i) { k.pl_current } else { k.pl_normal };
        // a song that could not be played is half faded
        let bg = if list.selected.contains(&i) { k.pl_selected_bg } else { k.pl_normal_bg };
        let color = if e.failed { ((color >> 1) & 0x7f7f7f) + ((bg >> 1) & 0x7f7f7f) } else { color };
        let time = e.secs().map(mmss).unwrap_or_default();
        let name = if v.numbers { format!("{}. {}", i + 1, e.title()) } else { e.title() };
        if let Some(f) = v.font {
            let mut f = f.borrow_mut();
            let z = c.zoom() as f32;
            let px = crate::ui::pl_font() as f32 * z;
            // baseline: 7 of 9 pixels down at the classic size
            let base = (ry as f32 + rh as f32 * 7.0 / 9.0) * z;
            let tw = f.width(&time, px);
            let right = (w - 20 - 4) as f32 * z;
            c.ttf(&mut f, &name, 15.0 * z, base, px, color, right - tw - 6.0 * z);
            c.ttf(&mut f, &time, right - tw, base, px, color, right + 1.0);
        } else {
            let tw = time.chars().count() as i32 * 5;
            c.text(k, &name, 15, ry + (rh - 5) / 2, w - 32 - 6 - tw - 4, Some(color));
            c.text(k, &time, w - 20 - 4 - tw, ry + (rh - 5) / 2, tw, Some(color));
        }
    }

    if is_down(t, Btn::Close) {
        c.blit(pe, 52, 42, 9, 9, w - 11, 3);
    }
    // scroll handle
    let max = list.entries.len().saturating_sub(rows());
    let frac = if max == 0 { 0.0 } else { list.scroll as f32 / max as f32 };
    let travel = h - 58 - 18;
    let hy = 20 + (frac * travel as f32).round() as i32;
    c.blit(pe, if dragging(t, Slider::PlScroll) { 61 } else { 52 }, 53, 8, 18, w - 15, hy);

    // totals (webamp: left 7, top 10 in the bottom-right corner) and the little clock (left 66, top 23)
    let sel = list.selected_secs();
    let line = format!("{}/{}", mmss(sel), mmss(list.total_secs()));
    c.text(k, &line, w - 150 + 7, h - 38 + 10, 70, None);
    if p.status != Status::Stopped {
        let pos = p.position() as i64;
        let (m, sec) = (pos / 60, pos % 60);
        let ms = if m >= 10 { format!("{m}") } else { format!("{m}") };
        let mw = ms.len() as i32 * 5;
        // the skin draws the colon itself
        c.text(k, &ms, w - 150 + 66 + 15 - mw, h - 38 + 23, 10, None);
        c.text(k, &format!("{sec:02}"), w - 150 + 66 + 20, h - 38 + 23, 10, None);
    }
    for (b, r) in crate::ui::buttons(Kind::Playlist).into_iter().filter(|(b, _)| {
        matches!(b, Btn::PlAdd | Btn::PlRem | Btn::PlSel | Btn::PlMisc | Btn::PlList | Btn::Prev | Btn::Play | Btn::Pause | Btn::Stop | Btn::Next | Btn::Eject)
    }) {
        if is_down(t, b) {
            c.darken(r.x, r.y, r.w, r.h);
        }
    }

    // pop-up menu
    if let Some((menu, hover)) = v.menu {
        let r = menu.rect();
        for (i, (_, sx, sy)) in menu.items().into_iter().enumerate() {
            let sel = if hover == Some(i) { 23 } else { 0 };
            c.blit(pe, sx + sel, sy, 22, 18, r.x, r.y + i as i32 * 18);
        }
    }
}
