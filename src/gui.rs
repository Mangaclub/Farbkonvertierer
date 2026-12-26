//! Native desktop GUI (eframe/egui) for Farbkonvertierer.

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

use crate::color::{BuiltinRgbSpace, Oklch, delta_e_2000, oklab_to_lab, oklab_to_srgb8};
use crate::convert::{Converter, PixelReport, TransformSet};
use crate::export::{
    ExportInfo, PdfExportInfo, export_cmyk_tiff, export_pdf, export_plates, export_softproof_png,
    inspect_pixel,
};
use crate::image_io::{
    SAMPLE_PNG, SourceImage, load_source_from_memory, load_source_image, make_preview_base,
    resample_region,
};
use crate::pdf::{PageInfo, PdfOptions, PdfStandard};
use crate::preview::{PreviewLuts, PreviewRender, render_preview_with_luts};
use crate::profiles::{
    BUNDLED_OUTPUT_PROFILES, InputProfileSpec, bundled_output, load_input_from_icc,
    load_output_from_path,
};
use crate::settings::{
    BLUE_BAND, Engine, GamutMapping, HUE_BANDS, HueBandDef, Intent, Settings, SpotAdjust,
};
use crate::templates::{
    Template, TemplateEntry, TemplateInput, combined_templates, delete_template,
    load_template_entry, save_template, templates_dir,
};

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
/// Maximum edge length of the high-resolution detail texture when zooming.
const DETAIL_MAX_DIM: usize = 1600;
/// Maximum zoom level relative to the fit view.
const MAX_ZOOM: f32 = 64.0;
const ZOOM_STEP: f32 = 1.25;
const ZOOM_DETAIL_MIN: f32 = 1.02;

const INK_COLORS: [Color32; 4] = [CYAN, MAGENTA, YELLOW, BLACK_INK];
const INK_NAMES: [&str; 4] = ["Cyan", "Magenta", "Yellow", "Black"];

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum ZoomAction {
    In,
    Out,
    Fit,
    Native,
}

/// High-resolution crop of the currently visible image region while zooming.
struct DetailView {
    /// Normalized image coordinates [x0, y0, x1, y1].
    region: [f32; 4],
    proof_tex: TextureHandle,
    original_tex: TextureHandle,
    render: PreviewRender,
    aux_view: Option<ViewMode>,
    aux_tex: Option<TextureHandle>,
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
    path: Option<PathBuf>,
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
    Pdf,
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
    preview_luts: Option<Arc<PreviewLuts>>,
    render: Option<PreviewRender>,
    original_preview_rgb8: Vec<u8>,

    proof_tex: Option<TextureHandle>,
    original_tex: Option<TextureHandle>,
    aux_tex: Option<TextureHandle>,

    view: ViewMode,
    split: f32,
    selected_band: usize,
    selected_spot: Option<usize>,
    picker_active: bool,
    picker_replace_active: bool,
    pinned: Vec<InspectorData>,

    templates_dir: PathBuf,
    templates: Vec<TemplateEntry>,
    selected_template: Option<String>,
    template_name: String,
    template_confirm_delete: bool,

    print_dpi: f32,
    print_bleed_mm: f32,
    pdf_standard: PdfStandard,

    /// Zoom relative to the fit view (1.0 = fitted).
    zoom: f32,
    /// View point in normalized image coordinates (0..1) located at the canvas center.
    view_center: [f32; 2],
    display_pct: f32,
    last_canvas_rect: Option<Rect>,
    detail: Option<DetailView>,
    detail_dirty: bool,
    last_detail_build: Instant,
    last_view_change: Instant,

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
            preview_luts: None,
            render: None,
            original_preview_rgb8: Vec::new(),
            proof_tex: None,
            original_tex: None,
            aux_tex: None,
            view: ViewMode::Softproof,
            split: 0.5,
            selected_band: BLUE_BAND,
            selected_spot: None,
            picker_active: false,
            picker_replace_active: false,
            pinned: Vec::new(),
            templates_dir: templates_dir(),
            templates: Vec::new(),
            selected_template: None,
            template_name: String::new(),
            template_confirm_delete: false,
            print_dpi: 300.0,
            print_bleed_mm: 3.0,
            pdf_standard: PdfStandard::PdfX4,
            zoom: 1.0,
            view_center: [0.5, 0.5],
            display_pct: 100.0,
            last_canvas_rect: None,
            detail: None,
            detail_dirty: false,
            last_detail_build: Instant::now() - Duration::from_secs(1),
            last_view_change: Instant::now() - Duration::from_secs(1),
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
        match load_source_from_memory("Sample image", SAMPLE_PNG) {
            Ok(img) => {
                app.set_image(Arc::new(img));
                app.status =
                    Some("Sample image loaded – open an image or move a slider.".to_string());
            }
            Err(e) => {
                app.error = Some(format!("Could not load sample image: {e:#}"));
            }
        }
        app.refresh_templates();
        app
    }

    fn set_image(&mut self, img: Arc<SourceImage>) {
        self.image_name = img
            .path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("image")
            .to_string();
        self.preview_base = Some(make_preview_base(&img, PREVIEW_MAX_DIM));
        self.image = Some(img);
        self.transform_set = None;
        self.converter = None;
        self.preview_luts = None;
        self.render = None;
        self.original_preview_rgb8.clear();
        self.proof_tex = None;
        self.original_tex = None;
        self.aux_tex = None;
        self.inspector = None;
        self.inspector_px = None;
        self.pinned.clear();
        self.picker_active = false;
        self.picker_replace_active = false;
        if self
            .selected_spot
            .is_some_and(|i| i >= self.settings.spots.len())
        {
            self.selected_spot = None;
        }
        self.last_image_rect = None;
        self.last_canvas_rect = None;
        self.zoom = 1.0;
        self.view_center = [0.5, 0.5];
        self.display_pct = 100.0;
        self.detail = None;
        self.detail_dirty = false;
        self.profiles_dirty = true;
        self.dirty = true;
        self.pending_inspector = true;
        self.last_change = Instant::now();
        self.error = None;
    }

    fn open_image_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter(
                "Images",
                &["png", "jpg", "jpeg", "webp", "tif", "tiff", "bmp", "gif"],
            )
            .set_title("Open input image")
            .pick_file()
        {
            self.load_image_path(path);
        }
    }

    fn load_image_path(&mut self, path: PathBuf) {
        match load_source_image(&path) {
            Ok(img) => {
                self.set_image(Arc::new(img));
                self.status = Some(format!("Loaded {}.", path.display()));
            }
            Err(e) => {
                self.error = Some(format!("Could not load image: {e:#}"));
            }
        }
    }

    fn pick_custom_input(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("ICC profile", &["icc", "icm"])
            .set_title("Choose custom RGB input profile")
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
                    path: Some(path),
                });
                self.input_choice = InputChoice::Custom;
                self.mark_profiles_dirty();
                self.error = None;
            }
            Err(e) => {
                self.error = Some(format!("Invalid input profile: {e:#}"));
            }
        }
    }

    fn pick_custom_output(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("ICC profile", &["icc", "icm"])
            .set_title("Choose custom CMYK output profile")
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
                self.error = Some(format!("Invalid output profile: {e:#}"));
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
                            self.profile_note = format!("{} · embedded image ICC", spec.label);
                            spec
                        }
                        Err(e) => {
                            self.profile_note = "sRGB · embedded ICC unusable".to_string();
                            self.error = Some(format!(
                                "Could not read embedded ICC profile; using sRGB: {e:#}"
                            ));
                            InputProfileSpec::srgb()
                        }
                    },
                    _ => {
                        self.profile_note = "sRGB · no ICC in image".to_string();
                        InputProfileSpec::srgb()
                    }
                }
            }
            InputChoice::Builtin(space) => {
                self.profile_note = format!("{} · exact matrix/TRC", space.label());
                InputProfileSpec::builtin(*space)
            }
            InputChoice::Custom => match &self.custom_input {
                Some(ci) => match load_input_from_icc(ci.bytes.clone()) {
                    Ok(spec) => {
                        self.profile_note = format!("{} · custom ICC", spec.label);
                        spec
                    }
                    Err(e) => {
                        self.error = Some(format!("Custom input profile unusable: {e:#}"));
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
                    self.error = Some(format!("Could not build profile pipeline: {e:#}"));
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
        let luts = Arc::new(PreviewLuts::build(&conv, base.rgb8.len()));
        let render = render_preview_with_luts(&conv, &luts, &base);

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
        self.preview_luts = Some(luts);
        self.detail = None;
        self.detail_dirty = self.detail_required();
        self.last_view_change = Instant::now();
        self.dirty = false;
        self.last_build = Instant::now();
        self.refresh_aux_texture(ctx);
        self.recompute_inspector();
        self.refresh_pinned();
        if let Some(r) = &self.render {
            self.status = Some(format!(
                "Preview updated · {:.0} ms · {}-LUT · {} × {} px",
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
            self.refresh_detail_aux(ctx);
        }
    }

    fn fit_size_for(canvas_rect: Rect, img_w: u32, img_h: u32) -> Vec2 {
        let pad = 14.0;
        let (w, h) = crate::image_io::fit_dimensions(
            img_w,
            img_h,
            (canvas_rect.width() - pad * 2.0).max(1.0),
            (canvas_rect.height() - pad * 2.0).max(1.0),
        );
        vec2(w, h)
    }

    fn image_rect_for(&self, canvas_rect: Rect, fit: Vec2) -> Rect {
        let draw = fit * self.zoom;
        let center = canvas_rect.center();
        let min = pos2(
            center.x - self.view_center[0] * draw.x,
            center.y - self.view_center[1] * draw.y,
        );
        Rect::from_min_size(min, draw)
    }

    fn clamp_view_center(center: [f32; 2], canvas_rect: Rect, fit: Vec2, zoom: f32) -> [f32; 2] {
        let clamp_axis = |c: f32, draw: f32, canvas: f32| {
            if draw <= canvas + 0.01 {
                0.5
            } else {
                let half = (canvas / (2.0 * draw)).clamp(0.0, 0.5);
                c.clamp(half, 1.0 - half)
            }
        };
        [
            clamp_axis(center[0], fit.x * zoom, canvas_rect.width()),
            clamp_axis(center[1], fit.y * zoom, canvas_rect.height()),
        ]
    }

    fn detail_required(&self) -> bool {
        if self.zoom <= ZOOM_DETAIL_MIN {
            return false;
        }
        let Some(img) = self.image.as_ref() else {
            return false;
        };
        let Some(base) = self.preview_base.as_ref() else {
            return false;
        };
        if !(img.width as usize > base.width || img.height as usize > base.height) {
            return false;
        }
        // Detail rendering only pays off once the base preview is stretched beyond
        // its native resolution on screen (in physical pixels).
        let disp_w = self.display_pct / 100.0 * img.width as f32;
        let disp_h = disp_w * img.height as f32 / img.width.max(1) as f32;
        (disp_w > base.width as f32 * 1.02 || disp_h > base.height as f32 * 1.02)
            && self.preview_luts.is_some()
            && self.render.is_some()
    }

    fn on_view_changed(&mut self) {
        self.last_view_change = Instant::now();
        self.detail_dirty = self.detail_required();
        if !self.detail_dirty {
            self.detail = None;
        }
    }

    fn reset_view(&mut self) {
        self.zoom = 1.0;
        self.view_center = [0.5, 0.5];
        self.detail = None;
        self.on_view_changed();
    }

    fn zoom_at(&mut self, target_zoom: f32, anchor: Pos2, canvas_rect: Rect, fit: Vec2) {
        let old_zoom = self.zoom;
        let new_zoom = target_zoom.clamp(1.0, MAX_ZOOM);
        if (new_zoom - old_zoom).abs() < 1e-4 {
            return;
        }
        let center = canvas_rect.center();
        let old_draw = fit * old_zoom;
        let new_draw = fit * new_zoom;
        let mut next_center = anchored_zoom_center(
            self.view_center,
            vec2(anchor.x - center.x, anchor.y - center.y),
            old_draw,
            new_draw,
        );
        self.zoom = new_zoom;
        if new_zoom <= 1.0001 {
            self.zoom = 1.0;
            next_center = [0.5, 0.5];
        }
        self.view_center = Self::clamp_view_center(next_center, canvas_rect, fit, self.zoom);
        self.detail = None;
        self.on_view_changed();
    }

    fn zoom_to_native(&mut self, canvas_rect: Rect, fit: Vec2, ppp: f32) {
        let Some(img) = self.image.as_ref() else {
            return;
        };
        let native_zoom = (img.width as f32 / (fit.x * ppp).max(1e-3)).max(1.0);
        self.zoom_at(native_zoom, canvas_rect.center(), canvas_rect, fit);
    }

    fn refresh_detail_aux(&mut self, ctx: &egui::Context) {
        let view = self.view;
        let Some(detail) = self.detail.as_mut() else {
            return;
        };
        if !view.needs_aux() {
            detail.aux_view = None;
            detail.aux_tex = None;
            return;
        }
        if detail.aux_view == Some(view) && detail.aux_tex.is_some() {
            return;
        }
        let rgb = build_aux_rgb(&detail.render, view);
        let img = ColorImage::from_rgb([detail.render.width, detail.render.height], &rgb);
        detail.aux_tex = Some(ctx.load_texture("detail-aux", img, TextureOptions::LINEAR));
        detail.aux_view = Some(view);
    }

    fn rebuild_detail(&mut self, ctx: &egui::Context) {
        if !self.detail_required() {
            self.detail = None;
            self.detail_dirty = false;
            return;
        }
        let (Some(canvas_rect), Some(image_rect)) = (self.last_canvas_rect, self.last_image_rect)
        else {
            return;
        };
        let (Some(img), Some(luts), Some(ts), Some(conv)) = (
            self.image.clone(),
            self.preview_luts.clone(),
            self.transform_set.clone(),
            self.converter.clone(),
        ) else {
            return;
        };
        let visible = image_rect.intersect(canvas_rect);
        if visible.width() <= 1.0 || visible.height() <= 1.0 {
            return;
        }
        let nx0 = ((visible.left() - image_rect.left()) / image_rect.width()).clamp(0.0, 1.0);
        let ny0 = ((visible.top() - image_rect.top()) / image_rect.height()).clamp(0.0, 1.0);
        let nx1 = ((visible.right() - image_rect.left()) / image_rect.width()).clamp(0.0, 1.0);
        let ny1 = ((visible.bottom() - image_rect.top()) / image_rect.height()).clamp(0.0, 1.0);
        let sx0 = ((nx0 * img.width as f32).floor() as u32).min(img.width.saturating_sub(1));
        let sy0 = ((ny0 * img.height as f32).floor() as u32).min(img.height.saturating_sub(1));
        let sx1 = ((nx1 * img.width as f32).ceil() as u32).clamp(sx0 + 1, img.width);
        let sy1 = ((ny1 * img.height as f32).ceil() as u32).clamp(sy0 + 1, img.height);
        let region = [
            sx0 as f32 / img.width as f32,
            sy0 as f32 / img.height as f32,
            sx1 as f32 / img.width as f32,
            sy1 as f32 / img.height as f32,
        ];
        let crop_w = (sx1 - sx0) as f32;
        let crop_h = (sy1 - sy0) as f32;
        let ppp = ctx.pixels_per_point();
        let disp_w = (region[2] - region[0]) * image_rect.width() * ppp;
        let disp_h = (region[3] - region[1]) * image_rect.height() * ppp;
        let cap_scale = (DETAIL_MAX_DIM as f32 / crop_w).min(DETAIL_MAX_DIM as f32 / crop_h);
        let scale = (disp_w / crop_w)
            .min(disp_h / crop_h)
            .min(1.0)
            .min(cap_scale)
            .max(1e-3);
        let out_w = ((crop_w * scale).round() as usize).max(1);
        let out_h = ((crop_h * scale).round() as usize).max(1);
        let crop = resample_region(&img, sx0, sy0, sx1, sy1, out_w, out_h);
        let detail_render = render_preview_with_luts(&conv, &luts, &crop);
        let original = ts.original_preview_rgb8(&crop.rgb8);
        let (w, h) = (detail_render.width, detail_render.height);
        let proof_img = ColorImage::from_rgb([w, h], &detail_render.proof_rgb);
        let proof_tex = ctx.load_texture("detail-proof", proof_img, TextureOptions::LINEAR);
        let orig_img = ColorImage::from_rgb([w, h], &original);
        let original_tex = ctx.load_texture("detail-original", orig_img, TextureOptions::LINEAR);
        let (aux_view, aux_tex) = if self.view.needs_aux() {
            let rgb = build_aux_rgb(&detail_render, self.view);
            let img = ColorImage::from_rgb([w, h], &rgb);
            (
                Some(self.view),
                Some(ctx.load_texture("detail-aux", img, TextureOptions::LINEAR)),
            )
        } else {
            (None, None)
        };
        self.detail = Some(DetailView {
            region,
            proof_tex,
            original_tex,
            render: detail_render,
            aux_view,
            aux_tex,
        });
        self.detail_dirty = false;
        self.last_detail_build = Instant::now();
    }

    fn sample_pixel(conv: &Converter, img: &SourceImage, px: u32, py: u32) -> InspectorData {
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
        InspectorData {
            px,
            py,
            report,
            source16,
            source_srgb8,
            proof_srgb8: oklab_to_srgb8(report.proof_oklab),
            adjusted_oklch: report.core.target_oklab.to_oklch(),
            proof_oklch: report.proof_oklab.to_oklch(),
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
        let sample = Self::sample_pixel(conv, img, px, py);
        self.inspector_px = Some((sample.px, sample.py));
        self.inspector = Some(sample);
        self.pending_inspector = false;
    }

    fn refresh_pinned(&mut self) {
        let (Some(conv), Some(img)) = (self.converter.as_ref(), self.image.as_ref()) else {
            return;
        };
        for pin in &mut self.pinned {
            *pin = Self::sample_pixel(conv, img, pin.px, pin.py);
        }
    }

    fn add_pinned_point(&mut self, px: u32, py: u32) {
        let (Some(conv), Some(img)) = (self.converter.as_ref(), self.image.as_ref()) else {
            self.error = Some("Wait for the preview before pinning a measurement point.".into());
            return;
        };
        if self.pinned.iter().any(|p| p.px == px && p.py == py) {
            self.status = Some(format!(
                "Measurement point at {px}, {py} is already pinned."
            ));
            return;
        }
        if self.pinned.len() >= 12 {
            self.error =
                Some("At most 12 pinned measurement points are shown; remove one first.".into());
            return;
        }
        let sample = Self::sample_pixel(conv, img, px, py);
        let hex = format!(
            "#{:02X}{:02X}{:02X}",
            sample.source_srgb8[0], sample.source_srgb8[1], sample.source_srgb8[2]
        );
        self.pinned.push(sample);
        self.status = Some(format!(
            "Pinned measurement point {} at {}, {} · {}",
            self.pinned.len(),
            px,
            py,
            hex
        ));
        self.error = None;
    }

    fn pick_spot_color(&mut self, px: u32, py: u32) {
        let (Some(conv), Some(img)) = (self.converter.as_ref(), self.image.as_ref()) else {
            return;
        };
        let px = px.min(img.width.saturating_sub(1));
        let py = py.min(img.height.saturating_sub(1));
        let source_f32 = img.pixel_f32(px, py);
        let base = conv.transforms.source_to_oklab(source_f32);
        let lch = base.to_oklch();
        let source_srgb = conv.transforms.source_to_srgb_display(source_f32);
        let swatch = [
            (source_srgb[0].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (source_srgb[1].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
            (source_srgb[2].clamp(0.0, 1.0) * 255.0 + 0.5) as u8,
        ];
        let name = format!(
            "#{:02X}{:02X}{:02X} · {},{}",
            swatch[0], swatch[1], swatch[2], px, py
        );
        let replacing = self.picker_replace_active
            && self
                .selected_spot
                .is_some_and(|i| i < self.settings.spots.len());
        if replacing {
            let idx = self.selected_spot.unwrap();
            let spot = &mut self.settings.spots[idx];
            spot.anchor_l = lch.l;
            spot.anchor_c = lch.c;
            spot.anchor_h = lch.h;
            spot.anchor_rgb = Some(source_f32);
            spot.swatch = swatch;
            spot.name = name.clone();
            self.status = Some(format!(
                "Updated spot anchor to {} (L {:.3}, C {:.3}, h {:.1}°).",
                name, lch.l, lch.c, lch.h
            ));
        } else {
            if self.settings.spots.len() >= 32 {
                self.error =
                    Some("At most 32 spot calibrations are supported; delete one first.".into());
                return;
            }
            self.settings.spots.push(SpotAdjust {
                name: name.clone(),
                swatch,
                anchor_l: lch.l,
                anchor_c: lch.c,
                anchor_h: lch.h,
                anchor_rgb: Some(source_f32),
                ..Default::default()
            });
            self.selected_spot = Some(self.settings.spots.len() - 1);
            self.status = Some(format!(
                "Picked {} (L {:.3}, C {:.3}, h {:.1}°) for spot calibration.",
                name, lch.l, lch.c, lch.h
            ));
        }
        self.settings.normalize();
        self.error = None;
        self.mark_dirty();
    }

    fn start_export(&mut self, kind: ExportKind) {
        self.error = None;
        let Some(img) = self.image.clone() else {
            self.error = Some("Open an image first.".to_string());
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
                    self.error = Some(format!("Could not build profile pipeline: {e:#}"));
                    return;
                }
            }
        }
        let Some(ts) = self.transform_set.clone() else {
            self.error = Some("Profile pipeline is not ready yet.".to_string());
            return;
        };
        let stem = img
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("image")
            .to_string();
        let dialog = rfd::FileDialog::new().set_title("Choose export destination");
        let target = match kind {
            ExportKind::Tiff16 => dialog
                .add_filter("CMYK TIFF", &["tif", "tiff"])
                .set_file_name(format!("{stem}_CMYK_16bit.tif"))
                .save_file(),
            ExportKind::Tiff8 => dialog
                .add_filter("CMYK TIFF", &["tif", "tiff"])
                .set_file_name(format!("{stem}_CMYK_8bit.tif"))
                .save_file(),
            ExportKind::SoftproofPng => dialog
                .add_filter("PNG", &["png"])
                .set_file_name(format!("{stem}_softproof.png"))
                .save_file(),
            ExportKind::Plates => dialog
                .set_title("Choose output folder for plates")
                .pick_folder(),
            ExportKind::Pdf => dialog
                .add_filter("PDF", &["pdf"])
                .set_file_name(format!("{stem}_{}.pdf", self.pdf_standard.file_tag()))
                .save_file(),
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
            ExportKind::Pdf => {
                if path.extension().is_none() {
                    path.set_extension("pdf");
                }
            }
            ExportKind::Plates => {}
        }
        let mut settings = self.settings.clone();
        settings.normalize();
        let conv = Arc::new(Converter::new(ts, settings));
        let dpi = self.print_dpi.max(1.0);
        let pdf_options = PdfOptions {
            standard: self.pdf_standard,
            dpi,
            bleed_mm: self.print_bleed_mm,
            title: Some(stem.clone()),
        };
        let (tx, rx) = channel();
        self.export_rx = Some(rx);
        self.status = Some("Export running in background…".to_string());
        std::thread::spawn(move || {
            let result = match kind {
                ExportKind::Tiff16 => export_cmyk_tiff(&conv, &img, &path, 16, dpi)
                    .map(|info| export_message("CMYK TIFF 16-bit", &info)),
                ExportKind::Tiff8 => export_cmyk_tiff(&conv, &img, &path, 8, dpi)
                    .map(|info| export_message("CMYK TIFF 8-bit", &info)),
                ExportKind::SoftproofPng => export_softproof_png(&conv, &img, &path)
                    .map(|info| export_message("Softproof PNG", &info)),
                ExportKind::Plates => export_plates(&conv, &img, &path).map(|(paths, info)| {
                    format!(
                        "Plates exported: {} files in {} ({:.0} ms)",
                        paths.len(),
                        path.display(),
                        info.duration_ms
                    )
                }),
                ExportKind::Pdf => export_pdf(&conv, &img, &path, &pdf_options)
                    .map(|info| pdf_export_message(&info)),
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
                self.error = Some(format!("Export failed: {e:#}"));
                self.export_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.error = Some("Export thread terminated unexpectedly.".to_string());
                self.export_rx = None;
            }
        }
    }
}

fn export_message(kind: &str, info: &ExportInfo) -> String {
    format!(
        "{kind} exported: {} ({} × {}, TAC max {:.0} %, {:.0} ms)",
        info.path.display(),
        info.width,
        info.height,
        info.ink.max_tac_pct,
        info.duration_ms
    )
}

fn pdf_export_message(export: &PdfExportInfo) -> String {
    let page = &export.page;
    let bleed = if page.bleed_px > 0 {
        format!(
            " + {:.1} mm bleed → {:.2} × {:.2} mm media",
            page.effective_bleed_mm, page.media_mm[0], page.media_mm[1]
        )
    } else {
        String::new()
    };
    format!(
        "{} exported: {} ({} × {} px · {:.2} × {:.2} mm trim{} · TAC max {:.0} %, {:.0} ms)",
        export.standard.label(),
        export.info.path.display(),
        page.trim_px[0],
        page.trim_px[1],
        page.trim_mm[0],
        page.trim_mm[1],
        bleed,
        export.info.ink.max_tac_pct,
        export.info.duration_ms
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
        if self.picker_active && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.picker_active = false;
            self.picker_replace_active = false;
        }

        // Determine the hover pixel from the last drawn image rectangle.
        self.hover_px = self.hover_from_pointer(ctx);
        if let Some(img) = self.image.as_ref() {
            let sample = self.hover_px.unwrap_or((img.width / 2, img.height / 2));
            if self.inspector_px != Some(sample) {
                self.pending_inspector = true;
            }
        }

        // Coalesced recomputation: immediately after release, while dragging
        // throttled to about every 350 ms so the preview keeps up live.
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

        // Detail-Rendering beim Zoomen/Pannen: nach kurzer Ruhephase bzw. gedrosselt
        // while dragging so interaction stays fluid.
        let pointer_down = ctx.input(|i| i.pointer.any_down());
        let detail_due = self.detail_dirty
            && self.detail_required()
            && ((!pointer_down && self.last_view_change.elapsed() >= Duration::from_millis(80))
                || (pointer_down
                    && self.last_detail_build.elapsed() >= Duration::from_millis(300)));
        if detail_due {
            self.rebuild_detail(ctx);
            ctx.request_repaint();
        }
        if self.detail_dirty && self.detail_required() {
            ctx.request_repaint_after(Duration::from_millis(40));
        }
    }
}

// ---------------------------------------------------------------------------
// Panels
// ---------------------------------------------------------------------------

impl App {
    fn pixel_from_pos(
        img: &SourceImage,
        rect: Rect,
        canvas: Rect,
        pos: Pos2,
    ) -> Option<(u32, u32)> {
        if !rect.contains(pos)
            || !canvas.contains(pos)
            || rect.width() <= 1.0
            || rect.height() <= 1.0
        {
            return None;
        }
        let rx = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 0.99999);
        let ry = ((pos.y - rect.top()) / rect.height()).clamp(0.0, 0.99999);
        Some((
            (rx * img.width as f32) as u32,
            (ry * img.height as f32) as u32,
        ))
    }

    fn hover_from_pointer(&self, ctx: &egui::Context) -> Option<(u32, u32)> {
        let rect = self.last_image_rect?;
        let canvas = self.last_canvas_rect?;
        let img = self.image.as_ref()?;
        let pointer = ctx.pointer_hover_pos()?;
        Self::pixel_from_pos(img, rect, canvas, pointer)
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
                            ui.menu_button(RichText::new("Export").strong(), |ui| {
                                ui.set_min_width(260.0);
                                if ui.button("CMYK TIFF · 16-bit (embedded ICC)").clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::Tiff16);
                                }
                                if ui.button("CMYK TIFF · 8-bit (embedded ICC)").clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::Tiff8);
                                }
                                ui.separator();
                                if ui.button("Softproof PNG (sRGB)").clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::SoftproofPng);
                                }
                                if ui.button("Plates · 4× grayscale PNG").clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::Plates);
                                }
                                ui.separator();
                                let pdf_label = format!(
                                    "Print-ready PDF · {} ({:.0} dpi, {:.1} mm bleed)",
                                    self.pdf_standard.label(),
                                    self.print_dpi,
                                    self.print_bleed_mm
                                );
                                if ui.button(pdf_label).clicked() {
                                    ui.close_menu();
                                    self.start_export(ExportKind::Pdf);
                                }
                            });
                        });
                        if ui
                            .add(
                                egui::Button::new(RichText::new("Open image").strong())
                                    .fill(Color32::from_rgb(30, 43, 66)),
                            )
                            .on_hover_text("Open image (Ctrl+O) – or drop a file onto the window")
                            .clicked()
                        {
                            self.open_image_dialog();
                        }
                        if ui
                            .add(
                                egui::Button::new(RichText::new("About").color(MUTED)).frame(false),
                            )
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
                        self.section_templates(ui);
                        ui.add_space(14.0);
                        self.section_profiles(ui);
                        ui.add_space(14.0);
                        self.section_conversion(ui);
                        ui.add_space(14.0);
                        self.section_selective_color(ui);
                        ui.add_space(14.0);
                        self.section_spot_color(ui);
                        ui.add_space(14.0);
                        self.section_gcr(ui);
                        ui.add_space(14.0);
                        self.section_ink(ui);
                        ui.add_space(14.0);
                        self.section_print(ui);
                        ui.add_space(18.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(egui::Button::new("Reset sliders"))
                                .on_hover_text(
                                    "Reset all hue, GCR, TAC and ink sliders to defaults",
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

    fn refresh_templates(&mut self) {
        self.templates = combined_templates(&self.templates_dir);
        if let Some(selected) = &self.selected_template {
            if !self.templates.iter().any(|entry| &entry.name == selected) {
                self.selected_template = None;
            }
        }
    }

    fn apply_template(&mut self, template: Template) {
        let mut settings = template.settings;
        settings.normalize();

        if bundled_output(&settings.output_profile).is_some() {
            self.custom_output = None;
            self.output_id = settings.output_profile.clone();
        } else {
            let path = PathBuf::from(&settings.output_profile);
            match load_output_from_path(&path) {
                Ok((profile, bytes, name)) => {
                    self.custom_output = Some(CustomOutput {
                        profile,
                        bytes,
                        name,
                        path,
                    });
                    self.output_id = String::new();
                }
                Err(e) => {
                    self.custom_output = None;
                    self.output_id = "pso-coated-v3".to_string();
                    settings.output_profile = self.output_id.clone();
                    self.error = Some(format!(
                        "Template output profile could not be loaded, using PSO Coated v3: {e:#}"
                    ));
                }
            }
        }

        self.custom_input = None;
        match template.input {
            TemplateInput::Auto => {
                self.input_choice = InputChoice::Auto;
            }
            TemplateInput::Builtin { space } => {
                self.input_choice = BuiltinRgbSpace::from_key(&space)
                    .map(InputChoice::Builtin)
                    .unwrap_or(InputChoice::Auto);
            }
            TemplateInput::Custom { path, label } => {
                let loaded = path.as_deref().map(PathBuf::from).and_then(|path| {
                    let bytes = std::fs::read(&path).ok()?;
                    let spec = load_input_from_icc(bytes.clone()).ok()?;
                    Some((path, bytes, spec.label))
                });
                match loaded {
                    Some((path, bytes, loaded_label)) => {
                        self.custom_input = Some(CustomInput {
                            bytes,
                            label: loaded_label,
                            path: Some(path),
                        });
                        self.input_choice = InputChoice::Custom;
                    }
                    None => {
                        self.input_choice = InputChoice::Auto;
                        if self.error.is_none() && !label.is_empty() {
                            self.error = Some(format!(
                                "Template input profile '{label}' is not available; using Auto."
                            ));
                        }
                    }
                }
            }
        }

        self.settings = settings;
        self.settings.normalize();
        self.selected_spot = if self.settings.spots.is_empty() {
            None
        } else {
            Some(0)
        };
        self.picker_active = false;
        self.picker_replace_active = false;
        self.template_confirm_delete = false;
        self.mark_profiles_dirty();
    }

    fn section_templates(&mut self, ui: &mut Ui) {
        section_title(ui, "TEMPLATES · SETTINGS");
        let mut load_requested = false;
        let mut save_requested = false;
        let mut delete_requested = false;
        card(ui, |ui| {
            ui.label(
                RichText::new(
                    "Save the full pipeline (profiles, sliders, GCR, ink and spot calibrations) as a named template and reuse it later.",
                )
                .size(10.8)
                .color(DIM),
            );
            ui.add_space(5.0);
            let selected_text = self
                .selected_template
                .clone()
                .unwrap_or_else(|| "Select template…".to_string());
            egui::ComboBox::from_id_salt("template_select")
                .width(ui.available_width())
                .selected_text(RichText::new(selected_text).color(TEXT))
                .show_ui(ui, |ui| {
                    if self.templates.is_empty() {
                        ui.label(
                            RichText::new("No templates saved yet.")
                                .color(DIM)
                                .size(11.0),
                        );
                    }
                    for entry in &self.templates {
                        let selected =
                            self.selected_template.as_deref() == Some(entry.name.as_str());
                        let label = if entry.builtin {
                            format!("{} · built-in", entry.name)
                        } else {
                            entry.name.clone()
                        };
                        if ui.selectable_label(selected, label).clicked() {
                            self.selected_template = Some(entry.name.clone());
                            self.template_name = entry.name.clone();
                            self.template_confirm_delete = false;
                        }
                    }
                });
            ui.add_space(5.0);
            ui.label(RichText::new("Name for saving").size(10.8).color(MUTED));
            ui.add(
                egui::TextEdit::singleline(&mut self.template_name)
                    .hint_text("e.g. Print Blue Boost")
                    .desired_width(f32::INFINITY),
            );
            ui.add_space(5.0);
            ui.horizontal_wrapped(|ui| {
                let selected_entry = self.selected_template.as_ref().and_then(|name| {
                    self.templates.iter().find(|entry| &entry.name == name)
                });
                let has_selected = selected_entry.is_some();
                let can_delete = selected_entry.is_some_and(|entry| !entry.builtin);
                let is_builtin = selected_entry.is_some_and(|entry| entry.builtin);
                if ui
                    .add_enabled(has_selected, egui::Button::new("Load"))
                    .on_hover_text("Load the selected template into the current session")
                    .clicked()
                {
                    load_requested = true;
                }
                if ui
                    .add(egui::Button::new(RichText::new("Save").strong()))
                    .on_hover_text(
                        "Save current settings under this name (overwrites the same name; saves a user copy when it matches a built-in template)",
                    )
                    .clicked()
                {
                    save_requested = true;
                }
                if ui
                    .add_enabled(can_delete, egui::Button::new("Delete"))
                    .on_hover_text(if is_builtin {
                        "Built-in templates cannot be deleted (save under a new name to make a user copy)"
                    } else {
                        "Delete the selected user template"
                    })
                    .clicked()
                {
                    self.template_confirm_delete = true;
                }
            });
            if self.template_confirm_delete {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Delete '{}'?",
                            self.selected_template.as_deref().unwrap_or("")
                        ))
                        .size(10.8)
                        .color(WARN),
                    );
                    if ui.small_button("Confirm").clicked() {
                        delete_requested = true;
                    }
                    if ui.small_button("Cancel").clicked() {
                        self.template_confirm_delete = false;
                    }
                });
            }
        });

        if save_requested {
            let name = self.template_name.trim().to_string();
            if name.is_empty() {
                self.error = Some("Enter a template name first.".to_string());
            } else {
                let input = match &self.input_choice {
                    InputChoice::Auto => TemplateInput::Auto,
                    InputChoice::Builtin(space) => TemplateInput::Builtin {
                        space: space.oklch_name().to_string(),
                    },
                    InputChoice::Custom => TemplateInput::Custom {
                        path: self
                            .custom_input
                            .as_ref()
                            .and_then(|c| c.path.as_ref())
                            .map(|p| p.display().to_string()),
                        label: self
                            .custom_input
                            .as_ref()
                            .map(|c| c.label.clone())
                            .unwrap_or_default(),
                    },
                };
                let template = Template {
                    name: name.clone(),
                    settings: self.settings.clone(),
                    input,
                    ..Default::default()
                };
                match save_template(&self.templates_dir, &name, &template) {
                    Ok(path) => {
                        let stored = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&name)
                            .to_string();
                        self.refresh_templates();
                        self.selected_template = Some(stored.clone());
                        self.template_name = stored.clone();
                        self.template_confirm_delete = false;
                        self.error = None;
                        self.status = Some(format!(
                            "Saved template '{}' to {}.",
                            stored,
                            self.templates_dir.display()
                        ));
                    }
                    Err(e) => self.error = Some(format!("Could not save template: {e:#}")),
                }
            }
        }
        if load_requested {
            if let Some(name) = self.selected_template.clone() {
                if let Some(entry) = self.templates.iter().find(|e| e.name == name).cloned() {
                    match load_template_entry(&entry) {
                        Ok(template) => {
                            self.error = None;
                            self.apply_template(template);
                            if self.error.is_none() {
                                self.status = Some(format!("Loaded template '{}'.", name));
                            }
                        }
                        Err(e) => self.error = Some(format!("Could not load template: {e:#}")),
                    }
                }
            }
        }
        if delete_requested {
            if let Some(name) = self.selected_template.clone() {
                if let Some(entry) = self.templates.iter().find(|e| e.name == name).cloned() {
                    if entry.builtin {
                        self.error = Some("Built-in templates cannot be deleted.".to_string());
                    } else {
                        match delete_template(&entry.path) {
                            Ok(()) => {
                                self.refresh_templates();
                                self.selected_template = None;
                                self.template_name.clear();
                                self.template_confirm_delete = false;
                                self.error = None;
                                self.status = Some(format!("Deleted template '{}'.", name));
                            }
                            Err(e) => {
                                self.error = Some(format!("Could not delete template: {e:#}"))
                            }
                        }
                    }
                }
            }
        }
    }

    fn section_profiles(&mut self, ui: &mut Ui) {
        section_title(ui, "PROFILE");
        card(ui, |ui| {
            ui.label(RichText::new("Input color space").size(11.5).color(MUTED));
            let selected = self.input_label();
            egui::ComboBox::from_id_salt("input_profile")
                .width(ui.available_width())
                .selected_text(RichText::new(selected).color(TEXT))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            matches!(self.input_choice, InputChoice::Auto),
                            "Auto (image ICC / sRGB)",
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
                            "Load custom ICC profile…",
                        )
                        .clicked()
                    {
                        self.pick_custom_input();
                    }
                });
            ui.add_space(3.0);
            ui.label(RichText::new(&self.profile_note).size(10.8).color(DIM));

            ui.add_space(9.0);
            ui.label(RichText::new("CMYK output profile").size(11.5).color(MUTED));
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
                        .selectable_label(self.custom_output.is_some(), "Load custom CMYK profile…")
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
                    "Auto (image ICC / sRGB)".to_string()
                } else {
                    "Auto (sRGB)".to_string()
                }
            }
            InputChoice::Builtin(space) => space.label().to_string(),
            InputChoice::Custom => self
                .custom_input
                .as_ref()
                .map(|c| c.label.clone())
                .unwrap_or_else(|| "Custom ICC profile".to_string()),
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
        section_title(ui, "CONVERSION");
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
            ui.label(RichText::new("Rendering intent").size(11.5).color(MUTED));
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
                    "GCR optimization always uses relative colorimetric with black point compensation."
                } else {
                    self.settings.effective_intent().description()
                })
                .size(10.8)
                .color(DIM),
            );

            ui.add_space(9.0);
            ui.label(RichText::new("Gamut mapping").size(11.5).color(MUTED));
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
        section_title(ui, "SELECTIVE COLOR CORRECTION · OKLCh");
        let mut changed = false;
        card(ui, |ui| {
            ui.label(
                RichText::new("Hue bands with soft transitions – e.g. shift blues specifically without affecting red or green.")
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
                format!("Blues · {}°", def.center.round() as i32)
            } else {
                format!("{} · {}°", def.name, def.center.round() as i32)
            };
            ui.horizontal(|ui| {
                swatch(ui, def.swatch, 14.0);
                ui.label(RichText::new(band_title).strong().size(12.5).color(TEXT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !band.is_neutral() && ui.small_button("Reset").clicked() {
                        band = Default::default();
                        changed = true;
                    }
                });
            });
            ui.add_space(2.0);

            let grad_hue = hue_gradient(def.center, 0.64, 0.16, 45.0);
            let mut v = band.hue;
            if gradient_slider(ui, "Hue", &mut v, -45.0..=45.0, 0.5, 0.0, "°", 1, &grad_hue) {
                band.hue = v;
                changed = true;
            }
            ui.add_space(2.0);
            let grad_chroma = chroma_gradient(def.center, 0.64, 0.16);
            let mut v = band.chroma * 100.0;
            if gradient_slider(
                ui,
                "Saturation",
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
                "Lightness",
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
                ui.label(RichText::new("Band width").size(11.5).color(MUTED));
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
                ui.label(RichText::new("Soft feather").size(11.5).color(MUTED));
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
                "Hue rotation",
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
                "Global saturation",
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
                "Global lightness",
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

    fn section_spot_color(&mut self, ui: &mut Ui) {
        section_title(ui, "SPOT COLOR CALIBRATION · OKLCh");
        let mut changed = false;
        let mut pick_new = false;
        let mut pick_replace = false;
        let mut toggle_picker_off = false;
        let mut selected_spot = self.selected_spot;
        card(ui, |ui| {
            ui.label(
                RichText::new(
                    "Pick a color from the image and recalibrate it in hue, saturation and lightness. Optionally include its lighter/darker gradient and neighboring colors.",
                )
                .size(10.8)
                .color(DIM),
            );
            ui.add_space(6.0);
            let has_image = self.image.is_some();
            ui.horizontal_wrapped(|ui| {
                let picking_new = self.picker_active && !self.picker_replace_active;
                let label = if picking_new {
                    "Picking… click image (Esc)"
                } else {
                    "Pick color from image"
                };
                let text_color = if picking_new { Color32::BLACK } else { TEXT };
                let button = egui::Button::new(RichText::new(label).color(text_color))
                    .fill(if picking_new { ACCENT } else { CARD_2 });
                if ui
                    .add_enabled(has_image, button)
                    .on_hover_text("Activate the eyedropper, then click a pixel in the image")
                    .clicked()
                {
                    if picking_new {
                        toggle_picker_off = true;
                    } else {
                        pick_new = true;
                    }
                }
                if selected_spot.is_some() && has_image {
                    if ui
                        .add_enabled(has_image, egui::Button::new("Re-pick anchor"))
                        .on_hover_text(
                            "Pick a new anchor color for the selected spot, keeping its adjustments",
                        )
                        .clicked()
                    {
                        pick_replace = true;
                    }
                }
            });
            if self.picker_active {
                ui.add_space(3.0);
                ui.label(
                    RichText::new(if self.picker_replace_active {
                        "Eyedropper active: click the image to replace the selected spot's anchor."
                    } else {
                        "Eyedropper active: click the image to add a spot color."
                    })
                    .size(10.4)
                    .color(ACCENT_SOFT),
                );
            }
            if !self.settings.spots.is_empty() {
                ui.add_space(7.0);
                ui.label(RichText::new("Spot colors").size(10.8).color(MUTED));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    for (i, spot) in self.settings.spots.iter().enumerate() {
                        let selected = selected_spot == Some(i);
                        let label = spot.name.clone();
                        if spot_chip(ui, spot.swatch, &label, selected).clicked() {
                            selected_spot = Some(i);
                        }
                    }
                });
            } else {
                ui.add_space(5.0);
                ui.label(RichText::new("No spot colors yet.").size(10.6).color(DIM));
            }
        });
        self.selected_spot = selected_spot;
        if toggle_picker_off {
            self.picker_active = false;
            self.picker_replace_active = false;
        }
        if pick_new {
            self.picker_active = true;
            self.picker_replace_active = false;
            self.status = Some(
                "Eyedropper: click a pixel in the image to pick a spot color (Esc to cancel)."
                    .to_string(),
            );
            self.error = None;
        }
        if pick_replace {
            self.picker_active = true;
            self.picker_replace_active = true;
            self.status = Some(
                "Eyedropper: click a pixel to replace the selected spot's anchor color (Esc to cancel)."
                    .to_string(),
            );
            self.error = None;
        }

        let Some(idx) = self
            .selected_spot
            .filter(|i| *i < self.settings.spots.len())
        else {
            return;
        };
        let mut spot = self.settings.spots[idx].clone();
        let anchor_report = match (self.converter.as_ref(), spot.anchor_rgb) {
            (Some(conv), Some(rgb)) => Some(conv.report(rgb)),
            _ => None,
        };
        let tac_limit = self.settings.ink.tac_limit;
        let mut delete_spot = false;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                swatch(ui, spot.swatch, 16.0);
                ui.label(
                    RichText::new(format!("Spot {}", idx + 1))
                        .strong()
                        .size(12.5)
                        .color(TEXT),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("Delete").clicked() {
                        delete_spot = true;
                    }
                    if !spot.is_neutral() && ui.small_button("Reset").clicked() {
                        let anchor = spot.clone();
                        spot = SpotAdjust {
                            enabled: anchor.enabled,
                            name: anchor.name,
                            swatch: anchor.swatch,
                            anchor_l: anchor.anchor_l,
                            anchor_c: anchor.anchor_c,
                            anchor_h: anchor.anchor_h,
                            anchor_rgb: anchor.anchor_rgb,
                            include_neighbors: anchor.include_neighbors,
                            range_l: anchor.range_l,
                            range_c: anchor.range_c,
                            range_h: anchor.range_h,
                            feather: anchor.feather,
                            ..Default::default()
                        };
                        changed = true;
                    }
                });
            });
            ui.label(RichText::new(&spot.name).size(10.5).color(MUTED));
            ui.add_space(2.0);
            let mut enabled = spot.enabled;
            if ui
                .checkbox(&mut enabled, RichText::new("Active").size(11.0).color(TEXT))
                .changed()
            {
                spot.enabled = enabled;
                changed = true;
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new(format!(
                    "Anchor OKLCh  L {:.3} · C {:.3} · h {:.1}° · RGB #{:02X}{:02X}{:02X}",
                    spot.anchor_l,
                    spot.anchor_c,
                    spot.anchor_h,
                    spot.swatch[0],
                    spot.swatch[1],
                    spot.swatch[2]
                ))
                .size(10.4)
                .color(DIM),
            );
            if let Some(rep) = anchor_report {
                ui.add_space(5.0);
                ui.label(
                    RichText::new("Picked color CMYK (current)")
                        .size(10.4)
                        .color(MUTED),
                );
                ui.add_space(3.0);
                ink_bar(ui, rep.core.cmyk);
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for (i, color) in INK_COLORS.iter().enumerate() {
                        ui.label(
                            RichText::new(format!(
                                "{} {:.1}%",
                                ["C", "M", "Y", "K"][i],
                                rep.core.cmyk[i] * 100.0
                            ))
                            .size(10.6)
                            .color(*color),
                        );
                    }
                    ui.label(
                        RichText::new(format!("TAC {:.1}%", rep.tac_pct))
                            .size(10.6)
                            .color(if rep.tac_pct > tac_limit + 0.5 {
                                WARN
                            } else {
                                TEXT
                            }),
                    );
                });
            }
            ui.add_space(6.0);

            let grad_hue =
                hue_gradient(spot.anchor_h, spot.anchor_l, spot.anchor_c.max(0.08), 45.0);
            let mut v = spot.hue;
            if gradient_slider(ui, "Hue", &mut v, -45.0..=45.0, 0.5, 0.0, "°", 1, &grad_hue) {
                spot.hue = v;
                changed = true;
            }
            ui.add_space(2.0);
            let grad_chroma = chroma_gradient(
                spot.anchor_h,
                spot.anchor_l,
                (spot.anchor_c * 1.6).max(0.08),
            );
            let mut v = spot.chroma * 100.0;
            if gradient_slider(
                ui,
                "Saturation",
                &mut v,
                -100.0..=100.0,
                1.0,
                0.0,
                "%",
                0,
                &grad_chroma,
            ) {
                spot.chroma = v / 100.0;
                changed = true;
            }
            ui.add_space(2.0);
            let grad_light =
                lightness_gradient(spot.anchor_h, spot.anchor_l, spot.anchor_c.max(0.03));
            let mut v = spot.lightness * 100.0;
            if gradient_slider(
                ui,
                "Lightness",
                &mut v,
                -25.0..=25.0,
                0.5,
                0.0,
                "%",
                1,
                &grad_light,
            ) {
                spot.lightness = v / 100.0;
                changed = true;
            }

            ui.add_space(7.0);
            ui.separator();
            ui.add_space(4.0);
            let mut neighbors = spot.include_neighbors;
            if ui
                .checkbox(
                    &mut neighbors,
                    RichText::new("Include lighter/darker gradient & neighbors")
                        .size(11.2)
                        .color(TEXT),
                )
                .on_hover_text(
                    "Extend the correction from the picked color to a soft zone around it, including lighter and darker shades",
                )
                .changed()
            {
                spot.include_neighbors = neighbors;
                changed = true;
            }
            if spot.include_neighbors {
                ui.add_space(4.0);
                if let Some(delta) = spot_gradient_ramp(ui, &spot) {
                    spot.anchor_l = (spot.anchor_l + delta).clamp(0.02, 0.99);
                    changed = true;
                }
                ui.label(
                    RichText::new(
                        "Click a shade to move the anchor. Top: original · Bottom: spot correction.",
                    )
                    .size(10.0)
                    .color(DIM),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("L ±").size(10.8).color(MUTED));
                    let mut rl = spot.range_l;
                    if ui
                        .add(
                            egui::DragValue::new(&mut rl)
                                .range(0.01..=0.5)
                                .speed(0.005)
                                .max_decimals(2),
                        )
                        .changed()
                    {
                        spot.range_l = rl;
                        changed = true;
                    }
                    ui.label(RichText::new("C ±").size(10.8).color(MUTED));
                    let mut rc = spot.range_c;
                    if ui
                        .add(
                            egui::DragValue::new(&mut rc)
                                .range(0.01..=0.35)
                                .speed(0.005)
                                .max_decimals(2),
                        )
                        .changed()
                    {
                        spot.range_c = rc;
                        changed = true;
                    }
                    ui.label(RichText::new("h ±").size(10.8).color(MUTED));
                    let mut rh = spot.range_h;
                    if ui
                        .add(
                            egui::DragValue::new(&mut rh)
                                .range(1.0..=180.0)
                                .speed(0.5)
                                .suffix("°")
                                .max_decimals(0),
                        )
                        .changed()
                    {
                        spot.range_h = rh;
                        changed = true;
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Soft feather").size(10.8).color(MUTED));
                    let mut f = spot.feather * 100.0;
                    if ui
                        .add(
                            egui::DragValue::new(&mut f)
                                .range(0.0..=95.0)
                                .speed(1.0)
                                .suffix("%")
                                .max_decimals(0),
                        )
                        .changed()
                    {
                        spot.feather = f / 100.0;
                        changed = true;
                    }
                    ui.label(
                        RichText::new(format!(
                            "full inside {:.0}% of range",
                            (1.0 - spot.feather) * 100.0
                        ))
                        .size(10.0)
                        .color(DIM),
                    );
                });
            } else {
                ui.add_space(3.0);
                ui.label(
                    RichText::new(
                        "Single-color mode: tight match around the picked color (L ±0.025 · C ±0.025 · h ±4°).",
                    )
                    .size(10.1)
                    .color(DIM),
                );
            }

            ui.add_space(7.0);
            ui.separator();
            ui.add_space(4.0);
            ui.label(
                RichText::new("Direct CMYK influence")
                    .strong()
                    .size(11.2)
                    .color(ACCENT_SOFT),
            );
            ui.label(
                RichText::new(
                    "Weighted channel shifts in percentage points for colors matched by this spot (applied before global ink shifts and TAC clamp).",
                )
                .size(10.0)
                .color(DIM),
            );
            ui.add_space(3.0);
            let ink_gradients = ink_channel_gradients();
            for i in 0..4 {
                let mut v = spot.cmyk[i];
                if gradient_slider(
                    ui,
                    &format!("{} ({})", INK_NAMES[i], ["C", "M", "Y", "K"][i]),
                    &mut v,
                    -100.0..=100.0,
                    1.0,
                    0.0,
                    " pp",
                    0,
                    &ink_gradients[i],
                ) {
                    spot.cmyk[i] = v;
                    changed = true;
                }
                if i < 3 {
                    ui.add_space(2.0);
                }
            }
        });
        if delete_spot {
            self.settings.spots.remove(idx);
            self.selected_spot = if self.settings.spots.is_empty() {
                None
            } else {
                Some(idx.min(self.settings.spots.len() - 1))
            };
            changed = true;
        } else if changed {
            self.settings.spots[idx] = spot;
            self.settings.normalize();
        }
        if changed {
            self.mark_dirty();
        }
    }

    fn section_gcr(&mut self, ui: &mut Ui) {
        section_title(ui, "BLACK GENERATION · GCR");
        let mut changed = false;
        let enabled = self.settings.engine == Engine::GcrOptimized;
        card(ui, |ui| {
            if !enabled {
                ui.label(
                    RichText::new("With the ICC engine the output profile controls black generation. Switch Engine to “GCR optimization” to control GCR strength, black start and width.")
                        .size(10.8)
                        .color(DIM),
                );
                return;
            }
            ui.label(
                RichText::new("K is prescribed; CMY is solved by Gauss-Newton against the output profile's A2B tables (ΔEOK minimization).")
                    .size(10.8)
                    .color(DIM),
            );
            ui.add_space(5.0);
            let mut strength = self.settings.gcr.strength * 100.0;
            if gradient_slider(
                ui,
                "GCR strength",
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
                "Black start",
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
                "Black width",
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
        section_title(ui, "INK & TAC");
        let mut changed = false;
        card(ui, |ui| {
            let mut tac = self.settings.ink.tac_limit;
            if gradient_slider(
                ui,
                "TAC limit (total area coverage)",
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
            let colors = ink_channel_gradients();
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
                RichText::new("Current pixel (center / pointer)")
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

    fn section_print(&mut self, ui: &mut Ui) {
        section_title(ui, "PRINT & PDF OUTPUT");
        let mut export_requested = false;
        card(ui, |ui| {
            ui.label(
                RichText::new(
                    "Physical size follows the image pixels and the resolution. PDF export embeds the CMYK profile as PDF/X output intent; bleed is filled by replicating the edge pixels.",
                )
                .size(10.8)
                .color(DIM),
            );
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Resolution").size(10.8).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.print_dpi)
                            .range(30.0..=2400.0)
                            .speed(1.0)
                            .suffix(" dpi"),
                    );
                });
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Bleed (each side)").size(10.8).color(MUTED));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add(
                        egui::DragValue::new(&mut self.print_bleed_mm)
                            .range(0.0..=20.0)
                            .speed(0.5)
                            .fixed_decimals(1)
                            .suffix(" mm"),
                    );
                });
            });
            ui.add_space(4.0);
            ui.label(RichText::new("PDF standard").size(10.8).color(MUTED));
            egui::ComboBox::from_id_salt("pdf_standard")
                .width(ui.available_width())
                .selected_text(RichText::new(self.pdf_standard.label()).color(TEXT))
                .show_ui(ui, |ui| {
                    for standard in PdfStandard::ALL {
                        ui.selectable_value(&mut self.pdf_standard, standard, standard.label());
                    }
                });
            ui.label(
                RichText::new(self.pdf_standard.description())
                    .size(10.2)
                    .color(DIM),
            );
            ui.add_space(7.0);
            if let Some(img) = &self.image {
                match PageInfo::compute(img.width, img.height, self.print_dpi, self.print_bleed_mm)
                {
                    Ok(page) => {
                        kv_row(
                            ui,
                            "Pixels · trim",
                            &format!("{} × {}", page.trim_px[0], page.trim_px[1]),
                        );
                        kv_row(
                            ui,
                            "Trim · mm",
                            &format!("{:.2} × {:.2}", page.trim_mm[0], page.trim_mm[1]),
                        );
                        kv_row(
                            ui,
                            "Trim · cm",
                            &format!("{:.2} × {:.2}", page.trim_cm[0], page.trim_cm[1]),
                        );
                        kv_row(
                            ui,
                            "Trim · inch",
                            &format!("{:.3} × {:.3}", page.trim_in[0], page.trim_in[1]),
                        );
                        kv_row(
                            ui,
                            "Trim · pt",
                            &format!("{:.1} × {:.1}", page.trim_pt[0], page.trim_pt[1]),
                        );
                        if page.bleed_px > 0 {
                            ui.add_space(3.0);
                            kv_row(
                                ui,
                                "Pixels · with bleed",
                                &format!("{} × {}", page.media_px[0], page.media_px[1]),
                            );
                            kv_row(
                                ui,
                                "Media · mm",
                                &format!("{:.2} × {:.2}", page.media_mm[0], page.media_mm[1]),
                            );
                            kv_row(
                                ui,
                                "Media · cm",
                                &format!("{:.2} × {:.2}", page.media_cm[0], page.media_cm[1]),
                            );
                            kv_row(
                                ui,
                                "Media · inch",
                                &format!("{:.3} × {:.3}", page.media_in[0], page.media_in[1]),
                            );
                            kv_row(
                                ui,
                                "Media · pt",
                                &format!("{:.1} × {:.1}", page.media_pt[0], page.media_pt[1]),
                            );
                            kv_row(
                                ui,
                                "Bleed",
                                &format!(
                                    "{:.1} mm · {} px each side",
                                    page.effective_bleed_mm, page.bleed_px
                                ),
                            );
                        }
                    }
                    Err(e) => {
                        ui.label(
                            RichText::new(format!("Invalid print settings: {e}"))
                                .size(10.8)
                                .color(WARN),
                        );
                    }
                }
            }
            ui.add_space(7.0);
            let button = egui::Button::new(
                RichText::new(format!("Export PDF ({})…", self.pdf_standard.label())).strong(),
            );
            if ui
                .add_enabled(self.image.is_some(), button)
                .on_hover_text(
                    "Save a print-ready PDF/X with embedded CMYK output intent, TrimBox/BleedBox and the selected resolution",
                )
                .clicked()
            {
                export_requested = true;
            }
        });
        if export_requested {
            self.start_export(ExportKind::Pdf);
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
        section_title(ui, "FIDELITY · PREVIEW");
        let Some(render) = self.render.as_ref() else {
            ui.label(RichText::new("No preview yet.").color(DIM).size(11.0));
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
                "Mean",
                metric_color(s.mean_de2000),
            );
            metric_tile(
                &mut cols[1],
                "ΔE2000 P95",
                format!("{:.2}", s.p95_de2000),
                "95th percentile",
                metric_color(s.p95_de2000),
            );
        });
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            metric_tile(
                &mut cols[0],
                "ΔEOK mean",
                format!("{:.4}", s.mean_de_ok),
                "OKLab distance",
                if s.mean_de_ok <= 0.02 {
                    OK_GREEN
                } else {
                    YELLOW
                },
            );
            metric_tile(
                &mut cols[1],
                "Gamut compressed",
                format!("{:.1}%", s.beyond_jnd_pct),
                "ΔEOK > 0.02",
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
                "TAC mean",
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
                "Preview: {:.0} ms · {}-LUT tetrahedral · {} pixels ({:.1} M)",
                s.render_ms,
                lut_res,
                s.samples,
                n as f32 / 1_000_000.0
            ))
            .size(10.5)
            .color(DIM),
        );
        ui.label(
            RichText::new("ΔE against the adjusted target color before gamut mapping.")
                .size(10.2)
                .color(DIM),
        );
    }

    fn section_inspector(&mut self, ui: &mut Ui) {
        section_title(ui, "COLOR SPACE INSPECTOR");
        let Some(insp) = self.inspector.clone() else {
            ui.label(
                RichText::new("Move the pointer over the image.")
                    .color(DIM)
                    .size(11.0),
            );
            return;
        };
        let rep = insp.report;
        let source_label = if self.hover_px.is_some() {
            format!("Pixel {}, {} · under pointer", insp.px, insp.py)
        } else {
            format!("Pixel {}, {} · image center", insp.px, insp.py)
        };
        ui.label(RichText::new(source_label).size(10.5).color(DIM));

        ui.add_space(5.0);
        ui.columns(2, |cols| {
            color_preview_tile(
                &mut cols[0],
                "Source",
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
            ui.label(RichText::new("Source RGB (16 bit)").size(10.5).color(MUTED));
            kv_row(
                ui,
                "R · G · B",
                &format!(
                    "{} · {} · {}",
                    insp.source16[0], insp.source16[1], insp.source16[2]
                ),
            );
            ui.add_space(5.0);
            ui.label(RichText::new("CMYK output").size(10.5).color(MUTED));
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
                "Gamut mapping",
                if rep.core.mapped {
                    "OKLCh Local-MINDE active"
                } else {
                    "in gamut"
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
                "OKLab (target)",
                &format!("{:.3}  {:.3}  {:.3}", ok.l, ok.a, ok.b),
            );
            kv_row(
                ui,
                "OKLCh (target)",
                &format!("L {:.3} · C {:.3} · h {:.1}°", lch.l, lch.c, lch.h),
            );
            kv_row(
                ui,
                "OKLCh (print)",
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
            RichText::new("Source = image pixel rendered in sRGB through the selected input profile. Print = soft proof via the output profile's A2B tables with black point compensation.")
                .size(10.2)
                .color(DIM),
        );

        self.section_pinned(ui);
    }

    fn section_pinned(&mut self, ui: &mut Ui) {
        if self.pinned.is_empty() {
            ui.add_space(8.0);
            ui.label(
                RichText::new(
                    "Right-click the image to pin a fixed color measurement point in the inspector.",
                )
                .size(10.2)
                .color(DIM),
            );
            return;
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("PINNED MEASUREMENT POINTS")
                    .size(10.5)
                    .strong()
                    .color(MUTED),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .small_button("Clear all")
                    .on_hover_text("Remove all pinned measurement points")
                    .clicked()
                {
                    self.pinned.clear();
                    self.status = Some("Cleared pinned measurement points.".to_string());
                }
            });
        });
        let hover = self.inspector.clone();
        let mut remove: Option<usize> = None;
        for (i, pin) in self.pinned.iter().enumerate() {
            ui.add_space(5.0);
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    swatch(ui, pin.source_srgb8, 15.0);
                    ui.label(
                        RichText::new(format!("Pin {} · pixel {}, {}", i + 1, pin.px, pin.py))
                            .strong()
                            .size(11.4)
                            .color(TEXT),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text("Remove this pinned measurement point")
                            .clicked()
                        {
                            remove = Some(i);
                        }
                    });
                });
                ui.add_space(3.0);
                kv_row(
                    ui,
                    "Source",
                    &format!(
                        "#{:02X}{:02X}{:02X}",
                        pin.source_srgb8[0], pin.source_srgb8[1], pin.source_srgb8[2]
                    ),
                );
                kv_row(
                    ui,
                    "R · G · B",
                    &format!(
                        "{} · {} · {}",
                        pin.source16[0], pin.source16[1], pin.source16[2]
                    ),
                );
                kv_row(
                    ui,
                    "CMYK",
                    &format!(
                        "{:.1} · {:.1} · {:.1} · {:.1} %",
                        pin.report.core.cmyk[0] * 100.0,
                        pin.report.core.cmyk[1] * 100.0,
                        pin.report.core.cmyk[2] * 100.0,
                        pin.report.core.cmyk[3] * 100.0
                    ),
                );
                kv_row(ui, "TAC", &format!("{:.1}%", pin.report.tac_pct));
                kv_row(
                    ui,
                    "OKLCh target",
                    &format!(
                        "L {:.3} · C {:.3} · h {:.1}°",
                        pin.adjusted_oklch.l, pin.adjusted_oklch.c, pin.adjusted_oklch.h
                    ),
                );
                kv_row(
                    ui,
                    "OKLCh print",
                    &format!(
                        "L {:.3} · C {:.3} · h {:.1}°",
                        pin.proof_oklch.l, pin.proof_oklch.c, pin.proof_oklch.h
                    ),
                );
                let lab = oklab_to_lab(pin.report.core.target_oklab);
                kv_row(
                    ui,
                    "CIELAB D50",
                    &format!("{:.1}  {:.1}  {:.1}", lab.l, lab.a, lab.b),
                );
                kv_row(
                    ui,
                    "ΔE2000 · ΔEOK",
                    &format!(
                        "{:.2} · {:.4}",
                        pin.report.delta_e_2000, pin.report.delta_e_ok
                    ),
                );
                if let Some(hover) = &hover {
                    if hover.px != pin.px || hover.py != pin.py {
                        let de = delta_e_2000(
                            oklab_to_lab(pin.proof_oklch.to_oklab()),
                            oklab_to_lab(hover.proof_oklch.to_oklab()),
                        );
                        kv_row(ui, "ΔE00 print vs pointer", &format!("{:.2}", de));
                    }
                }
            });
        }
        if let Some(i) = remove {
            self.pinned.remove(i);
            self.status = Some("Removed a pinned measurement point.".to_string());
        }
    }

    fn section_method(&mut self, ui: &mut Ui) {
        section_title(ui, "METHOD");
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
                RichText::new("Fidelity is measured in OKLab/OKLCh (perceptual) and CIEDE2000. The preview uses a 65³ LUT with tetrahedral interpolation; exports compute exact per-pixel values.")
                    .size(10.2)
                    .color(DIM),
            );
        });
    }

    fn central_panel(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(Frame::default().fill(BG).inner_margin(Margin::same(12)))
            .show(ctx, |ui| {
                let mut zoom_action: Option<ZoomAction> = None;

                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    for view in VIEWS {
                        if view_tab(ui, view.label(), self.view == view).clicked() {
                            self.set_view(view, ui.ctx());
                        }
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let active_spots = self.settings.active_spots();
                        if self.settings.hue.active_bands() > 0
                            || !self.settings.hue.is_neutral()
                            || active_spots > 0
                        {
                            let mut parts = Vec::new();
                            if self.settings.hue.active_bands() > 0
                                || !self.settings.hue.is_neutral()
                            {
                                parts.push(format!(
                                    "Hue active: {}",
                                    self.settings.hue.active_bands()
                                ));
                            }
                            if active_spots > 0 {
                                parts.push(format!("Spots active: {active_spots}"));
                            }
                            ui.label(
                                RichText::new(parts.join(" · "))
                                    .size(10.5)
                                    .color(ACCENT_SOFT),
                            );
                        }
                    });
                });
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                    ui.label(RichText::new("ZOOM").size(10.0).strong().color(MUTED));
                    if ui.small_button("−").on_hover_text("Zoom out (−)").clicked() {
                        zoom_action = Some(ZoomAction::Out);
                    }
                    ui.label(
                        RichText::new(format!("{:.0}%", self.display_pct))
                            .monospace()
                            .size(11.0)
                            .color(TEXT),
                    );
                    if ui.small_button("+").on_hover_text("Zoom in (+)").clicked() {
                        zoom_action = Some(ZoomAction::In);
                    }
                    if ui
                        .small_button("Fit")
                        .on_hover_text("Fit image to view (0)")
                        .clicked()
                    {
                        zoom_action = Some(ZoomAction::Fit);
                    }
                    if ui
                        .small_button("1:1")
                        .on_hover_text("100 %: one image pixel per screen pixel (1)")
                        .clicked()
                    {
                        zoom_action = Some(ZoomAction::Native);
                    }
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(4.0);
                    let picking = self.picker_active;
                    let pick_label = if picking {
                        "Picking color… (Esc)"
                    } else {
                        "Pick color"
                    };
                    let pick_text = RichText::new(pick_label)
                        .size(11.0)
                        .color(if picking { Color32::BLACK } else { TEXT });
                    let pick_btn = egui::Button::new(pick_text)
                        .fill(if picking { ACCENT } else { CARD_2 })
                        .corner_radius(6.0);
                    if ui
                        .add_enabled(
                            self.image.is_some(),
                            pick_btn,
                        )
                        .on_hover_text(
                            "Eyedropper: click a pixel to pick a color for spot calibration (Esc cancels)",
                        )
                        .clicked()
                    {
                        if picking {
                            self.picker_active = false;
                            self.picker_replace_active = false;
                        } else {
                            self.picker_active = true;
                            self.picker_replace_active = false;
                            self.status = Some(
                                "Eyedropper: click a pixel in the image to pick a spot color (Esc to cancel)."
                                    .to_string(),
                            );
                            self.error = None;
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Drag to pan · Wheel to zoom · Right-click pins a measurement point · Double-click to fit",
                        )
                        .size(10.2)
                        .color(DIM),
                    );
                });
                ui.add_space(6.0);

                let available = ui.available_size();
                let (canvas_rect, resp) =
                    ui.allocate_exact_size(available, Sense::click_and_drag());
                let painter = ui.painter_at(canvas_rect);
                painter.rect_filled(canvas_rect, 14.0, Color32::from_rgb(7, 10, 16));

                let Some(img) = self.image.clone() else {
                    self.empty_state(ui, canvas_rect);
                    self.last_image_rect = None;
                    self.last_canvas_rect = None;
                    return;
                };
                let Some(render) = self.render.as_ref() else {
                    painter.text(
                        canvas_rect.center(),
                        Align2::CENTER_CENTER,
                        "Computing preview…",
                        FontId::proportional(15.0),
                        MUTED,
                    );
                    self.last_image_rect = None;
                    return;
                };
                let lut_res = render.lut_resolution;
                let max_tac = render.stats.max_tac_pct;
                self.last_canvas_rect = Some(canvas_rect);

                let fit = Self::fit_size_for(canvas_rect, img.width, img.height);
                let ppp = ui.ctx().pixels_per_point();

                if let Some(action) = zoom_action {
                    match action {
                        ZoomAction::In => self.zoom_at(
                            self.zoom * ZOOM_STEP,
                            canvas_rect.center(),
                            canvas_rect,
                            fit,
                        ),
                        ZoomAction::Out => self.zoom_at(
                            self.zoom / ZOOM_STEP,
                            canvas_rect.center(),
                            canvas_rect,
                            fit,
                        ),
                        ZoomAction::Fit => self.reset_view(),
                        ZoomAction::Native => self.zoom_to_native(canvas_rect, fit, ppp),
                    }
                }
                if !ui.ctx().wants_keyboard_input() {
                    let (plus, minus, fit_key, native_key) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals),
                            i.key_pressed(egui::Key::Minus),
                            i.key_pressed(egui::Key::Num0),
                            i.key_pressed(egui::Key::Num1),
                        )
                    });
                    if plus {
                        self.zoom_at(
                            self.zoom * ZOOM_STEP,
                            canvas_rect.center(),
                            canvas_rect,
                            fit,
                        );
                    }
                    if minus {
                        self.zoom_at(
                            self.zoom / ZOOM_STEP,
                            canvas_rect.center(),
                            canvas_rect,
                            fit,
                        );
                    }
                    if fit_key {
                        self.reset_view();
                    }
                    if native_key {
                        self.zoom_to_native(canvas_rect, fit, ppp);
                    }
                }
                if let Some(pointer) = ui.ctx().pointer_hover_pos() {
                    if canvas_rect.contains(pointer) {
                        let (scroll_y, zoom_delta) =
                            ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
                        let factor = if (zoom_delta - 1.0).abs() > 0.001 {
                            zoom_delta
                        } else if scroll_y.abs() > 0.01 {
                            (scroll_y * 0.0022).exp()
                        } else {
                            1.0
                        };
                        if (factor - 1.0).abs() > 0.001 {
                            self.zoom_at(self.zoom * factor, pointer, canvas_rect, fit);
                        }
                    }
                }

                self.zoom = self.zoom.clamp(1.0, MAX_ZOOM);
                self.view_center =
                    Self::clamp_view_center(self.view_center, canvas_rect, fit, self.zoom);

                let mut image_rect = self.image_rect_for(canvas_rect, fit);
                let div_x_before = egui::lerp(image_rect.left()..=image_rect.right(), self.split);
                let pointer_pos = ui.ctx().pointer_hover_pos();
                let over_divider = self.view == ViewMode::Split
                    && pointer_pos.is_some_and(|p| {
                        (p.x - div_x_before).abs() <= 16.0
                            && p.y >= canvas_rect.top()
                            && p.y <= canvas_rect.bottom()
                    });
                let pan_drag = resp.dragged_by(egui::PointerButton::Primary)
                    || resp.dragged_by(egui::PointerButton::Middle);
                if pan_drag && !over_divider {
                    let delta = resp.drag_delta();
                    if delta.length_sq() > 0.0 {
                        let draw = fit * self.zoom;
                        let before = self.view_center;
                        let candidate = [
                            self.view_center[0] - delta.x / draw.x.max(1e-3),
                            self.view_center[1] - delta.y / draw.y.max(1e-3),
                        ];
                        self.view_center =
                            Self::clamp_view_center(candidate, canvas_rect, fit, self.zoom);
                        if self.view_center != before {
                            self.on_view_changed();
                        }
                    }
                }
                if resp.double_clicked() && !over_divider && self.zoom > 1.0 {
                    self.reset_view();
                }
                image_rect = self.image_rect_for(canvas_rect, fit);
                self.last_image_rect = Some(image_rect);
                self.display_pct = image_rect.width() * ppp / img.width.max(1) as f32 * 100.0;

                if resp.clicked_by(egui::PointerButton::Primary)
                    && self.picker_active
                    && !over_divider
                {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        if let Some((px, py)) = Self::pixel_from_pos(&img, image_rect, canvas_rect, pos)
                        {
                            self.pick_spot_color(px, py);
                        }
                    }
                }
                if resp.clicked_by(egui::PointerButton::Secondary) {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        if let Some((px, py)) = Self::pixel_from_pos(&img, image_rect, canvas_rect, pos)
                        {
                            self.add_pinned_point(px, py);
                        }
                    }
                }
                if self.detail_required() {
                    if self.detail.is_none() {
                        self.detail_dirty = true;
                    }
                } else {
                    self.detail = None;
                    self.detail_dirty = false;
                }

                let visible_rect = image_rect.intersect(canvas_rect);
                let div_x = egui::lerp(image_rect.left()..=image_rect.right(), self.split);
                if self.picker_active
                    && resp.hovered()
                    && pointer_pos.is_some_and(|p| canvas_rect.contains(p))
                    && !over_divider
                {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                } else if pan_drag && !over_divider && self.zoom > 1.0 {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                } else if resp.hovered()
                    && self.zoom > 1.0
                    && pointer_pos.is_some_and(|p| canvas_rect.contains(p))
                    && !over_divider
                {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab);
                }

                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                painter.rect_filled(image_rect.expand(1.0), 10.0, BORDER);

                let detail_info = if self.zoom > ZOOM_DETAIL_MIN {
                    self.detail.as_ref().map(|d| {
                        let aux = match (d.aux_view, d.aux_tex.as_ref()) {
                            (Some(v), Some(t)) if v == self.view => Some(t.id()),
                            _ => None,
                        };
                        (d.region, d.proof_tex.id(), d.original_tex.id(), aux)
                    })
                } else {
                    None
                };
                let detail_rect = detail_info.map(|(r, _, _, _)| {
                    Rect::from_min_max(
                        pos2(
                            image_rect.left() + r[0] * image_rect.width(),
                            image_rect.top() + r[1] * image_rect.height(),
                        ),
                        pos2(
                            image_rect.left() + r[2] * image_rect.width(),
                            image_rect.top() + r[3] * image_rect.height(),
                        ),
                    )
                });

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
                        let orig_clip =
                            Rect::from_min_max(image_rect.min, pos2(div_x, image_rect.max.y))
                                .intersect(canvas_rect);
                        painter.with_clip_rect(orig_clip).image(
                            orig_tex.id(),
                            image_rect,
                            uv,
                            Color32::WHITE,
                        );
                        if let (Some((_, proof_id, orig_id, _)), Some(drect)) =
                            (detail_info, detail_rect)
                        {
                            let d_clip = drect.intersect(canvas_rect);
                            painter.with_clip_rect(d_clip).image(
                                proof_id,
                                drect,
                                uv,
                                Color32::WHITE,
                            );
                            painter.with_clip_rect(d_clip.intersect(orig_clip)).image(
                                orig_id,
                                drect,
                                uv,
                                Color32::WHITE,
                            );
                        }
                        if visible_rect.is_positive() {
                            painter.line_segment(
                                [
                                    pos2(div_x, visible_rect.top()),
                                    pos2(div_x, visible_rect.bottom()),
                                ],
                                Stroke::new(2.0_f32, Color32::WHITE),
                            );
                            if div_x >= visible_rect.left() && div_x <= visible_rect.right() {
                                let handle = pos2(div_x, visible_rect.center().y);
                                painter.circle_filled(handle, 15.0, ACCENT);
                                painter.text(
                                    handle,
                                    Align2::CENTER_CENTER,
                                    "‹ ›",
                                    FontId::proportional(15.0),
                                    Color32::WHITE,
                                );
                            }
                            chip(
                                &painter,
                                pos2(visible_rect.left() + 10.0, visible_rect.top() + 10.0),
                                "ORIGINAL",
                                Color32::from_black_alpha(190),
                                Color32::WHITE,
                            );
                            chip(
                                &painter,
                                pos2(visible_rect.right() - 152.0, visible_rect.top() + 10.0),
                                "SOFT PROOF",
                                Color32::from_black_alpha(190),
                                Color32::WHITE,
                            );
                        }
                        let divider_rect = Rect::from_min_max(
                            pos2(div_x - 14.0, canvas_rect.top()),
                            pos2(div_x + 14.0, canvas_rect.bottom()),
                        );
                        let divider_resp =
                            ui.interact(divider_rect, ui.id().with("split_divider"), Sense::drag());
                        if divider_resp.dragged() {
                            if let Some(p) = divider_resp.interact_pointer_pos() {
                                self.split = ((p.x - image_rect.left()) / image_rect.width())
                                    .clamp(0.02, 0.98);
                            }
                        }
                        if divider_resp.hovered() || divider_resp.dragged() {
                            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                        }
                    }
                } else if let Some(tex) = texture {
                    painter.image(tex.id(), image_rect, uv, Color32::WHITE);
                    if let (Some((_, proof_id, orig_id, aux_id)), Some(drect)) =
                        (detail_info, detail_rect)
                    {
                        let detail_tex = match self.view {
                            ViewMode::Softproof => Some(proof_id),
                            ViewMode::Original => Some(orig_id),
                            ViewMode::C
                            | ViewMode::M
                            | ViewMode::Y
                            | ViewMode::K
                            | ViewMode::Gamut
                            | ViewMode::Tac => aux_id,
                            ViewMode::Split => None,
                        };
                        if let Some(id) = detail_tex {
                            painter.with_clip_rect(drect.intersect(canvas_rect)).image(
                                id,
                                drect,
                                uv,
                                Color32::WHITE,
                            );
                        }
                    }
                } else {
                    painter.text(
                        canvas_rect.center(),
                        Align2::CENTER_CENTER,
                        "Preparing view…",
                        FontId::proportional(14.0),
                        MUTED,
                    );
                }

                let label = match self.view {
                    ViewMode::Softproof => {
                        format!("SOFTPROOF · {} · {}-LUT", self.output_label(), lut_res)
                    }
                    ViewMode::Split => "SPLIT · LEFT ORIGINAL · RIGHT SOFT PROOF".to_string(),
                    ViewMode::Original => format!("ORIGINAL · {}", self.profile_note),
                    ViewMode::C => "CYAN PLATE · 100 % = BLACK".to_string(),
                    ViewMode::M => "MAGENTA PLATE · 100 % = BLACK".to_string(),
                    ViewMode::Y => "YELLOW PLATE · 100 % = BLACK".to_string(),
                    ViewMode::K => "BLACK PLATE · 100 % = BLACK".to_string(),
                    ViewMode::Gamut => {
                        "GAMUT WARNING · RED = NOTICEABLE DEVIATION (ΔEOK > 0.02)".to_string()
                    }
                    ViewMode::Tac => "TAC HEATMAP · BLUE = LOW · RED = HIGH INK".to_string(),
                };
                if self.view != ViewMode::Split && visible_rect.is_positive() {
                    chip(
                        &painter,
                        pos2(visible_rect.left() + 10.0, visible_rect.top() + 10.0),
                        &label,
                        Color32::from_black_alpha(185),
                        Color32::from_rgb(240, 244, 250),
                    );
                }

                for (i, pin) in self.pinned.iter().enumerate() {
                    let fx = (pin.px as f32 + 0.5) / img.width as f32;
                    let fy = (pin.py as f32 + 0.5) / img.height as f32;
                    let p = pos2(
                        image_rect.left() + fx * image_rect.width(),
                        image_rect.top() + fy * image_rect.height(),
                    );
                    if canvas_rect.contains(p) {
                        painter.circle_stroke(p, 8.0, Stroke::new(2.0_f32, Color32::from_black_alpha(210)));
                        painter.circle_filled(
                            p,
                            5.5,
                            Color32::from_rgb(
                                pin.source_srgb8[0],
                                pin.source_srgb8[1],
                                pin.source_srgb8[2],
                            ),
                        );
                        painter.circle_stroke(p, 5.5, Stroke::new(1.4_f32, Color32::WHITE));
                        let badge = pos2(p.x + 11.0, p.y - 11.0);
                        painter.circle_filled(badge, 7.5, ACCENT);
                        painter.text(
                            badge,
                            Align2::CENTER_CENTER,
                            format!("{}", i + 1),
                            FontId::monospace(9.0),
                            Color32::WHITE,
                        );
                    }
                }

                if let Some((px, py)) = self.hover_px {
                    let fx = (px as f32 + 0.5) / img.width as f32;
                    let fy = (py as f32 + 0.5) / img.height as f32;
                    let p = pos2(
                        image_rect.left() + fx * image_rect.width(),
                        image_rect.top() + fy * image_rect.height(),
                    );
                    if canvas_rect.contains(p) {
                        if self.picker_active {
                            painter.circle_stroke(
                                p,
                                10.0,
                                Stroke::new(1.6_f32, ACCENT),
                            );
                            painter.line_segment(
                                [pos2(p.x - 15.0, p.y), pos2(p.x - 6.0, p.y)],
                                Stroke::new(1.6_f32, Color32::WHITE),
                            );
                            painter.line_segment(
                                [pos2(p.x + 6.0, p.y), pos2(p.x + 15.0, p.y)],
                                Stroke::new(1.6_f32, Color32::WHITE),
                            );
                            painter.line_segment(
                                [pos2(p.x, p.y - 15.0), pos2(p.x, p.y - 6.0)],
                                Stroke::new(1.6_f32, Color32::WHITE),
                            );
                            painter.line_segment(
                                [pos2(p.x, p.y + 6.0), pos2(p.x, p.y + 15.0)],
                                Stroke::new(1.6_f32, Color32::WHITE),
                            );
                        }
                        painter.circle_filled(p, 5.0, Color32::from_black_alpha(180));
                        painter.circle_filled(p, 3.0, Color32::WHITE);
                    }
                }

                let zoom_suffix = if self.zoom > ZOOM_DETAIL_MIN {
                    format!(" · Zoom {:.0}% · Drag to pan", self.display_pct)
                } else {
                    String::new()
                };
                let foot = format!(
                    "{} × {} px · Source: {} · Output: {} · TAC max {:.0}% · Right-click: pin measurement point{}",
                    img.width,
                    img.height,
                    self.profile_note,
                    self.output_label(),
                    max_tac,
                    zoom_suffix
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
            ui.label(RichText::new("Color fidelity you can see.").size(28.0).strong().color(TEXT));
            ui.add_space(6.0);
            ui.label(
                RichText::new("Open an image or drop it here – ICC-based CMYK separation, OKLCh gamut mapping and selective color sliders.")
                    .size(13.0)
                    .color(MUTED),
            );
            ui.add_space(14.0);
            if ui.button(RichText::new("Open image").strong()).clicked() {
                self.open_image_dialog();
            }
            ui.add_space(6.0);
            if ui.button(RichText::new("Load sample image")).clicked() {
                if let Ok(img) = load_source_from_memory("Sample image", SAMPLE_PNG) {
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
                            ui.label(RichText::new("Exporting…").size(11.0).color(ACCENT_SOFT));
                        }
                        if let Some(img) = &self.image {
                            ui.label(
                                RichText::new(format!(
                                    "{} · {} × {} px{}",
                                    self.image_name,
                                    img.width,
                                    img.height,
                                    if img.was_16bit {
                                        " · 16-bit source"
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
        egui::Window::new("About Farbkonvertierer")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.label(RichText::new("Farbkonvertierer 0.6.0").strong().size(18.0).color(TEXT));
                ui.label(RichText::new("Color-faithful RGB → CMYK conversion in Rust").color(ACCENT_SOFT).size(12.0));
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Pipeline")
                        .strong()
                        .size(12.0)
                        .color(TEXT),
                );
                ui.label(
                    RichText::new("Source profile (exact matrix/TRC or ICC) → OKLab/OKLCh → hue-selective sliders → OKLCh Local-MINDE (CSS Color 4) → ICC B2A separation with BPC or colorimetric GCR optimization against the A2B tables → TAC limit and ink corrections → soft proof via A2B with black point compensation.")
                        .size(11.5)
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.label(RichText::new("Methods").strong().size(12.0).color(TEXT));
                ui.label(
                    RichText::new("• ICC-based separation with PSO Coated v3 (FOGRA51), PSO Uncoated v3 (FOGRA52) and eciCMYK v2 (FOGRA53/FOGRA59)\n• OKLCh Local-MINDE per CSS Color 4: chroma reduction until ΔEOK ≤ 0.02 while preserving hue and lightness\n• Colorimetric GCR optimization: K from a black generation curve, CMY solved by Gauss-Newton against the ICC forward model\n• Tetrahedral 3D LUT (65³, 16-bit nodes, integer 8-bit path) for real-time preview\n• Evaluation with CIEDE2000 and ΔEOK, TAC monitoring, ink plates and 16-bit CMYK TIFF with embedded ICC\n• Print-ready PDF/X-1a, PDF/X-3 and PDF/X-4 export with embedded output intent, TrimBox/BleedBox and selectable bleed")
                        .size(11.5)
                        .color(MUTED),
                );
                ui.add_space(8.0);
                ui.label(RichText::new("Profiles: ECI / Fogra (eci.org). Color management: moxcms (pure Rust).").size(10.5).color(DIM));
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

fn spot_chip(ui: &mut Ui, swatch_rgb: [u8; 3], label: &str, selected: bool) -> egui::Response {
    let text_width = (label.chars().count() as f32 * 6.6).clamp(24.0, 170.0);
    let desired = vec2(text_width + 34.0, 26.0);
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
        5.5,
        Color32::from_rgb(swatch_rgb[0], swatch_rgb[1], swatch_rgb[2]),
    );
    let visible: String = if label.chars().count() > 24 {
        label.chars().take(23).collect::<String>() + "…"
    } else {
        label.to_string()
    };
    p.text(
        pos2(rect.left() + 24.0, rect.center().y),
        Align2::LEFT_CENTER,
        visible,
        FontId::proportional(11.0),
        if selected { Color32::WHITE } else { TEXT },
    );
    resp
}

/// Two-row clickable ramp: original shades on top, spot-corrected shades below.
/// Returns the clicked lightness delta relative to the current anchor.
fn spot_gradient_ramp(ui: &mut Ui, spot: &SpotAdjust) -> Option<f32> {
    let width = ui.available_width().max(80.0);
    let row_h = 19.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h * 2.0 + 6.0), Sense::click());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 6.0, Color32::from_rgb(15, 20, 30));
    let top = Rect::from_min_max(
        pos2(rect.left() + 3.0, rect.top() + 3.0),
        pos2(rect.right() - 3.0, rect.top() + 3.0 + row_h),
    );
    let bottom = Rect::from_min_max(
        pos2(top.left(), top.bottom() + 3.0),
        pos2(top.right(), top.bottom() + 3.0 + row_h),
    );
    let segments = 40usize;
    let lr = spot.range_l.max(0.01);
    for i in 0..segments {
        let t0 = i as f32 / segments as f32;
        let t1 = (i + 1) as f32 / segments as f32;
        let shade = |t: f32| (spot.anchor_l + (t * 2.0 - 1.0) * lr).clamp(0.02, 0.99);
        let mid = (shade(t0) + shade(t1)) * 0.5;
        let source = Oklch {
            l: mid,
            c: spot.anchor_c,
            h: spot.anchor_h,
        };
        let x0 = egui::lerp(top.left()..=top.right(), t0);
        let x1 = egui::lerp(top.left()..=top.right(), t1);
        painter.rect_filled(
            Rect::from_min_max(pos2(x0, top.top()), pos2(x1, top.bottom())),
            0.0,
            oklch_color(source),
        );
        painter.rect_filled(
            Rect::from_min_max(pos2(x0, bottom.top()), pos2(x1, bottom.bottom())),
            0.0,
            oklch_color(spot.adjusted_lch(source)),
        );
    }
    let cx = top.center().x;
    painter.line_segment(
        [pos2(cx, top.top()), pos2(cx, bottom.bottom())],
        Stroke::new(1.0_f32, Color32::from_white_alpha(150)),
    );
    painter.text(
        pos2(top.left() + 4.0, top.top() + 2.0),
        Align2::LEFT_TOP,
        "Original",
        FontId::proportional(9.0),
        Color32::from_white_alpha(210),
    );
    painter.text(
        pos2(bottom.left() + 4.0, bottom.top() + 2.0),
        Align2::LEFT_TOP,
        "Spot corrected",
        FontId::proportional(9.0),
        Color32::from_white_alpha(210),
    );
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - top.left()) / top.width().max(1.0)).clamp(0.0, 1.0);
            return Some((t * 2.0 - 1.0) * lr);
        }
    }
    None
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

fn ink_channel_gradients() -> [Vec<Color32>; 4] {
    [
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
                .on_hover_text(format!("Reset to {default}{suffix}"))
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
    let _ = resp.on_hover_text("Drag to adjust · Double-click to reset");
    changed
}

// ---------------------------------------------------------------------------
// Additional preview views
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

/// Computes the new view center so that the image point under the
/// pointer stays at the same position while zooming.
fn anchored_zoom_center(
    center: [f32; 2],
    pointer_offset: Vec2,
    old_draw: Vec2,
    new_draw: Vec2,
) -> [f32; 2] {
    let nx = center[0] + pointer_offset.x / old_draw.x.max(1e-3);
    let ny = center[1] + pointer_offset.y / old_draw.y.max(1e-3);
    [
        nx - pointer_offset.x / new_draw.x.max(1e-3),
        ny - pointer_offset.y / new_draw.y.max(1e-3),
    ]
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
    .map_err(|e| anyhow::anyhow!("Could not start GUI: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_center_is_clamped_to_image_bounds() {
        let canvas = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
        let fit = vec2(600.0, 400.0);
        assert_eq!(
            App::clamp_view_center([0.9, 0.1], canvas, fit, 1.0),
            [0.5, 0.5]
        );
        let center = App::clamp_view_center([0.95, 0.05], canvas, fit, 2.0);
        let half_x = 1000.0 / (2.0 * 1200.0);
        let half_y = 600.0 / (2.0 * 800.0);
        assert!((center[0] - (1.0 - half_x)).abs() < 1e-6);
        assert!((center[1] - half_y).abs() < 1e-6);
        assert_eq!(
            App::clamp_view_center([0.2, 0.8], canvas, fit, 2.0),
            [half_x, 1.0 - half_y]
        );
    }

    #[test]
    fn anchored_zoom_keeps_pointer_target_fixed() {
        let center = [0.4, 0.6];
        let offset = vec2(120.0, -80.0);
        let old_draw = vec2(800.0, 600.0);
        let new_draw = vec2(1600.0, 1200.0);
        let next = anchored_zoom_center(center, offset, old_draw, new_draw);
        let nx = center[0] + offset.x / old_draw.x;
        let ny = center[1] + offset.y / old_draw.y;
        assert!(((nx - next[0]) * new_draw.x - offset.x).abs() < 1e-4);
        assert!(((ny - next[1]) * new_draw.y - offset.y).abs() < 1e-4);
    }
}
