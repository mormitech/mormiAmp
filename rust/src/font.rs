//! System UI font for text the skin's bitmap font cannot show (accents, dialogs).
//! Winamp itself draws the playlist in the system font, so this is the same idea.

use std::{collections::HashMap, fs};

use fontdue::{Font as Inner, FontSettings, Metrics};

pub struct Font {
    inner: Inner,
    cache: HashMap<(char, u32), (Metrics, Vec<u8>)>,
}

const CANDIDATES: &[&str] = &[
    // macOS
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/Library/Fonts/Arial.ttf",
    "/System/Library/Fonts/Helvetica.ttc",
    // Windows
    "C:\\Windows\\Fonts\\arial.ttf",
    "C:\\Windows\\Fonts\\segoeui.ttf",
    // Linux
    "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/liberation/LiberationSans-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
];

impl Font {
    pub fn load() -> Option<Font> {
        for p in CANDIDATES {
            if let Ok(bytes) = fs::read(p) {
                if let Ok(inner) = Inner::from_bytes(bytes, FontSettings::default()) {
                    return Some(Font { inner, cache: HashMap::new() });
                }
            }
        }
        None
    }

    pub fn glyph(&mut self, c: char, px: f32) -> &(Metrics, Vec<u8>) {
        let key = (c, (px * 4.0) as u32);
        let inner = &self.inner;
        self.cache.entry(key).or_insert_with(|| inner.rasterize(c, px))
    }

    pub fn width(&mut self, s: &str, px: f32) -> f32 {
        s.chars().map(|c| self.glyph(c, px).0.advance_width).sum()
    }
}
