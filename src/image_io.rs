//! Image loading, EXIF orientation, ICC extraction, preview downsampling and exports.

use std::fs::File;
use std::io::{BufRead, BufWriter, Cursor, Seek, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use image::metadata::Orientation;
use image::{DynamicImage, ImageDecoder, ImageReader};

/// Bundled demo image for GUI startup.
pub const SAMPLE_PNG: &[u8] = include_bytes!("../assets/sample.png");

/// Compact source pixel storage: 8-bit sources stay RGB8 (3 bytes/px),
/// higher-precision sources stay RGB16 (6 bytes/px) to keep large images usable.
pub enum SourcePixels {
    Rgb8(Vec<u8>),
    Rgb16(Vec<u16>),
}

impl SourcePixels {
    pub fn len(&self) -> usize {
        match self {
            SourcePixels::Rgb8(raw) => raw.len() / 3,
            SourcePixels::Rgb16(raw) => raw.len() / 3,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn pixel16_at(&self, index: usize) -> [u16; 3] {
        match self {
            SourcePixels::Rgb8(raw) => {
                let p = &raw[index * 3..index * 3 + 3];
                [p[0] as u16 * 257, p[1] as u16 * 257, p[2] as u16 * 257]
            }
            SourcePixels::Rgb16(raw) => {
                let p = &raw[index * 3..index * 3 + 3];
                [p[0], p[1], p[2]]
            }
        }
    }

    pub fn pixel_f32_at(&self, index: usize) -> [f32; 3] {
        match self {
            SourcePixels::Rgb8(raw) => {
                let p = &raw[index * 3..index * 3 + 3];
                [
                    p[0] as f32 / 255.0,
                    p[1] as f32 / 255.0,
                    p[2] as f32 / 255.0,
                ]
            }
            SourcePixels::Rgb16(raw) => {
                let p = &raw[index * 3..index * 3 + 3];
                [
                    p[0] as f32 / 65535.0,
                    p[1] as f32 / 65535.0,
                    p[2] as f32 / 65535.0,
                ]
            }
        }
    }

    pub fn pixel_u8_at(&self, index: usize) -> [u8; 3] {
        match self {
            SourcePixels::Rgb8(raw) => {
                let p = &raw[index * 3..index * 3 + 3];
                [p[0], p[1], p[2]]
            }
            SourcePixels::Rgb16(raw) => {
                let p = &raw[index * 3..index * 3 + 3];
                [
                    ((p[0] as u32 * 255 + 32767) / 65535) as u8,
                    ((p[1] as u32 * 255 + 32767) / 65535) as u8,
                    ((p[2] as u32 * 255 + 32767) / 65535) as u8,
                ]
            }
        }
    }
}

/// Full-resolution source image (encoded in the embedded/selected source profile).
pub struct SourceImage {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub pixels: SourcePixels,
    pub embedded_icc: Option<Vec<u8>>,
    pub was_16bit: bool,
}

impl SourceImage {
    pub fn from_rgb8(
        path: PathBuf,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        embedded_icc: Option<Vec<u8>>,
    ) -> Self {
        assert_eq!(pixels.len(), width as usize * height as usize * 3);
        Self {
            path,
            width,
            height,
            pixels: SourcePixels::Rgb8(pixels),
            embedded_icc,
            was_16bit: false,
        }
    }

    pub fn from_rgb16(
        path: PathBuf,
        width: u32,
        height: u32,
        pixels: Vec<u16>,
        embedded_icc: Option<Vec<u8>>,
        was_16bit: bool,
    ) -> Self {
        assert_eq!(pixels.len(), width as usize * height as usize * 3);
        Self {
            path,
            width,
            height,
            pixels: SourcePixels::Rgb16(pixels),
            embedded_icc,
            was_16bit,
        }
    }

    pub fn len(&self) -> usize {
        self.pixels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pixels.is_empty()
    }

    pub fn pixel16_at(&self, index: usize) -> [u16; 3] {
        self.pixels.pixel16_at(index)
    }

    pub fn pixel_f32_at(&self, index: usize) -> [f32; 3] {
        self.pixels.pixel_f32_at(index)
    }

    pub fn pixel16(&self, x: u32, y: u32) -> [u16; 3] {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        self.pixel16_at((y as usize) * self.width as usize + x as usize)
    }

    pub fn pixel_f32(&self, x: u32, y: u32) -> [f32; 3] {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        self.pixel_f32_at((y as usize) * self.width as usize + x as usize)
    }
}

fn decode_image<R: BufRead + Seek>(
    mut reader: ImageReader<R>,
    path: PathBuf,
    label: &str,
) -> Result<SourceImage> {
    reader = reader
        .with_guessed_format()
        .with_context(|| format!("Could not detect image format of '{label}'"))?;
    // The default 512 MiB allocation cap rejects large print images; our compact
    // storage is sized for them, so let the decoder use the available memory.
    reader.no_limits();
    let mut decoder = reader
        .into_decoder()
        .with_context(|| format!("Could not decode image '{label}'"))?;
    let icc = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut dyn_img = DynamicImage::from_decoder(decoder)
        .with_context(|| format!("Could not decode image '{label}'"))?;
    dyn_img.apply_orientation(orientation);

    let color = dyn_img.color();
    let was_16bit = matches!(
        color,
        image::ColorType::Rgb16
            | image::ColorType::Rgba16
            | image::ColorType::L16
            | image::ColorType::La16
    );
    let is_8bit = matches!(
        color,
        image::ColorType::Rgb8
            | image::ColorType::Rgba8
            | image::ColorType::L8
            | image::ColorType::La8
    );
    let (width, height, pixels) = if is_8bit {
        let rgb = dyn_img.into_rgb8();
        let (width, height) = (rgb.width(), rgb.height());
        (width, height, SourcePixels::Rgb8(rgb.into_raw()))
    } else {
        let rgb = dyn_img.into_rgb16();
        let (width, height) = (rgb.width(), rgb.height());
        (width, height, SourcePixels::Rgb16(rgb.into_raw()))
    };

    Ok(SourceImage {
        path,
        width,
        height,
        pixels,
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
    let max_dim = max_dim.max(1);
    if img.width <= max_dim && img.height <= max_dim {
        let rgb8 = match &img.pixels {
            SourcePixels::Rgb8(raw) => raw.as_chunks::<3>().0.to_vec(),
            SourcePixels::Rgb16(_) => (0..img.len()).map(|i| img.pixels.pixel_u8_at(i)).collect(),
        };
        return PreviewBase {
            width: img.width as usize,
            height: img.height as usize,
            rgb8,
        };
    }

    let scale = max_dim as f32 / img.width.max(img.height) as f32;
    let pw = ((img.width as f32 * scale).round() as u32).max(1);
    let ph = ((img.height as f32 * scale).round() as u32).max(1);
    resample_region(img, 0, 0, img.width, img.height, pw as usize, ph as usize)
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

    match &img.pixels {
        SourcePixels::Rgb8(raw) => {
            resample_region_with(&mut rgb8, src_w, x0, y0, rw, rh, out_w, out_h, |index| {
                let p = &raw[index * 3..index * 3 + 3];
                [p[0] as u16 * 257, p[1] as u16 * 257, p[2] as u16 * 257]
            });
        }
        SourcePixels::Rgb16(raw) => {
            resample_region_with(&mut rgb8, src_w, x0, y0, rw, rh, out_w, out_h, |index| {
                let p = &raw[index * 3..index * 3 + 3];
                [p[0], p[1], p[2]]
            });
        }
    }

    PreviewBase {
        width: out_w,
        height: out_h,
        rgb8,
    }
}

fn resample_region_with<F>(
    rgb8: &mut [[u8; 3]],
    src_w: usize,
    x0: u32,
    y0: u32,
    rw: u32,
    rh: u32,
    out_w: usize,
    out_h: usize,
    sample: F,
) where
    F: Fn(usize) -> [u16; 3] + Sync,
{
    use rayon::prelude::*;

    rgb8.par_chunks_mut(out_w)
        .enumerate()
        .for_each(|(ty, row)| {
            let sy0 = y0 + ((ty as u64 * rh as u64) / out_h as u64) as u32;
            let sy1 = (y0 + (((ty as u64 + 1) * rh as u64) / out_h as u64) as u32)
                .max(sy0 + 1)
                .min(y0 + rh);
            for (tx, dst) in row.iter_mut().enumerate() {
                let sx0 = x0 + ((tx as u128 * rw as u128) / out_w as u128) as u32;
                let sx1 = (x0 + (((tx as u128 + 1) * rw as u128) / out_w as u128) as u32)
                    .max(sx0 + 1)
                    .min(x0 + rw);
                let mut sum = [0u64; 3];
                let mut count = 0u64;
                for y in sy0..sy1 {
                    let row_base = y as usize * src_w;
                    for x in sx0..sx1 {
                        let p = sample(row_base + x as usize);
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
}

/// Streaming 8-bit PNG writer for scanline data (row-major, no filter bytes).
pub struct PngStream {
    path: PathBuf,
    stream: png::StreamWriter<'static, BufWriter<File>>,
}

impl PngStream {
    fn create(path: &Path, width: u32, height: u32, color: png::ColorType) -> Result<Self> {
        let file = File::create(path)
            .with_context(|| format!("Could not create PNG '{}'", path.display()))?;
        let mut encoder = png::Encoder::new(BufWriter::new(file), width, height);
        encoder.set_color(color);
        encoder.set_depth(png::BitDepth::Eight);
        let writer = encoder
            .write_header()
            .map_err(|e| anyhow::anyhow!("Could not write PNG '{}': {e}", path.display()))?;
        let stream = writer
            .into_stream_writer()
            .map_err(|e| anyhow::anyhow!("Could not write PNG '{}': {e}", path.display()))?;
        Ok(Self {
            path: path.to_path_buf(),
            stream,
        })
    }

    pub fn create_rgb(path: &Path, width: u32, height: u32) -> Result<Self> {
        Self::create(path, width, height, png::ColorType::Rgb)
    }

    pub fn create_gray(path: &Path, width: u32, height: u32) -> Result<Self> {
        Self::create(path, width, height, png::ColorType::Grayscale)
    }

    pub fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.stream
            .write_all(data)
            .map_err(|e| anyhow::anyhow!("Could not write PNG '{}': {e}", self.path.display()))
    }

    pub fn finish(self) -> Result<()> {
        self.stream
            .finish()
            .map_err(|e| anyhow::anyhow!("Could not finish PNG '{}': {e}", self.path.display()))
    }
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
                pixels16.extend([(x * 65535 / 199) as u16, (y * 65535 / 99) as u16, 32768]);
            }
        }
        let img =
            SourceImage::from_rgb16(PathBuf::from("synthetic"), 200, 100, pixels16, None, true);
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
                pixels16.extend([v, 65535 - v, 32768]);
            }
        }
        let img = SourceImage::from_rgb16(PathBuf::from("synthetic"), 4, 2, pixels16, None, true);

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

    #[test]
    fn rgb8_source_roundtrips_and_downscales_exactly() {
        let pixels: Vec<u8> = vec![0, 10, 255, 100, 150, 200, 50, 60, 70, 255, 255, 255];
        let img = SourceImage::from_rgb8(PathBuf::from("synthetic"), 4, 1, pixels, None);
        assert_eq!(img.pixel16(0, 0), [0, 2570, 65535]);
        assert_eq!(
            img.pixel_f32(2, 0),
            [50.0 / 255.0, 60.0 / 255.0, 70.0 / 255.0]
        );

        let exact = resample_region(&img, 0, 0, 4, 1, 4, 1);
        assert_eq!(
            exact.rgb8,
            vec![[0, 10, 255], [100, 150, 200], [50, 60, 70], [255, 255, 255]]
        );

        let avg = resample_region(&img, 0, 0, 4, 1, 2, 1);
        assert_eq!(avg.rgb8[0], [50, 80, 228]);
        assert_eq!(avg.rgb8[1], [153, 158, 163]);

        let preview = make_preview_base(&img, 4);
        assert_eq!(preview.width, 4);
        assert_eq!(preview.rgb8[1], [100, 150, 200]);
    }
}
