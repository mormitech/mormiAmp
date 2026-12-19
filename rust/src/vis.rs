//! Spectrum analyser and oscilloscope for the main window.
//!
//! Ported from webamp (VisPainter.ts and FFTNullsoft.ts, which in turn follow
//! Winamp's vis_classic): same FFT, same log mapping, same fall-off and peak
//! behaviour, so the little display moves like the original.

use std::f32::consts::PI;

pub const WIDTH: usize = 75;
pub const HEIGHT: i32 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Bars,
    Scope,
    Off,
}

/// FFT from Nullsoft's visualisation code: 1024 samples in, 512 equalised magnitudes out.
struct Fft {
    bitrev: Vec<usize>,
    envelope: Vec<f32>,
    equalize: Vec<f32>,
    cossin: Vec<(f32, f32)>,
}

impl Fft {
    fn new() -> Fft {
        const N: usize = 1024;
        let mut bitrev: Vec<usize> = (0..N).collect();
        let mut j = 0usize;
        for i in 0..N {
            if j > i {
                bitrev.swap(i, j);
            }
            let mut m = N >> 1;
            while m >= 1 && j >= m {
                j -= m;
                m >>= 1;
            }
            j += m;
        }
        let mult = 1.0 / N as f32 * 6.2831853;
        let envelope = (0..N).map(|i| 0.5 + 0.5 * (i as f32 * mult - 1.5707963268).sin()).collect();
        let mut equalize = Vec::with_capacity(N / 2);
        let mut bias = 0.04f32;
        for i in 0..N / 2 {
            let inv = (9.0 - bias) / (N / 2) as f32;
            equalize.push((1.0 + bias + (i + 1) as f32 * inv).log10());
            bias /= 1.0025;
        }
        let mut cossin = Vec::new();
        let mut size = 2;
        while size <= N {
            let theta = -2.0 * std::f64::consts::PI / size as f64;
            cossin.push((theta.cos() as f32, theta.sin() as f32));
            size <<= 1;
        }
        Fft { bitrev, envelope, equalize, cossin }
    }

    fn run(&self, input: &[f32], out: &mut [f32]) {
        const N: usize = 1024;
        let mut re = vec![0.0f32; N];
        let mut im = vec![0.0f32; N];
        for i in 0..N {
            let idx = self.bitrev[i];
            re[i] = if idx < input.len() { input[idx] * self.envelope[idx] } else { 0.0 };
        }
        let (mut size, mut t) = (2usize, 0usize);
        while size <= N {
            let (wpr, wpi) = self.cossin[t];
            let (mut wr, mut wi) = (1.0f32, 0.0f32);
            let half = size >> 1;
            for m in 0..half {
                let mut i = m;
                while i < N {
                    let j = i + half;
                    let tr = wr * re[j] - wi * im[j];
                    let ti = wr * im[j] + wi * re[j];
                    re[j] = re[i] - tr;
                    im[j] = im[i] - ti;
                    re[i] += tr;
                    im[i] += ti;
                    i += size;
                }
                let wt = wr;
                wr = wr * wpr - wi * wpi;
                wi = wi * wpr + wt * wpi;
            }
            size <<= 1;
            t += 1;
        }
        for i in 0..out.len() {
            out[i] = (re[i] * re[i] + im[i] * im[i]).sqrt() * self.equalize[i];
        }
    }
}

pub struct Vis {
    pub mode: Mode,
    fft: Fft,
    sa_peaks: [i16; WIDTH],
    sa_data2: [f32; WIDTH],
    sa_falloff: [f32; WIDTH],
    /// per column: bar height and peak height in pixels, already shifted down
    pub bar: [i32; WIDTH],
    pub peak: [i32; WIDTH],
    /// per column: top, bottom and colour index of the oscilloscope line
    pub scope: [(i32, i32, usize); WIDTH],
    last_y: i32,
}

/// How far the display is pushed down inside its 16 pixel box
pub fn push_down(doubled: bool) -> i32 {
    if doubled {
        0
    } else {
        2
    }
}

impl Vis {
    pub fn new() -> Vis {
        Vis {
            mode: Mode::Bars,
            fft: Fft::new(),
            sa_peaks: [0; WIDTH],
            sa_data2: [0.0; WIDTH],
            sa_falloff: [0.0; WIDTH],
            bar: [0; WIDTH],
            peak: [0; WIDTH],
            scope: [(0, 0, 0); WIDTH],
            last_y: 0,
        }
    }

    pub fn cycle(&mut self) {
        self.mode = match self.mode {
            Mode::Bars => Mode::Scope,
            Mode::Scope => Mode::Off,
            Mode::Off => Mode::Bars,
        };
    }

    pub fn clear(&mut self) {
        self.sa_peaks = [0; WIDTH];
        self.sa_data2 = [0.0; WIDTH];
        self.sa_falloff = [0.0; WIDTH];
        self.bar = [0; WIDTH];
        self.peak = [0; WIDTH];
        self.scope = [(0, 0, 0); WIDTH];
    }

    /// `samples` are the most recent 1024 output samples (-1..1), oldest first.
    pub fn update(&mut self, samples: &[f32], doubled: bool) {
        if samples.len() < 1024 {
            return;
        }
        let push = push_down(doubled);
        // what Web Audio's getByteTimeDomainData would hand over
        let bytes: Vec<f32> = samples[..1024].iter().map(|s| (s * 128.0 + 128.0).round().clamp(0.0, 255.0)).collect();
        match self.mode {
            Mode::Bars => self.analyzer(&bytes, push),
            Mode::Scope => self.oscilloscope(&bytes, push),
            Mode::Off => {}
        }
    }

    fn analyzer(&mut self, bytes: &[f32], push: i32) {
        let wave: Vec<f32> = bytes.iter().map(|b| (b - 128.0) / 24.0).collect();
        let mut spectral = vec![0.0f32; 512];
        self.fft.run(&wave, &mut spectral);

        let max_freq = 512.0f32;
        let log_max = max_freq.log10();
        let scale = 0.91f32;
        let mut sample = [0.0f32; WIDTH];
        for (x, s) in sample.iter_mut().enumerate() {
            let linear = x as f32 / (WIDTH - 1) as f32 * (max_freq - 1.0);
            let log = 10f32.powf(log_max * x as f32 / (WIDTH - 1) as f32);
            let scaled = (1.0 - scale) * linear + scale * log;
            let i1 = (scaled.floor() as usize).min(511);
            let i2 = (scaled.ceil() as usize).min(511);
            *s = if i1 == i2 {
                spectral[i1]
            } else {
                let f2 = scaled - i1 as f32;
                (1.0 - f2) * spectral[i1] + f2 * spectral[i2]
            };
        }

        let max_height = 15i16;
        for x in 0..WIDTH {
            // "wide" bandwidth: groups of four columns share their average
            let chunk = x & !3;
            let avg = if chunk + 3 >= WIDTH {
                0.0
            } else {
                (sample[chunk] + sample[chunk + 1] + sample[chunk + 2] + sample[chunk + 3]) / 4.0
            };
            let mut data = avg as i16;
            if data >= max_height {
                data = max_height;
            }
            if self.sa_peaks[x] >= max_height * 256 {
                self.sa_peaks[x] = max_height * 256;
            }
            self.sa_falloff[x] -= 12.0 / 16.0;
            if self.sa_falloff[x] <= data as f32 {
                self.sa_falloff[x] = data as f32;
            }
            if self.sa_peaks[x] as f32 <= (self.sa_falloff[x] * 256.0).round() {
                self.sa_peaks[x] = (self.sa_falloff[x] * 256.0) as i16;
                self.sa_data2[x] = 3.0;
            }
            let mut bar_peak = self.sa_peaks[x] / 256;
            self.sa_peaks[x] -= self.sa_data2[x].round() as i16;
            self.sa_data2[x] *= 1.1;
            if self.sa_peaks[x] <= 0 {
                self.sa_peaks[x] = 0;
            }
            if (bar_peak as f32).round() < 1.0 {
                bar_peak = -3;
            }
            self.bar[x] = self.sa_falloff[x].round() as i32 - push;
            self.peak[x] = bar_peak as i32 + 1 - push;
        }
    }

    fn oscilloscope(&mut self, bytes: &[f32], push: i32) {
        let _ = push;
        let slice = 576 / 75; // 7
        for x in 0..WIDTH {
            let amp = bytes[slice * x];
            let mut y = ((amp / 16.0 * 2.0).round() as i32) - 9;
            y = y.clamp(0, HEIGHT - 1);
            let v = y;
            if x == 0 {
                self.last_y = y;
            }
            let (mut top, mut bottom) = (y, self.last_y);
            self.last_y = y;
            if bottom < top {
                std::mem::swap(&mut top, &mut bottom);
                top += 1;
            }
            let color = match v {
                14.. => 4,
                12..=13 => 3,
                10..=11 => 2,
                8..=9 => 1,
                6..=7 => 0,
                4..=5 => 1,
                2..=3 => 2,
                _ => 3,
            };
            self.scope[x] = (top, bottom, color);
        }
    }
}

#[allow(dead_code)]
const _: f32 = PI;
