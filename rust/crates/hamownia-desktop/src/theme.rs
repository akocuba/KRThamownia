//! Colors, letters, sizes and places of everything on the screen.
//!
//! All sizes are in units. A window of 1600×900 has 100×56.25 of them, and a
//! smaller or larger one shows the same picture scaled.

use eframe::egui::emath::GuiRounding as _;
use eframe::egui::epaint::text::{FontTweak, VariationCoords};
use eframe::egui::{
    Color32, ColorImage, Context, FontData, FontDefinitions, FontFamily, FontId, Rect, Stroke,
    TextureHandle, TextureOptions, Theme, pos2, vec2,
};
use eframe::icon_data::from_png_bytes;
use std::env;
use std::fs;
use std::path::PathBuf;

pub const GROUND: Color32 = Color32::from_rgb(0x20, 0x24, 0x23);
pub const PANEL: Color32 = Color32::from_rgb(0x15, 0x17, 0x16);
pub const ORANGE: Color32 = Color32::from_rgb(0xf2, 0x65, 0x22);
pub const TEXT: Color32 = Color32::from_rgb(0xf3, 0xf4, 0xf2);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xc9, 0xcd, 0xcb);
pub const TEXT_OFF: Color32 = Color32::from_rgb(0x9a, 0xa0, 0x9d);
/// The plate of a number without a current value.
pub const PLATE_OFF: Color32 = Color32::from_rgb(0x34, 0x39, 0x37);
pub const LINE: Color32 = Color32::from_rgb(0x6b, 0x71, 0x6e);
pub const GRID: Color32 = Color32::from_rgb(0x3a, 0x3f, 0x3d);
pub const GREEN: Color32 = Color32::from_rgb(0x0b, 0x7a, 0x3b);
pub const YELLOW: Color32 = Color32::from_rgb(0xff, 0xd4, 0x00);
pub const RED: Color32 = Color32::from_rgb(0xb3, 0x00, 0x1b);
/// Red and green letters on a dark ground. The colors above are too dark there.
pub const RED_TEXT: Color32 = Color32::from_rgb(0xff, 0x7d, 0x74);
pub const GREEN_TEXT: Color32 = Color32::from_rgb(0x62, 0xc9, 0x86);

/// Around the button that Enter would press. No state of the screen is blue.
pub const FOCUS: Color32 = Color32::from_rgb(0x6c, 0xb8, 0xff);

pub const TORQUE: Color32 = Color32::WHITE;
pub const POWER: Color32 = ORANGE;

const REGULAR: &str = "regular";
const BOLD: &str = "bold";
const NARROW: &str = "narrow";
const NARROW_BOLD: &str = "narrow bold";
/// Weight and width of every family in the variable font of Windows.
const FAMILIES: [(&str, f32, f32); 4] = [
    (REGULAR, 400.0, 100.0),
    (BOLD, 700.0, 100.0),
    (NARROW, 400.0, 75.0),
    (NARROW_BOLD, 700.0, 75.0),
];

/// Only the shape matters. It is white, so that any color can be given to it.
const LOGO: &[u8] = include_bytes!("../assets/logo-krt.png");

pub fn regular(size: f32) -> FontId {
    named(REGULAR, size)
}

pub fn bold(size: f32) -> FontId {
    named(BOLD, size)
}

pub fn narrow(size: f32) -> FontId {
    named(NARROW, size)
}

pub fn narrow_bold(size: f32) -> FontId {
    named(NARROW_BOLD, size)
}

fn named(family: &'static str, size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(family.into()))
}

/// Bahnschrift, which comes with Windows 10 and later. The file may be missing.
pub fn windows_font() -> Option<PathBuf> {
    let windows = PathBuf::from(env::var_os("SystemRoot")?);
    Some(windows.join("Fonts").join("bahnschrift.ttf"))
}

/// What has to be given to egui before the first drawing.
pub struct Look {
    font: Option<PathBuf>,
    logo: Option<TextureHandle>,
    prepared: bool,
    unit: f32,
}

impl Look {
    pub fn new(font: Option<PathBuf>) -> Self {
        Self {
            font,
            logo: None,
            prepared: false,
            unit: 0.0,
        }
    }

    /// Returns false when the letters are ready only in the next pass.
    pub fn prepare(&mut self, ctx: &Context, unit: f32) -> bool {
        if !self.prepared {
            self.prepared = true;
            // Without the file the wider letters of egui are used.
            let file = self.font.as_ref().and_then(|path| fs::read(path).ok());
            ctx.set_fonts(describe_fonts(file));
            ctx.set_theme(Theme::Dark);
            self.logo = load_logo(ctx);
            ctx.request_repaint();
            return false;
        }
        if (unit - self.unit).abs() > 0.01 {
            self.unit = unit;
            apply_style(ctx, unit);
        }
        true
    }

    pub fn logo(&self) -> Option<&TextureHandle> {
        self.logo.as_ref()
    }
}

fn describe_fonts(file: Option<Vec<u8>>) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let own = fonts.families.get(&FontFamily::Proportional).cloned();
    for (name, weight, width) in FAMILIES {
        let mut family = own.clone().unwrap_or_default();
        if let Some(file) = &file {
            let tweak = FontTweak {
                coords: VariationCoords::new([(b"wght", weight), (b"wdth", width)]),
                // These letters stand too high in their row.
                y_offset_factor: 0.1,
                ..FontTweak::default()
            };
            let data = FontData::from_owned(file.clone()).tweak(tweak);
            fonts.font_data.insert(name.to_owned(), data.into());
            family.insert(0, name.to_owned());
        }
        fonts.families.insert(FontFamily::Name(name.into()), family);
    }
    fonts
}

fn load_logo(ctx: &Context) -> Option<TextureHandle> {
    let logo = from_png_bytes(LOGO).ok()?;
    let size = [logo.width as usize, logo.height as usize];
    let image = ColorImage::from_rgba_unmultiplied(size, &logo.rgba);
    // The file is much larger than the place on the screen.
    let options =
        TextureOptions::LINEAR.with_mipmap_mode(Some(TextureOptions::LINEAR.minification));
    Some(ctx.load_texture("logo", image, options))
}

/// The look of the widgets drawn by egui: the list of ports, the arm and questions.
fn apply_style(ctx: &Context, unit: f32) {
    ctx.all_styles_mut(|style| {
        for font in style.text_styles.values_mut() {
            *font = regular(1.35 * unit);
        }
        style.spacing.button_padding = vec2(0.8, 0.3) * unit;
        style.spacing.interact_size.y = 2.4 * unit;
        style.spacing.icon_width = 1.2 * unit;
        // An open list may be taller than the usual limit of egui.
        style.spacing.default_area_size.y = 45.0 * unit;
        // Always seen, because it tells that there are more measurements.
        style.spacing.scroll.dormant_handle_opacity = 0.7;
        style.spacing.scroll.dormant_background_opacity = 0.3;
        style.spacing.scroll.floating_width = 0.4 * unit;
        let visuals = &mut style.visuals;
        visuals.menu_corner_radius = 0.0.into();
        visuals.window_fill = PANEL;
        // egui rounds the size of an open list to this step and uses it in the
        // next pass. The rest of any other width would make the list grow.
        visuals.window_stroke = Stroke::new((0.12 * unit).round_ui(), LINE);
        visuals.override_text_color = Some(TEXT);
        visuals.selection.bg_fill = ORANGE;
        visuals.selection.stroke = Stroke::new(0.15 * unit, ORANGE);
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

/// Where the parts of the screen are. No text moves them.
pub struct Places {
    pub unit: f32,
    pub logo: Rect,
    pub status: Rect,
    pub tare: Rect,
    pub start: Rect,
    pub stop: Rect,
    pub plates: [Rect; 4],
    /// The dark ground under the three following parts.
    pub panel: Rect,
    pub maxima: Rect,
    pub chart: Rect,
    /// The button that shows the whole chart and the one that enlarges it.
    pub chart_buttons: [Rect; 2],
    /// Empty when the chart is large.
    pub rows: Rect,
    pub footer: Rect,
}

/// In points. Smaller letters would be hard to read, and a larger window would
/// not fit on a screen of 1366×768 pixels scaled to 150%.
pub const SMALLEST_WINDOW: [f32; 2] = [780.0, 440.0];

pub fn unit_of(window: Rect) -> f32 {
    (window.width() / 100.0).min(window.height() / 56.25)
}

impl Places {
    #[cfg(test)]
    pub fn new(window: Rect) -> Self {
        Self::arrange(window, false)
    }

    /// A large chart takes the place of the plates and of the measurements.
    /// Everything else stays where it was.
    pub fn arrange(window: Rect, has_large_chart: bool) -> Self {
        let u = unit_of(window);
        let area = Rect::from_min_max(
            window.min + vec2(1.8, 1.4) * u,
            window.max - vec2(1.8, 1.0) * u,
        );
        let header = area.top()..=area.top() + 6.0 * u;
        let button = |right: f32, width: f32| {
            let right = area.right() - right * u;
            Rect::from_x_y_ranges(right - width * u..=right, header.clone())
        };
        let (stop, start) = (button(0.0, 9.4), button(10.6, 9.4));
        // Farther from Start, because a tare is not a part of a measurement.
        let tare = button(21.8, 10.6);
        let logo = Rect::from_center_size(
            pos2(area.left() + 5.75 * u, area.top() + 3.0 * u),
            vec2(11.5, 11.5 * 212.0 / 1024.0) * u,
        );
        let status = Rect::from_x_y_ranges(
            logo.right() + 1.6 * u..=tare.left() - 1.2 * u,
            header.clone(),
        );

        let footer = Rect::from_min_max(pos2(area.left(), area.bottom() - 5.0 * u), area.max);
        let (top, bottom) = (header.end() + 1.2 * u, footer.top() - 1.1 * u);
        let plate = (bottom - top - 2.4 * u) / 4.0;
        let plates = [0.0, 1.0, 2.0, 3.0].map(|number| {
            let corner = pos2(area.left(), top + number * (plate + 0.8 * u));
            Rect::from_min_size(corner, vec2(25.0 * u, plate))
        });

        let panel = Rect::from_min_max(
            pos2(
                area.left() + if has_large_chart { 0.0 } else { 26.4 * u },
                top,
            ),
            pos2(area.right(), bottom),
        );
        let inside = panel.shrink2(vec2(1.2, 0.9) * u);
        let part = |from: f32, to: f32| Rect::from_x_y_ranges(inside.x_range(), from..=to);
        let rows = if has_large_chart { 0.0 } else { 5.1 * u };
        let rows = part(inside.bottom() - rows, inside.bottom());
        let maxima = part(inside.top(), inside.top() + 6.9 * u);
        let above_rows = if has_large_chart { 0.0 } else { 0.8 * u };
        let chart = part(maxima.bottom() + 0.6 * u, rows.top() - above_rows);
        // Between the names of the axes.
        let button = |right: f32, width: f32| {
            let corner = pos2(chart.right() - right * u, chart.top());
            Rect::from_two_pos(corner, corner + vec2(-width, 2.0) * u)
        };
        Self {
            unit: u,
            logo,
            status,
            tare,
            start,
            stop,
            plates,
            panel,
            maxima,
            chart,
            chart_buttons: [button(20.0, 6.0), button(8.4, 11.0)],
            rows,
            footer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Pos2;

    #[test]
    fn large_chart_moves_nothing_that_tells_the_state() {
        for size in [[1280.0, 720.0], SMALLEST_WINDOW, [1024.0, 768.0]] {
            let window = Rect::from_min_size(Pos2::ZERO, size.into());
            let [usual, large] = [false, true].map(|large| Places::arrange(window, large));
            for (before, after) in [
                (usual.status, large.status),
                (usual.tare, large.tare),
                (usual.start, large.start),
                (usual.stop, large.stop),
                (usual.footer, large.footer),
            ] {
                assert_eq!(before, after);
            }
            for place in [large.status, large.stop, large.footer] {
                assert!(!large.panel.intersects(place));
            }
            assert!(large.chart.area() > 1.5 * usual.chart.area());
        }
    }
}
