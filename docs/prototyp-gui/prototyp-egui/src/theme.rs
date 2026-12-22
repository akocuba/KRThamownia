//! Colours, fonts and the few shapes that make up the KRT look.

use eframe::egui::{
    self, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Painter, Pos2, Rect,
    Response, Shape, Stroke, StrokeKind, Ui,
    epaint::text::{FontTweak, VariationCoords},
    pos2,
};

pub const GROUND: Color32 = Color32::from_rgb(0x20, 0x24, 0x23);
pub const PANEL: Color32 = Color32::from_rgb(0x15, 0x17, 0x16);
pub const ORANGE: Color32 = Color32::from_rgb(0xf2, 0x65, 0x22);
pub const TEXT: Color32 = Color32::from_rgb(0xf3, 0xf4, 0xf2);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xc9, 0xcd, 0xcb);
pub const TEXT_OFF: Color32 = Color32::from_rgb(0x9a, 0xa0, 0x9d);
pub const PLATE_OFF: Color32 = Color32::from_rgb(0x34, 0x39, 0x37);
pub const LINE: Color32 = Color32::from_rgb(0x6b, 0x71, 0x6e);
pub const GRID: Color32 = Color32::from_rgb(0x3a, 0x3f, 0x3d);
pub const GREEN: Color32 = Color32::from_rgb(0x0b, 0x7a, 0x3b);
pub const YELLOW: Color32 = Color32::from_rgb(0xff, 0xd4, 0x00);
pub const RED: Color32 = Color32::from_rgb(0xb3, 0x00, 0x1b);

const REGULAR: &str = "regular";
const BOLD: &str = "bold";
const NARROW: &str = "narrow";
const NARROW_BOLD: &str = "narrow-bold";

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(REGULAR.into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

pub fn narrow(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(NARROW.into()))
}

pub fn narrow_bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(NARROW_BOLD.into()))
}

/// Bahnschrift is one variable file. Each family is the same file at another weight and width.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    let file = std::fs::read("C:/Windows/Fonts/bahnschrift.ttf").ok();
    for (name, weight, width) in [
        (REGULAR, 400.0, 100.0),
        (BOLD, 700.0, 100.0),
        (NARROW, 400.0, 75.0),
        (NARROW_BOLD, 700.0, 75.0),
    ] {
        let mut family = fallback.clone();
        if let Some(bytes) = &file {
            let tweak = FontTweak {
                coords: VariationCoords::new([(b"wght", weight), (b"wdth", width)]),
                // Bahnschrift sits high in its line box, so centred text needs a nudge down.
                y_offset_factor: 0.1,
                ..Default::default()
            };
            let data = FontData::from_owned(bytes.clone()).tweak(tweak);
            fonts.font_data.insert(name.into(), data.into());
            family.insert(0, name.into());
        }
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }
    ctx.set_fonts(fonts);
}

/// Widgets drawn by egui itself (combo boxes, text field) get the same flat look.
pub fn apply_style(ctx: &egui::Context, unit: f32) {
    ctx.all_styles_mut(|style| {
        for font in style.text_styles.values_mut() {
            *font = regular(1.35 * unit);
        }
        style.spacing.button_padding = egui::vec2(0.8 * unit, 0.3 * unit);
        style.spacing.interact_size.y = 2.4 * unit;
        style.spacing.icon_width = 1.2 * unit;
        let visuals = &mut style.visuals;
        visuals.window_fill = PANEL;
        visuals.panel_fill = GROUND;
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = ORANGE;
        let widgets = &mut visuals.widgets;
        for state in [
            &mut widgets.noninteractive,
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
            &mut widgets.open,
        ] {
            state.corner_radius = 0.0.into();
            state.bg_fill = PLATE_OFF;
            state.weak_bg_fill = PANEL;
            state.bg_stroke = Stroke::new(0.12 * unit, LINE);
            state.expansion = 0.0;
        }
        widgets.hovered.bg_stroke.color = TEXT;
        widgets.active.bg_stroke.color = ORANGE;
    });
}

/// Slanted banner. Only the outline is slanted, the text stays upright.
pub fn slanted_banner(p: &Painter, r: Rect, slant: f32, fill: Color32) {
    let points = vec![
        pos2(r.left() + slant, r.top()),
        r.right_top(),
        pos2(r.right() - slant, r.bottom()),
        r.left_bottom(),
    ];
    p.add(Shape::convex_polygon(points, fill, Stroke::NONE));
}

/// Plate with one cut corner.
pub fn cut_plate(p: &Painter, r: Rect, cut: egui::Vec2, fill: Color32) {
    let points = vec![
        r.left_top(),
        r.right_top(),
        pos2(r.right(), r.bottom() - cut.y),
        pos2(r.right() - cut.x, r.bottom()),
        r.left_bottom(),
    ];
    p.add(Shape::convex_polygon(points, fill, Stroke::NONE));
}

pub fn text(
    p: &Painter,
    at: Pos2,
    align: Align2,
    text: impl ToString,
    font: FontId,
    color: Color32,
) -> Rect {
    p.text(at, align, text, font, color)
}

pub enum Look {
    Filled(Color32),
    Outline,
}

/// Flat button placed at an exact rectangle. A disabled button is an outline with grey text.
pub fn button(
    ui: &mut Ui,
    r: Rect,
    label: &str,
    font: FontId,
    look: Look,
    enabled: bool,
) -> Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let response = ui.interact(r, ui.scope_id().with(label), sense);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    let (fill, color) = match look {
        _ if !enabled => (Color32::TRANSPARENT, TEXT_OFF),
        Look::Filled(fill) => (fill, PANEL),
        Look::Outline => (Color32::TRANSPARENT, TEXT),
    };
    let active = enabled && (response.hovered() || response.has_focus());
    let p = ui.painter();
    p.rect_filled(r, 0.0, fill);
    if active || fill == Color32::TRANSPARENT {
        let border = Stroke::new(r.height() * 0.03 + 1.0, if active { TEXT } else { LINE });
        p.rect_stroke(r, 0.0, border, StrokeKind::Inside);
    }
    p.text(r.center(), Align2::CENTER_CENTER, label, font, color);
    response
}
