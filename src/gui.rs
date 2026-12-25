//! Native Desktop-GUI (eframe/egui) für den Farbkonvertierer.

use std::ops::RangeInclusive;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use anyhow::Result;
use eframe::egui::{
    self, Align, Align2, Color32, ColorImage, CornerRadius, CursorIcon, FontData, FontDefinitions,
    FontFamily, FontId, Frame, Layout, Margin, Pos2, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use moxcms::ColorProfile;

use crate::color::{BuiltinRgbSpace, Oklch, oklab_to_lab, oklab_to_srgb8};
use crate::convert::{Converter, PixelReport, TransformSet};
use crate::export::{
    ExportInfo, export_cmyk_tiff, export_plates, export_softproof_png, inspect_pixel,
};
use crate::image_io::{
    SAMPLE_PNG, SourceImage, load_source_from_memory, load_source_image, make_preview_base,
};
use crate::preview::{PreviewRender, render_preview};
use crate::profiles::{
    BUNDLED_OUTPUT_PROFILES, InputProfileSpec, bundled_output, load_input_from_icc,
    load_output_from_path,
};
use crate::settings::{BLUE_BAND, Engine, GamutMapping, HUE_BANDS, HueBandDef, Intent, Settings};

// ---------------------------------------------------------------------------
// Farbpalette
// ---------------------------------------------------------------------------

const BG: Color32 = Color32::from_rgb(10, 13, 20);
const BG_SIDE: Color32 = Color32::from_rgb(14, 18, 27);
const CARD: Color32 = Color32::from_rgb(21, 27, 39);
const CARD_2: Color32 = Color32::from_rgb(27, 35, 51);
const CARD_HOVER: Color32 = Color32::from_rgb(35, 46, 67);
const BORDER: Color32 = Color32::from_rgb(40, 51, 71);
const TEXT: Color32 = Color32::from_rgb(233, 238, 247);
const MUTED: Color32 = Color32::from_rgb(139, 153, 176);
const DIM: Color32 = Color32::from_rgb(96, 109, 132);
const ACCENT: Color32 = Color32::from_rgb(70, 152, 255);
const ACCENT_SOFT: Color32 = Color32::from_rgb(132, 187, 255);
const CYAN: Color32 = Color32::from_rgb(90, 224, 232);
const MAGENTA: Color32 = Color32::from_rgb(238, 92, 196);
const YELLOW: Color32 = Color32::from_rgb(246, 214, 84);
const BLACK_INK: Color32 = Color32::from_rgb(52, 58, 72);
const OK_GREEN: Color32 = Color32::from_rgb(92, 222, 160);
const WARN: Color32 = Color32::from_rgb(255, 96, 112);
const PREVIEW_MAX_DIM: u32 = 1100;

const INK_COLORS: [Color32; 4] = [CYAN, MAGENTA, YELLOW, BLACK_INK];
const INK_NAMES: [&str; 4] = ["Cyan", "Magenta", "Gelb", "Schwarz"];

// ---------------------------------------------------------------------------
// View & Hilfstypen
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Softproof,
    Split,
    Original,
    C,
    M,
    Y,
    K,
    Gamut,
    Tac,
}

const VIEWS: [ViewMode; 9] = [
    ViewMode::Softproof,
    ViewMode::Split,
    ViewMode::Original,
    ViewMode::C,
    ViewMode::M,
    ViewMode::Y,
    ViewMode::K,
    ViewMode::Gamut,
    ViewMode::Tac,
];

impl ViewMode {
    fn label(self) -> &'static str {
        match self {
            ViewMode::Softproof => "Softproof",
            ViewMode::Split => "Split",
            ViewMode::Original => "Original",
            ViewMode::C => "C",
            ViewMode::M => "M",
            ViewMode::Y => "Y",
            ViewMode::K => "K",
            ViewMode::Gamut => "Gamut",
            ViewMode::Tac => "TAC",
        }
    }

    fn needs_aux(self) -> bool {
        matches!(
            self,
            ViewMode::C | ViewMode::M | ViewMode::Y | ViewMode::K | ViewMode::Gamut | ViewMode::Tac
        )
    }
}

#[derive(Clone, PartialEq)]
enum InputChoice {
    Auto,
    Builtin(BuiltinRgbSpace),
    Custom,
}

#[derive(Clone)]
struct CustomInput {
    bytes: Vec<u8>,
    label: String,
}

#[derive(Clone)]
struct CustomOutput {
    profile: Arc<ColorProfile>,
    bytes: Vec<u8>,
    name: String,
    path: PathBuf,
}

#[derive(Clone)]
struct InspectorData {
    px: u32,
    py: u32,
    report: PixelReport,
    source16: [u16; 3],
    source_srgb8: [u8; 3],
    proof_srgb8: [u8; 3],
    adjusted_oklch: Oklch,
    proof_oklch: Oklch,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExportKind {
    Tiff16,
    Tiff8,
    SoftproofPng,
    Plates,
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

pub struct App {
    settings: Settings,
    input_choice: InputChoice,
    custom_input: Option<CustomInput>,
    output_id: String,
    custom_output: Option<CustomOutput>,
    profile_note: String,
    source_spec: Option<InputProfileSpec>,

    image: Option<Arc<SourceImage>>,
    preview_base: Option<crate::image_io::PreviewBase>,
    image_name: String,

    transform_set: Option<Arc<TransformSet>>,
    converter: Option<Arc<Converter>>,
    render: Option<PreviewRender>,
    original_preview_rgb8: Vec<u8>,

    proof_tex: Option<TextureHandle>,
    original_tex: Option<TextureHandle>,
    aux_tex: Option<TextureHandle>,

    view: ViewMode,
    split: f32,
    selected_band: usize,

    dirty: bool,
    profiles_dirty: bool,
    last_change: Instant,
    last_build: Instant,
    last_image_rect: Option<Rect>,

    inspector: Option<InspectorData>,
    inspector_px: Option<(u32, u32)>,
    hover_px: Option<(u32, u32)>,
    pending_inspector: bool,

    status: Option<String>,
    error: Option<String>,
    export_rx: Option<Receiver<Result<String>>>,
    show_about: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        install_style(&cc.egui_ctx);
        let mut app = Self {
            settings: Settings::default(),
            input_choice: InputChoice::Auto,
            custom_input: None,
            output_id: "pso-coated-v3".to_string(),
            custom_output: None,
            profile_note: "sRGB".to_string(),
            source_spec: None,
            image: None,
            preview_base: None,
            image_name: String::new(),
            transform_set: None,
            converter: None,
            render: None,
            original_preview_rgb8: Vec::new(),
            proof_tex: None,
            original_tex: None,
            aux_tex: None,
            view: ViewMode::Softproof,
            split: 0.5,
            selected_band: BLUE_BAND,
            dirty: true,
            profiles_dirty: true,
            last_change: Instant::now(),
            last_build: Instant::now() - Duration::from_secs(1),
            last_image_rect: None,
            inspector: None,
            inspector_px: None,
            hover_px: None,
            pending_inspector: false,
            status: None,
            error: None,
            export_rx: None,
            show_about: false,
        };
        match load_source_from_memory("Beispielbild", SAMPLE_PNG) {
            Ok(img) => {
                app.set_image(Arc::new(img));
                app.status =
                    Some("Beispielbild geladen – Bild öffnen oder Regler bewegen.".to_string());
            }
            Err(e) => {
                app.error = Some(format!("Beispielbild konnte nicht geladen werden: {e:#}"));
            }
        }
        app
    }

    fn set_image(&mut self, img: Arc<SourceImage>) {
        self.image_name = img
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Bild")
            .to_string();
        self.preview_base = Some(make_preview_base(&img, PREVIEW_MAX_DIM));
        self.image = Some(img);
        self.transform_set = None;
        self.converter = None;
        self.render = None;
        self.original_preview_rgb8.clear();
        self.proof_tex = None;
        self.original_tex = None;
        self.aux_tex = None;
        self.inspector = None;
        self.inspector_px = None;
        self.last_image_rect = None;
        self.profiles_dirty = true;
        self.dirty = true;
        self.pending_inspector = true;
        self.last_change = Instant::now();
        self.error = None;
    }

    fn open_image_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Bilder",
                &["png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp", "gif"],
            )
            .set_title("Eingabebild öffnen")
            .pick_file()
        {
            self.load_image_path(path);
        }
    }

    fn load_image_path(&mut self, path: PathBuf) {
        match load_source_image(&path) {
            Ok(img) => {
                self.set_image(Arc::new(img));
                self.status = Some(format!("{} geladen.", path.display()));
            }
            Err(e) => {
                self.error = Some(format!("Bild konnte nicht geladen werden: {e:#}"));
            }
        }
    }

    fn pick_custom_input(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("ICC-Profil", &["icc", "icm"])
            .set_title("Eigenes RGB-Eingabeprofil wählen")
            .pick_file()
        else {
            return;
        };
        match std::fs::read(&path)
            .map_err(anyhow::Error::from)
            .and_then(load_input_from_icc)
        {
            Ok(spec) => {
                self.custom_input = Some(CustomInput {
                    bytes: spec.icc_bytes().map(|b| (*b).clone()).unwrap_or_default(),
                    label: spec.label.clone(),
                });
                self.input_choice = InputChoice::Custom;
                self.mark_profiles_dirty();
                self.error = None;
            }
            Err(e) => {
                self.error = Some(format!("Eingabeprofil ungültig: {e:#}"));
            }
        }
    }

    fn pick_custom_output(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("ICC-Profil", &["icc", "icm"])
            .set_title("Eigenes CMYK-Ausgabeprofil wählen")
            .pick_file()
        else {
            return;
        };
        match load_output_from_path(&path) {
            Ok((profile, bytes, name)) => {
                self.custom_output = Some(CustomOutput {
                    profile,
                    bytes,
                    name,
                    path: path.clone(),
                });
                self.settings.output_profile = path.display().to_string();
                self.mark_profiles_dirty();
                self.error = None;
            }
            Err(e) => {
                self.error = Some(format!("Ausgabeprofil ungültig: {e:#}"));
            }
        }
    }

    fn select_bundled_output(&mut self, id: &str) {
        self.custom_output = None;
        self.output_id = id.to_string();
        self.settings.output_profile = id.to_string();
        if let Some(info) = bundled_output(id) {
            self.settings.ink.tac_limit = info.default_tac;
        }
        self.mark_profiles_dirty();
    }

    fn mark_profiles_dirty(&mut self) {
        self.profiles_dirty = true;
        self.dirty = true;
        self.last_change = Instant::now();
    }

    fn mark_dirty(&mut self) {
        self.dirty = true;
        self.last_change = Instant::now();
    }

    fn resolve_source_spec(&mut self) -> InputProfileSpec {
        let spec = match &self.input_choice {
            InputChoice::Auto => {
                let embedded = self.image.as_ref().and_then(|i| i.embedded_icc.clone());
                match embedded {
                    Some(bytes) if !bytes.is_empty() => match load_input_from_icc(bytes) {
                        Ok(spec) => {
                            self.profile_note = format!("{} · aus Bild-ICC", spec.label);
                            spec
                        }
                        Err(e) => {
                            self.profile_note =
                                "sRGB · eingebettetes ICC nicht nutzbar".to_string();
                            self.error = Some(format!(
                                "Eingebettetes ICC-Profil konnte nicht gelesen werden, sRGB wird verwendet: {e:#}"
                            ));
                            InputProfileSpec::srgb()
                        }
                    },
                    _ => {
                        self.profile_note = "sRGB · kein ICC im Bild".to_string();
                        InputProfileSpec::srgb()
                    }
                }
            }
            InputChoice::Builtin(space) => {
                self.profile_note = format!("{} · exakte Matrix/TRC", space.label());
                InputProfileSpec::builtin(*space)
            }
            InputChoice::Custom => match &self.custom_input {
                Some(ci) => match load_input_from_icc(ci.bytes.clone()) {
                    Ok(spec) => {
                        self.profile_note = format!("{} · eigenes ICC", spec.label);
                        spec
                    }
                    Err(e) => {
                        self.error = Some(format!("Eigenes Eingabeprofil nicht nutzbar: {e:#}"));
                        self.profile_note = "sRGB".to_string();
                        InputProfileSpec::srgb()
                    }
                },
                None => InputProfileSpec::srgb(),
            },
        };
        self.source_spec = Some(spec.clone());
        spec
    }

    fn build_transform_set(&mut self) -> Result<Arc<TransformSet>> {
        let source = self.resolve_source_spec();
        let ts = if let Some(custom) = &self.custom_output {
            TransformSet::with_output(
                source,
                custom.profile.clone(),
                custom.bytes.clone(),
                custom.path.display().to_string(),
                custom.name.clone(),
            )?
        } else {
            TransformSet::bundled(source, &self.output_id)?
        };
        Ok(Arc::new(ts))
    }

    fn rebuild(&mut self, ctx: &egui::Context) {
        let Some(base) = self.preview_base.clone() else {
            return;
        };
        if self.profiles_dirty || self.transform_set.is_none() {
            match self.build_transform_set() {
                Ok(ts) => {
                    self.original_preview_rgb8 = ts.original_preview_rgb8(&base.rgb8);
                    self.original_tex = None;
                    self.transform_set = Some(ts);
                    self.profiles_dirty = false;
                }
                Err(e) => {
                    self.error = Some(format!(
                        "Profil-Pipeline konnte nicht erstellt werden: {e:#}"
                    ));
                    self.dirty = false;
                    return;
                }
            }
        }
        let Some(ts) = self.transform_set.clone() else {
            return;
        };
        self.settings.normalize();
        let conv = Arc::new(Converter::new(ts, self.settings.clone()));
        let render = render_preview(&conv, &base);

        let image = ColorImage::from_rgb([render.width, render.height], &render.proof_rgb);
        if let Some(tex) = &mut self.proof_tex {
            tex.set(image, TextureOptions::LINEAR);
        } else {
            self.proof_tex = Some(ctx.load_texture("proof", image, TextureOptions::LINEAR));
        }
        if self.original_tex.is_none() && !self.original_preview_rgb8.is_empty() {
            let img =
                ColorImage::from_rgb([render.width, render.height], &self.original_preview_rgb8);
            self.original_tex = Some(ctx.load_texture("original", img, TextureOptions::LINEAR));
        }

        self.aux_tex = None;
        self.render = Some(render);
        self.converter = Some(conv);
        self.dirty = false;
        self.last_build = Instant::now();
        self.refresh_aux_texture(ctx);
        self.recompute_inspector();
        if let Some(r) = &self.render {
            self.status = Some(format!(
                "Vorschau aktualisiert · {:.0} ms · {}-LUT · {} × {} px",
                r.stats.render_ms, r.lut_resolution, r.width, r.height
            ));
        }
    }

    fn refresh_aux_texture(&mut self, ctx: &egui::Context) {
        if !self.view.needs_aux() {
            self.aux_tex = None;
            return;
        }
        let Some(render) = self.render.as_ref() else {
            return;
        };
        let (w, h) = (render.width, render.height);
        let rgb = build_aux_rgb(render, self.view);
        let img = ColorImage::from_rgb([w, h], &rgb);
        if let Some(tex) = &mut self.aux_tex {
            tex.set(img, TextureOptions::LINEAR);
        } else {
            self.aux_tex = Some(ctx.load_texture("aux", img, TextureOptions::LINEAR));
        }
    }

    fn set_view(&mut self, view: ViewMode, ctx: &egui::Context) {
        if self.view != view {
            self.view = view;
            self.aux_tex = None;
            self.refresh_aux_texture(ctx);
        }
    }

    fn recompute_inspector(&mut self) {
        let Some(conv) = self.converter.as_ref() else {
            return;
        };
        let Some(img) = self.image.as_ref() else {
            return;
        };
        let (px, py) = self.hover_px.unwrap_or((img.width / 2, img.height / 2));
        let px = px.min(img.width.saturating_sub(1));
        let py = py.min(img.height.saturating_sub(1));
        let source16 = img.pixel16(px, py);
        let source_f32 = [
            source16[0] as f32 / 65535.0,
            source16[1] as f32 / 65535.0,
            source16[2] as f32 / 65535.0,
        ];
        let report = inspect_pixel(conv, img, px, py);
        let source_srgb = conv.transforms.source_to_srgb_display(source_f32);
        let source_srgb8 = [
            (source_srgb[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (source_srgb[1].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (source_srgb[2].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        ];
        self.inspector = Some(InspectorData {
            px,
            py,
            report,
            source16,
            source_srgb8,
            proof_srgb8: oklab_to_srgb8(report.proof_oklab),
            adjusted_oklch: report.core.target_oklab.to_oklch(),
            proof_oklch: report.proof_oklab.to_oklch(),
        });
        self.inspector_px = Some((px, py));
        self.pending_inspector = false;
    }

    fn start_export(&mut self, kind: ExportKind) {
        self.error = None;
        let Some(img) = self.image.clone() else {
            self.error = Some("Bitte zuerst ein Bild öffnen.".to_string());
            return;
        };
        if self.profiles_dirty || self.transform_set.is_none() {
            match self.build_transform_set() {
                Ok(ts) => {
                    self.transform_set = Some(ts);
                    self.profiles_dirty = false;
                    self.dirty = true;
                }
                Err(e) => {
                    self.error = Some(format!(
                        "Profil-Pipeline konnte nicht erstellt werden: {e:#}"
                    ));
                    return;
                }
            }
        }
        let Some(ts) = self.transform_set.clone() else {
            self.error = Some("Profil-Pipeline ist noch nicht bereit.".to_string());
            return;
        };
        let stem = img
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("bild")
            .to_string();
        let dialog = rfd::FileDialog::new().set_title("Exportziel wählen");
        let target = match kind {
            ExportKind::Tiff16 => dialog
                .add_filter("CMYK-TIFF", &["tif", "tiff"])
                .set_file_name(format!("{stem}_CMYK_16bit.tif"))
                .save_file(),
            ExportKind::Tiff8 => dialog
                .add_filter("CMYK-TIFF", &["tif", "tiff"])
                .set_file_name(format!("{stem}_CMYK_8bit.tif"))
                .save_file(),
            ExportKind::SoftproofPng => dialog
                .add_filter("PNG", &["png"])
                .set_file_name(format!("{stem}_Softproof.png"))
                .save_file(),
            ExportKind::Plates => dialog
                .set_title("Zielordner für Farbauszüge wählen")
                .pick_folder(),
        };
        let Some(mut path) = target else {
            return;
        };
        match kind {
            ExportKind::Tiff16 | ExportKind::Tiff8 => {
                if path.extension().is_none() {
                    path.set_extension("tif");
                }
            }
            ExportKind::SoftproofPng => {
                if path.extension().is_none() {
                    path.set_extension("png");
                }
            }
            ExportKind::Plates => {}
        }
        let mut settings = self.settings.clone();
        settings.normalize();
        let conv = Arc::new(Converter::new(ts, settings));
        let (tx, rx) = channel();
        self.export_rx = Some(rx);
        self.status = Some("Export läuft im Hintergrund …".to_string());
        std::thread::spawn(move || {
            let result = match kind {
                ExportKind::Tiff16 => export_cmyk_tiff(&conv, &img, &path, 16, 300.0)
                    .map(|info| export_message("CMYK-TIFF 16 Bit", &info)),
                ExportKind::Tiff8 => export_cmyk_tiff(&conv, &img, &path, 8, 300.0)
                    .map(|info| export_message("CMYK-TIFF 8 Bit", &info)),
                ExportKind::SoftproofPng => export_softproof_png(&conv, &img, &path)
                    .map(|info| export_message("Softproof-PNG", &info)),
                ExportKind::Plates => export_plates(&conv, &img, &path).map(|(paths, info)| {
                    format!(
                        "Farbauszüge exportiert: {} Dateien in {} ({:.0} ms)",
                        paths.len(),
                        path.display(),
                        info.duration_ms
                    )
                }),
            };
            let _ = tx.send(result);
        });
    }

    fn poll_export(&mut self) {
        let Some(rx) = self.export_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(msg)) => {
                self.status = Some(msg);
                self.export_rx = None;
            }
            Ok(Err(e)) => {
                self.error = Some(format!("Export fehlgeschlagen: {e:#}"));
                self.export_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = Some("Export-Thread wurde unerwartet beendet.".to_string());
                self.export_rx = None;
            }
        }
    }
}

fn export_message(kind: &str, info: &ExportInfo) -> String {
    format!(
        "{kind} exportiert: {} ({} × {}, TAC max {:.0} %, {:.0} ms)",
        info.path.display(),
        info.width,
        info.height,
        info.ink.max_tac_pct,
        info.duration_ms
    )
}

// ---------------------------------------------------------------------------
// eframe::App
// ---------------------------------------------------------------------------

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_export();

        // Drag & Drop
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if let Some(path) = dropped.into_iter().find_map(|f| f.path) {
            self.load_image_path(path);
        }
        if ctx.input(|i| i.key_pressed(egui::Key::O) && i.modifiers.command) {
            self.open_image_dialog();
        }

        // Hover-Pixel aus dem zuletzt gezeichneten Bildrechteck bestimmen.
        self.hover_px = self.hover_from_pointer(ctx);
        if let Some(img) = self.image.as_ref() {
            let sample = self.hover_px.unwrap_or((img.width / 2, img.height / 2));
            if self.inspector_px != Some(sample) {
                self.pending_inspector = true;
            }
        }

        // Gebündelte Neuberechnung: nach dem Loslassen sofort, während des Ziehens
        // gedrosselt etwa alle 350 ms, damit die Vorschau live mitläuft.
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        let due = self.dirty
            && (!pointer_down
                || self.last_change.elapsed() > Duration::from_millis(130)
                || self.last_build.elapsed() > Duration::from_millis(350));
        if due {
            self.rebuild(ctx);
        } else if self.pending_inspector {
            self.recompute_inspector();
        }
        if self.dirty {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
        if self.export_rx.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        self.top_bar(ctx);
        self.left_panel(ctx);
        self.right_panel(ctx);
        self.central_panel(ctx);
        self.status_bar(ctx);
        self.about_window(ctx);
    }
}

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

impl App {
    fn hover_from_pointer(&self, ctx: &egui::Context) -> Option<(u32, u32)> {
        let rect = self.last_image_rect?;
        let img = self.image.as_ref()?;
        let pointer = ctx.pointer_hover_pos()?;
        if !rect.contains(pointer) || rect.width() <= 1.0 || rect.height() <= 1.0 {
            return None;
        }
        let rx = ((pointer.x - rect.left()) / rect.width()).clamp(0.0, 0.99999);
        let ry = ((pointer.y - rect.top()) / rect.height()).clamp(0.0, 0.99999);
        Some((
            (rx * img.width as f32) as u32,
            (ry * img.height as f32) as u32,
        ))
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("topbar")
            .frame(
                Frame::default()
                    .fill(Color32::from_rgb(13, 17, 26))
                    .inner_margin(Margin::symmetric(18, 10)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    painter_logo(ui, 26.0);
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("FARBKONVERTIERER")
                                .strong()
                                .size(17.0)
                                .color(TEXT),
                        );
                        ui.label(
                            RichText::new("ICC · OKLCh · CMYK · 3D-LUT")
                                .size(10.5)
                                .color(MUTED),
                        );
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let export_enabled = self.image.is_some();
                        ui.add_enabled_ui(export_enabled, |ui| {
                            ui.menu_button(RichText::new("Exportieren").strong(), |ui| {
                                ui.set_min_width(260.0);
                                if ui.button("CMYK-TIFF · 16 Bit (ICC eingebettet)").clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::Tiff16);
                                }
                                if ui.button("CMYK-TIFF · 8 Bit (ICC eingebettet)").clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::Tiff8);
                                }
                                ui.separator();
                                if ui.button("Softproof-PNG (sRGB)").clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::SoftproofPng);
                                }
                                if ui.button("Farbauszüge · 4× Graustufen-PNG").clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::Plates);
                                }
                            });
                        });
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Bild öffnen").strong())
                                    .fill(Color32::from_rgb(30, 43, 66)),
                            )
                            .on_hover_text("Bild öffnen (Strg+O) – oder Datei ins Fenster ziehen")
                            .clicked()
                        {
                            self.open_image_dialog();
                        }
                        if ui
                            .add(egui::Button::new(RichText::new("Über").color(MUTED)).frame(false))
                            .clicked()
                        {
                            self.show_about = true;
                        }
                    });
                });
            });
    }

    fn left_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("controls")
            .resizable(false)
            .exact_width(372.0)
            .frame(
                Frame::default()
                    .fill(BG_SIDE)
                    .inner_margin(Margin::symmetric(14, 12)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    )
                    .show(ui, |ui| {
                        self.section_profiles(ui);
                        ui.add_space(14.0);
                        self.section_conversion(ui);
                        ui.add_space(14.0);
                        self.section_selective_color(ui);
                        ui.add_space(14.0);
                        self.section_gcr(ui);
                        ui.add_space(14.0);
                        self.section_ink(ui);
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(egui::Button::new("Slider zurücksetzen"))
                                .on_hover_text(
                                    "Alle Hue-, GCR-, TAC- und Tintenregler auf Standard",
                                )
                                .clicked()
                            {
                                self.settings.reset_hue();
                                self.settings.reset_ink();
                                self.settings.gcr = Default::default();
                                self.mark_dirty();
                            }
                        });
                        ui.add_space(12.0);
                    });
            });
    }

    fn section_profiles(&mut self, ui: &mut Ui) {
        section_title(ui, "PROFILE");
        card(ui, |ui| {
            ui.label(RichText::new("Eingabefarbraum").size(11.5).color(MUTED));
            let selected = self.input_label();
            egui::ComboBox::from_id_salt("input_profile")
                .width(ui.available_width())
                .selected_text(RichText::new(selected).color(TEXT))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            matches!(self.input_choice, InputChoice::Auto),
                            "Automatisch (Bild-ICC / sRGB)",
                        )
                        .clicked()
                    {
                        self.input_choice = InputChoice::Auto;
                        self.mark_profiles_dirty();
                    }
                    for space in [
                        BuiltinRgbSpace::Srgb,
                        BuiltinRgbSpace::DisplayP3,
                        BuiltinRgbSpace::AdobeRgb,
                        BuiltinRgbSpace::ProPhoto,
                        BuiltinRgbSpace::Rec2020,
                    ] {
                        if ui
                            .selectable_label(
                                self.input_choice == InputChoice::Builtin(space),
                                space.label(),
                            )
                            .clicked()
                        {
                            self.input_choice = InputChoice::Builtin(space);
                            self.mark_profiles_dirty();
                        }
                    }
                    ui.separator();
                    if ui
                        .selectable_label(
                            matches!(self.input_choice, InputChoice::Custom),
                            "Eigenes ICC-Profil laden …",
                        )
                        .clicked()
                    {
                        self.pick_custom_input();
                    }
                });
            ui.add_space(3.0);
            ui.label(RichText::new(&self.profile_note).size(10.8).color(DIM));

            ui.add_space(9.0);
            ui.label(RichText::new("CMYK-Ausgabeprofil").size(11.5).color(MUTED));
            let out_label = self.output_label();
            egui::ComboBox::from_id_salt("output_profile")
                .width(ui.available_width())
                .selected_text(RichText::new(out_label).color(TEXT))
                .show_ui(ui, |ui| {
                    for p in BUNDLED_OUTPUT_PROFILES {
                        let selected = self.custom_output.is_none() && self.output_id == p.id;
                        if ui.selectable_label(selected, p.name).clicked() {
                            self.select_bundled_output(p.id);
                        }
                    }
                    ui.separator();
                    if ui
                        .selectable_label(
                            self.custom_output.is_some(),
                            "Eigenes CMYK-Profil laden …",
                        )
                        .clicked()
                    {
                        self.pick_custom_output();
                    }
                });
            if let Some(info) = self
                .custom_output
                .as_ref()
                .map(|c| c.name.clone())
                .or_else(|| bundled_output(&self.output_id).map(|p| p.description.to_string()))
            {
                ui.add_space(3.0);
                ui.label(RichText::new(info).size(10.8).color(DIM));
            }
        });
    }

    fn input_label(&self) -> String {
        match &self.input_choice {
            InputChoice::Auto => {
                if self
                    .image
                    .as_ref()
                    .and_then(|i| i.embedded_icc.as_ref())
                    .is_some()
                {
                    "Automatisch (Bild-ICC / sRGB)".to_string()
                } else {
                    "Automatisch (sRGB)".to_string()
                }
            }
            InputChoice::Builtin(space) => space.label().to_string(),
            InputChoice::Custom => self
                .custom_input
                .as_ref()
                .map(|c| c.label.clone())
                .unwrap_or_else(|| "Eigenes ICC-Profil".to_string()),
        }
    }

    fn output_label(&self) -> String {
        if let Some(custom) = &self.custom_output {
            return custom.name.clone();
        }
        bundled_output(&self.output_id)
            .map(|p| p.name.to_string())
            .unwrap_or_else(|| self.output_id.clone())
    }

    fn section_conversion(&mut self, ui: &mut Ui) {
        section_title(ui, "KONVERTIERUNG");
        let mut changed = false;
        card(ui, |ui| {
            ui.label(RichText::new("Engine").size(11.5).color(MUTED));
            egui::ComboBox::from_id_salt("engine")
                .width(ui.available_width())
                .selected_text(RichText::new(self.settings.engine.label()).color(TEXT))
                .show_ui(ui, |ui| {
                    for e in [Engine::Icc, Engine::GcrOptimized] {
                        if ui
                            .selectable_label(self.settings.engine == e, e.label())
                            .clicked()
                        {
                            self.settings.engine = e;
                            changed = true;
                        }
                    }
                });
            ui.add_space(3.0);
            ui.label(
                RichText::new(self.settings.engine.description())
                    .size(10.8)
                    .color(DIM),
            );

            let gcr_engine = self.settings.engine == Engine::GcrOptimized;
            ui.add_space(9.0);
            ui.label(RichText::new("Rendering-Intent").size(11.5).color(MUTED));
            ui.add_enabled_ui(!gcr_engine, |ui| {
                egui::ComboBox::from_id_salt("intent")
                    .width(ui.available_width())
                    .selected_text(
                        RichText::new(self.settings.effective_intent().label()).color(TEXT),
                    )
                    .show_ui(ui, |ui| {
                        for i in [
                            Intent::Perceptual,
                            Intent::RelativeColorimetric,
                            Intent::Saturation,
                            Intent::AbsoluteColorimetric,
                        ] {
                            if ui
                                .selectable_label(self.settings.intent == i, i.label())
                                .clicked()
                            {
                                self.settings.intent = i;
                                changed = true;
                            }
                        }
                    });
            });
            ui.add_space(3.0);
            ui.label(
                RichText::new(if gcr_engine {
                    "GCR-Optimierung arbeitet immer relativ farbmetrisch mit Schwarzpunktkompensation."
                } else {
                    self.settings.effective_intent().description()
                })
                .size(10.8)
                .color(DIM),
            );

            ui.add_space(9.0);
            ui.label(RichText::new("Gamut-Mapping").size(11.5).color(MUTED));
            ui.add_enabled_ui(!gcr_engine, |ui| {
                egui::ComboBox::from_id_salt("gamut")
                    .width(ui.available_width())
                    .selected_text(
                        RichText::new(self.settings.effective_gamut().label()).color(TEXT),
                    )
                    .show_ui(ui, |ui| {
                        for g in [
                            GamutMapping::OklchLocalMinde,
                            GamutMapping::Profile,
                            GamutMapping::Clip,
                        ] {
                            if ui
                                .selectable_label(self.settings.gamut == g, g.label())
                                .clicked()
                            {
                                self.settings.gamut = g;
                                changed = true;
                            }
                        }
                    });
            });
            ui.add_space(3.0);
            ui.label(
                RichText::new(self.settings.effective_gamut().description())
                    .size(10.8)
                    .color(DIM),
            );
        });
        if changed {
            self.settings.normalize();
            self.mark_dirty();
        }
    }

    fn section_selective_color(&mut self, ui: &mut Ui) {
        section_title(ui, "SELEKTIVE FARBKORREKTUR · OKLCh");
        let mut changed = false;
        card(ui, |ui| {
            ui.label(
                RichText::new("Farbtonbänder mit weichem Übergang – z. B. Blautöne gezielt verschieben, ohne Rot oder Grün zu beeinflussen.")
                    .size(10.8)
                    .color(DIM),
            );
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for (i, def) in HUE_BANDS.iter().enumerate() {
                    if band_button(ui, def, self.selected_band == i).clicked() {
                        self.selected_band = i;
                    }
                }
            });

            ui.add_space(8.0);
            let mut band = self.settings.hue.bands[self.selected_band];
            let def = HUE_BANDS[self.selected_band];
            let band_title = if self.selected_band == BLUE_BAND {
                format!("Blautöne · {}°", def.center.round() as i32)
            } else {
                format!("{} · {}°", def.name, def.center.round() as i32)
            };
            ui.horizontal(|ui| {
                swatch(ui, def.swatch, 14.0);
                ui.label(RichText::new(band_title).strong().size(12.5).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !band.is_neutral() && ui.small_button("Zurücksetzen").clicked() {
                        band = Default::default();
                        changed = true;
                    }
                });
            });
            ui.add_space(2.0);

            let grad_hue = hue_gradient(def.center, 0.64, 0.16, 45.0);
            let mut v = band.hue;
            if gradient_slider(
                ui,
                "Farbton",
                &mut v,
                -45.0..=45.0,
                0.5,
                0.0,
                "°",
                1,
                &grad_hue,
            ) {
                band.hue = v;
                changed = true;
            }
            ui.add_space(2.0);
            let grad_chroma = chroma_gradient(def.center, 0.64, 0.16);
            let mut v = band.chroma * 100.0;
            if gradient_slider(
                ui,
                "Sättigung",
                &mut v,
                -100.0..=100.0,
                1.0,
                0.0,
                "%",
                0,
                &grad_chroma,
            ) {
                band.chroma = v / 100.0;
                changed = true;
            }
            ui.add_space(2.0);
            let grad_light = lightness_gradient(def.center, 0.64, 0.14);
            let mut v = band.lightness * 100.0;
            if gradient_slider(
                ui,
                "Helligkeit",
                &mut v,
                -25.0..=25.0,
                0.5,
                0.0,
                "%",
                1,
                &grad_light,
            ) {
                band.lightness = v / 100.0;
                changed = true;
            }

            if changed {
                self.settings.hue.bands[self.selected_band] = band;
            }

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Bandbreite").size(11.5).color(MUTED));
                let mut w = self.settings.hue.band_width;
                if ui
                    .add(
                        egui::DragValue::new(&mut w)
                            .range(5.0..=85.0)
                            .speed(0.5)
                            .suffix("°")
                            .max_decimals(0),
                    )
                    .changed()
                {
                    self.settings.hue.band_width = w;
                    changed = true;
                }
                ui.add_space(8.0);
                ui.label(RichText::new("Weicher Auslauf").size(11.5).color(MUTED));
                let mut f = self.settings.hue.band_feather;
                if ui
                    .add(
                        egui::DragValue::new(&mut f)
                            .range(0.0..=95.0)
                            .speed(0.5)
                            .suffix("°")
                            .max_decimals(0),
                    )
                    .changed()
                {
                    self.settings.hue.band_feather = f;
                    changed = true;
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(5.0);
            ui.label(
                RichText::new("Global")
                    .size(11.0)
                    .strong()
                    .color(ACCENT_SOFT),
            );
            ui.add_space(2.0);

            let mut v = self.settings.hue.global_hue;
            if gradient_slider(
                ui,
                "Farbtondrehung",
                &mut v,
                -30.0..=30.0,
                0.5,
                0.0,
                "°",
                1,
                &rainbow_gradient(),
            ) {
                self.settings.hue.global_hue = v;
                changed = true;
            }
            let mut v = self.settings.hue.global_chroma * 100.0;
            if gradient_slider(
                ui,
                "Globale Sättigung",
                &mut v,
                -100.0..=100.0,
                1.0,
                0.0,
                "%",
                0,
                &chroma_gradient(264.0, 0.62, 0.16),
            ) {
                self.settings.hue.global_chroma = v / 100.0;
                changed = true;
            }
            let mut v = self.settings.hue.global_lightness * 100.0;
            if gradient_slider(
                ui,
                "Globale Helligkeit",
                &mut v,
                -25.0..=25.0,
                0.5,
                0.0,
                "%",
                1,
                &grey_gradient(0.05, 0.98),
            ) {
                self.settings.hue.global_lightness = v / 100.0;
                changed = true;
            }
        });
        if changed {
            self.settings.normalize();
            self.mark_dirty();
        }
    }

    fn section_gcr(&mut self, ui: &mut Ui) {
        section_title(ui, "SCHWARZAUFBAU · GCR");
        let mut changed = false;
        let enabled = self.settings.engine == Engine::GcrOptimized;
        card(ui, |ui| {
            if !enabled {
                ui.label(
                    RichText::new("Für die ICC-Engine übernimmt das Ausgabeprofil den Schwarzaufbau. Engine auf „GCR-Optimierung“ stellen, um GCR, Schwarzstart und -breite zu steuern.")
                        .size(10.8)
                        .color(DIM),
                );
                return;
            }
            ui.label(
                RichText::new("K wird vorgegeben; CMY wird per Gauß-Newton gegen die A2B-Tabellen des Ausgabeprofils gelöst (ΔEOK-Minimierung).")
                    .size(10.8)
                    .color(DIM),
            );
            ui.add_space(5.0);
            let mut strength = self.settings.gcr.strength * 100.0;
            if gradient_slider(
                ui,
                "GCR-Stärke",
                &mut strength,
                0.0..=100.0,
                1.0,
                65.0,
                "%",
                0,
                &gcr_gradient(),
            ) {
                self.settings.gcr.strength = strength / 100.0;
                changed = true;
            }
            ui.add_space(2.0);
            let mut start = self.settings.gcr.black_start * 100.0;
            if gradient_slider(
                ui,
                "Schwarzstart",
                &mut start,
                0.0..=50.0,
                1.0,
                10.0,
                "%",
                0,
                &gcr_gradient(),
            ) {
                self.settings.gcr.black_start = start / 100.0;
                changed = true;
            }
            ui.add_space(2.0);
            let mut width = self.settings.gcr.black_width * 100.0;
            if gradient_slider(
                ui,
                "Schwarzbreite",
                &mut width,
                10.0..=90.0,
                1.0,
                60.0,
                "%",
                0,
                &gcr_gradient(),
            ) {
                self.settings.gcr.black_width = width / 100.0;
                changed = true;
            }
        });
        if changed {
            self.settings.normalize();
            self.mark_dirty();
        }
    }

    fn section_ink(&mut self, ui: &mut Ui) {
        section_title(ui, "TINTE & TAC");
        let mut changed = false;
        card(ui, |ui| {
            let mut tac = self.settings.ink.tac_limit;
            if gradient_slider(
                ui,
                "TAC-Limit (Gesamtfarbauftrag)",
                &mut tac,
                150.0..=350.0,
                1.0,
                300.0,
                "%",
                0,
                &tac_gradient(),
            ) {
                self.settings.ink.tac_limit = tac;
                changed = true;
            }
            ui.add_space(2.0);
            let colors: [Vec<Color32>; 4] = [
                vec![
                    Color32::from_rgb(235, 247, 250),
                    Color32::from_rgb(0, 158, 224),
                ],
                vec![
                    Color32::from_rgb(250, 235, 245),
                    Color32::from_rgb(214, 0, 122),
                ],
                vec![
                    Color32::from_rgb(250, 247, 225),
                    Color32::from_rgb(244, 214, 0),
                ],
                vec![
                    Color32::from_rgb(236, 238, 242),
                    Color32::from_rgb(28, 31, 40),
                ],
            ];
            for i in 0..4 {
                let mut v = self.settings.ink.shifts[i];
                if gradient_slider(
                    ui,
                    &format!("{} ({})", INK_NAMES[i], ["C", "M", "Y", "K"][i]),
                    &mut v,
                    -20.0..=20.0,
                    0.5,
                    0.0,
                    " pp",
                    1,
                    &colors[i],
                ) {
                    self.settings.ink.shifts[i] = v;
                    changed = true;
                }
            }

            ui.add_space(8.0);
            ui.label(
                RichText::new("Aktueller Pixel (Mitte / Mauszeiger)")
                    .size(10.8)
                    .color(MUTED),
            );
            ui.add_space(4.0);
            if let Some(insp) = self.inspector.clone() {
                ink_bar(ui, insp.report.core.cmyk);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (i, color) in INK_COLORS.iter().enumerate() {
                        ui.label(
                            RichText::new(format!(
                                "{} {:.0}%",
                                ["C", "M", "Y", "K"][i],
                                insp.report.core.cmyk[i] * 100.0
                            ))
                            .size(10.8)
                            .color(*color),
                        );
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("TAC {:.0}%", insp.report.tac_pct))
                                .size(10.8)
                                .strong()
                                .color(
                                    if insp.report.tac_pct > self.settings.ink.tac_limit + 0.5 {
                                        WARN
                                    } else {
                                        TEXT
                                    },
                                ),
                        );
                    });
                });
            }
        });
        if changed {
            self.settings.normalize();
            self.mark_dirty();
        }
    }

    fn right_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("inspector")
            .resizable(true)
            .default_width(322.0)
            .width_range(292.0..=390.0)
            .frame(
                Frame::default()
                    .fill(BG_SIDE)
                    .inner_margin(Margin::symmetric(14, 12)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.section_fidelity(ui);
                        ui.add_space(16.0);
                        self.section_inspector(ui);
                        ui.add_space(16.0);
                        self.section_method(ui);
                    });
            });
    }

    fn section_fidelity(&mut self, ui: &mut Ui) {
        section_title(ui, "FARBTREUE · VORSCHAU");
        let Some(render) = self.render.as_ref() else {
            ui.label(RichText::new("Noch keine Vorschau.").color(DIM).size(11.0));
            return;
        };
        let s = render.stats.clone();
        let lut_res = render.lut_resolution;
        let n = render.width * render.height;
        let metric_color = |de: f32| {
            if de <= 1.0 {
                OK_GREEN
            } else if de <= 3.0 {
                YELLOW
            } else {
                WARN
            }
        };
        ui.columns(2, |cols| {
            metric_tile(
                &mut cols[0],
                "ΔE2000 Ø",
                format!("{:.2}", s.mean_de2000),
                "Mittelwert",
                metric_color(s.mean_de2000),
            );
            metric_tile(
                &mut cols[1],
                "ΔE2000 P95",
                format!("{:.2}", s.p95_de2000),
                "95. Perzentil",
                metric_color(s.p95_de2000),
            );
        });
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            metric_tile(
                &mut cols[0],
                "ΔE OK Ø",
                format!("{:.4}", s.mean_de_ok),
                "OKLab-Distanz",
                if s.mean_de_ok <= 0.02 {
                    OK_GREEN
                } else {
                    YELLOW
                },
            );
            metric_tile(
                &mut cols[1],
                "Gamut komprimiert",
                format!("{:.1}%", s.beyond_jnd_pct),
                "ΔEOK > 0,02",
                if s.beyond_jnd_pct <= 10.0 {
                    OK_GREEN
                } else {
                    ACCENT_SOFT
                },
            );
        });
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            metric_tile(
                &mut cols[0],
                "TAC max",
                format!("{:.0}%", s.max_tac_pct),
                &format!("Limit {:.0}%", self.settings.ink.tac_limit),
                if s.max_tac_pct <= self.settings.ink.tac_limit + 0.5 {
                    OK_GREEN
                } else {
                    WARN
                },
            );
            metric_tile(
                &mut cols[1],
                "TAC Ø",
                format!("{:.0}%", s.mean_tac_pct),
                &format!(
                    "C/M/Y/K {:.0}/{:.0}/{:.0}/{:.0}",
                    s.mean_ink_pct[0], s.mean_ink_pct[1], s.mean_ink_pct[2], s.mean_ink_pct[3]
                ),
                TEXT,
            );
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "Vorschau: {:.0} ms · {}-LUT tetraedrisch · {} Pixel ({:.1} Mio.)",
                s.render_ms,
                lut_res,
                s.samples,
                n as f32 / 1_000_000.0
            ))
            .size(10.5)
            .color(DIM),
        );
        ui.label(
            RichText::new("ΔE gegen die angepasste Zielfarbe vor dem Gamut-Mapping.")
                .size(10.2)
                .color(DIM),
        );
    }

    fn section_inspector(&mut self, ui: &mut Ui) {
        section_title(ui, "FARBRAUM-INSPEKTOR");
        let Some(insp) = self.inspector.clone() else {
            ui.label(
                RichText::new("Maus über das Bild bewegen.")
                    .color(DIM)
                    .size(11.0),
            );
            return;
        };
        let rep = insp.report;
        let source_label = if self.hover_px.is_some() {
            format!("Pixel {}, {} · unter Mauszeiger", insp.px, insp.py)
        } else {
            format!("Pixel {}, {} · Bildmitte", insp.px, insp.py)
        };
        ui.label(RichText::new(source_label).size(10.5).color(DIM));

        ui.add_space(5.0);
        ui.columns(2, |cols| {
            color_preview_tile(
                &mut cols[0],
                "Quelle",
                insp.source_srgb8,
                &format!(
                    "#{:02X}{:02X}{:02X} · RGB {:.0}/{:.0}/{:.0}",
                    insp.source_srgb8[0],
                    insp.source_srgb8[1],
                    insp.source_srgb8[2],
                    insp.source16[0] as f32 / 257.0,
                    insp.source16[1] as f32 / 257.0,
                    insp.source16[2] as f32 / 257.0
                ),
            );
            color_preview_tile(
                &mut cols[1],
                "Softproof",
                insp.proof_srgb8,
                &format!(
                    "#{:02X}{:02X}{:02X} · ΔE00 {:.2}",
                    insp.proof_srgb8[0], insp.proof_srgb8[1], insp.proof_srgb8[2], rep.delta_e_2000
                ),
            );
        });

        ui.add_space(8.0);
        card(ui, |ui| {
            ui.label(RichText::new("Quell-RGB (16 Bit)").size(10.5).color(MUTED));
            kv_row(
                ui,
                "R · G · B",
                &format!(
                    "{} · {} · {}",
                    insp.source16[0], insp.source16[1], insp.source16[2]
                ),
            );
            ui.add_space(5.0);
            ui.label(RichText::new("CMYK-Ausgabe").size(10.5).color(MUTED));
            ink_bar(ui, rep.core.cmyk);
            ui.add_space(4.0);
            kv_row(
                ui,
                "C · M · Y · K",
                &format!(
                    "{:.1}% · {:.1}% · {:.1}% · {:.1}%",
                    rep.core.cmyk[0] * 100.0,
                    rep.core.cmyk[1] * 100.0,
                    rep.core.cmyk[2] * 100.0,
                    rep.core.cmyk[3] * 100.0
                ),
            );
            kv_row(ui, "TAC", &format!("{:.1}%", rep.tac_pct));
            kv_row(
                ui,
                "Gamut-Mapping",
                if rep.core.mapped {
                    "OKLCh Local-MINDE aktiv"
                } else {
                    "in Gamut"
                },
            );
        });

        ui.add_space(7.0);
        card(ui, |ui| {
            let ok = rep.core.target_oklab;
            let lch = insp.adjusted_oklch;
            let proof_lch = insp.proof_oklch;
            let lab = oklab_to_lab(ok);
            kv_row(
                ui,
                "OKLab (Ziel)",
                &format!("{:.3}  {:.3}  {:.3}", ok.l, ok.a, ok.b),
            );
            kv_row(
                ui,
                "OKLCh (Ziel)",
                &format!("L {:.3} · C {:.3} · h {:.1}°", lch.l, lch.c, lch.h),
            );
            kv_row(
                ui,
                "OKLCh (Druck)",
                &format!(
                    "L {:.3} · C {:.3} · h {:.1}°",
                    proof_lch.l, proof_lch.c, proof_lch.h
                ),
            );
            kv_row(
                ui,
                "CIELAB D50",
                &format!("{:.1}  {:.1}  {:.1}", lab.l, lab.a, lab.b),
            );
            kv_row(ui, "ΔE2000", &format!("{:.2}", rep.delta_e_2000));
            kv_row(ui, "ΔEOK", &format!("{:.4}", rep.delta_e_ok));
        });

        ui.add_space(6.0);
        ui.label(
            RichText::new("Quelle = Bildpixel über das gewählte Eingabeprofil in sRGB dargestellt. Druck = Softproof über die A2B-Tabellen des Ausgabeprofils mit Schwarzpunktkompensation.")
                .size(10.2)
                .color(DIM),
        );
    }

    fn section_method(&mut self, ui: &mut Ui) {
        section_title(ui, "METHODE");
        card(ui, |ui| {
            ui.label(
                RichText::new(self.settings.engine.short())
                    .strong()
                    .size(12.0)
                    .color(TEXT),
            );
            ui.label(
                RichText::new(format!(
                    "{} · {} · TAC {:.0}%",
                    self.settings.effective_intent().short(),
                    self.settings.effective_gamut().short(),
                    self.settings.ink.tac_limit
                ))
                .size(10.8)
                .color(ACCENT_SOFT),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new(self.settings.engine.description())
                    .size(10.5)
                    .color(DIM),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Farbtreue wird an OKLab/OKLCh (perzeptuell) und CIEDE2000 gemessen. Die Vorschau nutzt eine 65³-LUT mit tetraedrischer Interpolation; Exporte rechnen exakt pro Pixel.")
                    .size(10.2)
                    .color(DIM),
            );
        });
    }

    fn central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(Frame::default().fill(BG).inner_margin(Margin::same(12)))
            .show(ctx, |ui| {
                // Werkzeugleiste mit Ansichten
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    for view in VIEWS {
                        if view_tab(ui, view.label(), self.view == view).clicked() {
                            self.set_view(view, ui.ctx());
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.settings.hue.active_bands() > 0 || !self.settings.hue.is_neutral() {
                            ui.label(
                                RichText::new(format!(
                                    "Hue aktiv: {}",
                                    self.settings.hue.active_bands()
                                ))
                                .size(10.5)
                                .color(ACCENT_SOFT),
                            );
                        }
                    });
                });
                ui.add_space(8.0);

                let available = ui.available_size();
                let (canvas_rect, _resp) = ui.allocate_exact_size(available, Sense::hover());
                let painter = ui.painter_at(canvas_rect);
                painter.rect_filled(canvas_rect, 14.0, Color32::from_rgb(7, 10, 16));

                let Some(img) = self.image.clone() else {
                    self.empty_state(ui, canvas_rect);
                    self.last_image_rect = None;
                    return;
                };
                let Some(render) = self.render.as_ref() else {
                    painter.text(
                        canvas_rect.center(),
                        Align2::CENTER_CENTER,
                        "Vorschau wird berechnet …",
                        FontId::proportional(15.0),
                        MUTED,
                    );
                    return;
                };

                let pad = 14.0;
                let (w, h) = crate::image_io::fit_dimensions(
                    img.width,
                    img.height,
                    (canvas_rect.width() - pad * 2.0).max(1.0),
                    (canvas_rect.height() - pad * 2.0).max(1.0),
                );
                let image_rect = Rect::from_center_size(canvas_rect.center(), vec2(w, h));
                self.last_image_rect = Some(image_rect);
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.rect_filled(image_rect.expand(1.0), 10.0, BORDER);

                let texture = match self.view {
                    ViewMode::Softproof => self.proof_tex.as_ref(),
                    ViewMode::Original => self.original_tex.as_ref(),
                    ViewMode::C
                    | ViewMode::M
                    | ViewMode::Y
                    | ViewMode::K
                    | ViewMode::Gamut
                    | ViewMode::Tac => self.aux_tex.as_ref(),
                    ViewMode::Split => None,
                };

                if self.view == ViewMode::Split {
                    if let (Some(proof_tex), Some(orig_tex)) =
                        (self.proof_tex.as_ref(), self.original_tex.as_ref())
                    {
                        painter.image(proof_tex.id(), image_rect, uv, Color32::WHITE);
                        let div_x = egui::lerp(image_rect.left()..=image_rect.right(), self.split);
                        let clip =
                            Rect::from_min_max(image_rect.min, pos2(div_x, image_rect.max.y));
                        painter.with_clip_rect(clip.intersect(canvas_rect)).image(
                            orig_tex.id(),
                            image_rect,
                            uv,
                            Color32::WHITE,
                        );
                        painter.line_segment(
                            [
                                pos2(div_x, image_rect.top()),
                                pos2(div_x, image_rect.bottom()),
                            ],
                            Stroke::new(2.0_f32, Color32::WHITE),
                        );
                        painter.circle_filled(pos2(div_x, image_rect.center().y), 15.0, ACCENT);
                        painter.text(
                            pos2(div_x, image_rect.center().y),
                            Align2::CENTER_CENTER,
                            "‹ ›",
                            FontId::proportional(15.0),
                            Color32::WHITE,
                        );
                        let divider_rect = Rect::from_min_max(
                            pos2(div_x - 14.0, image_rect.top()),
                            pos2(div_x + 14.0, image_rect.bottom()),
                        );
                        let resp =
                            ui.interact(divider_rect, ui.id().with("split_divider"), Sense::drag());
                        if resp.dragged() {
                            if let Some(p) = resp.interact_pointer_pos() {
                                self.split = ((p.x - image_rect.left()) / image_rect.width())
                                    .clamp(0.02, 0.98);
                            }
                        }
                        if resp.hovered() || resp.dragged() {
                            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                        }
                        chip(
                            &painter,
                            pos2(image_rect.left() + 10.0, image_rect.top() + 10.0),
                            "ORIGINAL",
                            Color32::from_black_alpha(190),
                            Color32::WHITE,
                        );
                        chip(
                            &painter,
                            pos2(image_rect.right() - 152.0, image_rect.top() + 10.0),
                            "DRUCKSIMULATION",
                            Color32::from_black_alpha(190),
                            Color32::WHITE,
                        );
                    }
                } else if let Some(tex) = texture {
                    painter.image(tex.id(), image_rect, uv, Color32::WHITE);
                } else {
                    painter.text(
                        canvas_rect.center(),
                        Align2::CENTER_CENTER,
                        "Ansicht wird vorbereitet …",
                        FontId::proportional(14.0),
                        MUTED,
                    );
                }

                // Ansichtslabel oben links
                let label = match self.view {
                    ViewMode::Softproof => format!(
                        "SOFTPROOF · {} · {}-LUT",
                        self.output_label(),
                        render.lut_resolution
                    ),
                    ViewMode::Split => "SPLIT · LINKS ORIGINAL · RECHTS SOFT PROOF".to_string(),
                    ViewMode::Original => format!("ORIGINAL · {}", self.profile_note),
                    ViewMode::C => "FARBAUSZUG CYAN · 100 % = SCHWARZ".to_string(),
                    ViewMode::M => "FARBAUSZUG MAGENTA · 100 % = SCHWARZ".to_string(),
                    ViewMode::Y => "FARBAUSZUG GELB · 100 % = SCHWARZ".to_string(),
                    ViewMode::K => "FARBAUSZUG SCHWARZ · 100 % = SCHWARZ".to_string(),
                    ViewMode::Gamut => {
                        "GAMUT-WARNUNG · ROT = AUFFÄLLIGE FARBABWEICHUNG (ΔEOK > 0,02)".to_string()
                    }
                    ViewMode::Tac => "TAC-HEATMAP · BLAU = WENIG · ROT = VIEL TINTE".to_string(),
                };
                if self.view != ViewMode::Split {
                    chip(
                        &painter,
                        pos2(image_rect.left() + 10.0, image_rect.top() + 10.0),
                        &label,
                        Color32::from_black_alpha(185),
                        Color32::from_rgb(240, 244, 250),
                    );
                }

                // Fadenkreuz am Mauszeiger
                if let Some((px, py)) = self.hover_px {
                    let fx = (px as f32 + 0.5) / img.width as f32;
                    let fy = (py as f32 + 0.5) / img.height as f32;
                    let p = pos2(
                        image_rect.left() + fx * image_rect.width(),
                        image_rect.top() + fy * image_rect.height(),
                    );
                    painter.circle_filled(p, 5.0, Color32::from_black_alpha(180));
                    painter.circle_filled(p, 3.0, Color32::WHITE);
                }

                // Fußzeile im Canvas
                let foot = format!(
                    "{} × {} px · Quelle: {} · Ausgabe: {} · TAC max {:.0}%",
                    img.width,
                    img.height,
                    self.profile_note,
                    self.output_label(),
                    render.stats.max_tac_pct
                );
                painter.text(
                    pos2(canvas_rect.left() + 12.0, canvas_rect.bottom() - 12.0),
                    Align2::LEFT_BOTTOM,
                    foot,
                    FontId::proportional(10.5),
                    DIM,
                );
            });
    }

    fn empty_state(&mut self, ui: &mut Ui, rect: Rect) {
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect.shrink(24.0))
                .layout(Layout::centered_and_justified(egui::Direction::TopDown)),
        );
        child.vertical_centered(|ui| {
            ui.add_space(rect.height() * 0.22);
            ui.label(RichText::new("Farbtreue, die man sieht.").size(28.0).strong().color(TEXT));
            ui.add_space(6.0);
            ui.label(
                RichText::new("Bild öffnen oder hierher ziehen – ICC-basierte CMYK-Trennung, OKLCh-Gamut-Mapping und selektive Farb-Sliders.")
                    .size(13.0)
                    .color(MUTED),
            );
            ui.add_space(14.0);
            if ui.button(RichText::new("Bild öffnen").strong()).clicked() {
                self.open_image_dialog();
            }
            ui.add_space(6.0);
            if ui.button(RichText::new("Beispielbild laden")).clicked() {
                if let Ok(img) = load_source_from_memory("Beispielbild", SAMPLE_PNG) {
                    self.set_image(Arc::new(img));
                }
            }
        });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("statusbar")
            .frame(
                Frame::default()
                    .fill(Color32::from_rgb(12, 16, 24))
                    .inner_margin(Margin::symmetric(16, 6)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let reserve_right = 330.0 + if self.export_rx.is_some() { 90.0 } else { 0.0 };
                    let left_width = (ui.available_width() - reserve_right).max(140.0);
                    ui.allocate_ui_with_layout(
                        vec2(left_width, 18.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            if let Some(err) = &self.error {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("⚠ {err}")).size(11.0).color(WARN),
                                    )
                                    .truncate(),
                                )
                                .on_hover_text(err);
                                if ui.small_button("OK").clicked() {
                                    self.error = None;
                                }
                            } else if let Some(status) = &self.status {
                                ui.add(
                                    egui::Label::new(RichText::new(status).size(11.0).color(MUTED))
                                        .truncate(),
                                )
                                .on_hover_text(status);
                            }
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.export_rx.is_some() {
                            ui.spinner();
                            ui.label(RichText::new("Export …").size(11.0).color(ACCENT_SOFT));
                        }
                        if let Some(img) = &self.image {
                            ui.label(
                                RichText::new(format!(
                                    "{} · {} × {} px{}",
                                    self.image_name,
                                    img.width,
                                    img.height,
                                    if img.was_16bit {
                                        " · 16-Bit-Quelle"
                                    } else {
                                        ""
                                    }
                                ))
                                .size(11.0)
                                .color(MUTED),
                            );
                        }
                    });
                });
            });
    }

    fn about_window(&mut self, ctx: &egui::Context) {
        let mut open = self.show_about;
        egui::Window::new("Über Farbkonvertierer")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.label(RichText::new("Farbkonvertierer 0.1").strong().size(18.0).color(TEXT));
                ui.label(RichText::new("Farbtreue RGB→CMYK-Konvertierung in Rust").color(ACCENT_SOFT).size(12.0));
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Pipeline")
                        .strong()
                        .size(12.0)
                        .color(TEXT),
                );
                ui.label(
                    RichText::new("Quellprofil (Matrix/TRC exakt oder ICC) → OKLab/OKLCh → hue-selektive Sliders → OKLCh Local-MINDE (CSS Color 4) → ICC-B2A-Trennung mit BPC bzw. farbmetrische GCR-Optimierung über die A2B-Tabellen → TAC-Limit und Tintenkorrekturen → Softproof über A2B mit Schwarzpunktkompensation.")
                        .size(11.5)
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.label(RichText::new("Methoden").strong().size(12.0).color(TEXT));
                ui.label(
                    RichText::new("• ICC-basierte Trennung mit PSO Coated v3 (FOGRA51), PSO Uncoated v3 (FOGRA52) und eciCMYK v2 (FOGRA53)\n• OKLCh Local-MINDE nach CSS Color 4: chromareduktion bis ΔEOK ≤ 0,02 bei erhaltendem Farbton und Helligkeit\n• Farbmetrische GCR-Optimierung: K aus Schwarzaufbau-Kurve, CMY per Gauß-Newton gegen das ICC-Vorwärtsmodell\n• Tetraedrische 3D-LUT (65³, 16-Bit-Stützstellen, ganzzahliger 8-Bit-Pfad) für die Echtzeit-Vorschau\n• Bewertung mit CIEDE2000 und ΔEOK, TAC-Überwachung, Farbauszüge und 16-Bit-CMYK-TIFF mit eingebettetem ICC")
                        .size(11.5)
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.label(RichText::new("Profile: ECI / Fogra (eci.org). Farbmanagement: moxcms (pure Rust).").size(10.5).color(DIM));
            });
        self.show_about = open;
    }
}

// ---------------------------------------------------------------------------
// UI-Bausteine
// ---------------------------------------------------------------------------

fn install_style(ctx: &egui::Context) {
    if let Ok(data) = std::fs::read("C:/Windows/Fonts/segoeui.ttf") {
        let mut fonts = FontDefinitions::default();
        fonts
            .font_data
            .insert("segoe".to_string(), Arc::new(FontData::from_owned(data)));
        fonts
            .families
            .entry(FontFamily::Proportional)
            .or_default()
            .insert(0, "segoe".to_string());
        ctx.set_fonts(fonts);
    }
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(8, 11, 17);
    v.faint_bg_color = CARD_2;
    v.override_text_color = Some(TEXT);
    v.window_stroke = Stroke::new(1.0_f32, BORDER);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    v.widgets.noninteractive.bg_fill = CARD;
    v.widgets.noninteractive.weak_bg_fill = CARD;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, MUTED);
    v.widgets.inactive.bg_fill = Color32::from_rgb(27, 35, 51);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(27, 35, 51);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(48, 61, 84));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT);
    v.widgets.hovered.bg_fill = CARD_HOVER;
    v.widgets.hovered.weak_bg_fill = CARD_HOVER;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.widgets.active.bg_fill = Color32::from_rgb(45, 82, 136);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(45, 82, 136);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.selection.bg_fill = Color32::from_rgb(38, 76, 132);
    v.selection.stroke = Stroke::new(1.0_f32, ACCENT_SOFT);
    ctx.set_visuals(v);
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = vec2(8.0, 6.0);
    style.spacing.button_padding = vec2(10.0, 5.0);
    style.spacing.interact_size.y = 24.0;
    ctx.set_style(style);
}

fn section_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(10.8).strong().color(ACCENT_SOFT));
    ui.add_space(4.0);
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::default()
        .fill(CARD)
        .corner_radius(10.0)
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

fn metric_tile(ui: &mut Ui, label: &str, value: String, sub: &str, color: Color32) {
    Frame::default()
        .fill(CARD)
        .corner_radius(9.0)
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(label).size(10.2).color(MUTED));
            ui.label(RichText::new(value).size(21.0).strong().color(color));
            ui.label(RichText::new(sub).size(9.8).color(DIM));
        });
}

fn color_preview_tile(ui: &mut Ui, title: &str, rgb: [u8; 3], detail: &str) {
    Frame::default()
        .fill(CARD)
        .corner_radius(9.0)
        .inner_margin(Margin::same(9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(10.2).color(MUTED));
            let (rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
            ui.painter()
                .rect_filled(rect, 6.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
            ui.add_space(2.0);
            ui.label(RichText::new(detail).size(9.8).color(DIM));
        });
}

fn kv_row(ui: &mut Ui, key: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(key).size(10.8).color(MUTED));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).monospace().size(10.8).color(TEXT));
        });
    });
}

fn swatch(ui: &mut Ui, rgb: [u8; 3], size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter()
        .rect_filled(rect, 4.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
}

fn painter_logo(ui: &mut Ui, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 8.0, ACCENT);
    let inner = rect.shrink(size * 0.28);
    p.circle_filled(
        inner.center(),
        inner.width() * 0.5,
        Color32::from_rgb(10, 14, 22),
    );
    p.circle_filled(inner.center(), inner.width() * 0.25, CYAN);
}

fn band_button(ui: &mut Ui, def: &HueBandDef, selected: bool) -> egui::Response {
    let desired = vec2(78.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(desired, Sense::click());
    let fill = if selected {
        Color32::from_rgb(38, 60, 98)
    } else if resp.hovered() {
        CARD_HOVER
    } else {
        CARD_2
    };
    let p = ui.painter();
    p.rect_filled(rect, 7.0, fill);
    if selected {
        p.rect_stroke(rect, 7.0, Stroke::new(1.0_f32, ACCENT), StrokeKind::Inside);
    }
    p.circle_filled(
        pos2(rect.left() + 14.0, rect.center().y),
        5.0,
        Color32::from_rgb(def.swatch[0], def.swatch[1], def.swatch[2]),
    );
    p.text(
        pos2(rect.left() + 25.0, rect.center().y),
        Align2::LEFT_CENTER,
        def.name,
        FontId::proportional(11.5),
        if selected { Color32::WHITE } else { TEXT },
    );
    resp
}

fn view_tab(ui: &mut Ui, label: &str, selected: bool) -> egui::Response {
    let text = RichText::new(label)
        .size(12.0)
        .color(if selected { Color32::WHITE } else { MUTED });
    let btn = egui::Button::new(text)
        .fill(if selected {
            Color32::from_rgb(40, 70, 116)
        } else {
            Color32::from_rgb(20, 26, 38)
        })
        .corner_radius(7.0);
    ui.add(btn)
}

fn chip(painter: &egui::Painter, top_left: Pos2, text: &str, bg: Color32, fg: Color32) {
    let width = (text.chars().count() as f32 * 6.7 + 18.0).min(620.0);
    let rect = Rect::from_min_size(top_left, vec2(width, 24.0));
    painter.rect_filled(rect, 6.0, bg);
    painter.text(
        pos2(rect.left() + 9.0, rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(10.5),
        fg,
    );
}

fn ink_bar(ui: &mut Ui, cmyk: [f32; 4]) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 12.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 6.0, Color32::from_rgb(10, 13, 19));
    let sum: f32 = cmyk.iter().sum::<f32>().max(1e-5);
    let mut x = rect.left();
    let clipped = sum.min(1.0);
    let _ = clipped;
    for (i, v) in cmyk.iter().enumerate() {
        let w = (v / 3.0_f32.max(sum)).max(0.0) * rect.width();
        if w > 0.0 {
            let seg = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
            p.rect_filled(seg, 2.0, INK_COLORS[i]);
            x += w;
        }
    }
}

fn oklch_color(lch: Oklch) -> Color32 {
    let rgb = oklab_to_srgb8(lch.to_oklab());
    Color32::from_rgb(rgb[0], rgb[1], rgb[2])
}

fn hue_gradient(center: f32, l: f32, c: f32, span: f32) -> Vec<Color32> {
    (0..=24)
        .map(|i| {
            let t = i as f32 / 24.0;
            let shift = (t * 2.0 - 1.0) * span;
            oklch_color(Oklch {
                l,
                c,
                h: (center + shift).rem_euclid(360.0),
            })
        })
        .collect()
}

fn chroma_gradient(center: f32, l: f32, c_base: f32) -> Vec<Color32> {
    (0..=24)
        .map(|i| {
            let t = i as f32 / 24.0;
            oklch_color(Oklch {
                l,
                c: c_base * (t * 2.0),
                h: center,
            })
        })
        .collect()
}

fn lightness_gradient(center: f32, l_center: f32, c: f32) -> Vec<Color32> {
    (0..=24)
        .map(|i| {
            let t = i as f32 / 24.0;
            oklch_color(Oklch {
                l: (l_center + (t * 2.0 - 1.0) * 0.25).clamp(0.02, 0.99),
                c,
                h: center,
            })
        })
        .collect()
}

fn grey_gradient(l0: f32, l1: f32) -> Vec<Color32> {
    (0..=24)
        .map(|i| {
            let t = i as f32 / 24.0;
            oklch_color(Oklch {
                l: l0 + (l1 - l0) * t,
                c: 0.0,
                h: 0.0,
            })
        })
        .collect()
}

fn rainbow_gradient() -> Vec<Color32> {
    (0..=24)
        .map(|i| {
            let t = i as f32 / 24.0;
            oklch_color(Oklch {
                l: 0.68,
                c: 0.14,
                h: t * 360.0,
            })
        })
        .collect()
}

fn gcr_gradient() -> Vec<Color32> {
    vec![
        Color32::from_rgb(46, 118, 170),
        Color32::from_rgb(54, 98, 138),
        Color32::from_rgb(44, 62, 86),
        Color32::from_rgb(28, 34, 46),
        Color32::from_rgb(16, 18, 24),
    ]
}

fn tac_gradient() -> Vec<Color32> {
    vec![
        Color32::from_rgb(52, 132, 150),
        Color32::from_rgb(38, 92, 148),
        Color32::from_rgb(44, 54, 112),
        Color32::from_rgb(112, 48, 96),
        Color32::from_rgb(186, 56, 62),
    ]
}

fn gradient_color(stops: &[Color32], t: f32) -> Color32 {
    if stops.is_empty() {
        return TEXT;
    }
    if stops.len() == 1 {
        return stops[0];
    }
    let pos = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (pos.floor() as usize).min(stops.len() - 2);
    let f = pos - i as f32;
    let a = stops[i];
    let b = stops[i + 1];
    let lerp = |x: u8, y: u8| {
        (x as f32 + (y as f32 - x as f32) * f)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(lerp(a.r(), b.r()), lerp(a.g(), b.g()), lerp(a.b(), b.b()))
}

#[allow(clippy::too_many_arguments)]
fn gradient_slider(
    ui: &mut Ui,
    label: &str,
    value: &mut f32,
    range: RangeInclusive<f32>,
    step: f32,
    default: f32,
    suffix: &str,
    decimals: usize,
    gradient: &[Color32],
) -> bool {
    let min = *range.start();
    let max = *range.end();
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.6).color(TEXT));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .add(egui::Button::new(RichText::new("↺").size(12.0).color(DIM)).frame(false))
                .on_hover_text(format!("Zurücksetzen auf {default}{suffix}"))
                .clicked()
            {
                if (*value - default).abs() > 1e-6 {
                    *value = default;
                    changed = true;
                }
            }
            let mut v = *value;
            let resp = ui.add(
                egui::DragValue::new(&mut v)
                    .speed(step)
                    .range(min..=max)
                    .max_decimals(decimals)
                    .suffix(suffix),
            );
            if resp.changed() {
                *value = v.clamp(min, max);
                changed = true;
            }
        });
    });

    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 22.0), Sense::click_and_drag());
    let track = Rect::from_min_max(
        pos2(rect.left(), rect.center().y - 5.5),
        pos2(rect.right(), rect.center().y + 5.5),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, Color32::from_rgb(15, 20, 30));

    let segments = 40usize;
    let mut mesh = egui::Mesh::default();
    for i in 0..=segments {
        let t = i as f32 / segments as f32;
        let x = egui::lerp(track.left()..=track.right(), t);
        let col = gradient_color(gradient, t);
        mesh.colored_vertex(pos2(x, track.top()), col);
        mesh.colored_vertex(pos2(x, track.bottom()), col);
        if i > 0 {
            let base = ((i - 1) as u32) * 2;
            mesh.add_triangle(base, base + 1, base + 2);
            mesh.add_triangle(base + 1, base + 2, base + 3);
        }
    }
    painter.add(Shape::mesh(mesh));

    if resp.double_clicked() {
        if (*value - default).abs() > 1e-6 {
            *value = default;
            changed = true;
        }
    } else if resp.clicked() || resp.dragged() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - track.left()) / track.width().max(1.0)).clamp(0.0, 1.0);
            let mut v = min + t * (max - min);
            v = (v / step).round() * step;
            v = v.clamp(min, max);
            if (v - *value).abs() > 1e-6 {
                *value = v;
                changed = true;
            }
        }
    }
    let t = ((*value - min) / (max - min).max(1e-6)).clamp(0.0, 1.0);
    let hx = egui::lerp(track.left()..=track.right(), t);
    painter.circle_filled(pos2(hx, rect.center().y), 8.5, Color32::from_rgb(8, 11, 18));
    painter.circle_filled(pos2(hx, rect.center().y), 6.2, Color32::WHITE);
    painter.circle_filled(pos2(hx, rect.center().y), 2.4, ACCENT);
    let _ = resp.on_hover_text("Ziehen zum Ändern · Doppelklick zum Zurücksetzen");
    changed
}

// ---------------------------------------------------------------------------
// Vorschau-Zusatzansichten
// ---------------------------------------------------------------------------

fn build_aux_rgb(render: &PreviewRender, view: ViewMode) -> Vec<u8> {
    let n = render.width * render.height;
    let mut out = vec![0u8; n * 3];
    match view {
        ViewMode::C | ViewMode::M | ViewMode::Y | ViewMode::K => {
            let ch = match view {
                ViewMode::C => 0,
                ViewMode::M => 1,
                ViewMode::Y => 2,
                ViewMode::K => 3,
                _ => 0,
            };
            for i in 0..n {
                let ink = render.cmyk8[i][ch];
                let v = 255 - ink;
                out[i * 3] = v;
                out[i * 3 + 1] = v;
                out[i * 3 + 2] = v;
            }
        }
        ViewMode::Gamut => {
            for i in 0..n {
                let src = [
                    render.proof_rgb[i * 3] as f32,
                    render.proof_rgb[i * 3 + 1] as f32,
                    render.proof_rgb[i * 3 + 2] as f32,
                ];
                if render.gamut_mask[i] > 0 {
                    let mix = |a: f32, b: f32| (a * 0.25 + b * 0.75).round() as u8;
                    out[i * 3] = mix(src[0], 255.0);
                    out[i * 3 + 1] = mix(src[1], 52.0);
                    out[i * 3 + 2] = mix(src[2], 74.0);
                } else {
                    out[i * 3] = (src[0] * 0.82) as u8;
                    out[i * 3 + 1] = (src[1] * 0.82) as u8;
                    out[i * 3 + 2] = (src[2] * 0.82) as u8;
                }
            }
        }
        ViewMode::Tac => {
            for i in 0..n {
                let t = render.tac8[i] as f32 / 255.0;
                let col = tac_color(t);
                out[i * 3] = col[0];
                out[i * 3 + 1] = col[1];
                out[i * 3 + 2] = col[2];
            }
        }
        _ => {}
    }
    out
}

fn tac_color(t: f32) -> [u8; 3] {
    let stops = [
        [24, 38, 74],
        [28, 116, 150],
        [36, 176, 152],
        [232, 198, 72],
        [238, 78, 58],
    ];
    let pos = t.clamp(0.0, 1.0) * (stops.len() - 1) as f32;
    let i = (pos.floor() as usize).min(stops.len() - 2);
    let f = pos - i as f32;
    let mut out = [0u8; 3];
    for c in 0..3 {
        out[c] = (stops[i][c] as f32 + (stops[i + 1][c] as f32 - stops[i][c] as f32) * f)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    out
}

// ---------------------------------------------------------------------------
// Start
// ---------------------------------------------------------------------------

pub fn run_gui() -> Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1500.0, 940.0])
            .with_min_inner_size([1180.0, 740.0])
            .with_title("Farbkonvertierer – ICC · OKLCh · CMYK"),
        ..Default::default()
    };
    eframe::run_native(
        "Farbkonvertierer",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
    .map_err(|e| anyhow::anyhow!("GUI konnte nicht gestartet werden: {e}"))
}
