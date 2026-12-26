//! Minimal PDF/X writer for print-ready CMYK output.
//!
//! Writes a single-page PDF with one 8-bit DeviceCMYK image, an embedded ICC
//! output intent, document information, optional XMP metadata and
//! MediaBox/TrimBox/BleedBox for PDF/X-1a, PDF/X-3 and PDF/X-4.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use clap::ValueEnum;
use flate2::Compression;
use flate2::write::ZlibEncoder;
use serde::{Deserialize, Serialize};

pub const PDF_SOFTWARE: &str = "Farbkonvertierer 0.6.0 (Rust)";

const OBJ_CATALOG: u32 = 1;
const OBJ_PAGES: u32 = 2;
const OBJ_PAGE: u32 = 3;
const OBJ_CONTENTS: u32 = 4;
const OBJ_IMAGE: u32 = 5;
const OBJ_IMAGE_LENGTH: u32 = 6;
const OBJ_ICC: u32 = 7;
const OBJ_ICC_LENGTH: u32 = 8;
const OBJ_OUTPUT_INTENT: u32 = 9;
const OBJ_INFO: u32 = 10;
const OBJ_METADATA: u32 = 11;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, ValueEnum)]
pub enum PdfStandard {
    #[serde(rename = "pdfx-1a-2001")]
    #[value(name = "pdfx-1a-2001")]
    PdfX1a2001,
    #[serde(rename = "pdfx-1a-2003")]
    #[value(name = "pdfx-1a-2003")]
    PdfX1a2003,
    #[serde(rename = "pdfx-3-2002")]
    #[value(name = "pdfx-3-2002")]
    PdfX3_2002,
    #[serde(rename = "pdfx-3-2003")]
    #[value(name = "pdfx-3-2003")]
    PdfX3_2003,
    #[default]
    #[serde(rename = "pdfx-4")]
    #[value(name = "pdfx-4")]
    PdfX4,
}

impl PdfStandard {
    pub const ALL: [PdfStandard; 5] = [
        PdfStandard::PdfX1a2001,
        PdfStandard::PdfX1a2003,
        PdfStandard::PdfX3_2002,
        PdfStandard::PdfX3_2003,
        PdfStandard::PdfX4,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PdfStandard::PdfX1a2001 => "PDF/X-1a:2001",
            PdfStandard::PdfX1a2003 => "PDF/X-1a:2003",
            PdfStandard::PdfX3_2002 => "PDF/X-3:2002",
            PdfStandard::PdfX3_2003 => "PDF/X-3:2003",
            PdfStandard::PdfX4 => "PDF/X-4",
        }
    }

    pub fn pdf_version(self) -> &'static str {
        match self {
            PdfStandard::PdfX1a2001 | PdfStandard::PdfX3_2002 => "1.3",
            PdfStandard::PdfX1a2003 | PdfStandard::PdfX3_2003 => "1.4",
            PdfStandard::PdfX4 => "1.6",
        }
    }

    /// `GTS_PDFXVersion` / `pdfxid:GTS_PDFXVersion` identification.
    pub fn gts_version(self) -> &'static str {
        match self {
            PdfStandard::PdfX1a2001 => "PDF/X-1:2001",
            PdfStandard::PdfX1a2003 => "PDF/X-1:2003",
            PdfStandard::PdfX3_2002 => "PDF/X-3:2002",
            PdfStandard::PdfX3_2003 => "PDF/X-3:2003",
            PdfStandard::PdfX4 => "PDF/X-4",
        }
    }

    /// `GTS_PDFXConformance` for the PDF/X-1a flavours.
    pub fn conformance(self) -> Option<&'static str> {
        match self {
            PdfStandard::PdfX1a2001 => Some("PDF/X-1a:2001"),
            PdfStandard::PdfX1a2003 => Some("PDF/X-1a:2003"),
            _ => None,
        }
    }

    /// PDF/X-4 requires XMP identification; PDF 1.4 flavours include it too.
    pub fn uses_xmp(self) -> bool {
        self.pdf_version() != "1.3"
    }

    pub fn file_tag(self) -> &'static str {
        match self {
            PdfStandard::PdfX1a2001 => "PDFX1a2001",
            PdfStandard::PdfX1a2003 => "PDFX1a2003",
            PdfStandard::PdfX3_2002 => "PDFX3_2002",
            PdfStandard::PdfX3_2003 => "PDFX3_2003",
            PdfStandard::PdfX4 => "PDFX4",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            PdfStandard::PdfX1a2001 => {
                "Blind exchange, CMYK only, PDF 1.3 – legacy standard for older RIPs."
            }
            PdfStandard::PdfX1a2003 => {
                "Blind exchange, CMYK only, PDF 1.4 – widely accepted by print shops."
            }
            PdfStandard::PdfX3_2002 => {
                "Color-managed CMYK with output intent, PDF 1.3 – legacy workflows."
            }
            PdfStandard::PdfX3_2003 => {
                "Color-managed CMYK with output intent, PDF 1.4 – legacy workflows."
            }
            PdfStandard::PdfX4 => {
                "Modern PDF/X with ICC color management and transparency support, PDF 1.6 – recommended."
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PdfOptions {
    pub standard: PdfStandard,
    pub dpi: f32,
    /// Bleed on each side in millimetres. Bleed pixels are filled from the image edges.
    pub bleed_mm: f32,
    /// Document title; defaults to the source file name.
    pub title: Option<String>,
}

impl Default for PdfOptions {
    fn default() -> Self {
        Self {
            standard: PdfStandard::PdfX4,
            dpi: 300.0,
            bleed_mm: 3.0,
            title: None,
        }
    }
}

/// Page geometry and print dimensions in common units.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PageInfo {
    pub dpi: f32,
    /// Requested bleed on each side in millimetres.
    pub bleed_mm: f32,
    /// Effective bleed after rounding to whole pixels.
    pub effective_bleed_mm: f32,
    pub bleed_px: u32,
    pub trim_px: [u32; 2],
    pub media_px: [u32; 2],
    pub trim_mm: [f32; 2],
    pub trim_cm: [f32; 2],
    pub trim_in: [f32; 2],
    pub trim_pt: [f32; 2],
    pub media_mm: [f32; 2],
    pub media_cm: [f32; 2],
    pub media_in: [f32; 2],
    pub media_pt: [f32; 2],
}

impl PageInfo {
    pub fn compute(width_px: u32, height_px: u32, dpi: f32, bleed_mm: f32) -> Result<Self> {
        if width_px == 0 || height_px == 0 {
            bail!("Image dimensions must be greater than 0");
        }
        if !dpi.is_finite() || !(1.0..=10000.0).contains(&dpi) {
            bail!("Invalid print resolution: {dpi} dpi (allowed: 1–10000)");
        }
        if !bleed_mm.is_finite() || !(0.0..=50.0).contains(&bleed_mm) {
            bail!("Invalid bleed: {bleed_mm} mm (allowed: 0–50)");
        }
        let bleed_px_f = bleed_mm as f64 / 25.4 * dpi as f64;
        if bleed_px_f > 20_000.0 {
            bail!("Bleed is too large for the selected resolution");
        }
        let bleed_px = if bleed_mm > 0.0 {
            bleed_px_f.round().max(1.0) as u32
        } else {
            0
        };
        let bleed_total = bleed_px
            .checked_mul(2)
            .context("Image dimensions exceed PDF limits")?;
        let media_w = width_px
            .checked_add(bleed_total)
            .context("Image dimensions exceed PDF limits")?;
        let media_h = height_px
            .checked_add(bleed_total)
            .context("Image dimensions exceed PDF limits")?;

        let px_to_mm = 25.4 / dpi;
        let px_to_pt = 72.0 / dpi;
        let dims = |w: u32, h: u32| -> ([f32; 2], [f32; 2], [f32; 2], [f32; 2]) {
            let w = w as f32;
            let h = h as f32;
            (
                [w / dpi * 25.4, h / dpi * 25.4],
                [w * px_to_mm / 10.0, h * px_to_mm / 10.0],
                [w * px_to_mm / 25.4, h * px_to_mm / 25.4],
                [w * px_to_pt, h * px_to_pt],
            )
        };
        let (trim_mm, trim_cm, trim_in, trim_pt) = dims(width_px, height_px);
        let (media_mm, media_cm, media_in, media_pt) = dims(media_w, media_h);
        Ok(Self {
            dpi,
            bleed_mm,
            effective_bleed_mm: bleed_px as f32 / dpi * 25.4,
            bleed_px,
            trim_px: [width_px, height_px],
            media_px: [media_w, media_h],
            trim_mm,
            trim_cm,
            trim_in,
            trim_pt,
            media_mm,
            media_cm,
            media_in,
            media_pt,
        })
    }

    /// TrimBox in PDF points (origin bottom-left) for the media page.
    pub fn trim_box_pt(&self) -> [f32; 4] {
        let bleed_pt = self.bleed_px as f32 * 72.0 / self.dpi;
        [
            bleed_pt,
            bleed_pt,
            bleed_pt + self.trim_pt[0],
            bleed_pt + self.trim_pt[1],
        ]
    }
}

pub struct OutputIntent<'a> {
    pub condition_identifier: &'a str,
    pub condition: &'a str,
    pub registry_name: Option<&'a str>,
    pub info: &'a str,
    pub profile: &'a [u8],
}

/// Maps an output profile to a FOGRA condition identifier.
pub fn output_condition(output_id: &str, output_name: &str) -> (String, String) {
    match output_id {
        "pso-coated-v3" => ("FOGRA51".to_string(), "PSO Coated v3 (FOGRA51)".to_string()),
        "pso-uncoated-v3" => (
            "FOGRA52".to_string(),
            "PSO Uncoated v3 (FOGRA52)".to_string(),
        ),
        "ecicmyk-v2" => ("FOGRA59".to_string(), "eciCMYK v2 (FOGRA59)".to_string()),
        _ => {
            let upper = output_name.to_ascii_uppercase();
            if let Some(index) = upper.find("FOGRA") {
                let digits: String = upper[index + 5..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if !digits.is_empty() {
                    return (format!("FOGRA{digits}"), output_name.to_string());
                }
            }
            ("Custom".to_string(), output_name.to_string())
        }
    }
}

#[derive(Clone, Debug)]
pub struct PdfTimestamp {
    pub pdf: String,
    pub iso: String,
}

impl PdfTimestamp {
    pub fn now() -> Self {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        Self::from_unix(secs)
    }

    fn from_unix(secs: i64) -> Self {
        let days = secs.div_euclid(86_400);
        let rem = secs.rem_euclid(86_400);
        let (year, month, day) = civil_from_days(days);
        let hour = rem / 3600;
        let minute = (rem % 3600) / 60;
        let second = rem % 60;
        Self {
            pdf: format!("D:{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}Z"),
            iso: format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"),
        }
    }
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (year + if month <= 2 { 1 } else { 0 }, month, day)
}

struct CountingWriter<W: Write> {
    inner: W,
    pos: u64,
}

impl<W: Write> CountingWriter<W> {
    fn new(inner: W) -> Self {
        Self { inner, pos: 0 }
    }
}

impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.pos += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Streaming PDF/X writer: the CMYK image is compressed as rows arrive.
pub struct PdfWriter {
    path: PathBuf,
    page: PageInfo,
    standard: PdfStandard,
    title: String,
    timestamp: PdfTimestamp,
    offsets: Vec<(u32, u64)>,
    image_data_start: u64,
    rows_written: u32,
    row_bytes: usize,
    encoder: Option<ZlibEncoder<CountingWriter<BufWriter<File>>>>,
}

impl PdfWriter {
    pub fn create(
        path: &Path,
        page: &PageInfo,
        standard: PdfStandard,
        intent: &OutputIntent<'_>,
        title: &str,
        timestamp: &PdfTimestamp,
    ) -> Result<Self> {
        let file = File::create(path)
            .with_context(|| format!("Could not create PDF '{}'", path.display()))?;
        let mut w = CountingWriter::new(BufWriter::new(file));
        let mut offsets: Vec<(u32, u64)> = Vec::new();

        writeln!(w, "%PDF-{}", standard.pdf_version())?;
        w.write_all(b"%\xE2\xE3\xCF\xD3\n")?;

        let metadata = if standard.uses_xmp() {
            format!(" /Metadata {OBJ_METADATA} 0 R")
        } else {
            String::new()
        };
        begin_object(&mut w, OBJ_CATALOG, &mut offsets)?;
        write!(
            w,
            "<< /Type /Catalog /Pages {OBJ_PAGES} 0 R /OutputIntents [{OBJ_OUTPUT_INTENT} 0 R]{metadata} >>\nendobj\n"
        )?;

        begin_object(&mut w, OBJ_PAGES, &mut offsets)?;
        write!(
            w,
            "<< /Type /Pages /Kids [{OBJ_PAGE} 0 R] /Count 1 >>\nendobj\n"
        )?;

        let media = page.media_pt;
        let trim = page.trim_box_pt();
        begin_object(&mut w, OBJ_PAGE, &mut offsets)?;
        write!(
            w,
            "<< /Type /Page /Parent {OBJ_PAGES} 0 R /MediaBox [0 0 {} {}] /TrimBox [{} {} {} {}]",
            fmt_num(media[0]),
            fmt_num(media[1]),
            fmt_num(trim[0]),
            fmt_num(trim[1]),
            fmt_num(trim[2]),
            fmt_num(trim[3])
        )?;
        if page.bleed_px > 0 {
            write!(
                w,
                " /BleedBox [0 0 {} {}]",
                fmt_num(media[0]),
                fmt_num(media[1])
            )?;
        }
        write!(
            w,
            " /Resources << /XObject << /Im0 {OBJ_IMAGE} 0 R >> >> /Contents {OBJ_CONTENTS} 0 R >>\nendobj\n"
        )?;

        let content = format!(
            "q\n{} 0 0 {} 0 0 cm\n/Im0 Do\nQ\n",
            fmt_num(media[0]),
            fmt_num(media[1])
        );
        begin_object(&mut w, OBJ_CONTENTS, &mut offsets)?;
        write!(
            w,
            "<< /Length {} >>\nstream\n{}endstream\nendobj\n",
            content.len(),
            content
        )?;

        begin_object(&mut w, OBJ_ICC, &mut offsets)?;
        write!(
            w,
            "<< /N 4 /Alternate /DeviceCMYK /Filter /FlateDecode /Length {OBJ_ICC_LENGTH} 0 R >>\nstream\n"
        )?;
        let icc_start = w.pos;
        {
            let mut encoder = ZlibEncoder::new(&mut w, Compression::new(6));
            encoder.write_all(intent.profile)?;
            encoder.finish()?;
        }
        let icc_len = w.pos - icc_start;
        w.write_all(b"\nendstream\nendobj\n")?;
        begin_object(&mut w, OBJ_ICC_LENGTH, &mut offsets)?;
        write!(w, "{icc_len}\nendobj\n")?;

        begin_object(&mut w, OBJ_OUTPUT_INTENT, &mut offsets)?;
        write!(
            w,
            "<< /Type /OutputIntent /S /GTS_PDFX /OutputConditionIdentifier {} /OutputCondition {} /Info {}",
            pdf_text_string(intent.condition_identifier),
            pdf_text_string(intent.condition),
            pdf_text_string(intent.info)
        )?;
        if let Some(registry) = intent.registry_name {
            write!(w, " /RegistryName {}", pdf_text_string(registry))?;
        }
        write!(w, " /DestOutputProfile {OBJ_ICC} 0 R >>\nendobj\n")?;

        begin_object(&mut w, OBJ_IMAGE, &mut offsets)?;
        write!(
            w,
            "<< /Type /XObject /Subtype /Image /Width {} /Height {} /ColorSpace /DeviceCMYK /BitsPerComponent 8 /Filter /FlateDecode /Length {OBJ_IMAGE_LENGTH} 0 R >>\nstream\n",
            page.media_px[0], page.media_px[1]
        )?;
        let image_data_start = w.pos;
        let row_bytes = page.media_px[0] as usize * 4;
        let encoder = ZlibEncoder::new(w, Compression::new(6));
        Ok(Self {
            path: path.to_path_buf(),
            page: page.clone(),
            standard,
            title: title.to_string(),
            timestamp: timestamp.clone(),
            offsets,
            image_data_start,
            rows_written: 0,
            row_bytes,
            encoder: Some(encoder),
        })
    }

    /// Writes one full image row (DeviceCMYK, 8 bit, 4 bytes per pixel).
    pub fn write_image_row(&mut self, row: &[u8]) -> Result<()> {
        if row.len() != self.row_bytes {
            bail!(
                "PDF image row has {} bytes, expected {}",
                row.len(),
                self.row_bytes
            );
        }
        if self.rows_written >= self.page.media_px[1] {
            bail!("PDF image has too many rows");
        }
        let encoder = self
            .encoder
            .as_mut()
            .context("PDF image stream is already finished")?;
        encoder
            .write_all(row)
            .with_context(|| format!("Could not write PDF '{}'", self.path.display()))?;
        self.rows_written += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<()> {
        if self.rows_written != self.page.media_px[1] {
            bail!(
                "PDF image incomplete: {} of {} rows",
                self.rows_written,
                self.page.media_px[1]
            );
        }
        let encoder = self
            .encoder
            .take()
            .context("PDF image stream is already finished")?;
        let mut w = encoder
            .finish()
            .with_context(|| format!("Could not finish PDF '{}'", self.path.display()))?;
        let compressed_len = w.pos - self.image_data_start;
        w.write_all(b"\nendstream\nendobj\n")?;

        begin_object(&mut w, OBJ_IMAGE_LENGTH, &mut self.offsets)?;
        write!(w, "{compressed_len}\nendobj\n")?;

        begin_object(&mut w, OBJ_INFO, &mut self.offsets)?;
        write!(
            w,
            "<< /Title {} /Creator {} /Producer {} /CreationDate ({}) /ModDate ({}) /Trapped /False",
            pdf_text_string(&self.title),
            pdf_text_string(PDF_SOFTWARE),
            pdf_text_string(PDF_SOFTWARE),
            self.timestamp.pdf,
            self.timestamp.pdf
        )?;
        if let Some(version) = self.standard.info_gts_version() {
            write!(w, " /GTS_PDFXVersion {}", pdf_text_string(version))?;
        }
        if let Some(conformance) = self.standard.conformance() {
            write!(w, " /GTS_PDFXConformance {}", pdf_text_string(conformance))?;
        }
        w.write_all(b" >>\nendobj\n")?;

        let max_id = if self.standard.uses_xmp() {
            begin_object(&mut w, OBJ_METADATA, &mut self.offsets)?;
            let xmp = build_xmp(self.standard, &self.title, &self.timestamp, PDF_SOFTWARE);
            write!(
                w,
                "<< /Type /Metadata /Subtype /XML /Length {} >>\nstream\n",
                xmp.len()
            )?;
            w.write_all(&xmp)?;
            w.write_all(b"\nendstream\nendobj\n")?;
            OBJ_METADATA
        } else {
            OBJ_INFO
        };

        let xref_offset = w.pos;
        write!(w, "xref\n0 {}\n0000000000 65535 f \n", max_id + 1)?;
        for id in 1..=max_id {
            let offset = self
                .offsets
                .iter()
                .find(|(object, _)| *object == id)
                .map(|(_, offset)| *offset)
                .with_context(|| format!("Missing PDF object {id}"))?;
            writeln!(w, "{offset:010} 00000 n ")?;
        }
        let id = file_id(&self.title, &self.timestamp, &self.page);
        write!(
            w,
            "trailer\n<< /Size {} /Root {OBJ_CATALOG} 0 R /Info {OBJ_INFO} 0 R /ID [<{id}><{id}>] >>\nstartxref\n{xref_offset}\n%%EOF\n",
            max_id + 1
        )?;
        w.flush()?;
        Ok(())
    }
}

impl PdfStandard {
    fn info_gts_version(self) -> Option<&'static str> {
        match self {
            PdfStandard::PdfX4 => None,
            other => Some(other.gts_version()),
        }
    }
}

fn begin_object(
    w: &mut CountingWriter<BufWriter<File>>,
    id: u32,
    offsets: &mut Vec<(u32, u64)>,
) -> Result<()> {
    offsets.push((id, w.pos));
    writeln!(w, "{id} 0 obj")?;
    Ok(())
}

fn fmt_num(value: f32) -> String {
    let value = if value.abs() < 1e-5 { 0.0 } else { value };
    let mut text = format!("{value:.4}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn pdf_text_string(text: &str) -> String {
    let ascii = text
        .chars()
        .all(|c| c.is_ascii() && (c >= ' ' || c == '\t'));
    let mut out = String::new();
    if ascii {
        out.reserve(text.len() + 2);
        out.push('(');
        for ch in text.chars() {
            match ch {
                '(' => out.push_str("\\("),
                ')' => out.push_str("\\)"),
                '\\' => out.push_str("\\\\"),
                _ => out.push(ch),
            }
        }
        out.push(')');
    } else {
        out.push_str("<FEFF");
        for unit in text.encode_utf16() {
            out.push_str(&format!("{unit:04X}"));
        }
        out.push('>');
    }
    out
}

fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\t' && c != '\n' && c != '\r' => {}
            c => out.push(c),
        }
    }
    out
}

fn build_xmp(
    standard: PdfStandard,
    title: &str,
    timestamp: &PdfTimestamp,
    producer: &str,
) -> Vec<u8> {
    let conformance = standard
        .conformance()
        .map(|value| {
            format!(
                "\n   <pdfxid:GTS_PDFXConformance>{}</pdfxid:GTS_PDFXConformance>",
                xml_escape(value)
            )
        })
        .unwrap_or_default();
    let packet = format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         \x20<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         \x20\x20<rdf:Description rdf:about=\"\"\n\
         \x20\x20\x20\x20xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n\
         \x20\x20\x20\x20xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n\
         \x20\x20\x20\x20xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"\n\
         \x20\x20\x20\x20xmlns:pdfxid=\"http://www.npes.org/pdfx/ns/id/\">\n\
         \x20\x20\x20<dc:format>application/pdf</dc:format>\n\
         \x20\x20\x20<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{title}</rdf:li></rdf:Alt></dc:title>\n\
         \x20\x20\x20<xmp:CreateDate>{iso}</xmp:CreateDate>\n\
         \x20\x20\x20<xmp:ModifyDate>{iso}</xmp:ModifyDate>\n\
         \x20\x20\x20<xmp:MetadataDate>{iso}</xmp:MetadataDate>\n\
         \x20\x20\x20<xmp:CreatorTool>{producer}</xmp:CreatorTool>\n\
         \x20\x20\x20<pdf:Producer>{producer}</pdf:Producer>\n\
         \x20\x20\x20<pdf:Trapped>False</pdf:Trapped>\n\
         \x20\x20\x20<pdfxid:GTS_PDFXVersion>{version}</pdfxid:GTS_PDFXVersion>{conformance}\n\
         \x20\x20</rdf:Description>\n\
         \x20</rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>",
        title = xml_escape(title),
        iso = timestamp.iso,
        producer = xml_escape(producer),
        version = xml_escape(standard.gts_version()),
        conformance = conformance,
    );
    packet.into_bytes()
}

fn file_id(title: &str, timestamp: &PdfTimestamp, page: &PageInfo) -> String {
    let mut h1 = 0xcbf2_9ce4_8422_2325u64;
    let mut h2 = 0x8422_2325_cbf2_9ce4u64;
    let seed = format!(
        "{}|{}|{}|{}|{}",
        title, timestamp.pdf, page.trim_px[0], page.trim_px[1], page.media_px[0]
    );
    for byte in seed.bytes() {
        h1 ^= byte as u64;
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 = h2.rotate_left(5) ^ (byte as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    format!("{h1:016X}{h2:016X}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standards_map_to_versions_and_identifiers() {
        assert_eq!(PdfStandard::PdfX1a2001.pdf_version(), "1.3");
        assert_eq!(PdfStandard::PdfX1a2003.pdf_version(), "1.4");
        assert_eq!(PdfStandard::PdfX3_2002.pdf_version(), "1.3");
        assert_eq!(PdfStandard::PdfX3_2003.pdf_version(), "1.4");
        assert_eq!(PdfStandard::PdfX4.pdf_version(), "1.6");
        assert_eq!(PdfStandard::PdfX1a2003.gts_version(), "PDF/X-1:2003");
        assert_eq!(PdfStandard::PdfX1a2003.conformance(), Some("PDF/X-1a:2003"));
        assert_eq!(PdfStandard::PdfX3_2003.conformance(), None);
        assert_eq!(PdfStandard::PdfX4.gts_version(), "PDF/X-4");
        assert!(!PdfStandard::PdfX1a2001.uses_xmp());
        assert!(PdfStandard::PdfX4.uses_xmp());
        assert_eq!(PdfStandard::ALL.len(), 5);
    }

    #[test]
    fn page_info_reports_common_units_and_bleed() {
        let page = PageInfo::compute(1800, 1125, 300.0, 3.0).unwrap();
        assert_eq!(page.trim_px, [1800, 1125]);
        assert_eq!(page.bleed_px, 35);
        assert!((page.effective_bleed_mm - 2.9633).abs() < 0.01);
        assert_eq!(page.media_px, [1870, 1195]);
        assert!((page.trim_mm[0] - 152.4).abs() < 0.01);
        assert!((page.trim_cm[0] - 15.24).abs() < 0.01);
        assert!((page.trim_in[0] - 6.0).abs() < 0.001);
        assert!((page.trim_pt[0] - 432.0).abs() < 0.01);
        assert!((page.media_mm[0] - 158.3267).abs() < 0.02);
        assert!((page.media_pt[0] - 448.8).abs() < 0.05);
        let trim = page.trim_box_pt();
        assert!((trim[0] - 8.4).abs() < 0.02);
        assert!((trim[2] - (8.4 + 432.0)).abs() < 0.05);

        let none = PageInfo::compute(100, 100, 72.0, 0.0).unwrap();
        assert_eq!(none.bleed_px, 0);
        assert_eq!(none.media_px, [100, 100]);
        assert!((none.trim_in[0] - 1.3889).abs() < 0.01);
        assert!(PageInfo::compute(0, 10, 300.0, 0.0).is_err());
        assert!(PageInfo::compute(10, 10, 0.0, 0.0).is_err());
        assert!(PageInfo::compute(10, 10, 300.0, -1.0).is_err());
    }

    #[test]
    fn output_condition_detects_fogra_profiles() {
        assert_eq!(
            output_condition("pso-coated-v3", "PSO Coated v3 (FOGRA51)"),
            ("FOGRA51".to_string(), "PSO Coated v3 (FOGRA51)".to_string())
        );
        assert_eq!(
            output_condition("ecicmyk-v2", "eciCMYK v2"),
            ("FOGRA59".to_string(), "eciCMYK v2 (FOGRA59)".to_string())
        );
        assert_eq!(
            output_condition("custom", "My FOGRA39 press profile").0,
            "FOGRA39"
        );
        assert_eq!(output_condition("custom", "Custom press").0, "Custom");
    }

    #[test]
    fn timestamps_use_pdf_and_xmp_formats() {
        let stamp = PdfTimestamp::from_unix(0);
        assert_eq!(stamp.pdf, "D:19700101000000Z");
        assert_eq!(stamp.iso, "1970-01-01T00:00:00Z");
        let stamp = PdfTimestamp::from_unix(1_700_000_000);
        assert_eq!(stamp.pdf, "D:20231114221320Z");
        assert_eq!(stamp.iso, "2023-11-14T22:13:20Z");
    }

    #[test]
    fn text_strings_escape_or_use_utf16() {
        assert_eq!(pdf_text_string("a (b) \\ c"), "(a \\(b\\) \\\\ c)");
        assert_eq!(pdf_text_string("Grün"), "<FEFF0047007200FC006E>");
        assert_eq!(xml_escape("A & B <C>"), "A &amp; B &lt;C&gt;");
    }
}
