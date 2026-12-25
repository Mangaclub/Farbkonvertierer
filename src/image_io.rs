//! Bildladen, EXIF-Orientierung, ICC-Extraktion, Vorschau-Downsampling und Exporte.

use std::io::{BufRead, Cursor, Seek};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use image::metadata::Orientation;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageReader, RgbImage, imageops::FilterType,
};

/// Gebündeltes Demo-Bild für den GUI-Start.
pub const SAMPLE_PNG: &[u8] = include_bytes!("../assets/sample.png");

/// Vollauflösendes Quellbild als RGB16 (unkodiert, im eingebetteten/gewählten Quellprofil).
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
        .with_context(|| format!("Bildformat von '{label}' konnte nicht erkannt werden"))?;
    let mut decoder = reader
        .into_decoder()
        .with_context(|| format!("Bild '{label}' konnte nicht dekodiert werden"))?;
    let icc = decoder.icc_profile().ok().flatten();
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut dyn_img = DynamicImage::from_decoder(decoder)
        .with_context(|| format!("Bild '{label}' konnte nicht dekodiert werden"))?;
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
        .with_context(|| format!("Bild '{}' konnte nicht geöffnet werden", path.display()))?;
    decode_image(reader, path.to_path_buf(), &path.display().to_string())
}

/// Bild aus dem Speicher laden (z. B. gebündeltes Beispielbild).
pub fn load_source_from_memory(name: &str, bytes: &[u8]) -> Result<SourceImage> {
    let reader = ImageReader::new(Cursor::new(bytes.to_vec()));
    decode_image(reader, PathBuf::from(name), name)
}

/// Vorschau-Basis: auf `max_dim` herunterskaliertes Quellbild in RGB8.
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
    .expect("RGB16-Puffer passt zu den Abmessungen");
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

/// Vollauflösende Softproof-Ausgabe als RGB8.
pub fn save_softproof_png(path: &Path, width: u32, height: u32, rgb8: &[u8]) -> Result<()> {
    if rgb8.len() != width as usize * height as usize * 3 {
        bail!("RGB-Puffer passt nicht zu den Abmessungen");
    }
    image::save_buffer(path, rgb8, width, height, ExtendedColorType::Rgb8)
        .with_context(|| format!("PNG '{}' konnte nicht geschrieben werden", path.display()))
}

/// Speichert die vier Farbauszüge als Graustufen-PNGs: `<stem>_C.png` usw.
/// Werte: 0 = kein Auftrag (weiß), 255 = 100 % Farbe (schwarz).
pub fn save_plates_png(
    dir: &Path,
    stem: &str,
    width: u32,
    height: u32,
    cmyk8: &[[u8; 4]],
) -> Result<Vec<PathBuf>> {
    if cmyk8.len() != width as usize * height as usize {
        bail!("CMYK-Puffer passt nicht zu den Abmessungen");
    }
    let names = ["C", "M", "Y", "K"];
    let mut out = Vec::with_capacity(4);
    for (ch, name) in names.iter().enumerate() {
        let plane: Vec<u8> = cmyk8.iter().map(|p| p[ch]).collect();
        let path = dir.join(format!("{stem}_{name}.png"));
        image::save_buffer(&path, &plane, width, height, ExtendedColorType::L8).with_context(
            || {
                format!(
                    "Farbauszug '{}' konnte nicht geschrieben werden",
                    path.display()
                )
            },
        )?;
        out.push(path);
    }
    Ok(out)
}

/// Hilfsfunktion für Export: RGB8-Bild aus dem Vollbild erzeugen.
pub fn to_rgb8_image(width: u32, height: u32, rgb: &[u8]) -> Result<RgbImage> {
    RgbImage::from_raw(width, height, rgb.to_vec())
        .context("RGB8-Puffer konnte nicht erstellt werden")
}

/// Schätzt die Zieldimension für Vorschaubilder.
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
}
