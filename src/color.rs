//! Farbmathematik: RGB/XYZ/CIELAB/OKLab/OKLCh, Delta-E und hue-selektive Masken.
//!
//! Alle RGB-Arbeitsräume werden mit exakten Primärmatrizen und Transferfunktionen
//! verarbeitet, damit die Pipeline ohne zusätzliche LUT-Interpolation arbeitet.

/// ICC-PCS-Weißpunkt D50 (abgeleitet aus x=0,34567, y=0,35850).
pub const D50: [f32; 3] = [0.9642957, 1.0, 0.8251046];
/// D65-Weißpunkt (abgeleitet aus x=0,31272, y=0,32903).
pub const D65: [f32; 3] = [0.9504559, 1.0, 1.0890578];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Xyz {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lab {
    /// L* 0..100
    pub l: f32,
    /// a* ca. -128..127
    pub a: f32,
    /// b* ca. -128..127
    pub b: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Oklab {
    pub l: f32,
    pub a: f32,
    pub b: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Oklch {
    /// 0..1
    pub l: f32,
    /// Chroma (unbegrenzt, praktisch 0..0.45)
    pub c: f32,
    /// Hue in Grad [0, 360)
    pub h: f32,
}

impl Oklab {
    #[inline]
    pub const fn new(l: f32, a: f32, b: f32) -> Self {
        Self { l, a, b }
    }

    #[inline]
    pub fn to_oklch(self) -> Oklch {
        let c = (self.a * self.a + self.b * self.b).sqrt();
        let h = self.b.atan2(self.a).to_degrees().rem_euclid(360.0);
        Oklch {
            l: self.l,
            c,
            h: if c < 1e-8 { 0.0 } else { h },
        }
    }
}

impl Oklch {
    #[inline]
    pub fn to_oklab(self) -> Oklab {
        let rad = self.h.to_radians();
        Oklab {
            l: self.l,
            a: self.c * rad.cos(),
            b: self.c * rad.sin(),
        }
    }
}

// ---------------------------------------------------------------------------
// Transferfunktionen
// ---------------------------------------------------------------------------

/// sRGB EOTF (encoded -> linear).
#[inline]
pub fn srgb_to_linear(v: f32) -> f32 {
    let sign = v.signum();
    let a = v.abs();
    let out = if a <= 0.04045 {
        a / 12.92
    } else {
        ((a + 0.055) / 1.055).powf(2.4)
    };
    sign * out
}

/// sRGB OETF (linear -> encoded). Werte außerhalb [0,1] werden vorzeichenerhaltend behandelt.
#[inline]
pub fn linear_to_srgb(v: f32) -> f32 {
    let sign = v.signum();
    let a = v.abs();
    let out = if a <= 0.0031308 {
        12.92 * a
    } else {
        1.055 * a.powf(1.0 / 2.4) - 0.055
    };
    sign * out
}

/// ProPhoto/ROMM RGB reine Gamma-1.8-Kodierung (wie im moxcms-Profil).
#[inline]
pub fn prophoto_to_linear(v: f32) -> f32 {
    let sign = v.signum();
    sign * v.abs().powf(1.8)
}

#[inline]
pub fn linear_to_prophoto(v: f32) -> f32 {
    let sign = v.signum();
    sign * v.abs().powf(1.0 / 1.8)
}

// ---------------------------------------------------------------------------
// Matrizen
// ---------------------------------------------------------------------------

const SRGB_TO_XYZ_D65: [[f32; 3]; 3] = [
    [0.4123908, 0.35758434, 0.18048079],
    [0.21263901, 0.7151687, 0.072192315],
    [0.019330819, 0.11919478, 0.95053214],
];

const XYZ_D65_TO_SRGB: [[f32; 3]; 3] = [
    [3.2409699, -1.5373832, -0.49861076],
    [-0.96924365, 1.8759675, 0.04155506],
    [0.05563008, -0.20397696, 1.0569715],
];

const P3_TO_XYZ_D65: [[f32; 3]; 3] = [
    [0.48657095, 0.2656677, 0.19821729],
    [0.22897457, 0.69173855, 0.07928691],
    [0.0, 0.04511338, 1.0439444],
];

const ADOBE_TO_XYZ_D65: [[f32; 3]; 3] = [
    [0.57666904, 0.18555824, 0.18822865],
    [0.29734498, 0.62736356, 0.07529146],
    [0.02703136, 0.07068885, 0.99133754],
];

const REC2020_TO_XYZ_D65: [[f32; 3]; 3] = [
    [0.63695806, 0.1446169, 0.16888098],
    [0.2627002, 0.67799807, 0.059301715],
    [0.0, 0.028072694, 1.0609851],
];

const PROPHOTO_TO_XYZ_D50: [[f32; 3]; 3] = [
    [0.7977605, 0.13518584, 0.03134935],
    [0.28807113, 0.7118432, 0.00008565396],
    [0.0, 0.0, 0.8251046],
];

const XYZ_D50_TO_PROPHOTO: [[f32; 3]; 3] = [
    [1.3459433, -0.2556075, -0.0511118],
    [-0.5445989, 1.5081673, 0.0205351],
    [0.0, 0.0, 1.2118128],
];

// Bradford D50 <-> D65
const D50_TO_D65: [[f32; 3]; 3] = [
    [0.9555766, -0.0230393, 0.0631636],
    [-0.0282895, 1.0099416, 0.0210077],
    [0.0122982, -0.0204830, 1.3299098],
];

const D65_TO_D50: [[f32; 3]; 3] = [
    [1.0478112, 0.0228866, -0.0501270],
    [0.0295424, 0.9904844, -0.0170491],
    [-0.0092345, 0.0150436, 0.7521316],
];

// OKLab (CSS Color 4 / Björn Ottosson, aktualisierte Matrizen)
const XYZ_D65_TO_LMS: [[f32; 3]; 3] = [
    [0.81902244, 0.36190626, -0.12887378],
    [0.032983654, 0.92928686, 0.036144666],
    [0.04817719, 0.26423953, 0.6335478],
];

const LMS_TO_OKLAB: [[f32; 3]; 3] = [
    [0.21045426, 0.7936178, -0.004072043],
    [1.9779985, -2.4285922, 0.4505937],
    [0.025904037, 0.7827717, -0.80867577],
];

const OKLAB_TO_LMS: [[f32; 3]; 3] = [
    [1.0, 0.39633778, 0.21580376],
    [1.0, -0.10556135, -0.06385417],
    [1.0, -0.08948418, -1.2914855],
];

const LMS_TO_XYZ_D65: [[f32; 3]; 3] = [
    [1.2268799, -0.557815, 0.28139105],
    [-0.040575746, 1.1122868, -0.07171106],
    [-0.07637294, -0.42149332, 1.586924],
];

#[inline]
fn mul3(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

#[inline]
pub fn xyz_d50_to_d65(xyz: [f32; 3]) -> [f32; 3] {
    mul3(&D50_TO_D65, xyz)
}

#[inline]
pub fn xyz_d65_to_d50(xyz: [f32; 3]) -> [f32; 3] {
    mul3(&D65_TO_D50, xyz)
}

// ---------------------------------------------------------------------------
// CIE XYZ / Lab (D50)
// ---------------------------------------------------------------------------

#[inline]
fn lab_f(t: f32) -> f32 {
    const EPS: f32 = 216.0 / 24389.0;
    const KAPPA: f32 = 24389.0 / 27.0;
    if t > EPS {
        t.cbrt()
    } else {
        (KAPPA * t + 16.0) / 116.0
    }
}

#[inline]
fn lab_f_inv(t: f32) -> f32 {
    const DELTA: f32 = 6.0 / 29.0;
    if t > DELTA {
        t * t * t
    } else {
        3.0 * DELTA * DELTA * (t - 4.0 / 29.0)
    }
}

pub fn xyz_d50_to_lab(xyz: [f32; 3]) -> Lab {
    let fx = lab_f(xyz[0] / D50[0]);
    let fy = lab_f(xyz[1] / D50[1]);
    let fz = lab_f(xyz[2] / D50[2]);
    Lab {
        l: 116.0 * fy - 16.0,
        a: 500.0 * (fx - fy),
        b: 200.0 * (fy - fz),
    }
}

pub fn lab_to_xyz_d50(lab: Lab) -> [f32; 3] {
    let fy = (lab.l + 16.0) / 116.0;
    let fx = fy + lab.a / 500.0;
    let fz = fy - lab.b / 200.0;
    [
        lab_f_inv(fx) * D50[0],
        lab_f_inv(fy) * D50[1],
        lab_f_inv(fz) * D50[2],
    ]
}

// ---------------------------------------------------------------------------
// OKLab / OKLCh
// ---------------------------------------------------------------------------

pub fn xyz_d65_to_oklab(xyz: [f32; 3]) -> Oklab {
    let lms = mul3(&XYZ_D65_TO_LMS, xyz);
    let l_ = lms[0].cbrt();
    let m_ = lms[1].cbrt();
    let s_ = lms[2].cbrt();
    let lab = mul3(&LMS_TO_OKLAB, [l_, m_, s_]);
    Oklab::new(lab[0], lab[1], lab[2])
}

pub fn oklab_to_xyz_d65(oklab: Oklab) -> [f32; 3] {
    let lms_ = mul3(&OKLAB_TO_LMS, [oklab.l, oklab.a, oklab.b]);
    let lms = [
        lms_[0] * lms_[0] * lms_[0],
        lms_[1] * lms_[1] * lms_[1],
        lms_[2] * lms_[2] * lms_[2],
    ];
    mul3(&LMS_TO_XYZ_D65, lms)
}

pub fn oklab_to_xyz_d50(oklab: Oklab) -> [f32; 3] {
    xyz_d65_to_d50(oklab_to_xyz_d65(oklab))
}

pub fn xyz_d50_to_oklab(xyz: [f32; 3]) -> Oklab {
    xyz_d65_to_oklab(xyz_d50_to_d65(xyz))
}

pub fn oklab_to_lab(oklab: Oklab) -> Lab {
    xyz_d50_to_lab(oklab_to_xyz_d50(oklab))
}

pub fn lab_to_oklab(lab: Lab) -> Oklab {
    xyz_d50_to_oklab(lab_to_xyz_d50(lab))
}

pub fn srgb_to_oklab(rgb: [f32; 3]) -> Oklab {
    let lin = [
        srgb_to_linear(rgb[0]),
        srgb_to_linear(rgb[1]),
        srgb_to_linear(rgb[2]),
    ];
    let xyz = mul3(&SRGB_TO_XYZ_D65, lin);
    xyz_d65_to_oklab(xyz)
}

/// Ungeclampte sRGB-Kodierung (Werte können außerhalb [0,1] liegen).
pub fn oklab_to_srgb_linear(oklab: Oklab) -> [f32; 3] {
    let xyz = oklab_to_xyz_d65(oklab);
    mul3(&XYZ_D65_TO_SRGB, xyz)
}

pub fn oklab_to_srgb(oklab: Oklab) -> [f32; 3] {
    let lin = oklab_to_srgb_linear(oklab);
    [
        linear_to_srgb(lin[0]),
        linear_to_srgb(lin[1]),
        linear_to_srgb(lin[2]),
    ]
}

pub fn oklab_to_srgb8(oklab: Oklab) -> [u8; 3] {
    let rgb = oklab_to_srgb(oklab);
    [
        (rgb[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (rgb[1].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        (rgb[2].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
    ]
}

pub fn prophoto_to_xyz_d50(rgb: [f32; 3]) -> [f32; 3] {
    let lin = [
        prophoto_to_linear(rgb[0]),
        prophoto_to_linear(rgb[1]),
        prophoto_to_linear(rgb[2]),
    ];
    mul3(&PROPHOTO_TO_XYZ_D50, lin)
}

pub fn prophoto_to_oklab(rgb: [f32; 3]) -> Oklab {
    xyz_d50_to_oklab(prophoto_to_xyz_d50(rgb))
}

pub fn oklab_to_prophoto(oklab: Oklab) -> [f32; 3] {
    xyz_d50_to_prophoto_encoded(oklab_to_xyz_d50(oklab))
}

/// XYZ (D50) → kodiertes ProPhoto RGB (Gamma 1.8).
pub fn xyz_d50_to_prophoto_encoded(xyz: [f32; 3]) -> [f32; 3] {
    let lin = mul3(&XYZ_D50_TO_PROPHOTO, xyz);
    [
        linear_to_prophoto(lin[0]),
        linear_to_prophoto(lin[1]),
        linear_to_prophoto(lin[2]),
    ]
}

/// XYZ (D50) → kodiertes sRGB (D65).
pub fn xyz_d50_to_srgb_encoded(xyz: [f32; 3]) -> [f32; 3] {
    let d65 = xyz_d50_to_d65(xyz);
    let lin = mul3(&XYZ_D65_TO_SRGB, d65);
    [
        linear_to_srgb(lin[0]),
        linear_to_srgb(lin[1]),
        linear_to_srgb(lin[2]),
    ]
}

#[inline]
pub fn in_srgb_gamut(oklab: Oklab) -> bool {
    let lin = oklab_to_srgb_linear(oklab);
    lin[0] >= -1e-4
        && lin[0] <= 1.0001
        && lin[1] >= -1e-4
        && lin[1] <= 1.0001
        && lin[2] >= -1e-4
        && lin[2] <= 1.0001
}

/// Gibt die sRGB-Darstellung zurück, wenn die Farbe hineinpasst.
pub fn oklab_to_srgb_checked(oklab: Oklab) -> Option<[f32; 3]> {
    let lin = oklab_to_srgb_linear(oklab);
    if lin.iter().all(|v| *v >= -1e-4 && *v <= 1.0001) {
        Some([
            linear_to_srgb(lin[0]).clamp(0.0, 1.0),
            linear_to_srgb(lin[1]).clamp(0.0, 1.0),
            linear_to_srgb(lin[2]).clamp(0.0, 1.0),
        ])
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Eingebaute RGB-Farbräume (exakte Dekodierung)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinRgbSpace {
    Srgb,
    DisplayP3,
    AdobeRgb,
    ProPhoto,
    Rec2020,
}

impl BuiltinRgbSpace {
    pub fn label(self) -> &'static str {
        match self {
            BuiltinRgbSpace::Srgb => "sRGB",
            BuiltinRgbSpace::DisplayP3 => "Display P3",
            BuiltinRgbSpace::AdobeRgb => "Adobe RGB (1998)",
            BuiltinRgbSpace::ProPhoto => "ProPhoto RGB",
            BuiltinRgbSpace::Rec2020 => "Rec. 2020",
        }
    }

    pub fn oklch_name(self) -> &'static str {
        match self {
            BuiltinRgbSpace::Srgb => "srgb",
            BuiltinRgbSpace::DisplayP3 => "display-p3",
            BuiltinRgbSpace::AdobeRgb => "a98-rgb",
            BuiltinRgbSpace::ProPhoto => "prophoto-rgb",
            BuiltinRgbSpace::Rec2020 => "rec2020",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key.to_ascii_lowercase().replace('_', "-").as_str() {
            "srgb" => Some(BuiltinRgbSpace::Srgb),
            "display-p3" | "p3" => Some(BuiltinRgbSpace::DisplayP3),
            "adobe-rgb" | "adobergb" | "a98-rgb" => Some(BuiltinRgbSpace::AdobeRgb),
            "prophoto" | "prophoto-rgb" | "romm" => Some(BuiltinRgbSpace::ProPhoto),
            "rec2020" | "rec-2020" | "bt2020" => Some(BuiltinRgbSpace::Rec2020),
            _ => None,
        }
    }

    /// Exakte Dekodierung vom kodierten RGB [0,1] nach OKLab.
    pub fn to_oklab(self, rgb: [f32; 3]) -> Oklab {
        match self {
            BuiltinRgbSpace::Srgb => srgb_to_oklab(rgb),
            BuiltinRgbSpace::DisplayP3 => {
                let lin = [
                    srgb_to_linear(rgb[0]),
                    srgb_to_linear(rgb[1]),
                    srgb_to_linear(rgb[2]),
                ];
                xyz_d65_to_oklab(mul3(&P3_TO_XYZ_D65, lin))
            }
            BuiltinRgbSpace::AdobeRgb => {
                let lin = [
                    rgb[0].max(0.0).powf(2.19921875),
                    rgb[1].max(0.0).powf(2.19921875),
                    rgb[2].max(0.0).powf(2.19921875),
                ];
                xyz_d65_to_oklab(mul3(&ADOBE_TO_XYZ_D65, lin))
            }
            BuiltinRgbSpace::ProPhoto => {
                let lin = [
                    prophoto_to_linear(rgb[0]),
                    prophoto_to_linear(rgb[1]),
                    prophoto_to_linear(rgb[2]),
                ];
                xyz_d50_to_oklab(mul3(&PROPHOTO_TO_XYZ_D50, lin))
            }
            BuiltinRgbSpace::Rec2020 => {
                let lin = rgb.map(|v| {
                    let a = v.abs();
                    let out = if a < 0.0812428582986315 {
                        a / 4.5
                    } else {
                        ((a + 0.09929682680944) / 1.09929682680944).powf(1.0 / 0.45)
                    };
                    v.signum() * out
                });
                xyz_d65_to_oklab(mul3(&REC2020_TO_XYZ_D65, lin))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Delta E
// ---------------------------------------------------------------------------

#[inline]
pub fn delta_e_ok(a: Oklab, b: Oklab) -> f32 {
    let dl = a.l - b.l;
    let da = a.a - b.a;
    let db = a.b - b.b;
    (dl * dl + da * da + db * db).sqrt()
}

/// CIEDE2000 mit kL = kC = kH = 1.
pub fn delta_e_2000(lab1: Lab, lab2: Lab) -> f32 {
    let (l1, a1, b1) = (lab1.l as f64, lab1.a as f64, lab1.b as f64);
    let (l2, a2, b2) = (lab2.l as f64, lab2.a as f64, lab2.b as f64);

    let c1 = (a1 * a1 + b1 * b1).sqrt();
    let c2 = (a2 * a2 + b2 * b2).sqrt();
    let c_bar = (c1 + c2) / 2.0;
    let c_bar7 = c_bar.powi(7);
    let g = 0.5 * (1.0 - (c_bar7 / (c_bar7 + 25f64.powi(7))).sqrt());

    let a1p = (1.0 + g) * a1;
    let a2p = (1.0 + g) * a2;
    let c1p = (a1p * a1p + b1 * b1).sqrt();
    let c2p = (a2p * a2p + b2 * b2).sqrt();

    let h1p = if b1 == 0.0 && a1p == 0.0 {
        0.0
    } else {
        b1.atan2(a1p).to_degrees().rem_euclid(360.0)
    };
    let h2p = if b2 == 0.0 && a2p == 0.0 {
        0.0
    } else {
        b2.atan2(a2p).to_degrees().rem_euclid(360.0)
    };

    let dlp = l2 - l1;
    let dcp = c2p - c1p;
    let dhp = if c1p * c2p == 0.0 {
        0.0
    } else {
        let d = h2p - h1p;
        if d > 180.0 {
            d - 360.0
        } else if d < -180.0 {
            d + 360.0
        } else {
            d
        }
    };
    let dhp_big = 2.0 * (c1p * c2p).sqrt() * (dhp.to_radians() / 2.0).sin();

    let l_bar_p = (l1 + l2) / 2.0;
    let c_bar_p = (c1p + c2p) / 2.0;
    let h_bar_p = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };

    let t = 1.0 - 0.17 * (h_bar_p - 30.0).to_radians().cos()
        + 0.24 * (2.0 * h_bar_p).to_radians().cos()
        + 0.32 * (3.0 * h_bar_p + 6.0).to_radians().cos()
        - 0.20 * (4.0 * h_bar_p - 63.0).to_radians().cos();

    let d_theta = 30.0 * (-((h_bar_p - 275.0) / 25.0).powi(2)).exp();
    let c_bar_p7 = c_bar_p.powi(7);
    let r_c = 2.0 * (c_bar_p7 / (c_bar_p7 + 25f64.powi(7))).sqrt();
    let l50 = (l_bar_p - 50.0).powi(2);
    let s_l = 1.0 + (0.015 * l50) / (20.0 + l50).sqrt();
    let s_c = 1.0 + 0.045 * c_bar_p;
    let s_h = 1.0 + 0.015 * c_bar_p * t;
    let r_t = -r_c * (2.0 * d_theta.to_radians()).sin();

    let term_l = dlp / s_l;
    let term_c = dcp / s_c;
    let term_h = dhp_big / s_h;

    let de = (term_l * term_l + term_c * term_c + term_h * term_h + r_t * term_c * term_h).sqrt();
    de as f32
}

// ---------------------------------------------------------------------------
// Hue-selektive Masken (OKLCh)
// ---------------------------------------------------------------------------

#[inline]
pub fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    if (edge1 - edge0).abs() < f32::EPSILON {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Zirkulärer Abstand zweier Hue-Winkel in Grad [0, 180].
#[inline]
pub fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    if d > 180.0 { 360.0 - d } else { d }
}

/// Weiche Bandmaske: 1 innerhalb `width`, weicher Abfall über `feather`.
#[inline]
pub fn band_weight(hue: f32, center: f32, width: f32, feather: f32) -> f32 {
    let d = hue_distance(hue, center);
    if d <= width {
        1.0
    } else if d >= width + feather || feather <= f32::EPSILON {
        0.0
    } else {
        1.0 - smoothstep(width, width + feather, d)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_reference_values() {
        let white = srgb_to_oklab([1.0, 1.0, 1.0]);
        assert!((white.l - 1.0).abs() < 2e-4, "white L={}", white.l);
        assert!(white.a.abs() < 2e-4 && white.b.abs() < 2e-4);

        let red = srgb_to_oklab([1.0, 0.0, 0.0]);
        assert!((red.l - 0.627955).abs() < 2e-4, "red L={}", red.l);
        assert!((red.a - 0.224863).abs() < 2e-4, "red a={}", red.a);
        assert!((red.b - 0.125846).abs() < 2e-4, "red b={}", red.b);

        let blue = srgb_to_oklab([0.0, 0.0, 1.0]);
        assert!((blue.l - 0.452014).abs() < 2e-4, "blue L={}", blue.l);
        let lch = blue.to_oklch();
        assert!((lch.h - 264.05).abs() < 0.2, "blue hue={}", lch.h);
    }

    #[test]
    fn oklab_srgb_roundtrip() {
        for rgb in [
            [0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
            [0.2, 0.6, 0.9],
            [0.93, 0.41, 0.08],
            [0.05, 0.77, 0.31],
        ] {
            let back = oklab_to_srgb(srgb_to_oklab(rgb));
            for i in 0..3 {
                assert!((back[i] - rgb[i]).abs() < 2e-4, "{rgb:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn lab_roundtrip_and_white() {
        let white = xyz_d50_to_lab(D50);
        assert!((white.l - 100.0).abs() < 1e-2);
        assert!(white.a.abs() < 1e-2 && white.b.abs() < 1e-2);
        let lab = Lab {
            l: 54.29,
            a: 80.81,
            b: 69.89,
        };
        let back = xyz_d50_to_lab(lab_to_xyz_d50(lab));
        assert!((back.l - lab.l).abs() < 0.02);
        assert!((back.a - lab.a).abs() < 0.05);
        assert!((back.b - lab.b).abs() < 0.05);
    }

    #[test]
    fn ciede2000_sharma_reference_pairs() {
        let pairs = [
            ((50.0, 2.6772, -79.7751), (50.0, 0.0, -82.7485), 2.0425),
            ((50.0, 3.1571, -77.2803), (50.0, 0.0, -82.7485), 2.8615),
            ((50.0, 2.8361, -74.0200), (50.0, 0.0, -82.7485), 3.4412),
            ((50.0, -1.3802, -84.2814), (50.0, 0.0, -82.7485), 1.0000),
            ((50.0, 0.0, 0.0), (50.0, -1.0, 2.0), 2.3669),
            ((50.0, -1.0, 2.0), (50.0, 0.0, 0.0), 2.3669),
            ((50.0, 2.49, -0.001), (50.0, -2.49, 0.0009), 7.1792),
            ((50.0, 2.49, -0.001), (50.0, -2.49, 0.0010), 7.1792),
            ((50.0, 2.49, -0.001), (50.0, -2.49, 0.0011), 7.2195),
            ((50.0, 2.49, -0.001), (50.0, -2.49, 0.0012), 7.2195),
            ((50.0, -0.001, 2.49), (50.0, 0.0009, -2.49), 4.8045),
            (
                (60.2574, -34.0099, 36.2677),
                (60.4626, -34.1751, 39.4387),
                1.2644,
            ),
            (
                (63.0109, -31.0961, -5.8663),
                (62.8187, -29.7946, -4.0864),
                1.2630,
            ),
            (
                (35.0831, -44.1164, 3.7933),
                (35.0232, -40.0716, 1.5901),
                1.8645,
            ),
            (
                (22.7233, 20.0904, -46.6940),
                (23.0331, 14.9730, -42.5619),
                2.0373,
            ),
        ];
        for ((l1, a1, b1), (l2, a2, b2), expected) in pairs {
            let got = delta_e_2000(
                Lab {
                    l: l1,
                    a: a1,
                    b: b1,
                },
                Lab {
                    l: l2,
                    a: a2,
                    b: b2,
                },
            );
            assert!(
                (got - expected).abs() < 2e-3,
                "got {got}, expected {expected}"
            );
        }
    }

    #[test]
    fn band_mask_is_smooth_and_circular() {
        assert_eq!(band_weight(264.0, 264.0, 40.0, 25.0), 1.0);
        assert_eq!(band_weight(224.0, 264.0, 40.0, 25.0), 1.0);
        assert_eq!(band_weight(199.0, 264.0, 40.0, 25.0), 0.0);
        assert_eq!(band_weight(10.0, 350.0, 40.0, 25.0), 1.0);
        let mid = band_weight(214.0, 264.0, 40.0, 25.0);
        assert!(mid > 0.0 && mid < 1.0);
        // Rot bleibt bei Blau-Selektion unberührt
        assert_eq!(band_weight(29.0, 264.0, 40.0, 25.0), 0.0);
    }
}
