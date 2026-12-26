//! Colours, type and the ring.
//!
//! Lake teal for the surroundings, gold for "ready", scarlet for "missing":
//! the game uses gold and red signs for friends and invaders the same way.

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Painter,
    Pos2, Stroke, TextStyle, Vec2, Visuals, epaint::PathStroke,
};

pub const DEEP: Color32 = Color32::from_rgb(0x0F, 0x23, 0x2B);
pub const LAKE: Color32 = Color32::from_rgb(0x17, 0x30, 0x3A);
pub const SHALLOW: Color32 = Color32::from_rgb(0x25, 0x45, 0x50);
pub const MIST: Color32 = Color32::from_rgb(0xE3, 0xEB, 0xE6);
pub const HAZE: Color32 = Color32::from_rgb(0x9D, 0xB5, 0xB4);
pub const GOLD: Color32 = Color32::from_rgb(0xE9, 0xC4, 0x6F);
pub const SCARLET: Color32 = Color32::from_rgb(0xF0, 0x8A, 0x74);

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let bundled: [(&str, &[u8]); 3] = [
        (
            "body",
            include_bytes!("../assets/fonts/AlegreyaSans-Medium.ttf"),
        ),
        (
            "strong",
            include_bytes!("../assets/fonts/AlegreyaSans-Bold.ttf"),
        ),
        ("display", include_bytes!("../assets/fonts/Alegreya.ttf")),
    ];
    // Keep egui's own fonts as a fallback for symbols and other scripts.
    let fallback = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    for (name, bytes) in bundled {
        fonts
            .font_data
            .insert(name.to_owned(), FontData::from_static(bytes).into());
        let family = if name == "body" {
            FontFamily::Proportional
        } else {
            FontFamily::Name(name.into())
        };
        let mut chain = vec![name.to_owned()];
        chain.extend(fallback.iter().cloned());
        fonts.families.insert(family, chain);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(eframe::egui::Theme::Dark);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(15.0)),
            (TextStyle::Body, FontId::proportional(17.0)),
            (TextStyle::Button, FontId::proportional(17.0)),
            (TextStyle::Heading, display(25.0)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
        ]
        .into();
        // The text font has old-style digits, in which 0 looks like the letter o.
        style.drag_value_text_style = TextStyle::Monospace;
        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        style.spacing.button_padding = Vec2::new(12.0, 5.0);
        style.spacing.interact_size.y = 30.0;
        style.spacing.icon_width = 20.0;
        style.spacing.icon_width_inner = 11.0;
        style.spacing.menu_margin = Margin::same(8);

        let mut visuals = Visuals::dark();
        visuals.panel_fill = LAKE;
        visuals.window_fill = LAKE;
        visuals.extreme_bg_color = DEEP;
        visuals.faint_bg_color = Color32::from_rgb(0x1C, 0x39, 0x44);
        visuals.hyperlink_color = GOLD;
        visuals.selection.bg_fill = Color32::from_rgb(0x4A, 0x5C, 0x4C);
        visuals.selection.stroke = Stroke::new(1.0, GOLD);
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke = Stroke::new(1.0, MIST);
        widgets.noninteractive.bg_stroke = Stroke::new(1.0, SHALLOW);
        for (widget, fill, line) in [
            (&mut widgets.inactive, SHALLOW, Color32::TRANSPARENT),
            (
                &mut widgets.hovered,
                Color32::from_rgb(0x31, 0x57, 0x63),
                HAZE,
            ),
            (
                &mut widgets.active,
                Color32::from_rgb(0x3B, 0x66, 0x73),
                GOLD,
            ),
            (&mut widgets.open, SHALLOW, HAZE),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(1.0, line);
            widget.fg_stroke = Stroke::new(1.5, MIST);
            widget.corner_radius = CornerRadius::same(4);
            widget.expansion = 0.0;
        }
        style.visuals = visuals;
    });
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
            Self::Unknown => SHALLOW,
            Self::Missing => SCARLET,
            Self::Warning | Self::Ready => GOLD,
        }
    }
}

/// A broken ring whose pieces stand for the parts of the setup. Missing pieces
/// hang outside; the ring closes as `mended` goes from 0 to 1.
pub fn paint_ring(painter: &Painter, center: Pos2, radius: f32, pieces: &[Piece], mended: f32) {
    use std::f32::consts::TAU;
    let step = TAU / pieces.len().max(1) as f32;
    let gap = 0.17 * (1.0 - mended);
    for (index, piece) in pieces.iter().enumerate() {
        let start = -TAU / 4.0 + step * index as f32 + gap / 2.0;
        let end = start + step - gap;
        let (offset, width) = match piece {
            Piece::Ready => (0.0, 7.0),
            Piece::Warning | Piece::Unknown => (0.0, 3.0),
            Piece::Missing => (9.0, 4.0),
        };
        let middle = f32::midpoint(start, end);
        let shifted = center + Vec2::angled(middle) * offset;
        let count = 48;
        let points = (0..=count)
            .map(|i| {
                let angle = start + (end - start) * i as f32 / count as f32;
                shifted + Vec2::angled(angle) * radius
            })
            .collect();
        painter.line(points, PathStroke::new(width, piece.color()));
    }
    if mended > 0.0 {
        let inner = Stroke::new(1.5, GOLD.gamma_multiply(mended));
        painter.circle_stroke(center, radius - 13.0, inner);
    }
}
