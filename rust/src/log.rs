//! What mormiAmp did and what went wrong: one text file per day in the `logs` folder next to the settings.
//! The MCP tool `get_log` reads them, so they also tell about a mormiAmp that is no longer running.
//!
//! A line is `time process severity message`. Only the player writes (`start`); in tests and in
//! `mormiamp mcp` the calls do nothing. Never log tokens or addresses with a user name in them.

use std::{
    collections::VecDeque,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use chrono::{DateTime, Days, FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone};
use serde_json::{json, Value};

use crate::{config, updater};

/// How many days of logs are kept, today included
pub const DAYS: u64 = 14;
/// A day's file that gets this big is set aside once, so that the newest lines are always there
const MAX_SIZE: u64 = 10 * 1024 * 1024;
const MAX_MESSAGE: usize = 1000;
/// The same message again within this time is only counted
const REPEAT: Duration = Duration::from_secs(60);
const STARTED: &str = "Started: mormiAmp ";
const CLOSED: &str = "Closed";
const TIME: &str = "%Y-%m-%dT%H:%M:%S%.3f%:z";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Severity {
    Debug,
    Info,
    Warning,
    Error,
}

pub const SEVERITIES: [&str; 4] = ["debug", "info", "warning", "error"];

impl Severity {
    fn name(self) -> &'static str {
        SEVERITIES[self as usize]
    }

    fn parse(s: &str) -> Option<Severity> {
        [Severity::Debug, Severity::Info, Severity::Warning, Severity::Error].into_iter().find(|x| x.name() == s)
    }
}

// --- writing ---

struct Log {
    dir: PathBuf,
    file: Option<(NaiveDate, File, u64)>,
    last: Option<(Severity, String, Instant)>,
    repeats: usize,
}

static LOG: OnceLock<Mutex<Log>> = OnceLock::new();

pub fn dir() -> Option<PathBuf> {
    Some(config::dir()?.join("logs"))
}

/// Turns the log on, for crashes too
pub fn start() {
    let Some(dir) = dir() else { return };
    let _ = LOG.set(Mutex::new(Log::new(dir)));
    info(format!("{STARTED}{} on {} {}", updater::VERSION, std::env::consts::OS, std::env::consts::ARCH));
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| {
        let what = p.payload().downcast_ref::<&str>().map(|s| s.to_string()).or(p.payload().downcast_ref::<String>().cloned());
        let at = p.location().map(|l| format!(" at {}:{}", l.file(), l.line())).unwrap_or_default();
        error(format!("Crash (panic){at}: {}", what.unwrap_or_default()));
        before(p);
    }));
}

pub fn closed() {
    info(CLOSED);
}

pub fn debug(m: impl Into<String>) {
    write(Severity::Debug, m.into());
}

pub fn info(m: impl Into<String>) {
    write(Severity::Info, m.into());
}

pub fn warning(m: impl Into<String>) {
    write(Severity::Warning, m.into());
}

pub fn error(m: impl Into<String>) {
    write(Severity::Error, m.into());
}

fn write(s: Severity, m: String) {
    if let Some(l) = LOG.get() {
        // a panic elsewhere must not end the log
        l.lock().unwrap_or_else(|e| e.into_inner()).add(s, m);
    }
}

/// One line, whatever the text came from
fn one_line(m: &str) -> String {
    let mut out: String = m.chars().take(MAX_MESSAGE).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if m.chars().nth(MAX_MESSAGE).is_some() {
        out.push_str("...");
    }
    out
}

impl Log {
    fn new(dir: PathBuf) -> Log {
        Log { dir, file: None, last: None, repeats: 0 }
    }

    fn add(&mut self, s: Severity, m: String) {
        let m = one_line(&m);
        if self.last.as_ref().is_some_and(|(ls, lm, at)| *ls == s && *lm == m && at.elapsed() < REPEAT) {
            self.repeats += 1;
            return;
        }
        self.write_repeats();
        self.line(s, &m);
        self.last = Some((s, m, Instant::now()));
    }

    fn write_repeats(&mut self) {
        let n = std::mem::take(&mut self.repeats);
        if let (true, Some((s, m, _))) = (n > 0, self.last.take()) {
            self.line(s, &format!("{m} (again, {n} more times)"));
        }
    }

    fn line(&mut self, s: Severity, m: &str) {
        let now = Local::now();
        let day = now.date_naive();
        if self.file.as_ref().map_or(true, |f| f.0 != day || f.2 >= MAX_SIZE) {
            self.file = self.open(day);
        }
        if let Some((_, f, size)) = &mut self.file {
            let line = format!("{} {} {} {m}\n", now.format(TIME), std::process::id(), s.name());
            // in one piece: another mormiAmp may write to the same file
            if f.write_all(line.as_bytes()).is_ok() {
                *size += line.len() as u64;
            }
        }
    }

    fn open(&self, day: NaiveDate) -> Option<(NaiveDate, File, u64)> {
        fs::create_dir_all(&self.dir).ok()?;
        for (d, p) in files(&self.dir) {
            if d + Days::new(DAYS) <= day {
                let _ = fs::remove_file(p);
            }
        }
        let path = self.dir.join(format!("{day}.log"));
        if fs::metadata(&path).is_ok_and(|m| m.len() >= MAX_SIZE) {
            let _ = fs::rename(&path, self.dir.join(format!("{day}.1.log")));
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let f = options.open(path).ok()?;
        let size = f.metadata().map_or(0, |m| m.len());
        Some((day, f, size))
    }
}

/// The log files, oldest first. Others in the folder are left alone.
fn files(dir: &Path) -> Vec<(NaiveDate, PathBuf)> {
    let mut out: Vec<_> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let day = name.strip_suffix(".log")?;
            Some((day.strip_suffix(".1").unwrap_or(day).parse().ok()?, e.path()))
        })
        .collect();
    // "2026-12-29.1.log" sorts before "2026-12-29.log"
    out.sort();
    out
}

// --- reading ---

struct Line {
    time: DateTime<FixedOffset>,
    run: u32,
    severity: Severity,
    text: String,
}

impl Line {
    fn parse(l: &str) -> Option<Line> {
        let mut parts = l.splitn(4, ' ');
        let time = DateTime::parse_from_rfc3339(parts.next()?).ok()?;
        let run = parts.next()?.parse().ok()?;
        let severity = Severity::parse(parts.next()?)?;
        Some(Line { time, run, severity, text: parts.next()?.to_string() })
    }
}

fn lines(files: &[(NaiveDate, PathBuf)]) -> impl Iterator<Item = Line> + '_ {
    files.iter().filter_map(|(_, p)| File::open(p).ok()).flat_map(|f| {
        BufReader::new(f).split(b'\n').map_while(Result::ok).filter_map(|l| Line::parse(&String::from_utf8_lossy(&l)))
    })
}

/// One time mormiAmp ran
struct Run {
    id: u32,
    version: String,
    from: DateTime<FixedOffset>,
    /// when it closed, if it did so in order
    closed: Option<DateTime<FixedOffset>>,
    /// a later process got the same number
    until: Option<DateTime<FixedOffset>>,
}

fn runs(files: &[(NaiveDate, PathBuf)]) -> Vec<Run> {
    let mut out: Vec<Run> = Vec::new();
    for l in lines(files) {
        if let Some(v) = l.text.strip_prefix(STARTED) {
            if let Some(r) = out.iter_mut().rev().find(|r| r.id == l.run) {
                r.until = Some(l.time);
            }
            out.push(Run { id: l.run, version: v.split(' ').next().unwrap_or("").into(), from: l.time, closed: None, until: None });
        } else if l.text == CLOSED {
            if let Some(r) = out.iter_mut().rev().find(|r| r.id == l.run) {
                r.closed = Some(l.time);
            }
        }
    }
    out
}

/// A time given by a client: local, unless it says otherwise. `end` completes a date alone to the end of that day.
fn moment(s: &str, end: bool) -> Result<DateTime<FixedOffset>, String> {
    let s = s.trim();
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t);
    }
    let plain = s.replacen('T', " ", 1);
    let time = ["%Y-%m-%d %H:%M:%S%.f", "%Y-%m-%d %H:%M"].iter().find_map(|f| NaiveDateTime::parse_from_str(&plain, f).ok());
    let time = time.or_else(|| {
        let d: NaiveDate = plain.parse().ok()?;
        d.checked_add_days(Days::new(end as u64))?.and_hms_opt(0, 0, 0)
    });
    let bad = || format!("Not a time: {s}. Use YYYY-MM-DD or YYYY-MM-DD HH:MM[:SS], in the local time of the player's computer");
    let time = time.ok_or_else(bad)?;
    // an hour that is skipped in spring does not exist
    let local = |t| Local.from_local_datetime(&t).earliest();
    Ok(local(time).or_else(|| local(time.checked_add_signed(chrono::TimeDelta::hours(1))?)).ok_or_else(bad)?.fixed_offset())
}

/// Answers `get_log`. `own` is set in the running player.
pub fn query(args: &Value, own: bool) -> Result<Value, String> {
    if let (true, Some(l)) = (own, LOG.get()) {
        l.lock().unwrap_or_else(|e| e.into_inner()).write_repeats();
    }
    let dir = dir().ok_or("There is no settings folder")?;
    search(&dir, args, own.then(std::process::id))
}

fn search(dir: &Path, args: &Value, own: Option<u32>) -> Result<Value, String> {
    let text = |k: &str| args[k].as_str();
    let given = [args["last_minutes"].is_number(), text("date").is_some(), text("from").or(text("to")).is_some()];
    if given.iter().filter(|g| **g).count() > 1 {
        return Err("Give only one of last_minutes, date, and from / to".into());
    }
    let now = Local::now().fixed_offset();
    let (from, to) = match (args["last_minutes"].as_f64(), text("date")) {
        (Some(m), _) => (Some(now - chrono::TimeDelta::milliseconds((m * 60_000.0) as i64)), None),
        (_, Some(d)) => {
            d.trim().parse::<NaiveDate>().map_err(|_| format!("Not a date: {d}. Use YYYY-MM-DD"))?;
            (Some(moment(d, false)?), Some(moment(d, true)?))
        }
        _ => (text("from").map(|t| moment(t, false)).transpose()?, text("to").map(|t| moment(t, true)).transpose()?),
    };
    let wanted: Vec<Severity> = match (args["severities"].as_array(), text("min_severity").and_then(Severity::parse)) {
        (Some(_), Some(_)) => return Err("Give either min_severity or severities".into()),
        (Some(list), None) => list.iter().filter_map(Value::as_str).filter_map(Severity::parse).collect(),
        (None, min) => SEVERITIES.into_iter().filter_map(Severity::parse).filter(|s| *s >= min.unwrap_or(Severity::Info)).collect(),
    };
    let find = text("search").unwrap_or("").to_lowercase();
    let limit = args["limit"].as_u64().unwrap_or(200) as usize;

    let files = files(dir);
    let runs = runs(&files);
    let latest = own.and_then(|id| runs.iter().rposition(|r| r.id == id)).or(runs.len().checked_sub(1));
    let run = match text("run") {
        Some("latest") => Some(latest.ok_or("The log has no run of mormiAmp yet")?),
        Some("previous") => Some(latest.and_then(|i| i.checked_sub(1)).ok_or("The log has no run before the latest one")?),
        _ => None,
    };
    let run = run.map(|i| &runs[i]);

    // by severity, whatever severity was asked for: shows whether it is worth asking for more
    let mut counts = [0usize; 4];
    let mut found = 0;
    let mut newest = VecDeque::new();
    for l in lines(&files) {
        let fits = from.map_or(true, |t| l.time >= t)
            && to.map_or(true, |t| l.time < t)
            && run.map_or(true, |r| l.run == r.id && l.time >= r.from && r.until.map_or(true, |u| l.time < u))
            && (find.is_empty() || l.text.to_lowercase().contains(&find));
        if !fits {
            continue;
        }
        counts[l.severity as usize] += 1;
        if wanted.contains(&l.severity) {
            found += 1;
            newest.push_back(format!("{} [{}] {}: {}", l.time.format("%Y-%m-%d %H:%M:%S%.3f"), l.run, l.severity.name().to_uppercase(), l.text));
            if newest.len() > limit {
                newest.pop_front();
            }
        }
    }
    let time = |t: DateTime<FixedOffset>| t.format("%Y-%m-%d %H:%M:%S").to_string();
    let severities: serde_json::Map<String, Value> = SEVERITIES.iter().zip(counts).map(|(s, n)| (s.to_string(), json!(n))).collect();
    let recent: Vec<Value> = runs
        .iter()
        .rev()
        .take(5)
        .map(|r| json!({"run": r.id, "version": r.version, "started": time(r.from), "closed": r.closed.map(time), "answering": own == Some(r.id) && r.until.is_none()}))
        .collect();
    Ok(json!({
        "now": now.format("%Y-%m-%d %H:%M:%S %:z").to_string(),
        "folder": dir,
        "lines": newest,
        "matching": found,
        "omitted_older": found - newest.len(),
        "count_by_severity": severities,
        "recent_runs": recent,
        "days": files.iter().map(|f| f.0.to_string()).collect::<std::collections::BTreeSet<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mormiamp-test-{}-log-{name}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn at(minutes_ago: f64) -> String {
        (Local::now() - chrono::TimeDelta::seconds((minutes_ago * 60.0) as i64)).format(TIME).to_string()
    }

    fn asked(d: &Path, args: Value) -> Vec<String> {
        let r = search(d, &args, None).unwrap();
        r["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().rsplit(": ").next().unwrap().to_string()).collect()
    }

    #[test]
    fn lines_are_found_by_time_severity_run_and_text() {
        let d = folder("find");
        let day = |ago: i64| (Local::now() - chrono::TimeDelta::minutes(ago)).date_naive();
        let add = |ago: i64, run: u32, rest: &str| {
            let mut f = OpenOptions::new().create(true).append(true).open(d.join(format!("{}.log", day(ago)))).unwrap();
            writeln!(f, "{} {run} {rest}", at(ago as f64)).unwrap();
        };
        add(3000, 7, "info Started: mormiAmp 0.1.0 on x");
        add(2999, 7, "error old");
        add(60, 7, "info Started: mormiAmp 0.2.0 on x");
        add(59, 7, "warning hour");
        add(58, 7, "info Closed");
        add(5, 8, "info Started: mormiAmp 0.3.0 on x");
        add(4, 8, "debug detail");
        add(3, 8, "warning careful");
        add(2, 8, "error Broken");
        fs::write(d.join("notes.log"), "not ours").unwrap();

        assert_eq!(asked(&d, json!({"last_minutes": 10, "min_severity": "warning"})), ["careful", "Broken"]);
        assert_eq!(asked(&d, json!({"severities": ["error"]})), ["old", "Broken"]);
        assert_eq!(asked(&d, json!({"severities": ["info", "debug"], "last_minutes": 4.5})), ["detail"]);
        assert_eq!(asked(&d, json!({"min_severity": "debug", "run": "latest"})).len(), 4);
        // the number 7 was used twice
        assert_eq!(asked(&d, json!({"min_severity": "warning", "run": "previous"})), ["hour"]);
        assert_eq!(asked(&d, json!({"search": "bROKEN"})), ["Broken"]);
        assert_eq!(asked(&d, json!({"date": day(2999).to_string(), "severities": ["error"]}))[0], "old");
        assert_eq!(asked(&d, json!({"from": at(3.5), "to": at(2.5)})), ["careful"]);
        assert_eq!(asked(&d, json!({"date": "2001-01-01"})).len(), 0);
        // the default leaves out the details but says that there are some
        let r = search(&d, &json!({"limit": 2}), Some(8)).unwrap();
        assert_eq!((r["lines"].as_array().unwrap().len(), &r["omitted_older"], &r["count_by_severity"]["debug"]), (2, &json!(6), &json!(1)));
        assert_eq!(r["recent_runs"][0]["answering"], true);
        assert!(r["recent_runs"][0]["closed"].is_null() && r["recent_runs"][1]["closed"].is_string());
        for bad in [json!({"date": "yesterday"}), json!({"from": "10:00"}), json!({"date": "2026-01-01", "last_minutes": 1}), json!({"severities": ["info"], "min_severity": "info"})] {
            assert!(search(&d, &bad, None).is_err(), "{bad}");
        }
        let _ = fs::remove_dir_all(d);
    }

    #[test]
    fn it_writes_what_it_can_read_and_deletes_only_old_logs() {
        let d = folder("write");
        let today = Local::now().date_naive();
        let (old, kept) = (today - Days::new(DAYS), today - Days::new(DAYS - 1));
        for name in [format!("{old}.log"), format!("{kept}.log"), "2001-01-01.txt".into()] {
            fs::write(d.join(name), "").unwrap();
        }
        let mut l = Log::new(d.clone());
        l.add(Severity::Info, "two\nlines \u{1b}[31m".into());
        for _ in 0..5 {
            l.add(Severity::Error, "same".into());
        }
        l.add(Severity::Error, "x".repeat(5000));
        assert!(!d.join(format!("{old}.log")).exists());
        assert!(d.join(format!("{kept}.log")).exists() && d.join("2001-01-01.txt").exists());
        let all = asked(&d, json!({}));
        assert_eq!(all[..3], ["two lines  [31m", "same", "same (again, 4 more times)"]);
        assert_eq!((all.len(), all[3].len()), (4, MAX_MESSAGE + 3));
        // a full file is set aside, and both are read
        drop(l);
        let full = OpenOptions::new().append(true).open(d.join(format!("{today}.log"))).unwrap();
        full.set_len(MAX_SIZE).unwrap();
        Log::new(d.clone()).add(Severity::Info, "after".into());
        assert!(fs::metadata(d.join(format!("{today}.log"))).unwrap().len() < 1000);
        assert_eq!(asked(&d, json!({})).len(), 5);
        let _ = fs::remove_dir_all(d);
    }
}
