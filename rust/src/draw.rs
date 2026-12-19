//! Draws the three windows from the skin's sprite sheets.

use crate::{
    skin::{Sheet, Skin},
    ui::{Btn, Kind, State, Touch, Slider},
};

pub struct Canvas<'a> {
    buf: &'a mut [u32],
    w: i32,
    h: i32,
    /// device pixels per skin pixel
    zoom: f64,
}

fn glyph(ch: char) -> Option<(i32, i32)> {
    let c = ch.to_ascii_lowercase();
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
        Canvas { buf, w: w as i32, h: h as i32, zoom }
    }

    fn d(&self, v: i32) -> i32 {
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
            for px in x0.max(0)..x1.min(self.w) {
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

    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u32) {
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

pub fn draw(kind: Kind, c: &mut Canvas, k: &Skin, st: &State, t: &Touch, active: bool) {
    match kind {
        Kind::Main => main(c, k, st, t, active),
        Kind::Equalizer => equalizer(c, k, st, t, active),
        Kind::Playlist => playlist(c, k, t, active),
    }
}

fn main(c: &mut Canvas, k: &Skin, st: &State, t: &Touch, active: bool) {
    c.blit(&k.main, 0, 0, 275, 116, 0, 0);
    c.blit(&k.titlebar, 27, if active { 0 } else { 15 }, 275, 14, 0, 0);
    if is_down(t, Btn::Minimize) {
        c.blit(&k.titlebar, 9, 9, 9, 9, 244, 3);
    }
    if is_down(t, Btn::Shade) {
        c.blit(&k.titlebar, 9, 18, 9, 9, 254, 3);
    }
    if is_down(t, Btn::Close) {
        c.blit(&k.titlebar, 18, 9, 9, 9, 264, 3);
    }

    // stopped indicator, 00:00
    c.blit(&k.playpaus, 18, 0, 9, 9, 24, 28);
    for x in [48, 60, 78, 90] {
        c.blit(&k.numbers, 0, 0, 9, 13, x, 26);
    }

    c.text(k, "1. DJ Mike Llama - Llama Whippin' Intro (0:05)", 111, 24, 154, None);
    c.text(k, "128", 111, 43, 15, None);
    c.text(k, "44", 156, 43, 10, None);
    c.blit(&k.monoster, 0, 0, 29, 12, 239, 41);
    c.blit(&k.monoster, 29, 12, 27, 12, 212, 41);

    // volume and balance
    let frame = (st.volume * 27.0).round() as i32;
    c.blit(&k.volume, 0, frame * 15, 68, 13, 107, 57);
    let tx = 107 + (st.volume * 54.0).round() as i32;
    c.blit(&k.volume, if dragging(t, Slider::Volume) { 0 } else { 15 }, 422, 14, 11, tx, 58);
    let frame = ((st.balance - 0.5).abs() * 2.0 * 27.0).round() as i32;
    c.blit(&k.balance, 9, frame * 15, 38, 13, 177, 57);
    let tx = 177 + (st.balance * 24.0).round() as i32;
    c.blit(&k.balance, if dragging(t, Slider::Balance) { 0 } else { 15 }, 422, 14, 11, tx, 58);

    // EQ / PL toggles
    for (b, sx, x, on) in [(Btn::EqToggle, 0, 219, st.eq_visible), (Btn::PlToggle, 23, 242, st.pl_visible)] {
        let sx = if is_down(t, b) { sx + 46 } else { sx };
        c.blit(&k.shufrep, sx, if on { 73 } else { 61 }, 23, 12, x, 58);
    }

    // seek bar
    c.blit(&k.posbar, 0, 0, 248, 10, 16, 72);
    let tx = 16 + (st.seek * 219.0).round() as i32;
    c.blit(&k.posbar, if dragging(t, Slider::Seek) { 278 } else { 248 }, 0, 29, 10, tx, 72);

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
    c.blit(&k.shufrep, 28, row(st.shuffle, is_down(t, Btn::Shuffle)), 47, 15, 164, 89);
    c.blit(&k.shufrep, 0, row(st.repeat, is_down(t, Btn::Repeat)), 28, 15, 210, 89);
}

fn equalizer(c: &mut Canvas, k: &Skin, st: &State, t: &Touch, active: bool) {
    c.blit(&k.eqmain, 0, 0, 275, 116, 0, 0);
    c.blit(&k.eqmain, 0, if active { 134 } else { 149 }, 275, 14, 0, 0);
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
    for xx in 0..113 {
        let pos = xx as f32 / 112.0 * 9.0;
        let i = (pos.floor() as usize).min(8);
        let f = pos - i as f32;
        let v = st.eq[1 + i] * (1.0 - f) + st.eq[2 + i] * f;
        let y = ((1.0 - v) * 18.0).round() as i32;
        let color = k.eqmain.get(115, 294 + y);
        c.fill(86 + xx, 17 + y, 1, 1, color);
    }

    // sliders
    for (i, (s, r)) in crate::ui::sliders(Kind::Equalizer).into_iter().enumerate() {
        let v = st.eq[i];
        let frame = (v * 27.0).round() as i32;
        c.blit(&k.eqmain, 13 + (frame % 14) * 15, 164 + (frame / 14) * 65, 14, 63, r.x, r.y);
        let ty = r.y + ((1.0 - v) * 52.0).round() as i32;
        c.blit(&k.eqmain, 0, if dragging(t, s) { 176 } else { 164 }, 11, 11, r.x + 1, ty);
    }
}

fn playlist(c: &mut Canvas, k: &Skin, t: &Touch, active: bool) {
    let (w, h) = Kind::Playlist.size();
    let y = if active { 0 } else { 21 };
    let p = &k.pledit;

    // frame: tiled top, title, corners, sides, bottom
    let mut x = 0;
    while x < w {
        c.blit(p, 127, y, 25, 20, x, 0);
        x += 25;
    }
    c.blit(p, 26, y, 100, 20, (w - 100) / 2, 0);
    c.blit(p, 0, y, 25, 20, 0, 0);
    c.blit(p, 153, y, 25, 20, w - 25, 0);
    let mut yy = 20;
    while yy < h - 38 {
        let th = 29.min(h - 38 - yy);
        c.blit(p, 0, 42, 12, th, 0, yy);
        c.blit(p, 31, 42, 20, th, w - 20, yy);
        yy += 29;
    }
    c.blit(p, 0, 72, 125, 38, 0, h - 38);
    c.blit(p, 126, 72, 150, 38, w - 150, h - 38);

    // list
    c.fill(12, 20, w - 32, h - 58, k.pl_normal_bg);
    let rows = [
        ("1. DJ Mike Llama - Llama Whippin' Intro", "0:05"),
        ("2. Some Artist - Some Song", "3:53"),
        ("3. Another Artist - Another Song", "4:12"),
    ];
    for (i, (name, time)) in rows.iter().enumerate() {
        let ry = 23 + i as i32 * 9;
        let color = if i == 0 { k.pl_current } else { k.pl_normal };
        c.text(k, name, 15, ry, w - 32 - 40, Some(color));
        c.text(k, time, w - 20 - 4 - 20, ry, 20, Some(color));
    }

    if is_down(t, Btn::Close) {
        c.blit(p, 52, 42, 9, 9, w - 11, 3);
    }
    let down = is_down(t, Btn::PlScroll);
    c.blit(p, if down { 61 } else { 52 }, 53, 8, 18, w - 15, 22);

    // total time and the little time display
    c.text(k, "0:00/3:58", w - 150 + 11, h - 38 + 10, 60, Some(k.pl_normal));
    for (b, (bx, by, bw, bh)) in crate::ui::buttons(Kind::Playlist)
        .into_iter()
        .filter(|(b, _)| matches!(b, Btn::PlAdd | Btn::PlRem | Btn::PlSel | Btn::PlMisc | Btn::PlList))
        .map(|(b, r)| (b, (r.x, r.y, r.w, r.h)))
    {
        if is_down(t, b) {
            c.darken(bx, by, bw, bh);
        }
    }
}
