//! 3D-LUT mit tetraedrischer Interpolation.
//!
//! Umsetzung der in Luxen (2026, arXiv:2610.00203) beschriebenen Methode für
//! RGB→CMYK: 16 Bit pro Kanal, grobes Gitter, Tetraeder-Interpolation. Für
//! 17³/33³/65³/129³/257³ Gitter ist der 8-Bit-Pfad rein ganzzahlig.

use rayon::prelude::*;

#[inline]
fn tetra_offsets_f32(x: f32, y: f32, z: f32) -> ([(usize, usize, usize); 4], [f32; 4]) {
    let o000 = (0, 0, 0);
    if x >= y {
        if y >= z {
            (
                [o000, (1, 0, 0), (1, 1, 0), (1, 1, 1)],
                [1.0 - x, x - y, y - z, z],
            )
        } else if x >= z {
            (
                [o000, (1, 0, 0), (1, 0, 1), (1, 1, 1)],
                [1.0 - x, x - z, z - y, y],
            )
        } else {
            (
                [o000, (0, 0, 1), (1, 0, 1), (1, 1, 1)],
                [1.0 - z, z - x, x - y, y],
            )
        }
    } else if z >= y {
        (
            [o000, (0, 0, 1), (0, 1, 1), (1, 1, 1)],
            [1.0 - z, z - y, y - x, x],
        )
    } else if z >= x {
        (
            [o000, (0, 1, 0), (0, 1, 1), (1, 1, 1)],
            [1.0 - y, y - z, z - x, x],
        )
    } else {
        (
            [o000, (0, 1, 0), (1, 1, 0), (1, 1, 1)],
            [1.0 - y, y - x, x - z, z],
        )
    }
}

#[inline]
fn tetra_offsets_int(x: u32, y: u32, z: u32, scale: u32) -> ([(usize, usize, usize); 4], [u32; 4]) {
    let o000 = (0, 0, 0);
    if x >= y {
        if y >= z {
            (
                [o000, (1, 0, 0), (1, 1, 0), (1, 1, 1)],
                [scale - x, x - y, y - z, z],
            )
        } else if x >= z {
            (
                [o000, (1, 0, 0), (1, 0, 1), (1, 1, 1)],
                [scale - x, x - z, z - y, y],
            )
        } else {
            (
                [o000, (0, 0, 1), (1, 0, 1), (1, 1, 1)],
                [scale - z, z - x, x - y, y],
            )
        }
    } else if z >= y {
        (
            [o000, (0, 0, 1), (0, 1, 1), (1, 1, 1)],
            [scale - z, z - y, y - x, x],
        )
    } else if z >= x {
        (
            [o000, (0, 1, 0), (0, 1, 1), (1, 1, 1)],
            [scale - y, y - z, z - x, x],
        )
    } else {
        (
            [o000, (0, 1, 0), (1, 1, 0), (1, 1, 1)],
            [scale - y, y - x, x - z, z],
        )
    }
}

#[inline]
fn index_of(r: usize, g: usize, b: usize, n: usize) -> usize {
    (r * n + g) * n + b
}

fn validate_resolution(n: usize) -> usize {
    assert!(
        n >= 3 && !n.is_power_of_two() && (n - 1).is_power_of_two(),
        "LUT-Auflösung muss 2^k + 1 sein (z. B. 17, 33, 65)"
    );
    n
}

/// CMYK-LUT mit 16-Bit-Stützstellen. Der Speicherbedarf beträgt 8 Bytes pro Knoten.
#[derive(Clone)]
pub struct CmykLut {
    n: usize,
    nodes: Vec<[u16; 4]>,
}

impl CmykLut {
    /// `f(r, g, b)` liefert CMYK in [0,1]. Die Knoten werden parallel ausgewertet.
    pub fn build<F>(n: usize, f: F) -> Self
    where
        F: Fn(f32, f32, f32) -> [f32; 4] + Sync,
    {
        let n = validate_resolution(n);
        let inv = 1.0 / (n - 1) as f32;
        let mut nodes = vec![[0u16; 4]; n * n * n];
        nodes.par_iter_mut().enumerate().for_each(|(idx, dst)| {
            let b = idx % n;
            let g = (idx / n) % n;
            let r = idx / (n * n);
            let out = f(r as f32 * inv, g as f32 * inv, b as f32 * inv);
            for c in 0..4 {
                dst[c] = (out[c].clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
            }
        });
        Self { n, nodes }
    }

    pub fn resolution(&self) -> usize {
        self.n
    }

    pub fn node(&self, r: usize, g: usize, b: usize) -> [u16; 4] {
        self.nodes[index_of(r, g, b, self.n)]
    }

    /// Rein ganzzahlige Interpolation für 8-Bit-RGB (12-Bit-Gewichte, keine Division zur Laufzeit).
    /// Die Koordinaten werden so abgebildet, dass 0 und 255 exakt auf den Eckknoten landen.
    pub fn sample_u8(&self, rgb: [u8; 3]) -> [u16; 4] {
        const W_BITS: u32 = 12;
        const W_SCALE: u32 = 1 << W_BITS;
        let n1 = (self.n - 1) as u32;
        let coord = |v: u8| -> (usize, u32) {
            let c = ((v as u32 * n1 * W_SCALE) + 127) / 255;
            ((c >> W_BITS) as usize, c & (W_SCALE - 1))
        };
        let (r0, x) = coord(rgb[0]);
        let (g0, y) = coord(rgb[1]);
        let (b0, z) = coord(rgb[2]);
        let (off, w) = tetra_offsets_int(x, y, z, W_SCALE);
        let n = self.n;
        let r1 = (r0 + 1).min(n - 1);
        let g1 = (g0 + 1).min(n - 1);
        let b1 = (b0 + 1).min(n - 1);
        let mut sum = [0u32; 4];
        for k in 0..4 {
            let r = if off[k].0 == 0 { r0 } else { r1 };
            let g = if off[k].1 == 0 { g0 } else { g1 };
            let b = if off[k].2 == 0 { b0 } else { b1 };
            let node = self.nodes[index_of(r, g, b, n)];
            for c in 0..4 {
                sum[c] += w[k] * node[c] as u32;
            }
        }
        let round = W_SCALE >> 1;
        [
            ((sum[0] + round) >> W_BITS) as u16,
            ((sum[1] + round) >> W_BITS) as u16,
            ((sum[2] + round) >> W_BITS) as u16,
            ((sum[3] + round) >> W_BITS) as u16,
        ]
    }

    /// Tetraedrische Interpolation mit Gleitkommagewichten (für 16-Bit-Export).
    pub fn sample_f32(&self, rgb: [f32; 3]) -> [f32; 4] {
        let n1 = (self.n - 1) as f32;
        let rf = rgb[0].clamp(0.0, 1.0) * n1;
        let gf = rgb[1].clamp(0.0, 1.0) * n1;
        let bf = rgb[2].clamp(0.0, 1.0) * n1;
        let r0 = rf.floor() as usize;
        let g0 = gf.floor() as usize;
        let b0 = bf.floor() as usize;
        let r1 = (r0 + 1).min(self.n - 1);
        let g1 = (g0 + 1).min(self.n - 1);
        let b1 = (b0 + 1).min(self.n - 1);
        let x = (rf - r0 as f32).clamp(0.0, 1.0);
        let y = (gf - g0 as f32).clamp(0.0, 1.0);
        let z = (bf - b0 as f32).clamp(0.0, 1.0);
        let (off, w) = tetra_offsets_f32(x, y, z);
        let mut out = [0.0f32; 4];
        for k in 0..4 {
            let r = if off[k].0 == 0 { r0 } else { r1 };
            let g = if off[k].1 == 0 { g0 } else { g1 };
            let b = if off[k].2 == 0 { b0 } else { b1 };
            let node = self.nodes[index_of(r, g, b, self.n)];
            for c in 0..4 {
                out[c] += w[k] * node[c] as f32;
            }
        }
        out.map(|v| v / 65535.0)
    }

    pub fn approx_bytes(&self) -> usize {
        self.nodes.len() * 8
    }
}

/// 3-Kanal-LUT mit f32-Stützstellen (z. B. für den OKLab-Zielfarbraum der Vorschau).
#[derive(Clone)]
pub struct FloatLut3 {
    n: usize,
    nodes: Vec<[f32; 3]>,
}

impl FloatLut3 {
    pub fn build<F>(n: usize, f: F) -> Self
    where
        F: Fn(f32, f32, f32) -> [f32; 3] + Sync,
    {
        let n = validate_resolution(n);
        let inv = 1.0 / (n - 1) as f32;
        let mut nodes = vec![[0.0f32; 3]; n * n * n];
        nodes.par_iter_mut().enumerate().for_each(|(idx, dst)| {
            let b = idx % n;
            let g = (idx / n) % n;
            let r = idx / (n * n);
            *dst = f(r as f32 * inv, g as f32 * inv, b as f32 * inv);
        });
        Self { n, nodes }
    }

    pub fn resolution(&self) -> usize {
        self.n
    }

    #[inline]
    fn interpolate(&self, rf: f32, gf: f32, bf: f32) -> [f32; 3] {
        let r0 = rf.floor() as usize;
        let g0 = gf.floor() as usize;
        let b0 = bf.floor() as usize;
        let r1 = (r0 + 1).min(self.n - 1);
        let g1 = (g0 + 1).min(self.n - 1);
        let b1 = (b0 + 1).min(self.n - 1);
        let x = (rf - r0 as f32).clamp(0.0, 1.0);
        let y = (gf - g0 as f32).clamp(0.0, 1.0);
        let z = (bf - b0 as f32).clamp(0.0, 1.0);
        let (off, w) = tetra_offsets_f32(x, y, z);
        let mut out = [0.0f32; 3];
        for k in 0..4 {
            let r = if off[k].0 == 0 { r0 } else { r1 };
            let g = if off[k].1 == 0 { g0 } else { g1 };
            let b = if off[k].2 == 0 { b0 } else { b1 };
            let node = self.nodes[index_of(r, g, b, self.n)];
            for c in 0..3 {
                out[c] += w[k] * node[c];
            }
        }
        out
    }

    pub fn sample_f32(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n1 = (self.n - 1) as f32;
        self.interpolate(
            rgb[0].clamp(0.0, 1.0) * n1,
            rgb[1].clamp(0.0, 1.0) * n1,
            rgb[2].clamp(0.0, 1.0) * n1,
        )
    }

    pub fn sample_u8(&self, rgb: [u8; 3]) -> [f32; 3] {
        let n1 = (self.n - 1) as f32 / 255.0;
        self.interpolate(rgb[0] as f32 * n1, rgb[1] as f32 * n1, rgb[2] as f32 * n1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn linear_func(r: f32, g: f32, b: f32) -> [f32; 4] {
        [
            0.05 + 0.8 * r + 0.1 * b,
            0.10 + 0.5 * g + 0.2 * r,
            0.02 + 0.9 * b + 0.05 * g,
            0.01 + 0.3 * r + 0.3 * g + 0.3 * b,
        ]
    }

    #[test]
    fn tetrahedral_interpolation_reproduces_linear_functions_exactly() {
        let lut = CmykLut::build(17, linear_func);
        for rgb in [
            [0, 0, 0],
            [255, 255, 255],
            [17, 99, 201],
            [128, 128, 128],
            [1, 254, 77],
        ] {
            let got = lut.sample_u8(rgb);
            let expected = linear_func(
                rgb[0] as f32 / 255.0,
                rgb[1] as f32 / 255.0,
                rgb[2] as f32 / 255.0,
            );
            for c in 0..4 {
                let e = (expected[c] * 65535.0).round() as i32;
                assert!(
                    (got[c] as i32 - e).abs() <= 1,
                    "rgb={rgb:?} c={c} got={} expected={e}",
                    got[c]
                );
            }
        }
        let f = lut.sample_f32([0.33, 0.71, 0.12]);
        let e = linear_func(0.33, 0.71, 0.12);
        for c in 0..4 {
            assert!((f[c] - e[c]).abs() < 1e-4, "c={c} {f:?} vs {e:?}");
        }
    }

    #[test]
    fn corners_are_exact() {
        let lut = CmykLut::build(33, |r, g, b| [1.0 - r, 1.0 - g, 1.0 - b, (1.0 - r).min(g)]);
        assert_eq!(lut.sample_u8([0, 0, 0]), [65535, 65535, 65535, 0]);
        assert_eq!(lut.sample_u8([255, 255, 255]), [0, 0, 0, 0]);
        assert_eq!(lut.sample_u8([255, 0, 255]), [0, 65535, 0, 0]);
    }

    #[test]
    fn float_lut_is_exact_for_linear_function() {
        let lut = FloatLut3::build(17, |r, g, b| [r * 0.5 + 0.1, g * 0.8 + 0.2, b * 0.3 + 0.4]);
        let got = lut.sample_u8([51, 128, 230]);
        let e = [
            51.0 / 255.0 * 0.5 + 0.1,
            128.0 / 255.0 * 0.8 + 0.2,
            230.0 / 255.0 * 0.3 + 0.4,
        ];
        for c in 0..3 {
            assert!((got[c] - e[c]).abs() < 1e-5);
        }
    }

    #[test]
    fn sample_f32_grid_matches_nodes() {
        let lut = CmykLut::build(17, |r, g, b| [r, g, b, (r + g + b) / 3.0]);
        let got = lut.sample_f32([0.5, 0.25, 0.75]);
        assert!((got[0] - 0.5).abs() < 1e-4);
        assert!((got[1] - 0.25).abs() < 1e-4);
        assert!((got[2] - 0.75).abs() < 1e-4);
        assert!((got[3] - 0.5).abs() < 1e-4);
    }
}
