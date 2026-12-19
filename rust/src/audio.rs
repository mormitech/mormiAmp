//! Audio engine: a decoder thread (symphonia) fills a queue, the cpal output
//! callback drains it through the equaliser, volume and balance, and keeps a
//! copy of the last samples around for the spectrum display.

use std::{
    collections::VecDeque,
    f32::consts::PI,
    fs::File,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc::{channel, Receiver, Sender, TryRecvError},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, SampleFormat, SizedSample,
};
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{Decoder, DecoderOptions},
    errors::Error as SymError,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::MediaSourceStream,
    meta::MetadataOptions,
    probe::Hint,
    units::Time,
};

pub const VIS_LEN: usize = 1024;
const EQ_FREQS: [f32; 10] = [60.0, 170.0, 310.0, 600.0, 1000.0, 3000.0, 6000.0, 12000.0, 14000.0, 16000.0];

#[derive(Default)]
struct Queue {
    /// interleaved stereo at the device rate
    buf: VecDeque<f32>,
    /// frames played since `base`
    played: u64,
    /// seconds into the track where `played` starts counting
    base: f64,
    /// decoder reached the end of the file
    eof: bool,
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

enum Cmd {
    Load(PathBuf, f64),
    Seek(f64),
    Stop,
}

pub struct Engine {
    shared: Arc<Shared>,
    tx: Sender<Cmd>,
    _stream: Option<cpal::Stream>,
}

impl Engine {
    pub fn new() -> Engine {
        let host = cpal::default_host();
        let device = host.default_output_device();
        let config = device.as_ref().and_then(|d| d.default_output_config().ok());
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
                    _ => None,
                };
                if let Some(st) = &built {
                    let _ = st.play();
                }
                built
            }
            _ => None,
        };

        let (tx, rx) = channel();
        let sh = shared.clone();
        thread::spawn(move || decoder_thread(sh, rx));
        Engine { shared, tx, _stream: stream }
    }

    pub fn load(&self, path: PathBuf, start: f64) {
        self.shared.finished.store(false, Relaxed);
        {
            let mut q = self.shared.queue.lock().unwrap();
            q.buf.clear();
            q.played = 0;
            q.base = start;
            q.eof = false;
        }
        self.shared.playing.store(true, Relaxed);
        let _ = self.tx.send(Cmd::Load(path, start));
    }

    pub fn seek(&self, secs: f64) {
        self.shared.finished.store(false, Relaxed);
        {
            let mut q = self.shared.queue.lock().unwrap();
            q.buf.clear();
            q.played = 0;
            q.base = secs;
            q.eof = false;
        }
        let _ = self.tx.send(Cmd::Seek(secs));
    }

    pub fn stop(&self) {
        self.shared.playing.store(false, Relaxed);
        self.shared.finished.store(false, Relaxed);
        let mut q = self.shared.queue.lock().unwrap();
        q.buf.clear();
        q.played = 0;
        q.base = 0.0;
        q.eof = false;
        let _ = self.tx.send(Cmd::Stop);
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
            |e| eprintln!("audio error: {e}"),
            None,
        )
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

fn open(path: &PathBuf) -> Option<Track> {
    let file = File::open(path).ok()?;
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
pub fn probe(path: &std::path::Path) -> Option<(f64, u32, u8)> {
    let t = open(&path.to_path_buf())?;
    let track = t.format.default_track()?;
    let p = &track.codec_params;
    let secs = match (p.n_frames, p.sample_rate) {
        (Some(n), Some(r)) if r > 0 => n as f64 / r as f64,
        _ => 0.0,
    };
    Some((secs, p.sample_rate.unwrap_or(0), p.channels.map(|c| c.count() as u8).unwrap_or(0)))
}

impl Track {
    /// Decodes the next packet into the queue. False at the end of the stream.
    fn pump(&mut self, sh: &Shared) -> bool {
        let packet = loop {
            match self.format.next_packet() {
                Ok(p) if p.track_id() == self.id => break p,
                Ok(_) => continue,
                Err(_) => return false,
            }
        };
        let decoded = match self.decoder.decode(&packet) {
            Ok(d) => d,
            Err(SymError::DecodeError(_)) => return true,
            Err(_) => return false,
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
        if self.rate == sh.rate {
            for fr in &frames {
                out.extend_from_slice(fr);
            }
        } else {
            let ratio = self.rate as f64 / sh.rate as f64;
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
        sh.queue.lock().unwrap().buf.extend(out);
        true
    }
}

fn decoder_thread(sh: Arc<Shared>, rx: Receiver<Cmd>) {
    let mut track: Option<Track> = None;
    let limit = sh.rate as usize * 2; // about a second of stereo
    loop {
        let cmd = if track.is_some() {
            match rx.try_recv() {
                Ok(c) => Some(c),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => return,
            }
        };

        match cmd {
            Some(Cmd::Load(path, start)) => {
                reset(&sh, start);
                track = open(&path);
                match &mut track {
                    Some(t) => {
                        if start > 0.0 {
                            seek(t, start);
                        }
                    }
                    None => {
                        // unplayable: treat as finished so the playlist moves on
                        let mut q = sh.queue.lock().unwrap();
                        q.eof = true;
                    }
                }
            }
            Some(Cmd::Seek(s)) => {
                reset(&sh, s);
                if let Some(t) = &mut track {
                    seek(t, s);
                }
            }
            Some(Cmd::Stop) => {
                reset(&sh, 0.0);
                track = None;
            }
            None => {}
        }

        if let Some(t) = &mut track {
            let len = sh.queue.lock().unwrap().buf.len();
            if len >= limit {
                thread::sleep(Duration::from_millis(8));
            } else if !t.pump(&sh) {
                sh.queue.lock().unwrap().eof = true;
                track = None;
            }
        }
    }
}

/// Drops whatever was queued: it belongs to the old position
fn reset(sh: &Shared, base: f64) {
    let mut q = sh.queue.lock().unwrap();
    q.buf.clear();
    q.played = 0;
    q.base = base;
    q.eof = false;
}

fn seek(t: &mut Track, secs: f64) {
    let _ = t.format.seek(SeekMode::Coarse, SeekTo::Time { time: Time::from(secs.max(0.0)), track_id: Some(t.id) });
    t.decoder.reset();
    t.pos = 0.0;
    t.last = [0.0; 2];
}
