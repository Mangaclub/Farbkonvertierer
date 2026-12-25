//! Image loading, EXIF orientation, ICC extraction, preview downsampling and exports.

use std::io::{BufRead, Cursor, Seek};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use image::metadata::Orientation;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageReader, RgbImage, imageops::FilterType,
};

/// Bundled demo image for GUI startup.
pub const SAMPLE_PNG: &[u8] = include_bytes!("../assets/sample.png");

/// Full-resolution source image as RGB16 (encoded in the embedded/selected source profile).
pub struct SourceImage {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub pixels16: Vec<[u16; 3]>,
    pub embedded_icc: Option<Vec<u8>>,
    pub was_16bit: bool,
}

impl SourceImage {
    pub fn pixel16(&self, x: u32, y: u32) -> [u16; 3] {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        self.pixels16[(y as usize) * self.width as usize + x as usize]
    }

    pub fn pixel_f32(&self, x: u32, y: u32) -> [f32; 3] {
        let p = self.pixel16(x, y);
        [
            p[0] as f32 / 65535.0,
            p[1] as f32 / 65535.0,
            p[2] as f32 / 65535.0,
        ]
    }
}

fn decode_image<R: BufRead + Seek>(
    reader: ImageReader<R>,
    path: PathBuf,
    label: &str,
) -> Result<SourceImage> {
    let reader = reader
        .with_guessed_format()
        .with_context(|| format!("Could not detect image format of '{label}'"))?;
    let mut decoder = reader
        .into_decoder()
        .with_context(|| format!("Could not decode image '{label}'"))?;
    let icc = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut dyn_img = DynamicImage::from_decoder(decoder)
        .with_context(|| format!("Could not decode image '{label}'"))?;
    dyn_img.apply_orientation(orientation);

    let was_16bit = matches!(
        dyn_img.color(),
        image::ColorType::Rgb16
            | image::ColorType::Rgba16
            | image::ColorType::L16
            | image::ColorType::La16
    );
    let rgb16 = dyn_img.into_rgb16();
    let width = rgb16.width();
    let height = rgb16.height();
    let raw = rgb16.into_raw();
    let mut pixels16 = Vec::with_capacity((width as usize) * (height as usize));
    for chunk in raw.as_chunks::<3>().0 {
        pixels16.push(*chunk);
    }

    Ok(SourceImage {
        path,
        width,
        height,
        pixels16,
        embedded_icc: icc,
        was_16bit,
    })
}

pub fn load_source_image(path: &Path) -> Result<SourceImage> {
    let reader = ImageReader::open(path)
        .with_context(|| format!("Could not open image '{}'", path.display()))?;
    decode_image(reader, path.to_path_buf(), &path.display().to_string())
}

/// Load image from memory (e.g. bundled sample image).
pub fn load_source_from_memory(name: &str, bytes: &[u8]) -> Result<SourceImage> {
    let reader = ImageReader::new(Cursor::new(bytes.to_vec()));
    decode_image(reader, PathBuf::from(name), name)
}

/// Preview base: source image downscaled to `max_dim` in RGB8.
#[derive(Clone)]
pub struct PreviewBase {
    pub width: usize,
    pub height: usize,
    pub rgb8: Vec<[u8; 3]>,
}

pub fn make_preview_base(img: &SourceImage, max_dim: u32) -> PreviewBase {
    if img.width <= max_dim && img.height <= max_dim {
        let rgb8 = img
            .pixels16
            .iter()
            .map(|p| {
                [
                    ((p[0] as u32 * 255 + 32767) / 65535) as u8,
                    ((p[1] as u32 * 255 + 32767) / 65535) as u8,
                    ((p[2] as u32 * 255 + 32767) / 65535) as u8,
                ]
            })
            .collect();
        return PreviewBase {
            width: img.width as usize,
            height: img.height as usize,
            rgb8,
        };
    }

    let scale = max_dim as f32 / img.width.max(img.height) as f32;
    let pw = ((img.width as f32 * scale).round() as u32).max(1);
    let ph = ((img.height as f32 * scale).round() as u32).max(1);
    let buf = image::ImageBuffer::<image::Rgb<u16>, Vec<u16>>::from_raw(
        img.width,
        img.height,
        img.pixels16.iter().flat_map(|p| *p).collect(),
    )
    .expect("RGB16 buffer matches dimensions");
    let resized = image::imageops::resize(&buf, pw, ph, FilterType::Lanczos3);
    let rgb8 = resized
        .pixels()
        .map(|p| {
            [
                ((p[0] as u32 * 255 + 32767) / 65535) as u8,
                ((p[1] as u32 * 255 + 32767) / 65535) as u8,
                ((p[2] as u32 * 255 + 32767) / 65535) as u8,
            ]
        })
        .collect();
    PreviewBase {
        width: pw as usize,
        height: ph as usize,
        rgb8,
    }
}

/// Crops a source image region and scales it to `out_w` × `out_h`.
/// Downscaling uses area averaging (box filter); 1:1 is copied exactly.
/// The crop is clamped to image bounds; the output size is at least 1 × 1.
pub fn resample_region(
    img: &SourceImage,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    out_w: usize,
    out_h: usize,
) -> PreviewBase {
    use rayon::prelude::*;

    let x0 = x0.min(img.width.saturating_sub(1));
    let y0 = y0.min(img.height.saturating_sub(1));
    let x1 = x1.clamp(x0 + 1, img.width.max(x0 + 1));
    let y1 = y1.clamp(y0 + 1, img.height.max(y0 + 1));
    let rw = x1 - x0;
    let rh = y1 - y0;
    let out_w = out_w.max(1);
    let out_h = out_h.max(1);
    let src_w = img.width as usize;
    let mut rgb8 = vec![[0u8; 3]; out_w * out_h];

    rgb8.par_chunks_mut(out_w)
        .enumerate()
        .for_each(|(ty, row)| {
            let sy0 = y0 + ((ty as u64 * rh as u64) / out_h as u64) as u32;
            let sy1 = (y0 + (((ty as u64 + 1) * rh as u64) / out_h as u64) as u32)
                .max(sy0 + 1)
                .min(y1);
            for (tx, dst) in row.iter_mut().enumerate() {
                let sx0 = x0 + ((tx as u128 * rw as u128) / out_w as u128) as u32;
                let sx1 = (x0 + (((tx as u128 + 1) * rw as u128) / out_w as u128) as u32)
                    .max(sx0 + 1)
                    .min(x1);
                let mut sum = [0u64; 3];
                let mut count = 0u64;
                for y in sy0..sy1 {
                    let row_base = y as usize * src_w;
                    for x in sx0..sx1 {
                        let p = img.pixels16[row_base + x as usize];
                        sum[0] += p[0] as u64;
                        sum[1] += p[1] as u64;
                        sum[2] += p[2] as u64;
                        count += 1;
                    }
                }
                let denom = count * 65535;
                let to_u8 = |v: u64| ((v * 255 + denom / 2) / denom).min(255) as u8;
                *dst = [to_u8(sum[0]), to_u8(sum[1]), to_u8(sum[2])];
            }
        });

    PreviewBase {
        width: out_w,
        height: out_h,
        rgb8,
    }
}

/// Full-resolution soft-proof output as RGB8.
pub fn save_softproof_png(path: &Path, width: u32, height: u32, rgb8: &[u8]) -> Result<()> {
    if rgb8.len() != width as usize * height as usize * 3 {
        bail!("RGB buffer does not match dimensions");
    }
    image::save_buffer(path, rgb8, width, height, ExtendedColorType::Rgb8)
        .with_context(|| format!("Could not write PNG '{}'", path.display()))
}

/// Saves the four ink plates as grayscale PNGs: `<stem>_C.png` etc.
/// Values: 0 = no ink (white), 255 = 100 % ink (black).
pub fn save_plates_png(
    dir: &Path,
    stem: &str,
    width: u32,
    height: u32,
    cmyk8: &[[u8; 4]],
) -> Result<Vec<PathBuf>> {
    if cmyk8.len() != width as usize * height as usize {
        bail!("CMYK buffer does not match dimensions");
    }
    let names = ["C", "M", "Y", "K"];
    let mut out = Vec::with_capacity(4);
    for (ch, name) in names.iter().enumerate() {
        let plane: Vec<u8> = cmyk8.iter().map(|p| p[ch]).collect();
        let path = dir.join(format!("{stem}_{name}.png"));
        image::save_buffer(&path, &plane, width, height, ExtendedColorType::L8)
            .with_context(|| format!("Could not write plate '{}'", path.display()))?;
        out.push(path);
    }
    Ok(out)
}

/// Export helper: create an RGB8 image from the full frame.
pub fn to_rgb8_image(width: u32, height: u32, rgb: &[u8]) -> Result<RgbImage> {
    RgbImage::from_raw(width, height, rgb.to_vec()).context("Could not create RGB8 buffer")
}

/// Computes the target dimensions for preview images.
pub fn fit_dimensions(src_w: u32, src_h: u32, max_w: f32, max_h: f32) -> (f32, f32) {
    let sx = max_w / src_w as f32;
    let sy = max_h / src_h as f32;
    let s = sx.min(sy).max(0.0);
    (src_w as f32 * s, src_h as f32 * s)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_base_downscales_and_preserves_aspect() {
        let mut pixels16 = Vec::new();
        for y in 0..100u32 {
            for x in 0..200u32 {
                pixels16.push([(x * 65535 / 199) as u16, (y * 65535 / 99) as u16, 32768]);
            }
        }
        let img = SourceImage {
            path: PathBuf::from("synthetic"),
            width: 200,
            height: 100,
            pixels16,
            embedded_icc: None,
            was_16bit: false,
        };
        let p = make_preview_base(&img, 50);
        assert_eq!((p.width, p.height), (50, 25));
        assert_eq!(p.rgb8.len(), 50 * 25);
        let p2 = make_preview_base(&img, 400);
        assert_eq!((p2.width, p2.height), (200, 100));
    }

    #[test]
    fn resample_region_identity_and_area_average() {
        // 4×2 image: columns 0..3 with 16-bit values 0, 10000, 40000, 65535; both rows equal.
        let mut pixels16 = Vec::new();
        for _y in 0..2u32 {
            for x in 0..4u32 {
                let v = [0u16, 10000, 40000, 65535][x as usize];
                pixels16.push([v, 65535 - v, 32768]);
            }
        }
        let img = SourceImage {
            path: PathBuf::from("synthetic"),
            width: 4,
            height: 2,
            pixels16,
            embedded_icc: None,
            was_16bit: false,
        };

        // 1:1 crop (columns 1..3, row 0..1) returns exactly rounded 8-bit values.
        let exact = resample_region(&img, 1, 0, 3, 1, 2, 1);
        assert_eq!((exact.width, exact.height), (2, 1));
        let to8 = |v: u16| ((v as u32 * 255 + 32767) / 65535) as u8;
        assert_eq!(exact.rgb8[0], [to8(10000), to8(55535), to8(32768)]);
        assert_eq!(exact.rgb8[1], [to8(40000), to8(25535), to8(32768)]);

        // Full width downscaled to 2 pixels: average of (0, 10000) and (40000, 65535).
        let avg = resample_region(&img, 0, 0, 4, 2, 2, 1);
        let avg16 = |a: u16, b: u16| (a as u32 + b as u32).div_ceil(2) as u16;
        assert_eq!(avg.rgb8[0][0], to8(avg16(0, 10000)));
        assert_eq!(avg.rgb8[0][1], to8(avg16(65535, 55535)));
        assert_eq!(avg.rgb8[1][0], to8(avg16(40000, 65535)));
        assert_eq!(avg.rgb8[1][1], to8(avg16(25535, 0)));

        // Crop outside image bounds is clamped.
        let clamped = resample_region(&img, 99, 99, 200, 200, 1, 1);
        assert_eq!((clamped.width, clamped.height), (1, 1));
        assert_eq!(clamped.rgb8[0][0], to8(65535));
    }
}
