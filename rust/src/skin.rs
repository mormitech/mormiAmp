//! Loads a classic Winamp skin (.wsz = zip of BMP sprite sheets) into memory.

use std::{collections::HashMap, io::{Cursor, Read}};

pub struct Sheet {
    pub w: i32,
    pub h: i32,
    px: Vec<u32>,
}

impl Sheet {
    fn empty() -> Self {
        Sheet { w: 1, h: 1, px: vec![0] }
    }

    fn decode(bytes: &[u8]) -> Self {
        match image::load_from_memory_with_format(bytes, image::ImageFormat::Bmp) {
            Ok(img) => {
                let rgb = img.to_rgb8();
                let (w, h) = rgb.dimensions();
                let px = rgb
                    .pixels()
                    .map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32)
                    .collect();
                Sheet { w: w as i32, h: h as i32, px }
            }
            Err(_) => Sheet::empty(),
        }
    }

    pub fn get(&self, x: i32, y: i32) -> u32 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            0
        } else {
            self.px[(y * self.w + x) as usize]
        }
    }
}

pub struct Skin {
    pub main: Sheet,
    pub cbuttons: Sheet,
    pub titlebar: Sheet,
    pub shufrep: Sheet,
    pub numbers: Sheet,
    pub text: Sheet,
    pub posbar: Sheet,
    pub volume: Sheet,
    pub balance: Sheet,
    pub monoster: Sheet,
    pub playpaus: Sheet,
    pub eqmain: Sheet,
    pub pledit: Sheet,
    /// Playlist colours from pledit.txt (0xRRGGBB)
    pub pl_normal: u32,
    pub pl_current: u32,
    pub pl_normal_bg: u32,
}

fn parse_color(v: &str) -> Option<u32> {
    u32::from_str_radix(v.trim().trim_start_matches('#'), 16).ok()
}

impl Skin {
    pub fn load(wsz: &[u8]) -> Skin {
        let mut files: HashMap<String, Vec<u8>> = HashMap::new();
        if let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(wsz)) {
            for i in 0..zip.len() {
                if let Ok(mut f) = zip.by_index(i) {
                    let name = f.name().rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
                    let mut data = Vec::new();
                    if f.read_to_end(&mut data).is_ok() {
                        files.insert(name, data);
                    }
                }
            }
        }
        let sheet = |name: &str| files.get(name).map(|b| Sheet::decode(b)).unwrap_or_else(Sheet::empty);

        let (mut normal, mut current, mut bg) = (0x00ff00, 0xffffff, 0x000000);
        if let Some(txt) = files.get("pledit.txt") {
            for line in String::from_utf8_lossy(txt).lines() {
                if let Some((k, v)) = line.split_once('=') {
                    let target = match k.trim().to_ascii_lowercase().as_str() {
                        "normal" => &mut normal,
                        "current" => &mut current,
                        "normalbg" => &mut bg,
                        _ => continue,
                    };
                    if let Some(c) = parse_color(v) {
                        *target = c;
                    }
                }
            }
        }

        Skin {
            main: sheet("main.bmp"),
            cbuttons: sheet("cbuttons.bmp"),
            titlebar: sheet("titlebar.bmp"),
            shufrep: sheet("shufrep.bmp"),
            numbers: sheet("numbers.bmp"),
            text: sheet("text.bmp"),
            posbar: sheet("posbar.bmp"),
            volume: sheet("volume.bmp"),
            balance: sheet("balance.bmp"),
            monoster: sheet("monoster.bmp"),
            playpaus: sheet("playpaus.bmp"),
            eqmain: sheet("eqmain.bmp"),
            pledit: sheet("pledit.bmp"),
            pl_normal: normal,
            pl_current: current,
            pl_normal_bg: bg,
        }
    }
}
