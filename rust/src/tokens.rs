//! Tokens for MCP clients outside the local network: what each may do and until when.
//! They are kept in the settings folder, one per line: secret, permissions, last valid second.

use std::{
    fs,
    io::{self, Write},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

use crate::config;

const DAY: u64 = 24 * 60 * 60;

/// Permissions, combined as bits. Looking (status, playlist, tags) comes with every token.
pub const PLAYBACK: u8 = 1;
pub const PLAYLIST: u8 = 2;
pub const TAGS: u8 = 4;
pub const APP: u8 = 8;
pub const ALL: u8 = PLAYBACK | PLAYLIST | TAGS | APP;

/// Bit, name, and what it means in Preferences
pub const SCOPES: [(u8, &str, &str); 4] = [
    (PLAYBACK, "playback", "Control playback and sound"),
    (PLAYLIST, "playlist", "Open files, change and save the playlist"),
    (TAGS, "tags", "Edit the tags in song files"),
    (APP, "app", "Change windows and skins, read the log, quit"),
];

/// How long a new token can be valid, in days
pub const LIFETIMES: [(Option<u64>, &str); 6] =
    [(Some(1), "1 day"), (Some(7), "7 days"), (Some(30), "30 days"), (Some(90), "90 days"), (Some(365), "1 year"), (None, "Forever")];

#[derive(Clone, PartialEq, Debug)]
pub struct Token {
    pub secret: String,
    pub scopes: u8,
    /// last valid second (Unix time); None is forever
    pub until: Option<u64>,
}

/// A token being put together in Preferences
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Form {
    pub scopes: u8,
    /// index into `LIFETIMES`
    pub life: usize,
}

impl Default for Form {
    fn default() -> Form {
        Form { scopes: PLAYBACK | PLAYLIST, life: 2 }
    }
}

impl Form {
    pub fn until(&self, now: u64) -> Option<u64> {
        // to the end of that day, so that the date shown is a whole one
        LIFETIMES[self.life].0.map(|days| (now / DAY + days + 1) * DAY - 1)
    }

    pub fn create(&self) -> Option<Token> {
        let mut bytes = [0u8; 16];
        getrandom::getrandom(&mut bytes).ok()?;
        let secret = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Some(Token { secret, scopes: self.scopes, until: self.until(now()) })
    }
}

impl Token {
    pub fn valid(&self, now: u64) -> bool {
        self.until.map_or(true, |u| now <= u)
    }

    /// For the list in Preferences: which one it is and until when, and what it may do
    pub fn describe(&self, now: u64) -> (String, String) {
        let s = &self.secret;
        let until = match self.until {
            None => "forever".to_string(),
            Some(u) if now > u => format!("expired {}", date(u)),
            Some(u) => format!("until {}", date(u)),
        };
        (format!("{}...{}, {until}", &s[..4], &s[s.len() - 4..]), scope_names(self.scopes))
    }
}

fn scope_names(scopes: u8) -> String {
    match scopes {
        ALL => "Everything".into(),
        0 => "Only looking".into(),
        _ => {
            let names: Vec<&str> = SCOPES.iter().filter(|s| scopes & s.0 != 0).map(|s| s.1).collect();
            let list = names.join(", ");
            list[..1].to_uppercase() + &list[1..]
        }
    }
}

pub fn now() -> u64 {
    // a clock before 1970 is broken: count everything as expired
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(u64::MAX, |d| d.as_secs())
}

/// The day of a Unix time in UTC, as 2026-12-31
pub fn date(secs: u64) -> String {
    let mut days = secs / DAY;
    let leap = |y: u64| (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let mut year = 1970;
    while days >= 365 + leap(year) as u64 {
        days -= 365 + leap(year) as u64;
        year += 1;
    }
    let mut month = 1;
    for len in [31, 28 + leap(year) as u64, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < len {
            break;
        }
        days -= len;
        month += 1;
    }
    format!("{year}-{month:02}-{:02}", days + 1)
}

// --- the file ---

fn path() -> Option<PathBuf> {
    Some(config::dir()?.join("mcp-tokens.txt"))
}

fn format(tokens: &[Token]) -> String {
    let line = |t: &Token| {
        let scopes: Vec<&str> = SCOPES.iter().filter(|s| t.scopes & s.0 != 0).map(|s| s.1).collect();
        let scopes = if scopes.is_empty() { "look".to_string() } else { scopes.join(",") };
        format!("{} {scopes} {}\n", t.secret, t.until.map_or("forever".to_string(), |u| u.to_string()))
    };
    tokens.iter().map(line).collect()
}

/// A line that is not understood completely is no token
fn parse(text: &str) -> Vec<Token> {
    let line = |l: &str| {
        let parts: Vec<&str> = l.split_whitespace().collect();
        let &[secret, scopes, until] = parts.as_slice() else { return None };
        if secret.len() < 32 || !secret.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return None;
        }
        let mut bits = 0;
        for name in scopes.split(',').filter(|n| *n != "look") {
            bits |= SCOPES.iter().find(|s| s.1 == name)?.0;
        }
        let until = if until == "forever" { None } else { Some(until.parse().ok()?) };
        Some(Token { secret: secret.into(), scopes: bits, until })
    };
    text.lines().filter_map(line).collect()
}

pub fn load() -> Vec<Token> {
    path().and_then(|p| fs::read_to_string(p).ok()).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(tokens: &[Token]) -> io::Result<()> {
    let path = path().ok_or(io::ErrorKind::NotFound)?;
    if let Some(d) = path.parent() {
        fs::create_dir_all(d)?;
    }
    // a new file each time, readable only by this user from the start
    let tmp = path.with_extension("tmp");
    let _ = fs::remove_file(&tmp);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&tmp)?.write_all(format(tokens).as_bytes())?;
    fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        for (secs, day) in [(0, "1970-01-01"), (951_782_400, "2000-02-29"), (951_868_800, "2000-03-01"), (1_798_156_800, "2026-12-25"), (1_798_761_599, "2026-12-31"), (1_798_761_600, "2027-01-01")] {
            assert_eq!(date(secs), day);
        }
    }

    #[test]
    fn expiry() {
        let noon = 1_798_200_000; // 2026-12-25
        let form = |life| Form { life, ..Form::default() };
        assert_eq!(form(0).until(noon).map(date).unwrap(), "2026-12-26");
        assert_eq!(form(2).until(noon).map(date).unwrap(), "2027-01-24");
        assert_eq!(form(LIFETIMES.len() - 1).until(noon), None);
        let t = Token { secret: "0".repeat(32), scopes: ALL, until: Some(noon) };
        assert!(t.valid(noon) && !t.valid(noon + 1));
        assert!(t.describe(noon + 1).0.ends_with("expired 2026-12-25"));
        assert!(Token { until: None, ..t }.valid(u64::MAX));
    }

    #[test]
    fn the_file_keeps_every_kind_of_token() {
        let mut all = Vec::new();
        for scopes in 0..=ALL {
            for until in [None, Some(5)] {
                all.push(Token { until, ..Form { scopes, life: 0 }.create().unwrap() });
            }
        }
        assert_eq!(parse(&format(&all)), all);
        assert_ne!(all[0].secret, all[1].secret);
    }

    #[test]
    fn damaged_lines_open_nothing() {
        let s = "0".repeat(32);
        for l in [s.clone(), format!("{s} playback"), format!("{s} everything forever"), format!("{s} playback soon"), "short playback forever".into(), format!("{s} playback forever x")] {
            assert!(parse(&l).is_empty(), "{l}");
        }
    }
}
