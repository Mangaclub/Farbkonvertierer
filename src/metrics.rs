//! Farbtreue-Kennzahlen mit Streaming-Histogrammen (keine großen Sortierungen).

use serde::{Deserialize, Serialize};

pub const JND_OK: f32 = 0.02;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Stats {
    pub samples: u64,
    pub mean_de2000: f32,
    pub p95_de2000: f32,
    pub max_de2000: f32,
    pub mean_de_ok: f32,
    pub p95_de_ok: f32,
    pub max_de_ok: f32,
    /// Anteil der Pixel mit ΔEOK > 0,02 (sichtbare Abweichung / Gamut-Komprimierung)
    pub beyond_jnd_pct: f32,
    /// Anteil der Pixel, bei denen OKLCh Local-MINDE aktiv eingreifen musste
    pub mapped_pct: f32,
    pub max_tac_pct: f32,
    pub mean_tac_pct: f32,
    pub mean_ink_pct: [f32; 4],
    pub render_ms: f32,
}

const DE2000_MAX: f32 = 50.0;
const DE2000_BINS: usize = 1000;
const DEOK_MAX: f32 = 0.5;
const DEOK_BINS: usize = 500;

#[derive(Clone)]
pub struct StatsAccumulator {
    n: u64,
    sum_de2000: f64,
    max_de2000: f32,
    hist_de2000: Box<[u32; DE2000_BINS + 1]>,
    sum_deok: f64,
    max_deok: f32,
    hist_deok: Box<[u32; DEOK_BINS + 1]>,
    beyond_jnd: u64,
    mapped: u64,
    sum_tac: f64,
    max_tac: f32,
    sum_ink: [f64; 4],
}

impl Default for StatsAccumulator {
    fn default() -> Self {
        Self {
            n: 0,
            sum_de2000: 0.0,
            max_de2000: 0.0,
            hist_de2000: Box::new([0; DE2000_BINS + 1]),
            sum_deok: 0.0,
            max_deok: 0.0,
            hist_deok: Box::new([0; DEOK_BINS + 1]),
            beyond_jnd: 0,
            mapped: 0,
            sum_tac: 0.0,
            max_tac: 0.0,
            sum_ink: [0.0; 4],
        }
    }
}

impl StatsAccumulator {
    #[inline]
    pub fn add(&mut self, de2000: f32, de_ok: f32, cmyk: [f32; 4], mapped: bool) {
        let d2000 = if de2000.is_finite() {
            de2000.max(0.0)
        } else {
            DE2000_MAX
        };
        let dok = if de_ok.is_finite() {
            de_ok.max(0.0)
        } else {
            DEOK_MAX
        };
        self.n += 1;
        self.sum_de2000 += d2000 as f64;
        if d2000 > self.max_de2000 {
            self.max_de2000 = d2000;
        }
        let b = ((d2000 / DE2000_MAX) * DE2000_BINS as f32).round() as usize;
        self.hist_de2000[b.min(DE2000_BINS)] += 1;

        self.sum_deok += dok as f64;
        if dok > self.max_deok {
            self.max_deok = dok;
        }
        let b = ((dok / DEOK_MAX) * DEOK_BINS as f32).round() as usize;
        self.hist_deok[b.min(DEOK_BINS)] += 1;
        if dok > JND_OK {
            self.beyond_jnd += 1;
        }
        if mapped {
            self.mapped += 1;
        }

        let tac: f32 = cmyk.iter().sum();
        self.sum_tac += tac as f64;
        if tac > self.max_tac {
            self.max_tac = tac;
        }
        for i in 0..4 {
            self.sum_ink[i] += cmyk[i] as f64;
        }
    }

    pub fn merge(&mut self, other: &StatsAccumulator) {
        self.n += other.n;
        self.sum_de2000 += other.sum_de2000;
        self.max_de2000 = self.max_de2000.max(other.max_de2000);
        for i in 0..=DE2000_BINS {
            self.hist_de2000[i] += other.hist_de2000[i];
        }
        self.sum_deok += other.sum_deok;
        self.max_deok = self.max_deok.max(other.max_deok);
        for i in 0..=DEOK_BINS {
            self.hist_deok[i] += other.hist_deok[i];
        }
        self.beyond_jnd += other.beyond_jnd;
        self.mapped += other.mapped;
        self.sum_tac += other.sum_tac;
        self.max_tac = self.max_tac.max(other.max_tac);
        for i in 0..4 {
            self.sum_ink[i] += other.sum_ink[i];
        }
    }

    fn percentile(hist: &[u32], max_value: f32, q: f64) -> f32 {
        let total: u64 = hist.iter().map(|v| *v as u64).sum();
        if total == 0 {
            return 0.0;
        }
        let target = ((total as f64) * q).ceil() as u64;
        let mut acc = 0u64;
        let bins = hist.len() - 1;
        for (i, count) in hist.iter().enumerate() {
            acc += *count as u64;
            if acc >= target {
                return (i as f32 / bins as f32) * max_value;
            }
        }
        max_value
    }

    pub fn finish(self, render_ms: f32) -> Stats {
        if self.n == 0 {
            return Stats {
                render_ms,
                ..Default::default()
            };
        }
        let nf = self.n as f64;
        Stats {
            samples: self.n,
            mean_de2000: (self.sum_de2000 / nf) as f32,
            p95_de2000: Self::percentile(self.hist_de2000.as_ref(), DE2000_MAX, 0.95),
            max_de2000: self.max_de2000,
            mean_de_ok: (self.sum_deok / nf) as f32,
            p95_de_ok: Self::percentile(self.hist_deok.as_ref(), DEOK_MAX, 0.95),
            max_de_ok: self.max_deok,
            beyond_jnd_pct: self.beyond_jnd as f32 / self.n as f32 * 100.0,
            mapped_pct: self.mapped as f32 / self.n as f32 * 100.0,
            max_tac_pct: self.max_tac * 100.0,
            mean_tac_pct: (self.sum_tac / nf) as f32 * 100.0,
            mean_ink_pct: [
                (self.sum_ink[0] / nf) as f32 * 100.0,
                (self.sum_ink[1] / nf) as f32 * 100.0,
                (self.sum_ink[2] / nf) as f32 * 100.0,
                (self.sum_ink[3] / nf) as f32 * 100.0,
            ],
            render_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn streaming_stats_match_expectations() {
        let mut acc = StatsAccumulator::default();
        for i in 0..100 {
            let de_ok = i as f32 * 0.001; // 0..0.099
            acc.add(de_ok * 20.0, de_ok, [0.1, 0.1, 0.1, 0.7], i >= 50);
        }
        let s = acc.finish(1.0);
        assert_eq!(s.samples, 100);
        assert!((s.mean_de_ok - 0.0495).abs() < 0.001);
        assert!(s.p95_de_ok >= 0.09 && s.p95_de_ok <= 0.10);
        assert!(s.mapped_pct >= 49.0 && s.mapped_pct <= 51.0);
        assert!((s.mean_tac_pct - 100.0).abs() < 0.01);
    }
}
