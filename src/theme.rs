//! Colours and type.
//!
//! Night blue for the surroundings, gold for "ready", scarlet for "missing":
//! the game uses gold and red signs for friends and invaders the same way.

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak,
    Margin, Stroke, TextStyle, Vec2, Visuals,
};

pub const DEEP: Color32 = Color32::from_rgb(0x08, 0x13, 0x1A);
/// Glass over the painted lake. Dark enough for text on the brightest part.
pub const GLASS: Color32 = Color32::from_rgba_premultiplied(0x08, 0x14, 0x1B, 0xE4);
pub const RAISED: Color32 = Color32::from_rgba_premultiplied(0x07, 0x0D, 0x0F, 0x10);
pub const LINE: Color32 = Color32::from_rgba_premultiplied(0x22, 0x31, 0x34, 0x40);
pub const CONTROL: Color32 = Color32::from_rgb(0x1D, 0x35, 0x3F);
pub const MIST: Color32 = Color32::from_rgb(0xEE, 0xF1, 0xEA);
pub const HAZE: Color32 = Color32::from_rgb(0xA6, 0xBB, 0xBA);
pub const GOLD: Color32 = Color32::from_rgb(0xF0, 0xCB, 0x78);
pub const SCARLET: Color32 = Color32::from_rgb(0xF5, 0x90, 0x78);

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
    // The letters sit a little high in their line, which shows inside buttons.
    let tweak = FontTweak {
        y_offset_factor: 0.07,
        ..FontTweak::default()
    };
    for (name, bytes) in bundled {
        fonts.font_data.insert(
            name.to_owned(),
            FontData::from_static(bytes).tweak(tweak.clone()).into(),
        );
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
            (TextStyle::Heading, display(27.0)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
        ]
        .into();
        // The text font has old-style digits, in which 0 looks like the letter o.
        style.drag_value_text_style = TextStyle::Monospace;
        style.spacing.item_spacing = Vec2::new(10.0, 8.0);
        style.spacing.button_padding = Vec2::new(14.0, 6.0);
        style.spacing.interact_size.y = 34.0;
        style.spacing.icon_width = 20.0;
        style.spacing.icon_width_inner = 11.0;
        style.spacing.menu_margin = Margin::same(8);

        let mut visuals = Visuals::dark();
        visuals.panel_fill = DEEP;
        visuals.window_fill = DEEP;
        visuals.extreme_bg_color = DEEP;
        visuals.faint_bg_color = RAISED;
        visuals.hyperlink_color = GOLD;
        visuals.selection.bg_fill = Color32::from_rgb(0x4A, 0x5C, 0x4C);
        visuals.selection.stroke = Stroke::new(1.0, GOLD);
        let widgets = &mut visuals.widgets;
        widgets.noninteractive.fg_stroke = Stroke::new(1.0, MIST);
        widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        for (widget, fill, line) in [
            (&mut widgets.inactive, CONTROL, Color32::TRANSPARENT),
            (
                &mut widgets.hovered,
                Color32::from_rgb(0x2A, 0x49, 0x55),
                HAZE,
            ),
            (
                &mut widgets.active,
                Color32::from_rgb(0x34, 0x58, 0x65),
                GOLD,
            ),
            (&mut widgets.open, CONTROL, HAZE),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(1.0, line);
            widget.fg_stroke = Stroke::new(1.5, MIST);
            widget.corner_radius = CornerRadius::same(6);
            widget.expansion = 0.0;
        }
        style.visuals = visuals;
    });
}
