//! Minimal TIFF 6.0 / BigTIFF writer for CMYK (8/16-bit, uncompressed) with embedded ICC profile.
//!
//! Writes a little-endian TIFF (one strip, chunky CMYK, PhotometricInterpretation = 5,
//! InkSet = 1), automatically switching to BigTIFF when the file exceeds 4 GiB.
//! Ink values: 0 = no ink, maximum = full coverage.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

const TYPE_ASCII: u16 = 2;
const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;
const TYPE_UNDEFINED: u16 = 7;
const TYPE_LONG8: u16 = 16;

struct Entry {
    tag: u16,
    typ: u16,
    count: u32,
    data: Vec<u8>,
}

impl Entry {
    fn short(tag: u16, values: &[u16]) -> Self {
        let mut data = Vec::with_capacity(values.len() * 2);
        for v in values {
            data.extend_from_slice(&v.to_le_bytes());
        }
        Self {
            tag,
            typ: TYPE_SHORT,
            count: values.len() as u32,
            data,
        }
    }

    fn long(tag: u16, value: u32) -> Self {
        Self {
            tag,
            typ: TYPE_LONG,
            count: 1,
            data: value.to_le_bytes().to_vec(),
        }
    }

    fn rational(tag: u16, num: u32, den: u32) -> Self {
        let mut data = Vec::with_capacity(8);
        data.extend_from_slice(&num.to_le_bytes());
        data.extend_from_slice(&den.to_le_bytes());
        Self {
            tag,
            typ: TYPE_RATIONAL,
            count: 1,
            data,
        }
    }

    fn ascii(tag: u16, text: &str) -> Self {
        let mut data = text.as_bytes().to_vec();
        data.push(0);
        Self {
            tag,
            typ: TYPE_ASCII,
            count: data.len() as u32,
            data,
        }
    }

    fn undefined(tag: u16, bytes: &[u8]) -> Self {
        Self {
            tag,
            typ: TYPE_UNDEFINED,
            count: bytes.len() as u32,
            data: bytes.to_vec(),
        }
    }
}

fn align_to(buf: &mut Vec<u8>, alignment: usize) {
    while !buf.len().is_multiple_of(alignment) {
        buf.push(0);
    }
}

struct Layout {
    big: bool,
    resolved: Vec<(u16, u16, u64, [u8; 8])>,
    extra: Vec<u8>,
}

fn build_layout(entries: &[Entry], expected: u64, big: bool) -> Option<Layout> {
    let entry_count = entries.len() + 2;
    let (header_size, ifd_size): (u128, u128) = if big {
        (16, 8 + 20 * entry_count as u128 + 8)
    } else {
        (8, 2 + 12 * entry_count as u128 + 4)
    };
    let data_base = header_size + ifd_size;
    let inline_capacity = if big { 8 } else { 4 };
    let alignment = if big { 8 } else { 4 };

    let mut extra: Vec<u8> = Vec::new();
    let mut resolved: Vec<(u16, u16, u64, [u8; 8])> = Vec::with_capacity(entry_count);
    for e in entries {
        if e.data.len() <= inline_capacity {
            let mut inline = [0u8; 8];
            inline[..e.data.len()].copy_from_slice(&e.data);
            resolved.push((e.tag, e.typ, e.count as u64, inline));
        } else {
            align_to(&mut extra, alignment);
            let offset = data_base + extra.len() as u128;
            if offset > u64::MAX as u128 || (!big && offset > u32::MAX as u128) {
                return None;
            }
            extra.extend_from_slice(&e.data);
            let mut value = [0u8; 8];
            if big {
                value.copy_from_slice(&(offset as u64).to_le_bytes());
            } else {
                value[..4].copy_from_slice(&(offset as u32).to_le_bytes());
            }
            resolved.push((e.tag, e.typ, e.count as u64, value));
        }
    }
    align_to(&mut extra, alignment);
    let pixel_offset = data_base + extra.len() as u128;
    let end = pixel_offset + expected as u128;
    if end > u64::MAX as u128 || (!big && end > u32::MAX as u128) {
        return None;
    }
    let pixel_offset = pixel_offset as u64;
    if big {
        resolved.push((273, TYPE_LONG8, 1, pixel_offset.to_le_bytes()));
        resolved.push((279, TYPE_LONG8, 1, expected.to_le_bytes()));
    } else {
        let mut offset = [0u8; 8];
        offset[..4].copy_from_slice(&(pixel_offset as u32).to_le_bytes());
        let mut count = [0u8; 8];
        count[..4].copy_from_slice(&(expected as u32).to_le_bytes());
        resolved.push((273, TYPE_LONG, 1, offset));
        resolved.push((279, TYPE_LONG, 1, count));
    }
    resolved.sort_by_key(|e| e.0);
    Some(Layout {
        big,
        resolved,
        extra,
    })
}

/// Streaming TIFF writer for CMYK pixel data (single uncompressed strip).
/// Uses classic TIFF when it fits into 4 GiB, otherwise BigTIFF.
pub struct CmykTiffWriter {
    writer: BufWriter<File>,
    path: PathBuf,
    bits: u16,
    expected: u64,
    written: u64,
    scratch: Vec<u8>,
}

impl CmykTiffWriter {
    pub fn create(
        path: &Path,
        width: u32,
        height: u32,
        bits: u16,
        icc: Option<&[u8]>,
        description: &str,
        software: &str,
        dpi: f32,
    ) -> Result<Self> {
        Self::create_with_big(
            path,
            width,
            height,
            bits,
            icc,
            description,
            software,
            dpi,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn create_with_big(
        path: &Path,
        width: u32,
        height: u32,
        bits: u16,
        icc: Option<&[u8]>,
        description: &str,
        software: &str,
        dpi: f32,
        force_big: bool,
    ) -> Result<Self> {
        if width == 0 || height == 0 {
            bail!("Image dimensions must be greater than 0");
        }
        if bits != 8 && bits != 16 {
            bail!("Invalid TIFF bit depth: {bits} (allowed: 8 or 16)");
        }
        let bytes_per_sample = (bits / 8) as u128;
        let expected = width as u128 * height as u128 * 4 * bytes_per_sample;
        if expected > u64::MAX as u128 {
            bail!("Image dimensions exceed TIFF limits");
        }
        let expected = expected as u64;

        let mut entries = vec![
            Entry::long(256, width),
            Entry::long(257, height),
            Entry::short(258, &[bits, bits, bits, bits]),
            Entry::short(259, &[1]),  // keine Kompression
            Entry::short(262, &[5]),  // Separated (CMYK)
            Entry::short(274, &[1]),  // Orientation top-left
            Entry::short(277, &[4]),  // SamplesPerPixel
            Entry::long(278, height), // RowsPerStrip
            Entry::rational(282, (dpi * 1000.0).round() as u32, 1000),
            Entry::rational(283, (dpi * 1000.0).round() as u32, 1000),
            Entry::short(284, &[1]), // chunky
            Entry::short(296, &[2]), // inch
            Entry::ascii(305, software),
            Entry::short(332, &[1]), // InkSet = CMYK
            Entry::short(334, &[4]), // NumberOfInks
            Entry::ascii(270, description),
        ];
        if let Some(icc_bytes) = icc {
            entries.push(Entry::undefined(34675, icc_bytes));
        }
        entries.sort_by_key(|e| e.tag);

        let layout = if force_big {
            build_layout(&entries, expected, true)
        } else {
            build_layout(&entries, expected, false)
                .or_else(|| build_layout(&entries, expected, true))
        }
        .context("Image dimensions exceed TIFF limits")?;

        let file = File::create(path)
            .with_context(|| format!("Could not create TIFF '{}'", path.display()))?;
        let mut w = BufWriter::new(file);
        let entry_count = layout.resolved.len();
        w.write_all(b"II")?;
        if layout.big {
            w.write_all(&43u16.to_le_bytes())?;
            w.write_all(&8u16.to_le_bytes())?;
            w.write_all(&0u16.to_le_bytes())?;
            w.write_all(&16u64.to_le_bytes())?;
            w.write_all(&(entry_count as u64).to_le_bytes())?;
            for (tag, typ, count, value) in &layout.resolved {
                w.write_all(&tag.to_le_bytes())?;
                w.write_all(&typ.to_le_bytes())?;
                w.write_all(&count.to_le_bytes())?;
                w.write_all(value)?;
            }
            w.write_all(&0u64.to_le_bytes())?; // nÃ¤chste IFD
        } else {
            w.write_all(&42u16.to_le_bytes())?;
            w.write_all(&8u32.to_le_bytes())?;
            w.write_all(&(entry_count as u16).to_le_bytes())?;
            for (tag, typ, count, value) in &layout.resolved {
                w.write_all(&tag.to_le_bytes())?;
                w.write_all(&typ.to_le_bytes())?;
                w.write_all(&(*count as u32).to_le_bytes())?;
                w.write_all(&value[..4])?;
            }
            w.write_all(&0u32.to_le_bytes())?; // nÃ¤chste IFD
        }
        w.write_all(&layout.extra)?;

        Ok(Self {
            writer: w,
            path: path.to_path_buf(),
            bits,
            expected,
            written: 0,
            scratch: Vec::new(),
        })
    }

    fn flush_scratch(&mut self, bytes: usize) -> Result<()> {
        if self.written + bytes as u64 > self.expected {
            bail!("Pixel data exceeds TIFF dimensions");
        }
        self.writer
            .write_all(&self.scratch)
            .with_context(|| format!("Could not write TIFF '{}'", self.path.display()))?;
        self.written += bytes as u64;
        self.scratch.clear();
        Ok(())
    }

    pub fn write_u8(&mut self, pixels: &[[u8; 4]]) -> Result<()> {
        if self.bits != 8 {
            bail!("TIFF writer expects 16-bit pixels");
        }
        self.scratch.clear();
        self.scratch.reserve(pixels.len() * 4);
        for p in pixels {
            self.scratch.extend_from_slice(p);
        }
        let bytes = self.scratch.len();
        self.flush_scratch(bytes)
    }

    pub fn write_u16(&mut self, pixels: &[[u16; 4]]) -> Result<()> {
        if self.bits != 16 {
            bail!("TIFF writer expects 8-bit pixels");
        }
        self.scratch.clear();
        self.scratch.reserve(pixels.len() * 8);
        for p in pixels {
            for v in p {
                self.scratch.extend_from_slice(&v.to_le_bytes());
            }
        }
        let bytes = self.scratch.len();
        self.flush_scratch(bytes)
    }

    pub fn finish(mut self) -> Result<()> {
        if self.written != self.expected {
            bail!(
                "TIFF pixel data incomplete: {} of {} bytes",
                self.written,
                self.expected
            );
        }
        self.writer
            .flush()
            .with_context(|| format!("Could not finish TIFF '{}'", self.path.display()))
    }
}

pub fn write_cmyk_tiff_u8(
    path: &Path,
    width: u32,
    height: u32,
    pixels: &[[u8; 4]],
    icc: Option<&[u8]>,
    description: &str,
    dpi: f32,
) -> Result<()> {
    if pixels.len() != width as usize * height as usize {
        bail!("Pixel count does not match dimensions");
    }
    let mut writer = CmykTiffWriter::create(
        path,
        width,
        height,
        8,
        icc,
        description,
        "Farbkonvertierer 0.5.0 (Rust)",
        dpi,
    )?;
    writer.write_u8(pixels)?;
    writer.finish()
}

pub fn write_cmyk_tiff_u16(
    path: &Path,
    width: u32,
    height: u32,
    pixels: &[[u16; 4]],
    icc: Option<&[u8]>,
    description: &str,
    dpi: f32,
) -> Result<()> {
    if pixels.len() != width as usize * height as usize {
        bail!("Pixel count does not match dimensions");
    }
    let mut writer = CmykTiffWriter::create(
        path,
        width,
        height,
        16,
        icc,
        description,
        "Farbkonvertierer 0.5.0 (Rust)",
        dpi,
    )?;
    writer.write_u16(pixels)?;
    writer.finish()
}

/// Small parser for tests and validation (returns tag â†’ (type, count, value/offset)).
#[cfg(test)]
pub(crate) fn read_ifd_entries(bytes: &[u8]) -> Vec<(u16, u16, u32, [u8; 4])> {
    assert_eq!(&bytes[0..2], b"II");
    let ifd_offset = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    let count = u16::from_le_bytes(bytes[ifd_offset..ifd_offset + 2].try_into().unwrap()) as usize;
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let p = ifd_offset + 2 + i * 12;
        let tag = u16::from_le_bytes(bytes[p..p + 2].try_into().unwrap());
        let typ = u16::from_le_bytes(bytes[p + 2..p + 4].try_into().unwrap());
        let cnt = u32::from_le_bytes(bytes[p + 4..p + 8].try_into().unwrap());
        let val = bytes[p + 8..p + 12].try_into().unwrap();
        out.push((tag, typ, cnt, val));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmyk_tiff_has_required_tags_and_embedded_icc() {
        let dir = std::env::temp_dir().join("farbkonvertierer-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cmyk_test.tif");
        let pixels: Vec<[u8; 4]> = vec![[0, 10, 20, 30], [255, 128, 64, 0]];
        let icc = b"FAKE-ICC-PROFILE";
        write_cmyk_tiff_u8(&path, 2, 1, &pixels, Some(icc), "test", 300.0).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let entries = read_ifd_entries(&bytes);
        let find = |tag: u16| entries.iter().find(|e| e.0 == tag).copied().unwrap();
        assert_eq!(find(256).3, 2u32.to_le_bytes());
        assert_eq!(find(257).3, 1u32.to_le_bytes());
        assert_eq!(find(262).3[0..2], [5, 0]);
        assert_eq!(find(277).3[0..2], [4, 0]);
        assert_eq!(find(332).3[0..2], [1, 0]);
        assert_eq!(find(334).3[0..2], [4, 0]);
        assert_eq!(find(258).2, 4);
        let strip_off = u32::from_le_bytes(find(273).3) as usize;
        let strip_len = u32::from_le_bytes(find(279).3) as usize;
        assert_eq!(strip_len, 8);
        assert_eq!(
            &bytes[strip_off..strip_off + strip_len],
            &[0, 10, 20, 30, 255, 128, 64, 0]
        );
        let icc_entry = find(34675);
        assert_eq!(icc_entry.2 as usize, icc.len());
        let icc_off = u32::from_le_bytes(icc_entry.3) as usize;
        assert_eq!(&bytes[icc_off..icc_off + icc.len()], icc);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn cmyk_tiff_16bit_roundtrip() {
        let dir = std::env::temp_dir().join("farbkonvertierer-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cmyk16_test.tif");
        let pixels: Vec<[u16; 4]> = vec![[0, 65535, 32768, 12345]];
        write_cmyk_tiff_u16(&path, 1, 1, &pixels, None, "test16", 300.0).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let entries = read_ifd_entries(&bytes);
        let find = |tag: u16| entries.iter().find(|e| e.0 == tag).copied().unwrap();
        assert_eq!(find(258).2, 4);
        let bps_off = u32::from_le_bytes(find(258).3) as usize;
        let bps: Vec<u16> = (0..4)
            .map(|i| {
                u16::from_le_bytes(
                    bytes[bps_off + i * 2..bps_off + i * 2 + 2]
                        .try_into()
                        .unwrap(),
                )
            })
            .collect();
        assert_eq!(bps, vec![16, 16, 16, 16]);
        assert_eq!(u32::from_le_bytes(find(279).3), 8);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn cmyk_bigtiff_has_long8_offsets_and_streams_pixels() {
        let dir = std::env::temp_dir().join("farbkonvertierer-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cmyk_bigtiff_test.tif");
        let pixels: Vec<[u8; 4]> = vec![[0, 10, 20, 30], [255, 128, 64, 0]];
        let icc = b"FAKE-ICC-PROFILE";
        let mut writer = CmykTiffWriter::create_with_big(
            &path,
            2,
            1,
            8,
            Some(icc),
            "test bigtiff",
            "BigTIFF test software",
            300.0,
            true,
        )
        .unwrap();
        writer.write_u8(&pixels).unwrap();
        writer.finish().unwrap();

        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[0..2], b"II");
        assert_eq!(u16::from_le_bytes(bytes[2..4].try_into().unwrap()), 43);
        assert_eq!(u16::from_le_bytes(bytes[4..6].try_into().unwrap()), 8);
        assert_eq!(u16::from_le_bytes(bytes[6..8].try_into().unwrap()), 0);
        assert_eq!(u64::from_le_bytes(bytes[8..16].try_into().unwrap()), 16);

        let count = u64::from_le_bytes(bytes[16..24].try_into().unwrap()) as usize;
        let mut entries = Vec::with_capacity(count);
        for i in 0..count {
            let p = 24 + i * 20;
            let tag = u16::from_le_bytes(bytes[p..p + 2].try_into().unwrap());
            let typ = u16::from_le_bytes(bytes[p + 2..p + 4].try_into().unwrap());
            let cnt = u64::from_le_bytes(bytes[p + 4..p + 12].try_into().unwrap());
            let val: [u8; 8] = bytes[p + 12..p + 20].try_into().unwrap();
            entries.push((tag, typ, cnt, val));
        }
        let find = |tag: u16| entries.iter().find(|e| e.0 == tag).copied().unwrap();
        assert_eq!(find(256).3, 2u64.to_le_bytes());
        assert_eq!(find(257).3, 1u64.to_le_bytes());
        assert_eq!(find(262).3[0..2], [5, 0]);
        assert_eq!(find(277).3[0..2], [4, 0]);

        let strip_off_entry = find(273);
        assert_eq!(strip_off_entry.1, TYPE_LONG8);
        assert_eq!(strip_off_entry.2, 1);
        let strip_off = u64::from_le_bytes(strip_off_entry.3) as usize;
        let strip_len_entry = find(279);
        assert_eq!(strip_len_entry.1, TYPE_LONG8);
        let strip_len = u64::from_le_bytes(strip_len_entry.3) as usize;
        assert_eq!(strip_len, 8);
        assert_eq!(
            &bytes[strip_off..strip_off + strip_len],
            &[0, 10, 20, 30, 255, 128, 64, 0]
        );

        let icc_entry = find(34675);
        assert_eq!(icc_entry.2 as usize, icc.len());
        let icc_off = u64::from_le_bytes(icc_entry.3) as usize;
        assert_eq!(&bytes[icc_off..icc_off + icc.len()], icc);
        let _ = std::fs::remove_file(&path);
    }
}
