use crate::service::ServiceStatus;
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use egui_phosphor::Variant;

const APP_ICON_PNG: &[u8] = include_bytes!("../../ic_app.png");

// Refined Obsidian / Zinc Dark Palette
pub const BG_CANVAS: Color32 = Color32::from_rgb(11, 13, 18);
pub const BG_CHROME: Color32 = Color32::from_rgb(15, 18, 25);
pub const BG_SURFACE: Color32 = Color32::from_rgb(20, 24, 34);
pub const BG_SURFACE_ELEVATED: Color32 = Color32::from_rgb(26, 31, 44);
pub const BG_INSET: Color32 = Color32::from_rgb(12, 15, 22);

pub const BORDER_HAIRLINE: Color32 = Color32::from_rgb(35, 42, 58);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(52, 62, 84);

pub const ACCENT_PRIMARY: Color32 = Color32::from_rgb(59, 130, 246);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(16, 185, 129);
pub const ACCENT_TEAL: Color32 = Color32::from_rgb(20, 184, 166);
pub const ACCENT_PINK: Color32 = Color32::from_rgb(236, 72, 153);
pub const ACCENT_AMBER: Color32 = Color32::from_rgb(245, 158, 11);
pub const ACCENT_ROSE: Color32 = Color32::from_rgb(239, 68, 68);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(238, 242, 249);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(163, 175, 196);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(107, 119, 142);

pub fn install_fonts_and_theme(ctx: &egui::Context) {
    // Install Phosphor vector icon font into Proportional & Monospace fallbacks
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, Variant::Regular);
    if let Some(mono) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
        mono.push("phosphor".to_owned());
    }
    ctx.set_fonts(fonts);

    let mut visuals = egui::Visuals::dark();
    visuals.dark_mode = true;
    visuals.panel_fill = BG_CANVAS;
    visuals.window_fill = BG_SURFACE;
    visuals.extreme_bg_color = BG_INSET;
    visuals.faint_bg_color = Color32::from_rgb(17, 21, 30);
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(59, 130, 246, 60);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_PRIMARY);

    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.weak_bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER_HAIRLINE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = BG_SURFACE_ELEVATED;
    visuals.widgets.inactive.weak_bg_fill = BG_SURFACE_ELEVATED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_HAIRLINE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(33, 40, 56);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(33, 40, 56);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = Color32::from_rgb(40, 49, 68);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT_PRIMARY);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = BG_SURFACE_ELEVATED;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, ACCENT_PRIMARY);
    visuals.widgets.open.corner_radius = CornerRadius::same(6);

    visuals.window_stroke = Stroke::new(1.0_f32, BORDER_HAIRLINE);
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.menu_corner_radius = CornerRadius::same(6);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = Vec2::new(6.0, 6.0);
    style.spacing.button_padding = Vec2::new(9.0, 4.5);
    style.spacing.interact_size.y = 26.0;
    style.spacing.combo_height = 220.0;
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = true;
    ctx.set_style(style);
}

pub fn tint(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

pub fn status_color(status: &ServiceStatus) -> Color32 {
    match status {
        ServiceStatus::Running { .. } => ACCENT_EMERALD,
        ServiceStatus::Starting
        | ServiceStatus::Initializing
        | ServiceStatus::Stopping => ACCENT_AMBER,
        ServiceStatus::Error(_) => ACCENT_ROSE,
        ServiceStatus::Stopped => TEXT_MUTED,
    }
}

/// Load `ic_app.png` as an egui TextureHandle for rendering as the top-bar app logo.
pub fn load_app_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?;
    let resized = img
        .resize_exact(96, 96, image::imageops::FilterType::Lanczos3)
        .to_rgba8();
    let size = [resized.width() as usize, resized.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, resized.as_raw());
    Some(ctx.load_texture("devtools_app_logo", color_image, egui::TextureOptions::LINEAR))
}

/// Crisp painted anti-aliased status dot with optional soft glow halo.
pub fn status_dot(ui: &mut egui::Ui, color: Color32, glow: bool) {
    let size = Vec2::splat(10.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let center = rect.center();
    let p = ui.painter();
    if glow {
        p.circle_filled(center, 4.8, tint(color, 55));
    }
    p.circle_filled(center, 3.0, color);
}

/// Compact pill badge with soft tinted fill & subtle border.
pub fn pill(ui: &mut egui::Ui, icon: Option<&str>, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(tint(color, 22))
        .stroke(Stroke::new(1.0_f32, tint(color, 60)))
        .corner_radius(CornerRadius::same(99))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if let Some(ic) = icon {
                    ui.label(RichText::new(ic).size(11.0).color(color));
                }
                ui.label(RichText::new(text).size(11.0).strong().color(color));
            });
        });
}

/// Compact 26x26 square vector icon button with tooltip.
pub fn icon_button(
    ui: &mut egui::Ui,
    icon: &str,
    tooltip: &str,
    color: Color32,
    enabled: bool,
) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(icon)
            .size(14.0)
            .color(if enabled { color } else { TEXT_MUTED }),
    )
    .min_size(Vec2::splat(26.0))
    .fill(BG_SURFACE_ELEVATED)
    .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
    .corner_radius(CornerRadius::same(6));

    ui.add_enabled(enabled, btn).on_hover_text(tooltip)
}

/// Compact solid accent button with icon + label.
pub fn primary_button(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    fill: Color32,
    enabled: bool,
) -> egui::Response {
    let text = format!("{}  {}", icon, label);
    let btn = egui::Button::new(
        RichText::new(text)
            .size(12.0)
            .strong()
            .color(if enabled { Color32::WHITE } else { TEXT_MUTED }),
    )
    .min_size(Vec2::new(0.0, 26.0))
    .fill(if enabled { fill } else { BG_SURFACE_ELEVATED })
    .stroke(Stroke::new(
        1.0_f32,
        if enabled {
            tint(Color32::WHITE, 30)
        } else {
            BORDER_HAIRLINE
        },
    ))
    .corner_radius(CornerRadius::same(6));

    ui.add_enabled(enabled, btn)
}

/// Subtle outlined action button with icon + label.
pub fn ghost_button(
    ui: &mut egui::Ui,
    icon: &str,
    label: &str,
    accent: Color32,
    enabled: bool,
) -> egui::Response {
    let text = format!("{}  {}", icon, label);
    let btn = egui::Button::new(
        RichText::new(text)
            .size(12.0)
            .color(if enabled { accent } else { TEXT_MUTED }),
    )
    .min_size(Vec2::new(0.0, 26.0))
    .fill(BG_SURFACE_ELEVATED)
    .stroke(Stroke::new(1.0_f32, BORDER_HAIRLINE))
    .corner_radius(CornerRadius::same(6));

    ui.add_enabled(enabled, btn)
}

/// Clean card container with hairline border and compact padding.
pub fn card_frame(stroke_color: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(BG_SURFACE)
        .corner_radius(CornerRadius::same(8))
        .stroke(Stroke::new(1.0_f32, stroke_color))
        .inner_margin(Margin::same(12))
}

/// Section header with Phosphor icon + clean title.
pub fn section_header(ui: &mut egui::Ui, icon: &str, title: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(RichText::new(icon).size(14.0).color(ACCENT_PRIMARY));
        ui.label(RichText::new(title).size(13.0).strong().color(TEXT_PRIMARY));
    });
}

/// Load `ic_app.png` as the Windows window & taskbar icon (64x64 RGBA).
pub fn load_window_icon() -> egui::IconData {
    if let Ok(img) = image::load_from_memory(APP_ICON_PNG) {
        let resized = img
            .resize_exact(64, 64, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        return egui::IconData {
            width: resized.width(),
            height: resized.height(),
            rgba: resized.into_raw(),
        };
    }

    // Safe fallback if decoding ever fails
    egui::IconData {
        rgba: vec![59, 130, 246, 255].repeat(32 * 32),
        width: 32,
        height: 32,
    }
}
