//! Command-line interface (headless conversion, analysis, benchmark).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use clap::{Args, Parser, Subcommand, ValueEnum};
use serde::Serialize;

use crate::benchmark::run_benchmark;
use crate::color::BuiltinRgbSpace;
use crate::convert::{Converter, TransformSet};
use crate::export::{
    PdfExportInfo, analyze_source_image, export_cmyk_tiff, export_pdf, export_plates,
    export_softproof_png,
};
use crate::image_io::load_source_image;
use crate::metrics::Stats;
use crate::pdf::{PdfOptions, PdfStandard};
use crate::profiles::{
    BUNDLED_OUTPUT_PROFILES, InputProfileSpec, bundled_output, load_bundled_output,
    load_input_from_icc, load_output_from_path,
};
use crate::settings::{BLUE_BAND, Engine, GamutMapping, Intent, Settings, hue_band_index};
use crate::templates::load_preset_or_bundled;

#[derive(Parser, Debug)]
#[command(
    name = "farbkonvertierer",
    version,
    about = "Color-faithful RGB → CMYK converter (ICC, OKLCh Local-MINDE, GCR optimization, 3D LUT)",
    long_about = None
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// Convert an image to CMYK (TIFF with ICC) or a soft proof (PNG).
    Convert(ConvertArgs),
    /// Analyze image color fidelity (ΔE2000, ΔEOK, TAC).
    Analyze(AnalyzeArgs),
    /// Compare methods on an sRGB color cube incl. LUT accuracy.
    Benchmark(BenchArgs),
    /// List bundled profiles and available methods.
    Profiles,
}

#[derive(Clone, Debug, Args)]
pub struct CommonArgs {
    /// Output profile: bundled ID or path to an .icc/.icm file.
    #[arg(long)]
    pub profile: Option<String>,
    /// Input profile: auto, srgb, display-p3, adobe-rgb, prophoto, rec2020 or path to .icc.
    #[arg(long)]
    pub input_profile: Option<String>,
    #[arg(long, value_enum)]
    pub intent: Option<Intent>,
    #[arg(long, value_enum)]
    pub engine: Option<Engine>,
    #[arg(long, value_enum)]
    pub gamut: Option<GamutMapping>,
    /// JSON preset/template file, or the name of a built-in template.
    #[arg(long)]
    pub preset: Option<PathBuf>,
    /// Total area coverage in percent (150..350).
    #[arg(long)]
    pub tac: Option<f32>,
    /// GCR strength in percent (0..100).
    #[arg(long)]
    pub gcr_strength: Option<f32>,
    /// Black start in percent (0..50).
    #[arg(long)]
    pub black_start: Option<f32>,
    /// Black width in percent (10..90).
    #[arg(long)]
    pub black_width: Option<f32>,
    /// Blue hue shift in degrees (-45..+45; positive → violet, negative → cyan).
    #[arg(long, allow_negative_numbers = true)]
    pub blue_hue: Option<f32>,
    /// Blue saturation in percent (-100..+100).
    #[arg(long, allow_negative_numbers = true)]
    pub blue_chroma: Option<f32>,
    /// Blue lightness in OKLab L points (-25..+25).
    #[arg(long, allow_negative_numbers = true)]
    pub blue_lightness: Option<f32>,
    /// Core width of hue bands in degrees.
    #[arg(long)]
    pub band_width: Option<f32>,
    /// Soft feather of hue bands in degrees.
    #[arg(long)]
    pub band_feather: Option<f32>,
    /// Additional hue bands: KEY:HUE,CHROMA,LIGHTNESS (e.g. green:5,10,-2). May be repeated.
    #[arg(long = "hue-band")]
    pub hue_bands: Vec<String>,
    #[arg(long, allow_negative_numbers = true)]
    pub global_hue: Option<f32>,
    /// Global saturation in percent (-100..+100).
    #[arg(long, allow_negative_numbers = true)]
    pub global_chroma: Option<f32>,
    /// Global lightness in OKLab L points (-25..+25).
    #[arg(long, allow_negative_numbers = true)]
    pub global_lightness: Option<f32>,
    /// Ink corrections in percentage points as C,M,Y,K (e.g. 0,-5,0,3).
    #[arg(long, allow_negative_numbers = true)]
    pub ink_shifts: Option<String>,
}

impl CommonArgs {
    pub fn load_settings(&self) -> Result<Settings> {
        let mut s = match &self.preset {
            Some(path) => load_preset_or_bundled(path)?,
            None => Settings::default(),
        };
        if let Some(profile) = &self.profile {
            s.output_profile = profile.clone();
        }
        if let Some(v) = self.intent {
            s.intent = v;
        }
        if let Some(v) = self.engine {
            s.engine = v;
        }
        if let Some(v) = self.gamut {
            s.gamut = v;
        }
        if let Some(v) = self.tac {
            s.ink.tac_limit = v;
        }
        if let Some(v) = self.gcr_strength {
            s.gcr.strength = v / 100.0;
        }
        if let Some(v) = self.black_start {
            s.gcr.black_start = v / 100.0;
        }
        if let Some(v) = self.black_width {
            s.gcr.black_width = v / 100.0;
        }
        if let Some(v) = self.band_width {
            s.hue.band_width = v;
        }
        if let Some(v) = self.band_feather {
            s.hue.band_feather = v;
        }
        if let Some(v) = self.global_hue {
            s.hue.global_hue = v;
        }
        if let Some(v) = self.global_chroma {
            s.hue.global_chroma = v / 100.0;
        }
        if let Some(v) = self.global_lightness {
            s.hue.global_lightness = v / 100.0;
        }
        if let Some(v) = self.blue_hue {
            s.hue.bands[BLUE_BAND].hue = v;
        }
        if let Some(v) = self.blue_chroma {
            s.hue.bands[BLUE_BAND].chroma = v / 100.0;
        }
        if let Some(v) = self.blue_lightness {
            s.hue.bands[BLUE_BAND].lightness = v / 100.0;
        }
        for spec in &self.hue_bands {
            let (key, values) = spec.split_once(':').with_context(|| {
                format!("--hue-band expects KEY:HUE,CHROMA,LIGHTNESS, got '{spec}'")
            })?;
            let idx = hue_band_index(key).with_context(|| format!("Unknown hue band '{key}'"))?;
            let vals: Vec<f32> = values
                .split(',')
                .map(|v| {
                    v.trim()
                        .parse::<f32>()
                        .context("Invalid value in --hue-band")
                })
                .collect::<Result<_>>()?;
            if vals.len() != 3 {
                bail!("--hue-band '{spec}' requires exactly three values (HUE,CHROMA,LIGHTNESS)");
            }
            s.hue.bands[idx].hue = vals[0];
            s.hue.bands[idx].chroma = vals[1] / 100.0;
            s.hue.bands[idx].lightness = vals[2] / 100.0;
        }
        if let Some(spec) = &self.ink_shifts {
            let vals: Vec<f32> = spec
                .split(',')
                .map(|v| {
                    v.trim()
                        .parse::<f32>()
                        .context("Invalid value in --ink-shifts")
                })
                .collect::<Result<_>>()?;
            if vals.len() != 4 {
                bail!("--ink-shifts requires four values C,M,Y,K");
            }
            s.ink.shifts = [vals[0], vals[1], vals[2], vals[3]];
        }
        s.normalize();
        Ok(s)
    }

    pub fn resolve_source(&self, embedded_icc: Option<&[u8]>) -> Result<InputProfileSpec> {
        let choice = self.input_profile.as_deref().unwrap_or("auto");
        if choice.eq_ignore_ascii_case("auto") {
            return match embedded_icc {
                Some(bytes) if !bytes.is_empty() => load_input_from_icc(bytes.to_vec())
                    .context("Embedded ICC profile could not be used (specify --input-profile)"),
                _ => Ok(InputProfileSpec::srgb()),
            };
        }
        if let Some(space) = BuiltinRgbSpace::from_key(choice) {
            return Ok(InputProfileSpec::builtin(space));
        }
        let path = Path::new(choice);
        if path.exists() {
            let bytes = std::fs::read(path)
                .with_context(|| format!("Could not read input profile '{}'", path.display()))?;
            return load_input_from_icc(bytes);
        }
        bail!(
            "Unknown input profile '{choice}'. Allowed: auto, srgb, display-p3, adobe-rgb, prophoto, rec2020 or an ICC file path."
        );
    }
}

pub fn resolve_output(
    profile_spec: &str,
) -> Result<(Arc<moxcms::ColorProfile>, Vec<u8>, String, String)> {
    if let Some(info) = bundled_output(profile_spec) {
        let profile = load_bundled_output(info.id)?;
        return Ok((
            profile,
            info.bytes.to_vec(),
            info.id.to_string(),
            info.name.to_string(),
        ));
    }
    let path = Path::new(profile_spec);
    if path.exists() {
        let (profile, bytes, label) = load_output_from_path(path)?;
        return Ok((profile, bytes, path.display().to_string(), label));
    }
    bail!(
        "Unknown output profile '{profile_spec}'. See `farbkonvertierer profiles` or pass a path to an .icc file."
    )
}

pub fn build_context(
    common: &CommonArgs,
    embedded_icc: Option<&[u8]>,
) -> Result<(Converter, InputProfileSpec, Settings)> {
    let mut settings = common.load_settings()?;
    let source = common.resolve_source(embedded_icc)?;
    let (profile, bytes, id, name) = resolve_output(&settings.output_profile)?;
    settings.output_profile = id.clone();
    settings.normalize();
    let ts = Arc::new(TransformSet::with_output(
        source.clone(),
        profile,
        bytes,
        id,
        name,
    )?);
    let conv = Converter::new(ts, settings.clone());
    Ok((conv, source, settings))
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum OutputFormat {
    Auto,
    Tiff,
    Pdf,
    Softproof,
    Plates,
}

#[derive(Debug, Args)]
pub struct ConvertArgs {
    pub input: PathBuf,
    #[arg(short = 'o', long)]
    pub output: PathBuf,
    #[arg(long, value_enum, default_value = "auto")]
    pub format: OutputFormat,
    /// TIFF bit depth: 8 or 16 (PDF output is always 8-bit CMYK).
    #[arg(long, default_value_t = 16)]
    pub bits: u8,
    /// Print resolution in dots per inch (physical size of TIFF/PDF output).
    #[arg(long, default_value_t = 300.0)]
    pub dpi: f32,
    /// PDF standard for print-ready PDF output.
    #[arg(long, value_enum, default_value = "pdfx-4")]
    pub pdf_standard: PdfStandard,
    /// Bleed on each side in millimetres for PDF output (edge pixels fill the bleed).
    #[arg(long, default_value_t = 3.0)]
    pub bleed_mm: f32,
    /// PDF document title (defaults to the input file name).
    #[arg(long)]
    pub pdf_title: Option<String>,
    /// Optional JSON report file with exact metrics.
    #[arg(long)]
    pub report: Option<PathBuf>,
    #[arg(long, default_value_t = 65536)]
    pub samples: usize,
    #[command(flatten)]
    pub common: CommonArgs,
}

#[derive(Debug, Args)]
pub struct AnalyzeArgs {
    pub input: PathBuf,
    #[arg(long, default_value_t = 65536)]
    pub samples: usize,
    /// Emit the report as JSON.
    #[arg(long)]
    pub json: bool,
    #[command(flatten)]
    pub common: CommonArgs,
}

#[derive(Debug, Args)]
pub struct BenchArgs {
    #[arg(long, default_value = "pso-coated-v3")]
    pub profile: String,
    #[arg(long)]
    pub json: bool,
}

pub fn run(cli: Cli) -> Result<()> {
    match cli.command {
        None => bail!("GUI mode is started through the binary"),
        Some(Command::Convert(args)) => cmd_convert(args),
        Some(Command::Analyze(args)) => cmd_analyze(args),
        Some(Command::Benchmark(args)) => cmd_benchmark(args),
        Some(Command::Profiles) => cmd_profiles(),
    }
}

fn cmd_convert(args: ConvertArgs) -> Result<()> {
    let img = load_source_image(&args.input)?;
    let (conv, _source, settings) = build_context(&args.common, img.embedded_icc.as_deref())?;
    let format = match args.format {
        OutputFormat::Auto => match args
            .output
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .as_deref()
        {
            Some("tif") | Some("tiff") => OutputFormat::Tiff,
            Some("pdf") => OutputFormat::Pdf,
            Some("png") | Some("jpg") | Some("jpeg") => OutputFormat::Softproof,
            _ => OutputFormat::Tiff,
        },
        other => other,
    };
    let mut pdf_info: Option<PdfExportInfo> = None;
    let info = match format {
        OutputFormat::Tiff => export_cmyk_tiff(&conv, &img, &args.output, args.bits, args.dpi)?,
        OutputFormat::Pdf => {
            let options = PdfOptions {
                standard: args.pdf_standard,
                dpi: args.dpi,
                bleed_mm: args.bleed_mm,
                title: args.pdf_title.clone(),
            };
            let exported = export_pdf(&conv, &img, &args.output, &options)?;
            let info = exported.info.clone();
            pdf_info = Some(exported);
            info
        }
        OutputFormat::Softproof => export_softproof_png(&conv, &img, &args.output)?,
        OutputFormat::Plates => {
            std::fs::create_dir_all(&args.output).ok();
            let (_paths, info) = export_plates(&conv, &img, &args.output)?;
            info
        }
        OutputFormat::Auto => unreachable!(),
    };
    let stats = analyze_source_image(&conv, &img, args.samples.max(1));
    println!(
        "Converted: {} → {}",
        args.input.display(),
        info.path.display()
    );
    println!(
        "  Image:       {} × {} px · {} bit",
        info.width, info.height, info.bits
    );
    println!("  Profile:     {}", conv.transforms.output_name);
    println!("  Pipeline:    {}", settings.summary());
    println!(
        "  Ink:         TAC max {:.1} % · mean {:.1} % · C/M/Y/K {:.0}/{:.0}/{:.0}/{:.0} %",
        info.ink.max_tac_pct,
        info.ink.mean_tac_pct,
        info.ink.mean_ink_pct[0],
        info.ink.mean_ink_pct[1],
        info.ink.mean_ink_pct[2],
        info.ink.mean_ink_pct[3]
    );
    println!(
        "  Fidelity:    ΔE00 mean {:.2} · P95 {:.2} · max {:.2} | ΔEOK mean {:.4} · >JND {:.1} % | Gamut mapping {:.1} % (sample {})",
        stats.mean_de2000,
        stats.p95_de2000,
        stats.max_de2000,
        stats.mean_de_ok,
        stats.beyond_jnd_pct,
        stats.mapped_pct,
        stats.samples
    );
    println!("  Duration:    {:.0} ms", info.duration_ms);
    if let Some(pdf) = &pdf_info {
        let page = &pdf.page;
        println!(
            "  PDF:         {} · {:.0} dpi · bleed {:.2} mm ({} px each side)",
            pdf.standard.label(),
            page.dpi,
            page.effective_bleed_mm,
            page.bleed_px
        );
        println!(
            "  Trim:        {:.2} × {:.2} mm · {:.2} × {:.2} cm · {:.3} × {:.3} in · {:.1} × {:.1} pt",
            page.trim_mm[0],
            page.trim_mm[1],
            page.trim_cm[0],
            page.trim_cm[1],
            page.trim_in[0],
            page.trim_in[1],
            page.trim_pt[0],
            page.trim_pt[1]
        );
        println!(
            "  Media:       {:.2} × {:.2} mm · {:.2} × {:.2} cm · {:.3} × {:.3} in · {:.1} × {:.1} pt ({} × {} px)",
            page.media_mm[0],
            page.media_mm[1],
            page.media_cm[0],
            page.media_cm[1],
            page.media_in[0],
            page.media_in[1],
            page.media_pt[0],
            page.media_pt[1],
            page.media_px[0],
            page.media_px[1]
        );
    }
    if let Some(report_path) = args.report {
        let report = ConvertReport {
            input: args.input.display().to_string(),
            output: info.path.display().to_string(),
            format: format!("{format:?}"),
            bits: info.bits,
            width: info.width,
            height: info.height,
            output_profile: conv.transforms.output_name.clone(),
            settings: settings.clone(),
            duration_ms: info.duration_ms,
            ink: info.ink.clone(),
            stats,
            pdf: pdf_info.map(|pdf| PdfReport {
                standard: pdf.standard.label().to_string(),
                page: pdf.page,
            }),
        };
        std::fs::write(&report_path, serde_json::to_string_pretty(&report)?)
            .with_context(|| format!("Could not write report '{}'", report_path.display()))?;
        println!("  Report:      {}", report_path.display());
    }
    Ok(())
}

#[derive(Serialize)]
struct ConvertReport {
    input: String,
    output: String,
    format: String,
    bits: u8,
    width: u32,
    height: u32,
    output_profile: String,
    settings: Settings,
    duration_ms: f32,
    ink: crate::export::InkSummary,
    stats: Stats,
    #[serde(skip_serializing_if = "Option::is_none")]
    pdf: Option<PdfReport>,
}

#[derive(Serialize)]
struct PdfReport {
    standard: String,
    page: crate::pdf::PageInfo,
}

fn cmd_analyze(args: AnalyzeArgs) -> Result<()> {
    let img = load_source_image(&args.input)?;
    let (conv, _source, settings) = build_context(&args.common, img.embedded_icc.as_deref())?;
    let stats = analyze_source_image(&conv, &img, args.samples.max(1));
    if args.json {
        #[derive(Serialize)]
        struct Report<'a> {
            input: String,
            width: u32,
            height: u32,
            output_profile: &'a str,
            settings: &'a Settings,
            stats: &'a Stats,
        }
        let rep = Report {
            input: args.input.display().to_string(),
            width: img.width,
            height: img.height,
            output_profile: &conv.transforms.output_name,
            settings: &settings,
            stats: &stats,
        };
        println!("{}", serde_json::to_string_pretty(&rep)?);
    } else {
        println!(
            "Analysis: {} ({} × {} px)",
            args.input.display(),
            img.width,
            img.height
        );
        println!("  Profile:   {}", conv.transforms.output_name);
        println!("  Pipeline:  {}", settings.summary());
        println!("  Sample:    {} pixels (exact, no LUT)", stats.samples);
        println!(
            "  ΔE2000:    mean {:.2} · P95 {:.2} · max {:.2}",
            stats.mean_de2000, stats.p95_de2000, stats.max_de2000
        );
        println!(
            "  ΔEOK:      mean {:.4} · P95 {:.4} · max {:.4}",
            stats.mean_de_ok, stats.p95_de_ok, stats.max_de_ok
        );
        println!(
            "  Gamut:     {:.1} % visibly deviating (> 0.02) · {:.1} % compressed by OKLCh mapping",
            stats.beyond_jnd_pct, stats.mapped_pct
        );
        println!(
            "  Ink:       TAC max {:.1} % · mean {:.1} % · C/M/Y/K {:.1}/{:.1}/{:.1}/{:.1} %",
            stats.max_tac_pct,
            stats.mean_tac_pct,
            stats.mean_ink_pct[0],
            stats.mean_ink_pct[1],
            stats.mean_ink_pct[2],
            stats.mean_ink_pct[3]
        );
    }
    Ok(())
}

fn cmd_benchmark(args: BenchArgs) -> Result<()> {
    let report = run_benchmark(&args.profile)?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&report)?);
        return Ok(());
    }
    println!(
        "Method comparison · {} · {} sRGB grid points",
        report.profile, report.grid_points
    );
    println!(
        "{:<46} {:>8} {:>8} {:>8} {:>10} {:>7} {:>8} {:>8} {:>8}",
        "Method", "ΔE00 Ø", "P95", "Max", "ΔEOK Ø", ">JND%", "TACmax", "TACØ", "HueØ"
    );
    for row in &report.methods {
        let s = &row.stats;
        println!(
            "{:<46} {:>8.2} {:>8.2} {:>8.2} {:>10.4} {:>6.1}% {:>7.0}% {:>7.0}% {:>7.1}°",
            row.method,
            s.mean_de2000,
            s.p95_de2000,
            s.max_de2000,
            s.mean_de_ok,
            s.beyond_jnd_pct,
            s.max_tac_pct,
            s.mean_tac_pct,
            row.mean_hue_shift_deg
        );
    }
    println!("\n3D LUT accuracy (tetrahedral, vs exact pipeline, 2000 random colors):");
    for l in &report.lut {
        println!(
            "  {0:>2}³ = {1:>6} nodes · {2:>6.1} ms build · {3:>4} KiB · mean ink error {4:.3} pp · max {5:.3} pp",
            l.resolution,
            l.resolution * l.resolution * l.resolution,
            l.build_ms,
            l.size_kib,
            l.mean_ink_err_pp,
            l.max_ink_err_pp
        );
    }
    Ok(())
}

fn cmd_profiles() -> Result<()> {
    println!("Bundled CMYK output profiles:");
    for p in BUNDLED_OUTPUT_PROFILES {
        println!(
            "  {:<16} {:<28} {} (default TAC {:.0} %)",
            p.id, p.name, p.description, p.default_tac
        );
    }
    println!(
        "\nInput profiles: auto, srgb, display-p3, adobe-rgb, prophoto, rec2020 or path to .icc"
    );
    println!("Output profiles: bundled ID or path to .icc/.icm");
    println!("\nEngines: icc, gcr-optimized");
    println!("Intents: perceptual, relative, saturation, absolute");
    println!("Gamut: profile, oklch (Local-MINDE), clip");
    Ok(())
}

/// For tests only: build the CLI parser.
pub fn parse_for_test(args: &[&str]) -> Cli {
    Cli::parse_from(std::iter::once("farbkonvertierer").chain(args.iter().copied()))
}

/// Used by main when no GUI should be started.
pub fn run_from_env() -> Result<()> {
    let cli = Cli::parse();
    run(cli)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parse_blue_and_engine_flags() {
        let cli = parse_for_test(&[
            "analyze",
            "bild.png",
            "--engine",
            "gcr-optimized",
            "--blue-hue",
            "6",
            "--blue-chroma",
            "15",
            "--blue-lightness",
            "-3",
            "--hue-band",
            "green:4,10,-2",
            "--ink-shifts",
            "0,-5,0,3",
        ]);
        let Some(Command::Analyze(args)) = cli.command else {
            panic!("expected analyze");
        };
        let s = args.common.load_settings().unwrap();
        assert_eq!(s.engine, Engine::GcrOptimized);
        assert_eq!(s.gamut, GamutMapping::OklchLocalMinde);
        assert_eq!(s.hue.bands[BLUE_BAND].hue, 6.0);
        assert!((s.hue.bands[BLUE_BAND].chroma - 0.15).abs() < 1e-6);
        assert!((s.hue.bands[BLUE_BAND].lightness + 0.03).abs() < 1e-6);
        let green = hue_band_index("green").unwrap();
        assert_eq!(s.hue.bands[green].hue, 4.0);
        assert_eq!(s.ink.shifts, [0.0, -5.0, 0.0, 3.0]);
    }

    #[test]
    fn convert_command_defaults_to_existing_bundled_profile() {
        let cli = parse_for_test(&[
            "convert",
            "a.png",
            "-o",
            "b.tif",
            "--profile",
            "pso-coated-v3",
        ]);
        let Some(Command::Convert(args)) = cli.command else {
            panic!("expected convert");
        };
        let s = args.common.load_settings().unwrap();
        assert_eq!(s.output_profile, "pso-coated-v3");
        assert_eq!(args.bits, 16);
    }

    #[test]
    fn cli_accepts_short_intent_and_gamut_names() {
        let cli = parse_for_test(&[
            "analyze", "bild.png", "--intent", "relative", "--gamut", "oklch", "--engine", "gcr",
        ]);
        let Some(Command::Analyze(args)) = cli.command else {
            panic!("expected analyze");
        };
        let s = args.common.load_settings().unwrap();
        assert_eq!(s.engine, Engine::GcrOptimized);
        assert_eq!(s.intent, Intent::RelativeColorimetric);
        assert_eq!(s.gamut, GamutMapping::OklchLocalMinde);
    }
}
