//! The sound of a source, from the thread that receives it to the one that mixes it. Each
//! source has its own clock, never quite equal to the mixer's: read at a fixed pace, it
//! would run out or pile up. It is read a little faster or slower, as needed.

use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex};

use crate::input::lock;

pub const RATE: usize = 48_000;
/// What is mixed at once: 10 ms.
pub const BLOCK: usize = RATE / 100;
/// Left and right.
pub type Sample = [f32; 2];

const MS: usize = RATE / 1000;
/// Kept at most: the longest delay and something more.
const KEEP: usize = 2 * RATE;
/// Further than this from what there should be, it is put right at once.
const FAR: f64 = 150.0 * MS as f64;
/// How much faster or slower at most: it cannot be heard.
const BEND: f64 = 0.003;

const TAPS: usize = 32;
const PHASES: usize = 256;

/// Windowed sine for each position between two samples.
static KERNEL: LazyLock<Vec<[f32; TAPS]>> = LazyLock::new(|| {
    use std::f64::consts::PI;
    (0..=PHASES)
        .map(|p| {
            let taps: [f64; TAPS] = std::array::from_fn(|k| {
                let x = k as f64 - (TAPS / 2 - 1) as f64 - p as f64 / PHASES as f64;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { (PI * x).sin() / (PI * x) };
                let w = (x / (TAPS / 2) as f64).clamp(-1.0, 1.0);
                sinc * (0.42 + 0.5 * (PI * w).cos() + 0.08 * (2.0 * PI * w).cos())
            });
            let sum: f64 = taps.iter().sum();
            taps.map(|t| (t / sum) as f32)
        })
        .collect()
});

#[derive(Default)]
struct Store {
    data: VecDeque<Sample>,
    /// The largest packet that has come.
    packet: usize,
}

#[derive(Default)]
pub struct Feed(Mutex<Store>);

impl Feed {
    pub fn push(&self, samples: impl ExactSizeIterator<Item = Sample>) {
        let mut s = lock(&self.0);
        s.packet = s.packet.max(samples.len()).min(RATE / 4);
        s.data.extend(samples);
        let extra = s.data.len().saturating_sub(KEEP);
        s.data.drain(..extra);
    }

    /// Another source is going to use it.
    pub fn reset(&self) {
        *lock(&self.0) = Store::default();
    }
}

/// Where the mixer is in a feed.
pub struct Reader {
    /// In store beyond the size of the packets.
    margin: usize,
    running: bool,
    /// Between the first sample in store and the next.
    phase: f64,
    /// How much more there is than there should be, smoothed.
    error: f64,
    delay: usize,
    /// More in store for a source that comes in bursts.
    extra: usize,
    blocks: usize,
}

impl Default for Reader {
    /// For what comes from outside.
    fn default() -> Reader {
        Reader::new(30)
    }
}

impl Reader {
    /// The steadier the source, the less `margin_ms` it needs.
    pub fn new(margin_ms: usize) -> Reader {
        Reader { margin: margin_ms * MS, running: false, phase: 0.0, error: 0.0, delay: 0, extra: 0, blocks: 0 }
    }

    /// Fills `out`; with silence if there is nothing.
    pub fn read(&mut self, feed: &Feed, delay_ms: u32, out: &mut [Sample; BLOCK]) {
        *out = [[0.0; 2]; BLOCK];
        let mut s = lock(&feed.0);
        let delay = delay_ms as usize * MS;
        let target = s.packet + self.margin + self.extra + delay;
        let mut fade_in = false;
        if !self.running {
            if s.data.len() < target + TAPS {
                return;
            }
            let old = s.data.len() - target - TAPS;
            s.data.drain(..old);
            *self = Reader { running: true, phase: 0.0, error: 0.0, delay, blocks: 0, ..*self };
            fade_in = true;
        }
        let error = s.data.len() as f64 - TAPS as f64 - target as f64;
        self.error += (error - self.error) * 0.02;
        let step = 1.0 + (self.error / RATE as f64 * 0.05).clamp(-BEND, BEND);
        let need = (self.phase + step * BLOCK as f64) as usize + 1 + TAPS;
        // Seen one block ahead, to end softly.
        let short = s.data.len() < need + BLOCK;
        let fade_out = short || self.delay != delay || self.error.abs() > FAR;
        let data = s.data.make_contiguous();
        for (i, o) in out.iter_mut().enumerate() {
            let at = self.phase + step * i as f64;
            let from = at as usize;
            let Some(window) = data.get(from..from + TAPS) else { break };
            let p = (at - from as f64) * PHASES as f64;
            let (a, b, t) = (&KERNEL[p as usize], &KERNEL[p as usize + 1], p.fract() as f32);
            for (k, x) in window.iter().enumerate() {
                let c = a[k] + (b[k] - a[k]) * t;
                o[0] += x[0] * c;
                o[1] += x[1] * c;
            }
        }
        let end = self.phase + step * BLOCK as f64;
        let used = (end as usize).min(s.data.len());
        self.phase = end.fract();
        s.data.drain(..used);
        self.blocks += 1;
        for (i, o) in out.iter_mut().enumerate() {
            let at = i as f32 / BLOCK as f32;
            let g = if fade_in { at } else { 1.0 } * if fade_out { 1.0 - at } else { 1.0 };
            *o = o.map(|v| v * g);
        }
        if fade_out {
            self.running = false;
            // It runs out often: more in store. Otherwise it was just a pause.
            self.extra = if short && self.blocks < 1000 { (self.extra + 10 * MS).min(60 * MS) } else { 0 };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone from a source whose clock is `drift` off, during `seconds`; returns how far
    /// each sample is from what the previous two foretell, at worst, and the final store.
    fn tone(drift: f64, seconds: usize) -> (f32, usize) {
        let (feed, mut reader) = (Feed::default(), Reader::default());
        let w = 2.0 * std::f64::consts::PI * 440.0 / RATE as f64;
        let (mut made, mut due) = (0usize, 0.0);
        let mut heard = Vec::new();
        for _ in 0..seconds * 100 {
            due += BLOCK as f64 * (1.0 + drift);
            // In packets of 1024, as many codecs do.
            while made + 1024 <= due as usize {
                feed.push((made..made + 1024).map(|n| [(w * n as f64).sin() as f32; 2]));
                made += 1024;
            }
            let mut out = [[0.0; 2]; BLOCK];
            reader.read(&feed, 0, &mut out);
            heard.extend(out.iter().map(|s| s[0]));
        }
        let steady = &heard[RATE..];
        let k = 2.0 * w.cos() as f32;
        let worst = steady.windows(3).map(|v| (v[2] - (k * v[1] - v[0])).abs()).fold(0.0, f32::max);
        let left = lock(&feed.0).data.len();
        (worst, left)
    }

    #[test]
    fn clocks_that_differ() {
        for drift in [0.0, 200e-6, -200e-6] {
            let (worst, left) = tone(drift, 120);
            assert!(worst < 0.002, "{drift}: salto de {worst}");
            assert!((30 * MS..90 * MS).contains(&left), "{drift}: quedan {left}");
        }
    }

    #[test]
    fn nothing_and_back() {
        let (feed, mut reader) = (Feed::default(), Reader::default());
        let mut out = [[1.0; 2]; BLOCK];
        reader.read(&feed, 0, &mut out);
        assert_eq!(out, [[0.0; 2]; BLOCK]);
        feed.push(vec![[0.5; 2]; 100 * MS].into_iter());
        let mut last = 0.0;
        for i in 0..12 {
            reader.read(&feed, 0, &mut out);
            for s in &out {
                // No clicks, neither coming nor going.
                assert!((s[0] - last).abs() < 0.01, "bloque {i}");
                last = s[0];
            }
        }
        assert_eq!(last, 0.0);
    }

    #[test]
    fn delay() {
        let (feed, mut reader) = (Feed::default(), Reader::default());
        let mut heard = Vec::new();
        for i in 0..100 {
            feed.push(vec![[if i >= 50 { 1.0 } else { 0.0 }; 2]; BLOCK].into_iter());
            let mut out = [[0.0; 2]; BLOCK];
            reader.read(&feed, 200, &mut out);
            heard.extend(out);
        }
        let ms = heard.iter().position(|s| s[0] > 0.5).unwrap() / MS - 500;
        assert!((225..260).contains(&ms), "{ms}");
    }
}
