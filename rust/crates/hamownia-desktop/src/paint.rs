//! Texts, buttons and shapes placed at exact positions.
//!
//! A text drawn this way does not move its neighbors, so every text gets the
//! width it may use. Too long ones get smaller and then lose their end, which
//! is shown under the pointer.

use crate::theme::{self, LINE, PANEL, TEXT, TEXT_OFF};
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
        let chosen = response.hovered() || response.has_focus();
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
