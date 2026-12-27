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
    /// `numbers` also has a blank and a minus sign (nums_ex.bmp)
    pub has_minus: bool,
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
    pub pl_selected_bg: u32,
    /// viscolor.txt: 24 colours for the spectrum and scope
    pub vis: [u32; 24],
}

/// Skins that ship with the app
pub const BUILTIN: &[(&str, &[u8])] = &[
    ("Green Dimension V2", include_bytes!("../assets/skins/Green-Dimension-V2.wsz")),
    ("Mac OS X Aqua", include_bytes!("../assets/skins/MacOSXAqua1-5.wsz")),
    ("Skinner Atlas", include_bytes!("../assets/skins/Skinner_Atlas.wsz")),
    ("Topaz Amp", include_bytes!("../assets/skins/TopazAmp1-2.wsz")),
    ("Vizor", include_bytes!("../assets/skins/Vizor1-01.wsz")),
    ("XMMS Turquoise", include_bytes!("../assets/skins/XMMS-Turquoise.wsz")),
    ("Zaxon Remake", include_bytes!("../assets/skins/ZaxonRemake1-0.wsz")),
];

fn parse_color(v: &str) -> Option<u32> {
    u32::from_str_radix(v.trim().trim_start_matches('#'), 16).ok()
}

fn read_zip(wsz: &[u8]) -> HashMap<String, Vec<u8>> {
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
    files
}

impl Skin {
    /// Loads a skin. Whatever the skin does not provide comes from the built-in classic one.
    pub fn load(user: Option<&[u8]>) -> Skin {
        let mut files = read_zip(include_bytes!("../assets/mormiamp-default.wsz"));
        if let Some(u) = user {
            files.extend(read_zip(u));
        }
        let sheet = |name: &str| files.get(name).map(|b| Sheet::decode(b)).unwrap_or_else(Sheet::empty);

        let (mut normal, mut current, mut bg, mut sel) = (0x00ff00, 0xffffff, 0x000000, 0x0000ff);
        if let Some(txt) = files.get("pledit.txt") {
            for line in String::from_utf8_lossy(txt).lines() {
                if let Some((k, v)) = line.split_once('=') {
                    let target = match k.trim().to_ascii_lowercase().as_str() {
                        "normal" => &mut normal,
                        "current" => &mut current,
                        "normalbg" => &mut bg,
                        "selectedbg" => &mut sel,
                        _ => continue,
                    };
                    if let Some(c) = parse_color(v) {
                        *target = c;
                    }
                }
            }
        }

        let mut vis = [0u32; 24];
        if let Some(txt) = files.get("viscolor.txt") {
            let mut i = 0;
            for line in String::from_utf8_lossy(txt).lines() {
                let nums: Vec<u32> = line.split("//").next().unwrap_or("").split(',').filter_map(|v| v.trim().parse().ok()).collect();
                if nums.len() >= 3 && i < 24 {
                    vis[i] = nums[0] << 16 | nums[1] << 8 | nums[2];
                    i += 1;
                }
            }
        }

        // like Winamp: nums_ex.bmp wins over numbers.bmp
        let nums_ex = files.get("nums_ex.bmp").map(|b| Sheet::decode(b)).filter(|s| s.w >= 108 && s.h >= 13);

        Skin {
            main: sheet("main.bmp"),
            cbuttons: sheet("cbuttons.bmp"),
            titlebar: sheet("titlebar.bmp"),
            shufrep: sheet("shufrep.bmp"),
            has_minus: nums_ex.is_some(),
            numbers: nums_ex.unwrap_or_else(|| sheet("numbers.bmp")),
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
            pl_selected_bg: sel,
            vis,
        }
    }
}
