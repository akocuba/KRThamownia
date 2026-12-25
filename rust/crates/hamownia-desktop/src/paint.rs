//! Texts, buttons and shapes placed at exact positions.
//!
//! A text drawn this way does not move its neighbors, so every text gets the
//! width it may use. Too long ones get smaller and then lose their end, which
//! is shown under the pointer.

use crate::theme::{self, FOCUS, LINE, PANEL, TEXT, TEXT_OFF};
use eframe::egui::accesskit::Role;
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{
    Align, Align2, Color32, FontId, Galley, Id, Painter, Pos2, Rect, Response, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2, vec2,
};
use std::sync::Arc;

/// Smaller letters would be hard to read.
const SMALLEST_SCALE: f32 = 0.75;

/// One row not wider than `width`.
pub fn fit(
    painter: &Painter,
    text: &str,
    font: &FontId,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    fit_parts(painter, &[(text, font.clone())], color, width)
}

/// The same for a text of parts with different letters.
pub fn fit_parts(
    painter: &Painter,
    parts: &[(&str, FontId)],
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let lay_out = |scale: f32, wrap: TextWrapping| {
        let mut job = LayoutJob {
            wrap,
            ..LayoutJob::default()
        };
        for (text, font) in parts {
            let font = FontId::new(font.size * scale, font.family.clone());
            let mut format = TextFormat::simple(font, color);
            format.valign = Align::Center;
            job.append(text, 0.0, format);
        }
        painter.layout_job(job)
    };
    let natural = lay_out(1.0, TextWrapping::no_max_width());
    if natural.size().x <= width {
        return natural;
    }
    let scale = (0.98 * width / natural.size().x).max(SMALLEST_SCALE);
    lay_out(scale, TextWrapping::truncate_at_width(width))
}

/// A path that does not fit loses its beginning, because the name is at the end.
pub fn fit_path(
    painter: &Painter,
    path: &str,
    font: &FontId,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut shown = path.to_owned();
    loop {
        let galley = painter.layout_no_wrap(shown.clone(), font.clone(), color);
        if galley.size().x <= width {
            return galley;
        }
        let mut rest = shown.trim_start_matches('…').chars();
        if rest.next().is_none() {
            return galley;
        }
        shown = format!("…{}", rest.as_str());
    }
}

/// For the first line of an open list. A row as wide as the list may be rounded up
/// to a whole pixel, and egui would then make the list wider in every pass.
pub fn keep_list_width(ui: &mut Ui) {
    ui.set_max_width(ui.available_width() - 1.0 / ui.pixels_per_point());
}

/// Draws the text and makes it known to screen readers. `text` is its full form.
pub fn put(ui: &mut Ui, at: Pos2, align: Align2, text: &str, galley: Arc<Galley>) -> Rect {
    let place = align.anchor_size(at, galley.size());
    let shortened = galley.elided || galley.text() != text;
    ui.painter().galley(place.min, galley, TEXT);
    let response = announce(ui, place, text);
    if shortened {
        response.on_hover_text(text);
    }
    place
}

pub fn announce(ui: &mut Ui, place: Rect, text: &str) -> Response {
    let id = ui.next_auto_id();
    ui.skip_ahead_auto_ids(1);
    let response = ui.interact(place, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    response
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Filled(Color32),
    Outlined,
}

pub struct Button<'a> {
    pub label: &'a str,
    /// The first word is drawn with these letters and the rest smaller below it.
    pub font: FontId,
    /// Explains the button below its label.
    pub hint: Option<&'a str>,
    pub look: Look,
    pub enabled: bool,
}

impl Button<'_> {
    /// Returns whether the button was clicked.
    pub fn put(self, ui: &mut Ui, place: Rect) -> bool {
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(place, Id::unique(("button", self.label)), sense);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, self.enabled, self.label));
        let (fill, color) = match self.look {
            _ if !self.enabled => (Color32::TRANSPARENT, TEXT_OFF),
            Look::Filled(fill) => (fill, PANEL),
            Look::Outlined => (Color32::TRANSPARENT, TEXT),
        };
        let chosen = response.hovered();
        let border = match self.look {
            _ if !self.enabled => LINE,
            Look::Outlined if chosen => theme::ORANGE,
            _ => TEXT,
        };
        let painter = ui.painter();
        painter.rect_filled(place, 0.0, fill);
        if chosen || fill == Color32::TRANSPARENT {
            let width = 1.0 + 0.03 * place.height();
            painter.rect_stroke(place, 0.0, Stroke::new(width, border), StrokeKind::Inside);
        }
        if response.has_focus() {
            // Outside of the button, so that it is seen on every color of it.
            let width = 0.045 * place.height().max(60.0);
            let ring = Stroke::new(width, FOCUS);
            painter.rect_stroke(place.expand(1.5 * width), 0.0, ring, StrokeKind::Outside);
        }
        let label = self.lay_out_label(painter, place, color);
        let hint = self.hint.map(|hint| {
            let font = theme::narrow(0.5 * self.font.size);
            fit(painter, hint, &font, color, 0.9 * place.width())
        });
        let below = hint.as_ref().map_or(0.0, |hint| hint.size().y);
        let top = place.center().y - (label.size().y + below) / 2.0;
        let bottom = top + label.size().y;
        // The rows of the label are centered around its position.
        painter.galley(pos2(place.center().x, top), label, color);
        if let Some(hint) = hint {
            let left = place.center().x - hint.size().x / 2.0;
            painter.galley(pos2(left, bottom), hint, color);
        }
        response.clicked()
    }

    fn lay_out_label(&self, painter: &Painter, place: Rect, color: Color32) -> Arc<Galley> {
        let end = self.label.find(" (").unwrap_or(self.label.len());
        let (name, key) = self.label.split_at(end);
        let mut job = LayoutJob {
            halign: Align::Center,
            wrap: TextWrapping::wrap_at_width(0.77 * place.width()),
            ..LayoutJob::default()
        };
        job.append(name, 0.0, TextFormat::simple(self.font.clone(), color));
        let small = theme::regular(0.56 * self.font.size);
        job.append(key, 0.0, TextFormat::simple(small, color));
        painter.layout_job(job)
    }
}

/// Its square has the color of what it shows.
pub struct CheckBox<'a> {
    pub label: &'a str,
    pub font: FontId,
    pub color: Color32,
    pub checked: bool,
    pub enabled: bool,
}

impl CheckBox<'_> {
    /// Returns whether it was clicked.
    pub fn put(self, ui: &mut Ui, place: Rect) -> bool {
        let sense = if self.enabled {
            Sense::click()
        } else {
            Sense::hover()
        };
        let response = ui.interact(place, Id::unique(("check box", self.label)), sense);
        response.widget_info(|| {
            WidgetInfo::selected(Role::CheckBox, self.enabled, self.checked, self.label)
        });
        let size = self.font.size;
        let middle = place.left_center() + vec2(0.6 * size, 0.0);
        let square = Rect::from_center_size(middle, Vec2::splat(1.1 * size));
        let painter = ui.painter();
        if self.checked {
            painter.rect_filled(square, 0.0, self.color);
            let mark = [(-0.3, 0.0), (-0.08, 0.24), (0.32, -0.26)];
            let mark = mark.map(|(x, y)| middle + vec2(x, y) * size);
            painter.line(mark.to_vec(), Stroke::new(0.15 * size, PANEL));
        } else {
            let border = Stroke::new(0.12 * size, self.color);
            painter.rect_stroke(square, 0.0, border, StrokeKind::Inside);
        }
        let color = if !self.checked {
            TEXT_OFF
        } else if self.enabled && response.hovered() {
            theme::ORANGE
        } else {
            TEXT
        };
        let left = square.right() + 0.5 * size;
        let galley = fit(painter, self.label, &self.font, color, place.right() - left);
        painter.galley(pos2(left, middle.y - galley.size().y / 2.0), galley, color);
        if response.has_focus() {
            let ring = Stroke::new(0.15 * size, FOCUS);
            painter.rect_stroke(place, 0.0, ring, StrokeKind::Outside);
        }
        response.clicked()
    }
}

/// Only the sides are slanted. The text on it stays straight.
pub fn slanted(painter: &Painter, place: Rect, slant: f32, fill: Color32) {
    let points = vec![
        place.left_top() + vec2(slant, 0.0),
        place.right_top(),
        place.right_bottom() - vec2(slant, 0.0),
        place.left_bottom(),
    ];
    painter.add(Shape::convex_polygon(points, fill, Stroke::NONE));
}

/// A rectangle without its right bottom corner.
pub fn cut(painter: &Painter, place: Rect, corner: Vec2, fill: Color32) {
    let points = vec![
        place.left_top(),
        place.right_top(),
        place.right_bottom() - vec2(0.0, corner.y),
        place.right_bottom() - vec2(corner.x, 0.0),
        place.left_bottom(),
    ];
    painter.add(Shape::convex_polygon(points, fill, Stroke::NONE));
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::theme::{Look as Theme, unit_of};
    use eframe::egui::{Context, RawInput};
    use std::path::PathBuf;

    /// Everything drawn in a window of this size, from the bottom to the top.
    pub fn draw_shapes(
        size: [f32; 2],
        font: Option<PathBuf>,
        mut draw: impl FnMut(&mut Ui, f32),
    ) -> Vec<Shape> {
        let window = Rect::from_min_size(Pos2::ZERO, size.into());
        let unit = unit_of(window);
        let mut theme = Theme::new(font);
        let ctx = Context::default();
        let mut shapes = Vec::new();
        // The first pass only loads the letters and measures.
        for _ in 0..3 {
            let input = RawInput {
                screen_rect: Some(window),
                focused: true,
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                if theme.prepare(ui.ctx(), unit) {
                    draw(ui, unit);
                }
            });
            output.textures_delta.clear();
            shapes.clear();
            for shape in output.shapes {
                flatten(shape.shape, &mut shapes);
            }
        }
        shapes
    }

    fn flatten(shape: Shape, all: &mut Vec<Shape>) {
        match shape {
            Shape::Vec(shapes) => shapes.into_iter().for_each(|shape| flatten(shape, all)),
            shape => all.push(shape),
        }
    }

    /// The colors of the letters of all texts with this beginning.
    pub fn colors_of(shapes: &[Shape], beginning: &str) -> Vec<Color32> {
        let texts = shapes.iter().filter_map(|shape| match shape {
            Shape::Text(text) if text.galley.text().starts_with(beginning) => {
                Some(text.galley.job.sections[0].format.color)
            }
            _ => None,
        });
        texts.collect()
    }

    pub fn has_ground(shapes: &[Shape], fill: Color32) -> bool {
        shapes.iter().any(|shape| match shape {
            Shape::Rect(rect) => rect.fill == fill,
            Shape::Path(path) => path.fill == fill,
            _ => false,
        })
    }

    fn draw_button(look: Look, enabled: bool, focused: bool) -> Vec<Shape> {
        draw_shapes([1280.0, 720.0], None, |ui, u| {
            if focused {
                ui.memory_mut(|memory| memory.request_focus(Id::unique(("button", "Start (F5)"))));
            }
            let button = Button {
                label: "Start (F5)",
                font: theme::bold(2.5 * u),
                hint: None,
                look,
                enabled,
            };
            button.put(
                ui,
                Rect::from_min_size(pos2(100.0, 100.0), vec2(120.0, 76.0)),
            );
        })
    }

    fn has_border(shapes: &[Shape], color: Color32) -> bool {
        shapes.iter().any(
            |shape| matches!(shape, Shape::Rect(rect) if rect.stroke.color == color && rect.stroke.width > 1.0),
        )
    }

    #[test]
    fn disabled_button_never_looks_like_an_active_one() {
        for look in [Look::Filled(theme::ORANGE), Look::Outlined] {
            let shapes = draw_button(look, false, false);
            assert!(!has_ground(&shapes, theme::ORANGE));
            assert!(has_border(&shapes, LINE) && !has_border(&shapes, TEXT));
            assert_eq!(colors_of(&shapes, "Start"), [TEXT_OFF]);
        }
        let shapes = draw_button(Look::Filled(theme::ORANGE), true, false);
        assert!(has_ground(&shapes, theme::ORANGE));
        assert_eq!(colors_of(&shapes, "Start"), [PANEL]);
        let shapes = draw_button(Look::Outlined, true, false);
        assert!(has_border(&shapes, TEXT));
        assert_eq!(colors_of(&shapes, "Start"), [TEXT]);
    }

    #[test]
    fn focused_button_has_a_ring_around_it() {
        for look in [
            Look::Filled(theme::ORANGE),
            Look::Filled(Color32::WHITE),
            Look::Outlined,
        ] {
            assert!(has_border(&draw_button(look, true, true), FOCUS));
            assert!(!has_border(&draw_button(look, true, false), FOCUS));
        }
    }
}
