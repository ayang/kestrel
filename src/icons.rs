//! Small vector icons painted directly with egui shapes.
//!
//! Avoiding an icon font keeps the binary self-contained and makes every glyph
//! crisp at any DPI. Icons are simple geometric marks, not copied artwork.

use eframe::egui::{
    Align2, Color32, CornerRadius, IconData, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2,
};

use crate::model::ItemKind;
use crate::theme::{self, bold, Theme};

fn kind_hex(kind: ItemKind) -> u32 {
    match kind {
        ItemKind::Application => 0xF6B45A,
        ItemKind::File => 0x7DA8FF,
        ItemKind::Folder => 0x5FB2F2,
        ItemKind::Calculation => 0x5CE1C6,
        ItemKind::WebSearch => 0xBD9BFF,
        ItemKind::Clipboard => 0xFF8FA3,
        ItemKind::Snippet => 0xC5E86C,
        ItemKind::Extension => 0xF6B45A,
        ItemKind::Command => 0x9BA6BC,
        ItemKind::Setting => 0x9BA6BC,
        ItemKind::History => 0x7DA8FF,
        ItemKind::Info => 0x7DA8FF,
        ItemKind::Error => 0xFF7A7A,
    }
}

fn kind_base_color(kind: ItemKind, theme: &Theme) -> Color32 {
    if kind == ItemKind::Application || kind == ItemKind::Extension {
        theme.accent
    } else {
        theme::rgba(kind_hex(kind), 1.0)
    }
}

/// Paint a rounded kind tile and its geometric glyph inside `rect`.
pub fn paint_kind_tile(
    painter: &Painter,
    rect: Rect,
    kind: ItemKind,
    theme: &Theme,
    selected: bool,
) {
    let base = kind_base_color(kind, theme);
    let fill = Color32::from_rgba_unmultiplied(
        base.r(),
        base.g(),
        base.b(),
        if theme.dark {
            if selected {
                48
            } else {
                34
            }
        } else if selected {
            46
        } else {
            32
        },
    );
    let border = if selected {
        Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 175)
    } else {
        Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 105)
    };
    let ink = if theme.dark {
        theme::mix(base, Color32::WHITE, 0.45)
    } else {
        theme::mix(base, Color32::from_rgb(0x15, 0x18, 0x1E), 0.42)
    };
    painter.rect_filled(rect, CornerRadius::same(11), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(11),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    let center = rect.center();
    let size = rect.width().min(rect.height());
    let stroke = Stroke::new((size * 0.055).clamp(1.3, 2.0), ink);
    paint_glyph(painter, center, size * 0.28, kind, ink, stroke);
}

fn paint_glyph(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    kind: ItemKind,
    ink: Color32,
    stroke: Stroke,
) {
    match kind {
        ItemKind::Application => {
            let cell = radius * 0.52;
            let gap = radius * 0.28;
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let c = center + Vec2::new(sx * (cell + gap) * 0.5, sy * (cell + gap) * 0.5);
                let r = Rect::from_center_size(c, Vec2::splat(cell));
                painter.rect_filled(r, CornerRadius::same(2), ink);
            }
        }
        ItemKind::File => {
            let w = radius * 0.74;
            let h = radius;
            let fold = radius * 0.38;
            let top_left = center + Vec2::new(-w, -h);
            let top_right = center + Vec2::new(w - fold, -h);
            let fold_bottom = center + Vec2::new(w, -h + fold);
            let bottom_left = center + Vec2::new(-w, h);
            let bottom_right = center + Vec2::new(w, h);
            let points = vec![
                top_left,
                top_right,
                center + Vec2::new(w, -h + fold),
                bottom_right,
                bottom_left,
            ];
            painter.add(Shape::closed_line(points, stroke));
            painter.line_segment([top_right, center + Vec2::new(w - fold, -h + fold)], stroke);
            painter.line_segment(
                [center + Vec2::new(w - fold, -h + fold), fold_bottom],
                stroke,
            );
            painter.line_segment(
                [
                    center + Vec2::new(-w * 0.48, -h * 0.05),
                    center + Vec2::new(w * 0.55, -h * 0.05),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    center + Vec2::new(-w * 0.48, h * 0.32),
                    center + Vec2::new(w * 0.55, h * 0.32),
                ],
                stroke,
            );
        }
        ItemKind::Folder => {
            let w = radius;
            let h = radius * 0.72;
            let points = vec![
                center + Vec2::new(-w, -h * 0.85),
                center + Vec2::new(-w * 0.18, -h * 0.85),
                center + Vec2::new(w * 0.02, -h * 0.45),
                center + Vec2::new(w, -h * 0.45),
                center + Vec2::new(w, h),
                center + Vec2::new(-w, h),
            ];
            painter.add(Shape::closed_line(points, stroke));
        }
        ItemKind::Calculation => {
            painter.text(
                center + Vec2::new(0.0, -1.0),
                Align2::CENTER_CENTER,
                "=",
                bold(radius * 2.0),
                ink,
            );
        }
        ItemKind::WebSearch => {
            painter.circle_stroke(center, radius * 0.92, stroke);
            painter.line_segment(
                [
                    center + Vec2::new(-radius * 0.92, 0.0),
                    center + Vec2::new(radius * 0.92, 0.0),
                ],
                stroke,
            );
            painter.add(Shape::ellipse_stroke(
                center,
                Vec2::new(radius * 0.45, radius * 0.92),
                stroke,
            ));
        }
        ItemKind::Clipboard => {
            let w = radius * 0.78;
            let h = radius;
            let board =
                Rect::from_center_size(center + Vec2::new(0.0, 2.0), Vec2::new(w * 2.0, h * 1.8));
            painter.rect_stroke(board, CornerRadius::same(3), stroke, StrokeKind::Inside);
            let clip = Rect::from_center_size(
                center + Vec2::new(0.0, -h + 2.0),
                Vec2::new(w * 1.15, h * 0.5),
            );
            painter.rect_filled(clip, CornerRadius::same(2), ink);
            for index in 0..2 {
                let y = center.y + radius * (0.12 + index as f32 * 0.38);
                painter.line_segment(
                    [
                        Pos2::new(center.x - w * 0.55, y),
                        Pos2::new(center.x + w * 0.55, y),
                    ],
                    Stroke::new(stroke.width * 0.85, ink),
                );
            }
        }
        ItemKind::Snippet => {
            painter.text(
                center + Vec2::new(0.0, -1.0),
                Align2::CENTER_CENTER,
                "{}",
                bold(radius * 2.0),
                ink,
            );
        }
        ItemKind::Extension => {
            let outer = radius * 1.08;
            let inner = radius * 0.34;
            let points = vec![
                center + Vec2::new(0.0, -outer),
                center + Vec2::new(inner, -inner),
                center + Vec2::new(outer, 0.0),
                center + Vec2::new(inner, inner),
                center + Vec2::new(0.0, outer),
                center + Vec2::new(-inner, inner),
                center + Vec2::new(-outer, 0.0),
                center + Vec2::new(-inner, -inner),
            ];
            painter.add(Shape::closed_line(points, stroke));
            painter.circle_filled(center, radius * 0.16, ink);
        }
        ItemKind::Command => {
            let w = radius * 1.05;
            let h = radius * 0.82;
            let bounds = Rect::from_center_size(center, Vec2::new(w * 2.0, h * 2.0));
            painter.rect_stroke(bounds, CornerRadius::same(3), stroke, StrokeKind::Inside);
            painter.line(
                vec![
                    center + Vec2::new(-w * 0.52, -h * 0.36),
                    center + Vec2::new(-w * 0.18, 0.0),
                    center + Vec2::new(-w * 0.52, h * 0.36),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    center + Vec2::new(w * 0.05, h * 0.36),
                    center + Vec2::new(w * 0.55, h * 0.36),
                ],
                stroke,
            );
        }
        ItemKind::Setting => {
            let outer = radius * 0.7;
            painter.circle_stroke(center, outer, stroke);
            painter.circle_stroke(center, radius * 0.24, stroke);
            for index in 0..8 {
                let angle = index as f32 * std::f32::consts::TAU / 8.0;
                let dir = Vec2::new(angle.cos(), angle.sin());
                painter.line_segment(
                    [center + dir * (outer + 1.0), center + dir * radius],
                    stroke,
                );
            }
        }
        ItemKind::History => {
            painter.circle_stroke(center, radius * 0.92, stroke);
            let c = center;
            painter.line(
                vec![
                    c + Vec2::new(0.0, -radius * 0.58),
                    c,
                    c + Vec2::new(radius * 0.42, radius * 0.28),
                ],
                stroke,
            );
        }
        ItemKind::Info => {
            painter.circle_stroke(center, radius * 0.92, stroke);
            painter.circle_filled(
                center + Vec2::new(0.0, -radius * 0.42),
                stroke.width * 0.85,
                ink,
            );
            painter.line_segment(
                [
                    center + Vec2::new(0.0, -radius * 0.08),
                    center + Vec2::new(0.0, radius * 0.5),
                ],
                stroke,
            );
        }
        ItemKind::Error => {
            let points = vec![
                center + Vec2::new(0.0, -radius),
                center + Vec2::new(radius, radius * 0.85),
                center + Vec2::new(-radius, radius * 0.85),
            ];
            painter.add(Shape::closed_line(points, stroke));
            painter.line_segment(
                [
                    center + Vec2::new(0.0, -radius * 0.42),
                    center + Vec2::new(0.0, radius * 0.18),
                ],
                stroke,
            );
            painter.circle_filled(
                center + Vec2::new(0.0, radius * 0.52),
                stroke.width * 0.85,
                ink,
            );
        }
    }
}

/// Magnifying-glass icon for the search field.
pub fn paint_search(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let stroke = Stroke::new(1.8_f32, color);
    painter.circle_stroke(center + Vec2::new(-1.5, -1.5), radius * 0.62, stroke);
    painter.line_segment(
        [
            center + Vec2::new(radius * 0.20, radius * 0.20),
            center + Vec2::new(radius * 0.78, radius * 0.78),
        ],
        stroke,
    );
}

/// Two sliders used as a compact settings affordance.
pub fn paint_settings(painter: &Painter, center: Pos2, radius: f32, color: Color32) {
    let stroke = Stroke::new((radius * 0.24).clamp(1.2, 1.8), color);
    for (offset, knob) in [(-0.42, 0.38), (0.42, -0.34)] {
        let y = center.y + radius * offset;
        painter.line_segment(
            [
                Pos2::new(center.x - radius, y),
                Pos2::new(center.x + radius, y),
            ],
            stroke,
        );
        let knob_pos = Pos2::new(center.x + radius * knob, y);
        painter.circle_filled(knob_pos, radius * 0.24 + 0.7, color);
    }
}

/// The Kestrel brand mark: a rounded accent tile with a dark `K`.
pub fn paint_brand_mark(painter: &Painter, rect: Rect, theme: &Theme) {
    painter.rect_filled(rect, CornerRadius::same(12), theme.accent);
    painter.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, theme::mix(theme.accent, Color32::WHITE, 0.25)),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center() + Vec2::new(0.0, -0.5),
        Align2::CENTER_CENTER,
        "K",
        bold(rect.height() * 0.58),
        theme.on_accent,
    );
}

/// A small circular activity indicator. `phase` should advance over time.
pub fn paint_spinner(painter: &Painter, center: Pos2, radius: f32, phase: f32, color: Color32) {
    let dots = 8;
    for index in 0..dots {
        let angle =
            index as f32 * std::f32::consts::TAU / dots as f32 + phase * std::f32::consts::TAU;
        let pos = center + Vec2::new(angle.cos(), angle.sin()) * radius;
        let fade = ((index as f32 + phase * dots as f32 * 0.4).sin() * 0.5 + 0.5).clamp(0.15, 1.0);
        let alpha = (fade * color.a() as f32) as u8;
        painter.circle_filled(
            pos,
            (radius * 0.22).max(1.0),
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha),
        );
    }
}

/// A subtle vertical three-dot menu affordance.
pub fn paint_dots(painter: &Painter, center: Pos2, color: Color32) {
    for offset in [-5.0, 0.0, 5.0] {
        painter.circle_filled(center + Vec2::new(0.0, offset), 1.5, color);
    }
}

/// Draw a soft horizontal hairline that fades toward the edges.
pub fn paint_hairline(painter: &Painter, rect: Rect, color: Color32) {
    let left = rect.left_center();
    let right = rect.right_center();
    let mid = rect.center();
    let edge = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), color.a() / 3);
    painter.line_segment([left, mid], Stroke::new(1.0_f32, edge));
    painter.line_segment([mid, right], Stroke::new(1.0_f32, edge));
}

fn inside_rounded_square(x: f32, y: f32, size: f32, radius: f32) -> bool {
    if x < 0.0 || y < 0.0 || x > size || y > size {
        return false;
    }
    let dx = (x - size * 0.5).abs() - (size * 0.5 - radius);
    let dy = (y - size * 0.5).abs() - (size * 0.5 - radius);
    if dx <= 0.0 || dy <= 0.0 {
        true
    } else {
        dx * dx + dy * dy <= radius * radius
    }
}

fn distance_to_segment(x: f32, y: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let vx = bx - ax;
    let vy = by - ay;
    let length_squared = vx * vx + vy * vy;
    if length_squared <= f32::EPSILON {
        return ((x - ax).powi(2) + (y - ay).powi(2)).sqrt();
    }
    let t = (((x - ax) * vx + (y - ay) * vy) / length_squared).clamp(0.0, 1.0);
    let px = ax + t * vx;
    let py = ay + t * vy;
    ((x - px).powi(2) + (y - py).powi(2)).sqrt()
}

fn in_brand_k(x: f32, y: f32, size: f32) -> bool {
    let scale = size / 256.0;
    let half_width = 13.0 * scale;
    let segments = [
        (92.0 * scale, 62.0 * scale, 92.0 * scale, 194.0 * scale),
        (100.0 * scale, 128.0 * scale, 166.0 * scale, 60.0 * scale),
        (100.0 * scale, 128.0 * scale, 172.0 * scale, 196.0 * scale),
    ];
    segments
        .iter()
        .any(|&(ax, ay, bx, by)| distance_to_segment(x, y, ax, ay, bx, by) <= half_width)
}

fn mix_rgb(a: [u8; 3], b: [u8; 3], amount: f32) -> [u8; 3] {
    let amount = amount.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * amount).round() as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * amount).round() as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * amount).round() as u8,
    ]
}

/// Build the application/window icon as an anti-aliased RGBA bitmap. The mark
/// is an original amber rounded square with a dark geometric "K"; it does not
/// depend on a font renderer or on external assets.
pub fn app_icon() -> IconData {
    app_icon_sized(256)
}

/// Build the application mark at an explicit square size. Small sizes are used
/// for panel tray icons, where a downscaled 256px bitmap would look soft.
pub fn app_icon_sized(size: u32) -> IconData {
    let size_px = size.max(1);
    const SAMPLES: u32 = 4;
    let size = size_px as f32;
    let radius = size * 22.0 / 256.0;
    let top = [252u8, 195, 113];
    let bottom = [230u8, 155, 68];
    let ink = [27u8, 21, 10];
    let mut rgba = Vec::with_capacity((size_px * size_px * 4) as usize);
    for y in 0..size_px {
        for x in 0..size_px {
            let mut covered = 0u32;
            let mut foreground = 0u32;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let px = x as f32 + (sx as f32 + 0.5) / SAMPLES as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / SAMPLES as f32;
                    if inside_rounded_square(px, py, size, radius) {
                        covered += 1;
                        if in_brand_k(px, py, size) {
                            foreground += 1;
                        }
                    }
                }
            }
            if covered == 0 {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
                continue;
            }
            let gradient = (x as f32 / size * 0.55 + y as f32 / size * 0.45).clamp(0.0, 1.0);
            let base = mix_rgb(top, bottom, gradient);
            let ratio = foreground as f32 / covered as f32;
            let color = mix_rgb(base, ink, ratio);
            let alpha = ((covered as f32 / (SAMPLES * SAMPLES) as f32) * 255.0).round() as u8;
            rgba.extend_from_slice(&[color[0], color[1], color[2], alpha]);
        }
    }
    IconData {
        rgba,
        width: size_px,
        height: size_px,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_icon_is_an_anti_aliased_rgba_mark() {
        let icon = app_icon();
        assert_eq!(icon.width, 256);
        assert_eq!(icon.height, 256);
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
        let pixel = |x: usize, y: usize| {
            let index = (y * 256 + x) * 4;
            [
                icon.rgba[index],
                icon.rgba[index + 1],
                icon.rgba[index + 2],
                icon.rgba[index + 3],
            ]
        };
        assert_eq!(pixel(0, 0)[3], 0, "rounded corners should stay transparent");
        let vertical_bar = pixel(92, 128);
        assert_eq!(vertical_bar[3], 255);
        assert!(
            vertical_bar[0] < 80 && vertical_bar[1] < 80,
            "the K mark should be dark, got {vertical_bar:?}"
        );
    }

    #[test]
    fn icon_can_be_rendered_at_panel_sizes() {
        for size in [16, 22, 32] {
            let icon = app_icon_sized(size);
            assert_eq!(icon.width, size);
            assert_eq!(icon.height, size);
            assert_eq!(icon.rgba.len(), (size * size * 4) as usize);
            assert!(icon.rgba.chunks_exact(4).any(|pixel| pixel[3] == 255));
        }
    }
}
