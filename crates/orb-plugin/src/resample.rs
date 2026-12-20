//! The deterministic resampler from the engine's 44.1 kHz to the host's rate (task-197).
//!
//! A fixed-ratio windowed-sinc interpolator: host frame `j` is the engine signal at the engine
//! position `x = j * 44100 / rate - delay`, kept as an exact rational (an integer and a
//! remainder), from the `2W` engine frames around it, each weighted by a Blackman-Harris
//! windowed sinc whose cutoff is 0.94 of the lower Nyquist frequency. The weights of each phase
//! are normalized to a sum of 1. Everything is computed in f64 from the frame index alone: the
//! output does not depend on how the host splits its buffers, and nothing reads a clock.
//!
//! `delay = 64 + W` engine frames: the frames a host frame needs end 64 frames before
//! `j * 44100 / rate`, so the engine block they lie in has been rendered with the host events
//! up to that host frame (`crate::core`). The plugin reports `delay * rate / 44100`, rounded up,
//! as its latency.

use orb_engine::frame::TAP_WIDTH;

use crate::core::{AuxOut, BLOCK, BlockOut, DEVICE_OUTPUTS};

/// The engine's rate.
pub const ENGINE_RATE: u32 = 44_100;

/// The kernel's half width in engine frames when the host rate is at least 44.1 kHz.
const HALF: usize = 32;

/// The phases precomputed at most (more distinct phases are computed per frame).
const MAX_TABLE_PHASES: u64 = 4096;

/// The cutoff, a fraction of the lower Nyquist frequency.
const CUTOFF: f64 = 0.94;

/// Where the engine's frames come from.
pub trait Blocks {
    /// The next engine block: [`BLOCK`] frames of interleaved stereo int16, and their taps.
    fn next_block(&mut self) -> BlockOut<'_>;
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The weights of phase `p` (the fraction `p / den` of an engine frame) for a kernel of half
/// width `half` and cutoff `cutoff`: tap `i` is engine frame `base - half + 1 + i`.
fn weights(den: u64, half: usize, cutoff: f64, p: u64, w: &mut [f64]) {
    let frac = p as f64 / den as f64;
    let half = half as f64;
    let mut sum = 0.0;
    for (i, x) in w.iter_mut().enumerate() {
        let d = (i as f64 - half + 1.0) - frac;
        let t = d / half;
        let win = if t.abs() >= 1.0 {
            0.0
        } else {
            let a = std::f64::consts::PI * t;
            0.35875 + 0.48829 * a.cos() + 0.14128 * (2.0 * a).cos() + 0.01168 * (3.0 * a).cos()
        };
        let s = if d == 0.0 {
            1.0
        } else {
            let a = std::f64::consts::PI * cutoff * d;
            a.sin() / a
        };
        *x = cutoff * s * win;
        sum += *x;
    }
    for x in w.iter_mut() {
        *x /= sum;
    }
}

/// The resampler's state for one host rate.
pub struct Resampler {
    /// Engine frames per host frame, `num / den`, reduced.
    num: u64,
    den: u64,
    /// The kernel's half width `W` in engine frames.
    half: usize,
    /// The delay in engine frames (`64 + W`).
    delay: i64,
    /// The normalized cutoff (cycles per engine frame times 2).
    cutoff: f64,
    /// `den` phases of `2W` weights, when `den` is small enough.
    table: Option<Box<[f64]>>,
    /// The weights of one phase, computed per frame when there is no table.
    scratch: Box<[f64]>,
    /// The position of the next host frame: `pos + rem / den` engine frames, before the delay.
    pos: i64,
    rem: u64,
    /// The last engine frames, indexed by `frame & mask` (frames before 0 are silence).
    ring: Box<[[i16; 2]]>,
    /// Their taps (task-256), indexed as `ring`.
    taps: Box<[[f32; TAP_WIDTH]]>,
    mask: usize,
    /// The next engine frame to be written into the ring.
    next: i64,
}

impl Resampler {
    /// A resampler from 44.1 kHz to `rate` (not 44.1 kHz itself, which needs none).
    pub fn new(rate: u32) -> Resampler {
        let rate = rate.max(1) as u64;
        let g = gcd(ENGINE_RATE as u64, rate);
        let (num, den) = (ENGINE_RATE as u64 / g, rate / g);
        // below 44.1 kHz the cutoff falls to the host's Nyquist frequency and the kernel widens
        let ratio = num as f64 / den as f64;
        let scale = if ratio > 1.0 { 1.0 / ratio } else { 1.0 };
        let half = (HALF as f64 / scale).ceil() as usize;
        let cutoff = CUTOFF * scale;
        // the kernel, the block ahead and, rendered before an event, one block more
        // (`render_before`), with a block to spare
        let cap = (2 * half + 4 * BLOCK).next_power_of_two();
        let mut r = Resampler {
            num,
            den,
            half,
            delay: (BLOCK + half) as i64,
            cutoff,
            table: None,
            scratch: vec![0.0; 2 * half].into_boxed_slice(),
            pos: 0,
            rem: 0,
            ring: vec![[0; 2]; cap].into_boxed_slice(),
            taps: vec![[0.0; TAP_WIDTH]; cap].into_boxed_slice(),
            mask: cap - 1,
            next: 0,
        };
        if den <= MAX_TABLE_PHASES {
            let mut t = vec![0.0; den as usize * 2 * half];
            for (p, w) in t.chunks_mut(2 * half).enumerate() {
                weights(den, half, cutoff, p as u64, w);
            }
            r.table = Some(t.into_boxed_slice());
        }
        r
    }

    /// The delay in host frames, rounded up: what the plugin adds to its reported latency.
    pub fn latency(&self) -> u32 {
        // rounded up, so the reported latency is never shorter than the delay
        (self.delay as u64 * self.den).div_ceil(self.num) as u32
    }

    /// The engine frames the next host frame needs end here (inclusive).
    fn needs(&self) -> i64 {
        self.pos - self.delay + self.half as i64
    }

    /// Puts the next engine block's frames into the ring.
    fn push(&mut self, b: BlockOut) {
        let taps = b.taps.as_chunks::<TAP_WIDTH>().0;
        for (&[fl, fr], t) in b.main.as_chunks::<2>().0.iter().zip(taps) {
            let i = self.next as usize & self.mask;
            self.ring[i] = [fl, fr];
            self.taps[i] = *t;
            self.next += 1;
        }
    }

    /// Renders, ahead of their time, the engine blocks whose first frame plays at or before host
    /// frame `host - 1` after the host's latency compensation ([`Resampler::latency`]): engine
    /// frame `b` plays at host frame `(b + delay) * den / num`, compensated
    /// `(b + delay) * den / num - latency`, a fraction of a frame early at most (the latency is
    /// rounded up). An event at `host` then reaches only the blocks that start after frame
    /// `host - 1`, within a frame of it or later (`crate::core`, task-226).
    pub fn render_before(&mut self, host: u64, engine: &mut impl Blocks) {
        let limit = (host as i128 - 1 + self.latency() as i128) * self.num as i128;
        while (self.next as i128 + self.delay as i128) * (self.den as i128) <= limit {
            self.push(engine.next_block());
        }
    }

    /// Fills `l` and `r` with host frames, and frames `at..at + l.len()` of the buses of `aux`
    /// with the taps resampled the same way, pulling engine blocks from `engine` as they are
    /// needed. A bus that is `None` costs nothing.
    pub fn fill(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        aux: &mut AuxOut,
        at: usize,
        engine: &mut impl Blocks,
    ) {
        for (j, (ol, or)) in l.iter_mut().zip(r.iter_mut()).enumerate() {
            while self.next <= self.needs() {
                self.push(engine.next_block());
            }
            let base = self.pos - self.delay;
            let first = base - self.half as i64 + 1;
            let n = 2 * self.half;
            let w: &[f64] = match &self.table {
                Some(t) => {
                    let p = self.rem as usize;
                    &t[p * n..(p + 1) * n]
                }
                None => {
                    weights(
                        self.den,
                        self.half,
                        self.cutoff,
                        self.rem,
                        &mut self.scratch,
                    );
                    &self.scratch
                }
            };
            let (mut sl, mut sr) = (0.0f64, 0.0f64);
            for (i, &k) in w.iter().enumerate() {
                let f = (first + i as i64) as usize & self.mask;
                let [a, b] = self.ring[f];
                sl += k * a as f64;
                sr += k * b as f64;
            }
            *ol = (sl / 32768.0) as f32;
            *or = (sr / 32768.0) as f32;
            for (c, a) in aux.iter_mut().enumerate() {
                if let Some([al, ar]) = a {
                    // the mono tap on both sides; a device's with its echoes (task-364), each
                    // side resampled
                    let sides = if c < DEVICE_OUTPUTS { 2 } else { 1 };
                    let mut s = [0.0f64; 2];
                    for (side, s) in s.iter_mut().enumerate().take(sides) {
                        for (i, &k) in w.iter().enumerate() {
                            let t = &self.taps[(first + i as i64) as usize & self.mask];
                            *s += k * crate::core::side(t, c, side) as f64;
                        }
                    }
                    al[at + j] = s[0] as f32;
                    ar[at + j] = s[sides - 1] as f32;
                }
            }
            self.rem += self.num;
            self.pos += (self.rem / self.den) as i64;
            self.rem %= self.den;
        }
    }
}

/// A stereo f32 stream from one rate to another, for the effect plugins (task-351): the host's
/// input to the engine's 44.1 kHz and the engine's output back, with [`Resampler`]'s kernel
/// (the same windowed sinc, cutoff and widths, [`weights`]).
///
/// Output frame `k` is the input signal at input position `k * from / to - W` (`W` the
/// kernel's half width in input frames), from the `2W` input frames around it; input frames
/// before the first are silence. So output frame `k` needs the input frames up to
/// `floor(k * from / to)`: [`Converter::pull`] gives it once they have been pushed. Everything
/// is f64 and depends on the frame indices only.
pub struct Converter {
    /// Input frames per output frame, `num / den`, reduced.
    num: u64,
    den: u64,
    half: usize,
    cutoff: f64,
    table: Option<Box<[f64]>>,
    scratch: Box<[f64]>,
    /// The next output frame's position, `pos + rem / den` input frames, before the delay.
    pos: i64,
    rem: u64,
    ring: Box<[[f32; 2]]>,
    mask: usize,
    /// The next input frame to be pushed.
    next: i64,
}

impl Converter {
    /// A converter from rate `from` to rate `to`.
    pub fn new(from: u32, to: u32) -> Converter {
        let (from, to) = (from.max(1) as u64, to.max(1) as u64);
        let g = gcd(from, to);
        let (num, den) = (from / g, to / g);
        // the cutoff falls to the output's Nyquist frequency when the output is the slower,
        // and the kernel widens with it (as `Resampler::new`)
        let ratio = num as f64 / den as f64;
        let scale = if ratio > 1.0 { 1.0 / ratio } else { 1.0 };
        let half = (HALF as f64 / scale).ceil() as usize;
        let cutoff = CUTOFF * scale;
        // the kernel and the frames a host call or an engine block pushes before a pull
        let cap = (2 * half + 8 * BLOCK + 2 * (ratio.ceil() as usize)).next_power_of_two();
        let table = (den <= MAX_TABLE_PHASES).then(|| {
            let mut t = vec![0.0; den as usize * 2 * half];
            for (p, w) in t.chunks_mut(2 * half).enumerate() {
                weights(den, half, cutoff, p as u64, w);
            }
            t.into_boxed_slice()
        });
        Converter {
            num,
            den,
            half,
            cutoff,
            table,
            scratch: vec![0.0; 2 * half].into_boxed_slice(),
            pos: 0,
            rem: 0,
            ring: vec![[0.0; 2]; cap].into_boxed_slice(),
            mask: cap - 1,
            next: 0,
        }
    }

    /// The kernel's half width `W` in input frames: the converter's delay.
    pub fn half(&self) -> usize {
        self.half
    }

    /// The input frames held at most between pulls (the ring's size less the kernel).
    pub fn capacity(&self) -> usize {
        self.ring.len() - 2 * self.half
    }

    /// The next input frame.
    pub fn push(&mut self, x: [f32; 2]) {
        self.ring[self.next as usize & self.mask] = x;
        self.next += 1;
    }

    /// The next output frame, once the input frames it needs have been pushed.
    pub fn pull(&mut self) -> Option<[f32; 2]> {
        if self.pos >= self.next {
            return None;
        }
        let first = self.pos - 2 * self.half as i64 + 1;
        let n = 2 * self.half;
        let w: &[f64] = match &self.table {
            Some(t) => {
                let p = self.rem as usize;
                &t[p * n..(p + 1) * n]
            }
            None => {
                weights(
                    self.den,
                    self.half,
                    self.cutoff,
                    self.rem,
                    &mut self.scratch,
                );
                &self.scratch
            }
        };
        let (mut sl, mut sr) = (0.0f64, 0.0f64);
        for (i, &k) in w.iter().enumerate() {
            let f = first + i as i64;
            if f >= 0 {
                let [a, b] = self.ring[f as usize & self.mask];
                sl += k * a as f64;
                sr += k * b as f64;
            }
        }
        self.rem += self.num;
        self.pos += (self.rem / self.den) as i64;
        self.rem %= self.den;
        Some([sl as f32, sr as f32])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::AUX_OUTPUTS;
    use orb_engine::frame::TAP_ECHO;

    /// A sine of 100 engine frames, left, and its negation, right.
    /// Its taps: channel c is the sample times `c + 1` (mono, on both sides of its bus); each
    /// device's echoes (task-364) the sample times 1/4 on the left and -1/4 on the right.
    struct Sine {
        k: u64,
        block: [i16; 2 * BLOCK],
        taps: [f32; TAP_WIDTH * BLOCK],
    }

    impl Sine {
        fn new() -> Sine {
            Sine {
                k: 0,
                block: [0; 2 * BLOCK],
                taps: [0.0; TAP_WIDTH * BLOCK],
            }
        }
    }

    impl Blocks for Sine {
        fn next_block(&mut self) -> BlockOut<'_> {
            let taps = self.taps.as_chunks_mut::<TAP_WIDTH>().0;
            for (f, t) in self.block.as_chunks_mut::<2>().0.iter_mut().zip(taps) {
                let a = 2.0 * std::f64::consts::PI * self.k as f64 / 100.0;
                let v = (10000.0 * a.sin()) as i16;
                f[0] = v;
                f[1] = -v;
                for (c, x) in t.iter_mut().enumerate() {
                    let g = match c {
                        c if c < TAP_ECHO => (c + 1) as f32,
                        c if (c - TAP_ECHO).is_multiple_of(2) => 0.25,
                        _ => -0.25,
                    };
                    *x = v as f32 / 32768.0 * g;
                }
                self.k += 1;
            }
            BlockOut {
                main: &self.block,
                taps: &self.taps,
            }
        }
    }

    fn run(rate: u32, frames: usize, chunk: usize) -> Vec<f32> {
        run_aux(rate, frames, chunk, false).0
    }

    /// The main output interleaved, and with `aux` the four buses (each interleaved).
    fn run_aux(rate: u32, frames: usize, chunk: usize, aux: bool) -> (Vec<f32>, Vec<Vec<f32>>) {
        let mut r = Resampler::new(rate);
        let mut sine = Sine::new();
        let (mut l, mut rr) = (vec![0f32; frames], vec![0f32; frames]);
        let mut buses = vec![vec![0f32; frames]; 2 * AUX_OUTPUTS];
        let mut i = 0;
        while i < frames {
            let n = chunk.min(frames - i);
            let mut it = buses.iter_mut();
            let mut a: AuxOut = std::array::from_fn(|_| {
                let (bl, br) = (it.next().unwrap(), it.next().unwrap());
                aux.then_some([&mut bl[..], &mut br[..]])
            });
            r.fill(&mut l[i..i + n], &mut rr[i..i + n], &mut a, i, &mut sine);
            i += n;
        }
        let main = l.into_iter().zip(rr).flat_map(|(a, b)| [a, b]).collect();
        let buses = buses
            .chunks(2)
            .map(|p| p[0].iter().zip(&p[1]).flat_map(|(&a, &b)| [a, b]).collect())
            .collect();
        (main, buses)
    }

    #[test]
    fn the_taps_are_resampled_as_the_main_output() {
        for rate in [48_000, 22_050] {
            let (main, buses) = run_aux(rate, 3000, 333, true);
            assert_eq!(
                main,
                run(rate, 3000, 3000),
                "the buses do not change the main output"
            );
            for (c, b) in buses.iter().enumerate() {
                assert_eq!(
                    *b,
                    run_aux(rate, 3000, 7, true).1[c],
                    "rate {rate}, bus {c}"
                );
                // both sides of the bus are the left sample times c + 1 (the main output's
                // right is the negated sample), a device's with its echoes, +1/4 on the left
                // and -1/4 on the right
                let e = if c < DEVICE_OUTPUTS { 0.25 } else { 0.0 };
                for (j, (&x, &m)) in b.iter().zip(&main).enumerate() {
                    let want = if j % 2 == 0 {
                        m * ((c + 1) as f32 + e)
                    } else {
                        -m * ((c + 1) as f32 - e)
                    };
                    assert!((x - want).abs() < 1e-6, "rate {rate}, bus {c}, sample {j}");
                }
            }
        }
    }

    #[test]
    fn the_ratio_is_reduced_and_the_latency_rounded() {
        let r = Resampler::new(48_000);
        assert_eq!((r.num, r.den, r.half), (147, 160, 32));
        // (64 + 32) * 48000 / 44100 = 104.49
        assert_eq!(r.latency(), 105);
        let r = Resampler::new(96_000);
        assert_eq!(r.latency(), 209);
        let r = Resampler::new(22_050);
        assert_eq!((r.num, r.den, r.half), (2, 1, 64));
        assert_eq!(r.latency(), 64);
    }

    #[test]
    fn the_output_does_not_depend_on_the_chunks() {
        for rate in [48_000, 22_050, 96_000, 44_101] {
            let a = run(rate, 5000, 5000);
            for chunk in [1, 7, 64, 333] {
                assert_eq!(a, run(rate, 5000, chunk), "rate {rate}, chunk {chunk}");
            }
        }
    }

    #[test]
    fn a_sine_comes_out_delayed_by_the_latency() {
        // 441 Hz at 44.1 kHz (period 100 frames) is 441 Hz at 48 kHz: period 48000/441 frames
        let out = run(48_000, 4000, 4000);
        let r = Resampler::new(48_000);
        let d = r.delay as f64 * 48_000.0 / 44_100.0;
        let mut worst = 0.0f64;
        for j in 500..4000 {
            let t = (j as f64 - d) * 44_100.0 / 48_000.0;
            let want = 10000.0 * (2.0 * std::f64::consts::PI * t / 100.0).sin() / 32768.0;
            worst = worst.max((out[2 * j] as f64 - want).abs());
            assert_eq!(out[2 * j], -out[2 * j + 1]);
        }
        // the int16 truncation of the source alone is up to 1/32768
        assert!(worst < 2e-4, "worst error {worst}");
    }
}
