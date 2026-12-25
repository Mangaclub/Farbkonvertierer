//! Minimaler TIFF-6.0-Writer für CMYK (8/16 Bit, unkomprimiert) mit eingebettetem ICC-Profil.
//!
//! Geschrieben wird ein klassisches TIFF (Little Endian, ein Strip, chunky CMYK,
//! PhotometricInterpretation = 5, InkSet = 1). Die Tintenwerte sind 0 = keine Farbe,
//! Maximum = volle Deckung.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result, bail};

const TYPE_ASCII: u16 = 2;
const TYPE_SHORT: u16 = 3;
const TYPE_LONG: u16 = 4;
const TYPE_RATIONAL: u16 = 5;
const TYPE_UNDEFINED: u16 = 7;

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

fn align4(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(4) {
        buf.push(0);
    }
}

fn write_tiff_payload(
    path: &Path,
    width: u32,
    height: u32,
    bits: u16,
    pixel_bytes: &[u8],
    icc: Option<&[u8]>,
    description: &str,
    software: &str,
    dpi: f32,
) -> Result<()> {
    if width == 0 || height == 0 {
        bail!("Bildabmessungen müssen größer als 0 sein");
    }
    let bytes_per_sample = (bits / 8) as usize;
    let expected = width as usize * height as usize * 4 * bytes_per_sample;
    if pixel_bytes.len() != expected {
        bail!(
            "Pixelpuffer hat {} Bytes, erwartet werden {} Bytes",
            pixel_bytes.len(),
            expected
        );
    }
    if expected > u32::MAX as usize {
        bail!("Bild ist für klassisches TIFF zu groß (> 4 GiB)");
    }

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

    let entry_count = entries.len() + 2; // + StripOffsets + StripByteCounts
    let ifd_size = 2 + 12 * entry_count + 4;
    let data_base = 8 + ifd_size;

    // Offsets für alle außerhalb der IFD liegenden Daten berechnen.
    entries.sort_by_key(|e| e.tag);
    let mut extra: Vec<u8> = Vec::new();
    let mut resolved: Vec<(u16, u16, u32, [u8; 4])> = Vec::with_capacity(entry_count);
    for e in &entries {
        if e.data.len() <= 4 {
            let mut inline = [0u8; 4];
            inline[..e.data.len()].copy_from_slice(&e.data);
            resolved.push((e.tag, e.typ, e.count, inline));
        } else {
            align4(&mut extra);
            let offset = data_base + extra.len();
            if offset > u32::MAX as usize {
                bail!("TIFF-Metadaten überschreiten 4 GiB");
            }
            extra.extend_from_slice(&e.data);
            resolved.push((e.tag, e.typ, e.count, (offset as u32).to_le_bytes()));
        }
    }
    align4(&mut extra);
    let pixel_offset = data_base + extra.len();
    if pixel_offset + expected > u32::MAX as usize {
        bail!("TIFF überschreitet die 4-GiB-Grenze");
    }
    resolved.push((273, TYPE_LONG, 1, (pixel_offset as u32).to_le_bytes()));
    resolved.push((279, TYPE_LONG, 1, (expected as u32).to_le_bytes()));
    resolved.sort_by_key(|e| e.0);

    let file = File::create(path)
        .with_context(|| format!("TIFF '{}' konnte nicht angelegt werden", path.display()))?;
    let mut w = BufWriter::new(file);
    w.write_all(b"II")?;
    w.write_all(&42u16.to_le_bytes())?;
    w.write_all(&8u32.to_le_bytes())?;
    w.write_all(&(entry_count as u16).to_le_bytes())?;
    for (tag, typ, count, value) in &resolved {
        w.write_all(&tag.to_le_bytes())?;
        w.write_all(&typ.to_le_bytes())?;
        w.write_all(&count.to_le_bytes())?;
        w.write_all(value)?;
    }
    w.write_all(&0u32.to_le_bytes())?; // nächste IFD
    w.write_all(&extra)?;
    w.write_all(pixel_bytes)?;
    w.flush()?;
    Ok(())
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
        bail!("Pixelanzahl passt nicht zu den Abmessungen");
    }
    let flat: Vec<u8> = pixels.iter().flat_map(|p| *p).collect();
    write_tiff_payload(
        path,
        width,
        height,
        8,
        &flat,
        icc,
        description,
        "Farbkonvertierer 0.1 (Rust)",
        dpi,
    )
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
        bail!("Pixelanzahl passt nicht zu den Abmessungen");
    }
    let mut flat = Vec::with_capacity(pixels.len() * 8);
    for p in pixels {
        for v in p {
            flat.extend_from_slice(&v.to_le_bytes());
        }
    }
    write_tiff_payload(
        path,
        width,
        height,
        16,
        &flat,
        icc,
        description,
        "Farbkonvertierer 0.1 (Rust)",
        dpi,
    )
}

/// Kleiner Parser für Tests und Validierung (liefert Tag → (Typ, Count, Wert/Offset)).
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
}
