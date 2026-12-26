//! The painted lake behind everything, and the ring above it.
//!
//! The pictures come from `tools/paint_scene.py`. One shows the valley at
//! dusk, the other only the ring's light, which is added on top.

use std::f32::consts::TAU;

use eframe::egui::{
    Color32, ColorImage, Context, Painter, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Vec2,
    epaint::PathStroke, pos2,
};

use crate::theme::{DEEP, GOLD, HAZE, SCARLET};

/// Where the light comes from, as a share of the picture's size.
const FOCUS: Vec2 = Vec2::new(0.36, 0.36);

/// The glow of gold. Gold itself looks green over the teal sky.
const AMBER: Color32 = Color32::from_rgb(0xF2, 0x9C, 0x3E);

pub struct Scene {
    dusk: TextureHandle,
    light: TextureHandle,
}

impl Scene {
    pub fn load(ctx: &Context) -> Self {
        let load = |name: &str, bytes: &[u8], to_color: fn([u8; 3]) -> Color32| {
            let picture = image::load_from_memory_with_format(bytes, image::ImageFormat::Jpeg)
                .expect("the bundled picture is a valid JPEG")
                .into_rgb8();
            let size = [picture.width() as usize, picture.height() as usize];
            let pixels = picture.pixels().map(|pixel| to_color(pixel.0)).collect();
            ctx.load_texture(name, ColorImage::new(size, pixels), TextureOptions::LINEAR)
        };
        Self {
            dusk: load(
                "dusk",
                include_bytes!("../assets/scene-dusk.jpg"),
                |[r, g, b]| Color32::from_rgb(r, g, b),
            ),
            light: load(
                "light",
                include_bytes!("../assets/scene-light.jpg"),
                |[r, g, b]| added(r, g, b),
            ),
        }
    }

    /// Fills `area`, with the light's source at `focus`. `brightness` goes
    /// from 0 to 1.
    pub fn paint(&self, painter: &Painter, area: Rect, focus: Pos2, brightness: f32) {
        let picture = self.dusk.resolution_vec2();
        let before = (focus - area.min) / FOCUS;
        let after = (area.max - focus) / (Vec2::splat(1.0) - FOCUS);
        let scale = (before.max(after) / picture).max_elem();
        let size = picture * scale;
        let target = Rect::from_min_size(focus - size * FOCUS, size);
        let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        let painter = painter.with_clip_rect(area);
        painter.image(self.dusk.id(), target, whole, Color32::WHITE);
        let tint = Color32::from_gray(scaled(255, brightness));
        painter.image(self.light.id(), target, whole, tint);
    }
}

/// A colour that is added to what is behind it, like light.
fn added(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgba_premultiplied(r, g, b, 0)
}

fn glow(color: Color32, strength: f32) -> Color32 {
    let part = |value: u8| scaled(value, strength);
    added(part(color.r()), part(color.g()), part(color.b()))
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a share of a u8 fits into a u8"
)]
fn scaled(value: u8, share: f32) -> u8 {
    (f32::from(value) * share.clamp(0.0, 1.0)) as u8
}

/// One piece of the ring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece {
    Unknown,
    Missing,
    Warning,
    Ready,
}

impl Piece {
    pub fn color(self) -> Color32 {
        match self {
            Self::Unknown => HAZE.gamma_multiply(0.6),
            Self::Missing => SCARLET,
            Self::Warning | Self::Ready => GOLD,
        }
    }
}

/// Widths of the strokes that add up to a soft glow.
fn halos() -> impl Iterator<Item = f32> {
    (1_u8..=16).map(|step| 5.0 + f32::from(step) * 2.6)
}

fn arc(center: Pos2, radius: f32, from: f32, to: f32) -> Vec<Pos2> {
    let count = 64;
    (0..=count)
        .map(|i| center + Vec2::angled(from + (to - from) * i as f32 / count as f32) * radius)
        .collect()
}

/// A broken ring whose pieces stand for the parts of the setup. Missing pieces
/// hang outside; the ring closes and shines as `mended` goes from 0 to 1.
pub fn paint_ring(painter: &Painter, center: Pos2, radius: f32, pieces: &[Piece], mended: f32) {
    // Darkens the sky inside, so the words there stay readable.
    for step in 0_u8..12 {
        let share = f32::from(step) / 12.0;
        let color = DEEP.gamma_multiply(0.085);
        painter.circle_filled(center, radius * (0.98 - 0.42 * share), color);
    }

    if mended >= 1.0 {
        // One closed circle, as pieces would shine twice where they meet.
        for halo in halos() {
            painter.circle_stroke(center, radius, Stroke::new(halo, glow(AMBER, 0.034)));
        }
        painter.circle_stroke(center, radius, Stroke::new(5.0, GOLD));
        let fine = Stroke::new(1.0, GOLD.gamma_multiply(0.7));
        painter.circle_stroke(center, radius - 9.0, fine);
        paint_marks(painter, center, radius + 14.0, mended);
        return;
    }

    let step = TAU / pieces.len().max(1) as f32;
    let gap = 0.15 * (1.0 - mended);
    for (index, piece) in pieces.iter().enumerate() {
        let from = -TAU / 4.0 + step * index as f32 + gap / 2.0;
        let to = from + step - gap;
        let (offset, width) = match piece {
            Piece::Ready => (0.0, 5.0),
            Piece::Warning | Piece::Unknown => (0.0, 2.0),
            Piece::Missing => (radius * 0.09, 2.5),
        };
        let shifted = center + Vec2::angled(f32::midpoint(from, to)) * offset;
        let points = arc(shifted, radius, from, to);
        if *piece != Piece::Unknown {
            for halo in halos() {
                let color = if *piece == Piece::Missing {
                    SCARLET
                } else {
                    AMBER
                };
                let stroke = PathStroke::new(halo, glow(color, 0.018 + 0.016 * mended));
                painter.line(points.clone(), stroke);
            }
        }
        painter.line(points, PathStroke::new(width, piece.color()));
        // A fine second line gives the ring the look of worked metal.
        if *piece == Piece::Ready {
            let fine = PathStroke::new(1.0, GOLD.gamma_multiply(0.7));
            painter.line(arc(shifted, radius - 9.0, from + 0.02, to - 0.02), fine);
        }
    }

    if mended > 0.0 {
        paint_marks(painter, center, radius + 14.0, mended);
    }
}

/// The fine outer circle with its marks, which appears as the ring closes.
fn paint_marks(painter: &Painter, center: Pos2, radius: f32, strength: f32) {
    let fine = Stroke::new(1.0, GOLD.gamma_multiply(0.55 * strength));
    painter.circle_stroke(center, radius, fine);
    for mark in 0_u8..72 {
        let direction = Vec2::angled(TAU * f32::from(mark) / 72.0);
        let length = if mark % 6 == 0 { 9.0 } else { 4.0 };
        let ends = [
            center + direction * radius,
            center + direction * (radius + length),
        ];
        painter.line_segment(ends, fine);
    }
}
