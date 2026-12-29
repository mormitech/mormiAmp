//! Audio engine: a decoder thread (symphonia) fills a queue, the cpal output
//! callback drains it through the equaliser, volume and balance, and keeps a
//! copy of the last samples around for the spectrum display.
//!
//! Every track gets its own decoder thread. Opening or reading a file on a network
//! share whose server is gone can block for minutes and cannot be interrupted, so
//! such a thread is abandoned: it no longer owns the queue and ends when the system
//! lets go of it, while the next track plays on a new one.

use std::{
    collections::VecDeque,
    f32::consts::PI,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc::{channel, Receiver, Sender},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample,
};
use crate::log;
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{Decoder, DecoderOptions},
    errors::Error as SymError,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
    units::Time,
};

pub const VIS_LEN: usize = 1024;
/// A single open or read that takes longer than this is a stall
pub const STALL: Duration = Duration::from_secs(8);
/// Abandoned decoder threads allowed before new tracks are refused
const MAX_WORKERS: usize = 64;
const EQ_FREQS: [f32; 10] = [60.0, 170.0, 310.0, 600.0, 1000.0, 3000.0, 6000.0, 12000.0, 14000.0, 16000.0];

/// Why a track cannot be played (any further)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    NotFound,
    Denied,
    /// not audio, or a format we do not know
    Unsupported,
    /// the system reported a read error
    Read,
    /// the disk or server does not answer
    Stalled,
}

impl From<&io::Error> for Failure {
    fn from(e: &io::Error) -> Failure {
        match e.kind() {
            io::ErrorKind::NotFound => Failure::NotFound,
            io::ErrorKind::PermissionDenied => Failure::Denied,
            _ => Failure::Read,
        }
    }
}

/// What a decoder thread is doing with its file: since when the current operation runs, and the last error
#[derive(Default)]
struct Io {
    /// for the log; empty when the file is not being played
    name: String,
    since: Mutex<Option<Instant>>,
    error: Mutex<Option<Failure>>,
}

impl Io {
    fn run<T>(&self, op: impl FnOnce() -> io::Result<T>) -> io::Result<T> {
        *self.since.lock().unwrap() = Some(Instant::now());
        let r = op();
        *self.since.lock().unwrap() = None;
        if let Err(e) = &r {
            if e.kind() != io::ErrorKind::Interrupted {
                if !self.name.is_empty() {
                    log::warning(format!("Reading {} failed: {e}", self.name));
                }
                *self.error.lock().unwrap() = Some(e.into());
            }
        }
        r
    }

    fn stalled(&self) -> bool {
        self.since.lock().unwrap().is_some_and(|t| t.elapsed() > STALL)
    }
}

/// A file that keeps `Io` up to date. The decoder library reports a lost connection and the end of
/// the file alike; this tells them apart.
struct Source {
    file: File,
    len: Option<u64>,
    seekable: bool,
    io: Arc<Io>,
}

impl Source {
    fn open(path: &Path, io: Arc<Io>) -> io::Result<Source> {
        let (file, meta) = io.run(|| {
            let f = File::open(crate::disk::spelled(path))?;
            let m = f.metadata()?;
            Ok((f, m))
        })?;
        Ok(Source { file, len: meta.is_file().then_some(meta.len()), seekable: meta.is_file(), io })
    }
}

impl Read for Source {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let Source { file, io, .. } = self;
        io.run(|| file.read(buf))
    }
}

impl Seek for Source {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        // moves the offset only: it does not touch the disk, and a bad position is not a disk error
        self.file.seek(to)
    }
}

impl MediaSource for Source {
    fn is_seekable(&self) -> bool {
        self.seekable
    }

    fn byte_len(&self) -> Option<u64> {
        self.len
    }
}

#[derive(Default)]
struct Queue {
    /// which `load` the contents belong to; a decoder thread with another number must not touch them
    gen: u64,
    failure: Option<Failure>,
    /// interleaved stereo at the device rate
    buf: VecDeque<f32>,
    /// frames played since `base`
    played: u64,
    /// seconds into the track where `played` starts counting
    base: f64,
    /// decoder reached the end of the file
    eof: bool,
}

impl Queue {
    /// Drops whatever was queued: it belongs to the old position. A failure stays, there is no decoder any more.
    fn restart(&mut self, base: f64) {
        *self = Queue { gen: self.gen, base, failure: self.failure, ..Queue::default() };
    }
}

struct Shared {
    queue: Mutex<Queue>,
    volume: AtomicU32,
    balance: AtomicU32,
    eq_on: AtomicBool,
    eq: [AtomicU32; 11],
    eq_version: AtomicU32,
    playing: AtomicBool,
    finished: AtomicBool,
    vis: Mutex<(Vec<f32>, usize)>,
    rate: u32,
}

fn f(a: &AtomicU32) -> f32 {
    f32::from_bits(a.load(Relaxed))
}

pub struct Engine {
    shared: Arc<Shared>,
    current: Mutex<Option<Worker>>,
    workers: Arc<()>,
    _stream: Option<cpal::Stream>,
}

/// The decoder thread that owns the queue
struct Worker {
    seek: Sender<f64>,
    io: Arc<Io>,
}

impl Engine {
    pub fn new() -> Engine {
        let host = cpal::default_host();
        let device = host.default_output_device();
        if device.is_none() {
            log::error("There is no audio output device: nothing will be heard");
        }
        let config = device.as_ref().and_then(|d| d.default_output_config().map_err(|e| log::error(format!("Audio output: {e}"))).ok());
        let rate = config.as_ref().map(|c| c.sample_rate().0).unwrap_or(44100);

        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            volume: AtomicU32::new(0.78f32.to_bits()),
            balance: AtomicU32::new(0.5f32.to_bits()),
            eq_on: AtomicBool::new(true),
            eq: std::array::from_fn(|_| AtomicU32::new(0.5f32.to_bits())),
            eq_version: AtomicU32::new(1),
            playing: AtomicBool::new(false),
            finished: AtomicBool::new(false),
            vis: Mutex::new((vec![0.0; VIS_LEN], 0)),
            rate,
        });

        let stream = match (device, config) {
            (Some(d), Some(c)) => {
                let channels = c.channels() as usize;
                let cfg: cpal::StreamConfig = c.clone().into();
                let s = shared.clone();
                let built = match c.sample_format() {
                    SampleFormat::F32 => build::<f32>(&d, &cfg, channels, s),
                    SampleFormat::I16 => build::<i16>(&d, &cfg, channels, s),
                    SampleFormat::U16 => build::<u16>(&d, &cfg, channels, s),
                    SampleFormat::I32 => build::<i32>(&d, &cfg, channels, s),
                    f => {
                        log::error(format!("Audio output: the sample format {f} is not supported"));
                        None
                    }
                };
                if let Some(st) = &built {
                    match st.play() {
                        Ok(()) => log::info(format!("Audio output: {}, {rate} Hz, {channels} channels", d.name().unwrap_or_default())),
                        Err(e) => log::error(format!("Audio output does not start: {e}")),
                    }
                }
                built
            }
            _ => None,
        };

        Engine { shared, current: Mutex::new(None), workers: Arc::new(()), _stream: stream }
    }

    pub fn load(&self, path: PathBuf, start: f64) {
        let gen = self.take_queue(start);
        self.shared.playing.store(true, Relaxed);
        if Arc::strong_count(&self.workers) > MAX_WORKERS {
            log::error("Too many files are still waiting for a disk that does not answer");
            self.shared.queue.lock().unwrap().failure = Some(Failure::Stalled);
            return;
        }
        let (seek, rx) = channel();
        let io = Arc::new(Io { name: path.display().to_string(), ..Io::default() });
        *self.current.lock().unwrap() = Some(Worker { seek, io: io.clone() });
        let (sh, alive) = (self.shared.clone(), self.workers.clone());
        thread::spawn(move || {
            let _alive = alive;
            decoder_thread(&sh, gen, &path, start, rx, io);
        });
    }

    /// Empties the queue and takes it away from the decoder thread that filled it
    fn take_queue(&self, base: f64) -> u64 {
        *self.current.lock().unwrap() = None;
        let mut q = self.shared.queue.lock().unwrap();
        self.shared.finished.store(false, Relaxed);
        *q = Queue { gen: q.gen + 1, base, ..Queue::default() };
        q.gen
    }

    pub fn seek(&self, secs: f64) {
        {
            let mut q = self.shared.queue.lock().unwrap();
            self.shared.finished.store(false, Relaxed);
            q.restart(secs);
        }
        if let Some(w) = &*self.current.lock().unwrap() {
            let _ = w.seek.send(secs);
        }
    }

    pub fn stop(&self) {
        self.shared.playing.store(false, Relaxed);
        self.take_queue(0.0);
    }

    /// Why the track cannot go on, once everything decoded before that was played.
    /// The position stays where the sound stopped.
    pub fn take_failure(&self) -> Option<Failure> {
        let stalled = self.current.lock().unwrap().as_ref().is_some_and(|w| w.io.stalled());
        let failure = {
            let mut q = self.shared.queue.lock().unwrap();
            if q.buf.len() >= 2 {
                return None;
            }
            q.failure.take().or(stalled.then_some(Failure::Stalled))?
        };
        self.take_queue(self.position());
        Some(failure)
    }

    /// Something of the current track was heard since it was loaded or last sought
    pub fn sounding(&self) -> bool {
        self.shared.queue.lock().unwrap().played > 0
    }

    pub fn set_paused(&self, paused: bool) {
        self.shared.playing.store(!paused, Relaxed);
    }

    /// Seconds into the current track
    pub fn position(&self) -> f64 {
        let q = self.shared.queue.lock().unwrap();
        q.base + q.played as f64 / self.shared.rate as f64
    }

    /// True once when the track has played to its end
    pub fn take_finished(&self) -> bool {
        self.shared.finished.swap(false, Relaxed)
    }

    pub fn set_volume(&self, v: f32) {
        self.shared.volume.store(v.to_bits(), Relaxed);
    }

    pub fn set_balance(&self, v: f32) {
        self.shared.balance.store(v.to_bits(), Relaxed);
    }

    pub fn set_eq(&self, on: bool, values: &[f32; 11]) {
        self.shared.eq_on.store(on, Relaxed);
        for (a, v) in self.shared.eq.iter().zip(values) {
            a.store(v.to_bits(), Relaxed);
        }
        self.shared.eq_version.fetch_add(1, Relaxed);
    }

    /// The most recent output samples (mono), oldest first
    pub fn snapshot(&self) -> Vec<f32> {
        let g = self.shared.vis.lock().unwrap();
        let (buf, pos) = &*g;
        let mut out = Vec::with_capacity(VIS_LEN);
        out.extend_from_slice(&buf[*pos..]);
        out.extend_from_slice(&buf[..*pos]);
        out
    }
}

// --- output ---

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl Biquad {
    const FLAT: Biquad = Biquad { b0: 1.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0 };

    /// The three filter shapes webamp's Web Audio graph uses (RBJ cookbook, Q = 1, shelf slope 1)
    fn new(kind: Shape, rate: f32, freq: f32, gain_db: f32) -> Biquad {
        if freq >= rate * 0.45 || gain_db.abs() < 0.01 {
            return Biquad::FLAT;
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w = 2.0 * PI * freq / rate;
        let (sn, cs) = (w.sin(), w.cos());
        let (b0, b1, b2, a0, a1, a2);
        match kind {
            Shape::Peaking => {
                let alpha = sn / 2.0;
                b0 = 1.0 + alpha * a;
                b1 = -2.0 * cs;
                b2 = 1.0 - alpha * a;
                a0 = 1.0 + alpha / a;
                a1 = -2.0 * cs;
                a2 = 1.0 - alpha / a;
            }
            Shape::LowShelf => {
                let t = 2.0 * a.sqrt() * (sn / 2.0 * 2f32.sqrt());
                b0 = a * ((a + 1.0) - (a - 1.0) * cs + t);
                b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cs);
                b2 = a * ((a + 1.0) - (a - 1.0) * cs - t);
                a0 = (a + 1.0) + (a - 1.0) * cs + t;
                a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cs);
                a2 = (a + 1.0) + (a - 1.0) * cs - t;
            }
            Shape::HighShelf => {
                let t = 2.0 * a.sqrt() * (sn / 2.0 * 2f32.sqrt());
                b0 = a * ((a + 1.0) + (a - 1.0) * cs + t);
                b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cs);
                b2 = a * ((a + 1.0) + (a - 1.0) * cs - t);
                a0 = (a + 1.0) - (a - 1.0) * cs + t;
                a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cs);
                a2 = (a + 1.0) - (a - 1.0) * cs - t;
            }
        }
        Biquad { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }
}

#[derive(Clone, Copy)]
enum Shape {
    LowShelf,
    Peaking,
    HighShelf,
}

struct Eq {
    version: u32,
    coef: [Biquad; 10],
    /// per channel, per band: z1, z2
    state: [[(f32, f32); 10]; 2],
    preamp: f32,
}

impl Eq {
    fn update(&mut self, sh: &Shared) {
        let v = sh.eq_version.load(Relaxed);
        if v == self.version {
            return;
        }
        self.version = v;
        let db = |x: f32| x * 24.0 - 12.0;
        self.preamp = 10f32.powf(db(f(&sh.eq[0])) / 20.0);
        for i in 0..10 {
            let shape = match i {
                0 => Shape::LowShelf,
                9 => Shape::HighShelf,
                _ => Shape::Peaking,
            };
            self.coef[i] = Biquad::new(shape, sh.rate as f32, EQ_FREQS[i], db(f(&sh.eq[i + 1])));
        }
    }

    fn process(&mut self, ch: usize, mut x: f32) -> f32 {
        x *= self.preamp;
        for (c, s) in self.coef.iter().zip(self.state[ch].iter_mut()) {
            let y = c.b0 * x + s.0;
            s.0 = c.b1 * x - c.a1 * y + s.1;
            s.1 = c.b2 * x - c.a2 * y;
            x = y;
        }
        x
    }
}

fn build<T>(device: &cpal::Device, cfg: &cpal::StreamConfig, channels: usize, sh: Arc<Shared>) -> Option<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let mut eq = Eq { version: 0, coef: [Biquad::FLAT; 10], state: [[(0.0, 0.0); 10]; 2], preamp: 1.0 };
    device
        .build_output_stream(
            cfg,
            move |data: &mut [T], _| {
                eq.update(&sh);
                let eq_on = sh.eq_on.load(Relaxed);
                let vol = f(&sh.volume);
                let bal = f(&sh.balance);
                let b = (bal - 0.5) * 2.0; // -1 left .. 1 right
                let (bl, br) = (if b > 0.0 { 1.0 - b } else { 1.0 }, if b < 0.0 { 1.0 + b } else { 1.0 });
                let playing = sh.playing.load(Relaxed);
                let mut q = sh.queue.lock().unwrap();
                let mut vis = sh.vis.lock().unwrap();
                for frame in data.chunks_mut(channels) {
                    let (mut l, mut r) = (0.0, 0.0);
                    if playing {
                        if q.buf.len() >= 2 {
                            l = q.buf.pop_front().unwrap();
                            r = q.buf.pop_front().unwrap();
                            q.played += 1;
                            if eq_on {
                                l = eq.process(0, l);
                                r = eq.process(1, r);
                            }
                            l *= bl;
                            r *= br;
                            // the analyser sits before the volume control
                            let (buf, pos) = &mut *vis;
                            buf[*pos] = (l + r) * 0.5;
                            *pos = (*pos + 1) % VIS_LEN;
                            l = (l * vol).clamp(-1.0, 1.0);
                            r = (r * vol).clamp(-1.0, 1.0);
                        } else if q.eof {
                            sh.playing.store(false, Relaxed);
                            sh.finished.store(true, Relaxed);
                        }
                    }
                    for (i, out) in frame.iter_mut().enumerate() {
                        let v = match i {
                            0 => l,
                            1 => r,
                            _ => 0.0,
                        };
                        *out = T::from_sample(v);
                    }
                    if channels == 1 {
                        frame[0] = T::from_sample((l + r) * 0.5);
                    }
                }
            },
            |e| log::error(format!("Audio output: {e}")),
            None,
        )
        .map_err(|e| log::error(format!("Audio output cannot be opened: {e}")))
        .ok()
}

// --- decoding ---

struct Track {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    id: u32,
    rate: u32,
    chans: usize,
    /// resampler state
    pos: f64,
    last: [f32; 2],
}

fn open(path: &Path, io: &Arc<Io>) -> Result<Track, Failure> {
    let file = Source::open(path, io.clone()).map_err(|e| Failure::from(&e))?;
    // a format error may only be the consequence of a read error
    decode(path, file).ok_or_else(|| io.error.lock().unwrap().take().unwrap_or(Failure::Unsupported))
}

fn decode(path: &Path, file: Source) -> Option<Track> {
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, mss, &FormatOptions { enable_gapless: true, ..Default::default() }, &MetadataOptions::default())
        .ok()?;
    let format = probed.format;
    let track = format.default_track()?;
    let decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).ok()?;
    Some(Track {
        id: track.id,
        rate: track.codec_params.sample_rate.unwrap_or(44100),
        chans: track.codec_params.channels.map(|c| c.count()).unwrap_or(2),
        format,
        decoder,
        pos: 0.0,
        last: [0.0; 2],
    })
}

/// Duration (s), sample rate and channel count as the decoder sees them. Used when the tag reader cannot parse a file.
pub fn probe(path: &Path) -> Option<(f64, u32, u8)> {
    let t = open(path, &Arc::default()).ok()?;
    let track = t.format.default_track()?;
    let p = &track.codec_params;
    let secs = match (p.n_frames, p.sample_rate) {
        (Some(n), Some(r)) if r > 0 => n as f64 / r as f64,
        _ => 0.0,
    };
    Some((secs, p.sample_rate.unwrap_or(0), p.channels.map(|c| c.count() as u8).unwrap_or(0)))
}

impl Track {
    /// Decodes the next packet. None at the end of the stream.
    fn pump(&mut self, out_rate: u32) -> Option<Vec<f32>> {
        let packet = loop {
            match self.format.next_packet() {
                Ok(p) if p.track_id() == self.id => break p,
                Ok(_) => continue,
                Err(_) => return None,
            }
        };
        let decoded = match self.decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(_)) => return Some(Vec::new()),
            Err(_) => return None,
        };
        let spec = *decoded.spec();
        let mut sb = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        sb.copy_interleaved_ref(decoded);
        let n = spec.channels.count().max(1);
        self.chans = n;
        let frames: Vec<[f32; 2]> = sb
            .samples()
            .chunks_exact(n)
            .map(|c| if n == 1 { [c[0], c[0]] } else { [c[0], c[1]] })
            .collect();

        let mut out = Vec::with_capacity(frames.len() * 2 + 8);
        if self.rate == out_rate {
            for fr in &frames {
                out.extend_from_slice(fr);
            }
        } else {
            let ratio = self.rate as f64 / out_rate as f64;
            let mut seq = Vec::with_capacity(frames.len() + 1);
            seq.push(self.last);
            seq.extend_from_slice(&frames);
            while self.pos + 1.0 < seq.len() as f64 {
                let i = self.pos as usize;
                let t = (self.pos - i as f64) as f32;
                for c in 0..2 {
                    out.push(seq[i][c] + (seq[i + 1][c] - seq[i][c]) * t);
                }
                self.pos += ratio;
            }
            self.pos -= (seq.len() - 1) as f64;
            self.last = *seq.last().unwrap();
        }
        Some(out)
    }
}

/// Plays one file into the queue until another `load` takes the queue away.
fn decoder_thread(sh: &Shared, gen: u64, path: &Path, start: f64, seeks: Receiver<f64>, io: Arc<Io>) {
    // the queue, as long as it is still ours
    let own = || Some(sh.queue.lock().unwrap()).filter(|q| q.gen == gen);
    let fail = |f: Failure| {
        if let Some(mut q) = own() {
            q.failure = Some(f);
        }
    };

    let since = Instant::now();
    let mut track = match open(path, &io) {
        Ok(t) => {
            let m = format!("Opened {} in {:.2} s ({} Hz, {} channels)", path.display(), since.elapsed().as_secs_f64(), t.rate, t.chans);
            // slow enough to be noticed
            if since.elapsed() > Duration::from_secs(2) { log::warning(m) } else { log::info(m) }
            t
        }
        Err(f) => return fail(f),
    };
    if start > 0.0 {
        seek(&mut track, start);
    }
    let limit = sh.rate as usize * 2; // about a second of stereo
    let mut ended = false;
    let mut decoded = start > 0.0;
    loop {
        // only the last of several seeks matters
        if let Some(s) = seeks.try_iter().last() {
            match own() {
                Some(mut q) => q.restart(s),
                None => return,
            }
            seek(&mut track, s);
            ended = false;
            decoded = true;
        }
        let Some(len) = own().map(|q| q.buf.len()) else { return };
        if ended || len >= limit {
            thread::sleep(Duration::from_millis(8));
            continue;
        }
        let samples = track.pump(sh.rate);
        let Some(mut q) = own() else { return };
        match samples {
            Some(s) => {
                decoded |= !s.is_empty();
                q.buf.extend(s);
            }
            None => {
                if let Some(f) = io.error.lock().unwrap().take() {
                    q.failure = Some(f);
                    return;
                }
                if !decoded {
                    q.failure = Some(Failure::Unsupported);
                    return;
                }
                q.eof = true;
                ended = true;
            }
        }
    }
}

fn seek(t: &mut Track, secs: f64) {
    let _ = t.format.seek(SeekMode::Coarse, SeekTo::Time { time: Time::from(secs.max(0.0)), track_id: Some(t.id) });
    t.decoder.reset();
    t.pos = 0.0;
    t.last = [0.0; 2];
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silence(name: &str, secs: usize) -> PathBuf {
        let p = std::env::temp_dir().join(format!("mormiamp-test-{}-{name}.wav", std::process::id()));
        let n = (44100 * 4 * secs) as u32;
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + n).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend([1, 0, 2, 0]);
        b.extend(44100u32.to_le_bytes());
        b.extend((44100u32 * 4).to_le_bytes());
        b.extend([4, 0, 16, 0]);
        b.extend(b"data");
        b.extend(n.to_le_bytes());
        b.resize(44 + n as usize, 0);
        std::fs::write(&p, b).unwrap();
        p
    }

    fn shared() -> Arc<Shared> {
        Arc::new(Shared {
            queue: Mutex::default(),
            volume: AtomicU32::new(0),
            balance: AtomicU32::new(0),
            eq_on: AtomicBool::new(false),
            eq: Default::default(),
            eq_version: AtomicU32::new(0),
            playing: AtomicBool::new(true),
            finished: AtomicBool::new(false),
            vis: Mutex::new((vec![0.0; VIS_LEN], 0)),
            rate: 44100,
        })
    }

    /// An engine without a sound device: nothing drains the queue
    fn silent_engine() -> Engine {
        Engine { shared: shared(), current: Mutex::new(None), workers: Arc::new(()), _stream: None }
    }

    fn wait(what: &str, limit: Duration, mut ok: impl FnMut() -> bool) {
        let t = Instant::now();
        while !ok() {
            assert!(t.elapsed() < limit, "timed out: {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn failures_are_told_apart() {
        let e = silent_engine();
        let mut got = None;
        e.load(PathBuf::from("/nonexistent/x.mp3"), 0.0);
        wait("missing", Duration::from_secs(5), || { got = e.take_failure(); got.is_some() });
        assert_eq!(got, Some(Failure::NotFound));

        let junk = std::env::temp_dir().join(format!("mormiamp-test-{}-junk.mp3", std::process::id()));
        std::fs::write(&junk, b"this is not audio").unwrap();
        e.load(junk.clone(), 0.0);
        wait("junk", Duration::from_secs(5), || { got = e.take_failure(); got.is_some() });
        assert_eq!(got, Some(Failure::Unsupported));
        let _ = std::fs::remove_file(junk);
    }

    /// Opening a FIFO nobody writes to blocks, just like a file on a dead share
    #[cfg(unix)]
    #[test]
    fn a_blocked_file_does_not_stop_the_next_one() {
        let fifo = std::env::temp_dir().join(format!("mormiamp-test-{}-fifo.mp3", std::process::id()));
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let good = silence("after-block", 3);
        let e = silent_engine();
        e.load(fifo.clone(), 7.0);
        wait("stall noticed", STALL + Duration::from_secs(3), || e.take_failure() == Some(Failure::Stalled));
        assert_eq!(e.position(), 7.0, "the position is kept for a retry");
        e.load(good.clone(), 0.0);
        wait("good file decodes", Duration::from_secs(5), || e.shared.queue.lock().unwrap().buf.len() > 1000);
        // the blocked thread wakes up late and must leave the new track's queue alone
        drop(std::fs::OpenOptions::new().write(true).open(&fifo).unwrap());
        thread::sleep(Duration::from_millis(200));
        assert!(e.take_failure().is_none());
        assert_eq!(e.shared.queue.lock().unwrap().failure, None);
        let _ = std::fs::remove_file(fifo);
        let _ = std::fs::remove_file(good);
    }

    #[test]
    fn a_read_error_is_not_the_end_of_the_song() {
        let io = Io::default();
        assert!(io.run(|| Err::<(), _>(io::Error::from_raw_os_error(5))).is_err());
        assert_eq!(io.error.lock().unwrap().take(), Some(Failure::Read));
    }

    #[test]
    fn seeking_back_after_the_end_plays_again() {
        let good = silence("seek", 1);
        let e = silent_engine();
        e.load(good.clone(), 0.5);
        wait("end", Duration::from_secs(5), || e.shared.queue.lock().unwrap().eof);
        e.seek(0.0);
        wait("plays again", Duration::from_secs(5), || e.shared.queue.lock().unwrap().buf.len() > 60_000);
        let _ = std::fs::remove_file(good);
    }
}
