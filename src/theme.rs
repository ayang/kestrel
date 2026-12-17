//! Visual design tokens and egui style application.

use eframe::egui::{
    self, Color32, CornerRadius, FontFamily, FontId, Shadow, Stroke, TextStyle, Visuals,
};
use std::sync::Arc;

use crate::config::Config;

pub const ACCENTS: [(&str, &str, u32); 6] = [
    ("amber", "Amber", 0xF6B45A),
    ("teal", "Teal", 0x5CE1C6),
    ("blue", "Blue", 0x72A7FF),
    ("rose", "Rose", 0xFF8FA3),
    ("violet", "Violet", 0xBD9BFF),
    ("lime", "Lime", 0xC5E86C),
];

pub fn semibold_family() -> FontFamily {
    FontFamily::Name(Arc::from("semibold"))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, semibold_family())
}

pub fn rgba(hex: u32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        ((hex >> 16) & 0xFF) as u8,
        ((hex >> 8) & 0xFF) as u8,
        (hex & 0xFF) as u8,
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(
        lerp(a.r(), b.r()),
        lerp(a.g(), b.g()),
        lerp(a.b(), b.b()),
        lerp(a.a(), b.a()),
    )
}

fn accent_hex(name: &str) -> u32 {
    ACCENTS
        .iter()
        .find(|(id, _, _)| *id == name)
        .map(|(_, _, hex)| *hex)
        .unwrap_or(0xF6B45A)
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub dark: bool,
    pub accent: Color32,
    pub accent_bright: Color32,
    pub accent_soft: Color32,
    pub accent_border: Color32,
    /// Panel background (may be translucent).
    pub panel: Color32,
    pub surface: Color32,
    pub surface_alt: Color32,
    pub raised: Color32,
    pub input_bg: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub hover: Color32,
    pub selection: Color32,
    pub selection_border: Color32,
    pub selected_text: Color32,
    pub on_accent: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub shadow: Shadow,
    pub card_shadow: Shadow,
}

fn relative_luminance(color: Color32) -> f32 {
    let linear = |value: u8| {
        let channel = value as f32 / 255.0;
        if channel <= 0.03928 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(color.r()) + 0.7152 * linear(color.g()) + 0.0722 * linear(color.b())
}

impl Theme {
    pub fn from_config(config: &Config) -> Self {
        let opacity = config.opacity.clamp(0.6, 1.0);
        let accent = Color32::from_rgb(
            ((accent_hex(&config.accent) >> 16) & 0xFF) as u8,
            ((accent_hex(&config.accent) >> 8) & 0xFF) as u8,
            (accent_hex(&config.accent) & 0xFF) as u8,
        );
        let on_accent = if relative_luminance(accent) > 0.34 {
            Color32::from_rgb(0x14, 0x18, 0x20)
        } else {
            Color32::WHITE
        };
        if config.dark_mode {
            let accent_bright = mix(accent, Color32::WHITE, 0.18);
            let text = Color32::from_rgb(0xF2, 0xF5, 0xF9);
            Self {
                dark: true,
                accent,
                accent_bright,
                accent_soft: Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    40,
                ),
                accent_border: Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    140,
                ),
                panel: rgba(0x14161C, opacity),
                surface: rgba(0x1B1E27, (opacity + 0.02).min(1.0)),
                surface_alt: rgba(0x20242F, (opacity + 0.02).min(1.0)),
                raised: rgba(0x262B38, 0.92),
                input_bg: rgba(0x0F1116, 0.55),
                border: rgba(0x2E3443, 0.95),
                border_strong: rgba(0x414A5E, 1.0),
                text,
                muted: Color32::from_rgb(0x9B, 0xA4, 0xB5),
                faint: Color32::from_rgb(0x68, 0x70, 0x81),
                hover: rgba(0x2A3040, 0.78),
                selection: Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 26),
                selection_border: Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    125,
                ),
                selected_text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                on_accent,
                success: Color32::from_rgb(0x62, 0xD2, 0x9B),
                warning: Color32::from_rgb(0xF2, 0xC0, 0x6B),
                danger: Color32::from_rgb(0xFF, 0x7A, 0x7A),
                shadow: Shadow {
                    offset: [0, 10],
                    blur: 32,
                    spread: 0,
                    color: Color32::from_black_alpha(110),
                },
                card_shadow: Shadow {
                    offset: [0, 2],
                    blur: 10,
                    spread: 0,
                    color: Color32::from_black_alpha(36),
                },
            }
        } else {
            let accent_light = mix(accent, Color32::from_rgb(0x16, 0x22, 0x3A), 0.38);
            let text = Color32::from_rgb(0x1B, 0x24, 0x33);
            Self {
                dark: false,
                accent,
                accent_bright: accent_light,
                accent_soft: Color32::from_rgba_unmultiplied(
                    accent.r(),
                    accent.g(),
                    accent.b(),
                    36,
                ),
                accent_border: Color32::from_rgba_unmultiplied(
                    accent_light.r(),
                    accent_light.g(),
                    accent_light.b(),
                    150,
                ),
                panel: rgba(0xF3F5F9, opacity),
                surface: rgba(0xFFFFFF, (opacity + 0.04).min(1.0)),
                surface_alt: rgba(0xF0F3F8, (opacity + 0.03).min(1.0)),
                raised: rgba(0xE7ECF4, 0.96),
                input_bg: rgba(0xFFFFFF, 0.92),
                border: rgba(0xDCE3EE, 0.98),
                border_strong: rgba(0xC1CCDC, 1.0),
                text,
                muted: Color32::from_rgb(0x5B, 0x67, 0x7A),
                faint: Color32::from_rgb(0x8B, 0x96, 0xA8),
                hover: rgba(0xE8EEF7, 0.90),
                selection: Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 38),
                selection_border: Color32::from_rgba_unmultiplied(
                    accent_light.r(),
                    accent_light.g(),
                    accent_light.b(),
                    150,
                ),
                selected_text: Color32::from_rgb(0x13, 0x1B, 0x2B),
                on_accent,
                success: Color32::from_rgb(0x15, 0x80, 0x3D),
                warning: Color32::from_rgb(0xB4, 0x53, 0x09),
                danger: Color32::from_rgb(0xDC, 0x26, 0x26),
                shadow: Shadow {
                    offset: [0, 12],
                    blur: 36,
                    spread: 0,
                    color: Color32::from_rgba_unmultiplied(0x0F, 0x17, 0x2A, 42),
                },
                card_shadow: Shadow {
                    offset: [0, 2],
                    blur: 10,
                    spread: 0,
                    color: Color32::from_rgba_unmultiplied(0x0F, 0x17, 0x2A, 20),
                },
            }
        }
    }

    /// Install the visual theme and typography into the egui context.
    pub fn apply(&self, ctx: &egui::Context) {
        let mut style = (*ctx.style()).clone();
        style.visuals = self.visuals();
        style.text_styles.insert(TextStyle::Heading, bold(22.0));
        style
            .text_styles
            .insert(TextStyle::Body, FontId::proportional(14.0));
        style.text_styles.insert(TextStyle::Button, bold(13.5));
        style
            .text_styles
            .insert(TextStyle::Small, FontId::proportional(11.5));
        style
            .text_styles
            .insert(TextStyle::Monospace, FontId::monospace(12.0));
        style.spacing.item_spacing = egui::vec2(10.0, 7.0);
        style.spacing.button_padding = egui::vec2(14.0, 8.0);
        style.spacing.interact_size = egui::vec2(36.0, 34.0);
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        style.spacing.menu_margin = egui::Margin::same(10);
        style.spacing.window_margin = egui::Margin::same(12);
        style.animation_time = 0.10;
        ctx.set_style(style);
    }

    fn visuals(&self) -> Visuals {
        let mut visuals = if self.dark {
            Visuals::dark()
        } else {
            Visuals::light()
        };
        visuals.dark_mode = self.dark;
        visuals.override_text_color = Some(self.text);
        visuals.panel_fill = Color32::TRANSPARENT;
        visuals.window_fill = self.surface_alt;
        visuals.window_stroke = Stroke::new(1.0_f32, self.border);
        visuals.window_corner_radius = CornerRadius::same(14);
        visuals.window_shadow = self.shadow;
        visuals.menu_corner_radius = CornerRadius::same(10);
        visuals.popup_shadow = self.shadow;
        visuals.faint_bg_color = self.surface;
        visuals.extreme_bg_color = self.input_bg;
        visuals.code_bg_color = self.surface_alt;
        visuals.hyperlink_color = self.accent_bright;
        visuals.warn_fg_color = self.warning;
        visuals.error_fg_color = self.danger;
        visuals.selection.bg_fill = self.accent_soft;
        visuals.selection.stroke = Stroke::new(1.0_f32, self.accent_border);
        visuals.slider_trailing_fill = true;
        visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, self.text);
        visuals.widgets.noninteractive.bg_fill = self.surface;
        visuals.widgets.noninteractive.weak_bg_fill = self.surface;
        visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, self.border);
        visuals.widgets.noninteractive.corner_radius = CornerRadius::same(10);
        let set_widget =
            |widget: &mut egui::style::WidgetVisuals, bg: Color32, stroke: Color32, fg: Color32| {
                widget.bg_fill = bg;
                widget.weak_bg_fill = bg;
                widget.bg_stroke = Stroke::new(1.0_f32, stroke);
                widget.fg_stroke = Stroke::new(1.0_f32, fg);
                widget.corner_radius = CornerRadius::same(9);
                widget.expansion = 0.0;
            };
        set_widget(
            &mut visuals.widgets.inactive,
            self.raised,
            self.border,
            self.text,
        );
        set_widget(
            &mut visuals.widgets.hovered,
            self.hover,
            self.border_strong,
            self.text,
        );
        set_widget(
            &mut visuals.widgets.active,
            self.accent_soft,
            self.accent_border,
            self.text,
        );
        set_widget(
            &mut visuals.widgets.open,
            self.surface_alt,
            self.border_strong,
            self.text,
        );
        visuals
    }
}

/// A stable identifier for the accent palette, validated against [`ACCENTS`].
pub fn accent_name(name: &str) -> &str {
    ACCENTS
        .iter()
        .find(|(id, _, _)| *id == name)
        .map(|(id, _, _)| *id)
        .unwrap_or("amber")
}
