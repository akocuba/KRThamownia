//! Torque and power against RPM, with a reference run, zoom and exact samples.

use crate::sample_data::Sample;
use crate::snapshot::{Snapshot, format_number, is_gap};
use crate::theme::{self, GRID, ORANGE, PANEL, TEXT, YELLOW};
use eframe::egui::{
    Align2, Color32, Pos2, Rect, Response, Shape, Stroke, Ui, UiBuilder, pos2, vec2,
};
use egui_plot::{
    AxisHints, GridInput, GridMark, HPlacement, Line, LineStyle, Plot, PlotBounds, PlotPoint,
    PlotPoints, PlotTransform, Points,
};
use std::ops::RangeInclusive;

pub const FULL_RPM: (f64, f64) = (0.0, 14_000.0);
const MIN_SPAN: f64 = 800.0;
const MAX_VALUE: f64 = 35.0;

pub struct ChartView {
    pub rpm: (f64, f64),
    pub cursor: Option<f64>,
    pub torque: bool,
    pub power: bool,
}

#[derive(Clone, Copy)]
pub enum Quantity {
    Torque,
    Power,
}

impl Quantity {
    pub fn of(self, s: &Sample) -> f64 {
        match self {
            Self::Torque => s.torque_nm,
            Self::Power => s.power_km,
        }
    }

    fn color(self) -> Color32 {
        match self {
            Self::Torque => Color32::WHITE,
            Self::Power => ORANGE,
        }
    }
}

pub fn find_max(samples: &[Sample], q: Quantity) -> Option<&Sample> {
    // `max_by` returns the last of equal values, the mock-up shows the first one.
    samples.iter().rev().max_by(|a, b| q.of(a).total_cmp(&q.of(b)))
}

/// Nearest real sample. Values between samples are never interpolated.
pub fn find_nearest(samples: &[Sample], rpm: f64) -> Option<&Sample> {
    samples.iter().min_by(|a, b| (a.rpm - rpm).abs().total_cmp(&(b.rpm - rpm).abs()))
}

impl ChartView {
    pub fn show_all(&mut self) {
        self.rpm = FULL_RPM;
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        unit: f32,
        snap: &Snapshot,
        reference: &[Sample],
    ) {
        let current = snap.samples();
        let quantities = self.quantities();
        let (x0, x1) = self.rpm;
        let (y0, y1) = self.value_range([current, reference]);

        // Reserved before the plot is drawn, so the hatch lands under the curves.
        let hatch_slot = ui.painter().add(Shape::Noop);
        let plot_area = Rect::from_min_max(
            area.min + vec2(0.0, 2.5 * unit),
            area.max - vec2(0.0, 1.6 * unit),
        );
        let mut plot_ui = ui.new_child(UiBuilder::new().max_rect(plot_area));
        let response = build_plot(unit, x1 - x0, y1 - y0).show(&mut plot_ui, |plot| {
            plot.set_plot_bounds(PlotBounds::from_min_max([x0, y0], [x1, y1]));
            let show_samples = x1 - x0 < 4000.0;
            for (run, is_current) in [(reference, false), (current, true)] {
                let (width, radius) = if is_current { (0.42, 0.4) } else { (0.2, 0.28) };
                let style = match is_current {
                    true => LineStyle::Solid,
                    false => LineStyle::Dashed { length: 0.9 * unit },
                };
                for &q in &quantities {
                    for part in run.chunk_by(|a, b| !is_gap(a, b)) {
                        let points: Vec<[f64; 2]> = part.iter().map(|s| [s.rpm, q.of(s)]).collect();
                        let line = Line::new("", PlotPoints::from(points.clone()));
                        plot.line(line.color(q.color()).width(width * unit).style(style));
                        if show_samples {
                            let marks = Points::new("", PlotPoints::from(points));
                            plot.points(marks.color(q.color()).radius(radius * unit));
                        }
                    }
                }
            }
        });

        let transform = response.transform;
        let frame = *transform.frame();
        let to_screen =
            |rpm: f64, value: f64| transform.position_from_point(&PlotPoint::new(rpm, value));

        let mut hatch = Vec::new();
        for &(a, b) in &snap.gaps {
            let band = Rect::from_x_y_ranges(to_screen(a, y0).x..=to_screen(b, y0).x, frame.y_range());
            let stroke = Stroke::new(0.15 * unit, YELLOW.gamma_multiply(0.7));
            add_hatch(&mut hatch, band.intersect(frame), 0.85 * unit, stroke);
        }
        ui.painter().set(hatch_slot, Shape::Vec(hatch));

        let p = ui.painter().with_clip_rect(frame.expand(0.6 * unit));
        if let Some(last) = current.last().filter(|s| s.rpm >= x0 && s.rpm <= x1) {
            for &q in &quantities {
                let ring = Stroke::new(0.16 * unit, PANEL);
                p.circle(to_screen(last.rpm, q.of(last)), 0.5 * unit, q.color(), ring);
            }
        }
        if let Some(cursor) = self.cursor {
            p.vline(to_screen(cursor, y0).x, frame.y_range(), Stroke::new(0.1 * unit, TEXT));
            for s in [reference, current].into_iter().filter_map(|run| find_nearest(run, cursor)) {
                for &q in &quantities {
                    let ring = Stroke::new(0.2 * unit, q.color());
                    p.circle(to_screen(s.rpm, q.of(s)), 0.5 * unit, PANEL, ring);
                }
            }
        }

        let font = theme::regular(1.25 * unit);
        let label = |at: Pos2, align, text: &str| p.text(at, align, text, theme::bold(1.4 * unit), TEXT);
        let labelled = if current.len() > 12 { current } else { reference };
        if let Some(s) = find_nearest(labelled, 4600.0).filter(|_| self.is_full()) {
            for &q in &quantities {
                let (name, dy) = match q {
                    Quantity::Torque => ("Moment", -2.0),
                    Quantity::Power => ("Moc", 2.0),
                };
                label(to_screen(s.rpm, q.of(s)) + vec2(0.0, dy * unit), Align2::CENTER_CENTER, name);
            }
        }
        if current.is_empty() {
            let at = pos2(frame.center().x, frame.top() + 1.6 * unit);
            label(at, Align2::CENTER_CENTER, "Krzywa bieżąca pojawi się po naciśnięciu Start.");
        }

        let p = ui.painter();
        p.text(area.left_top(), Align2::LEFT_TOP, "Moment [N·m]", font.clone(), TEXT);
        p.text(area.right_top(), Align2::RIGHT_TOP, "Moc [KM]", font.clone(), TEXT);
        let below = pos2(frame.center().x, area.bottom());
        p.text(below, Align2::CENTER_BOTTOM, "RPM", font, TEXT);

        self.handle_pointer(ui, &response.response, &transform);
    }

    fn quantities(&self) -> Vec<Quantity> {
        let all = [(self.torque, Quantity::Torque), (self.power, Quantity::Power)];
        all.into_iter().filter(|(on, _)| *on).map(|(_, q)| q).collect()
    }

    /// The value axis follows the visible samples once the chart is zoomed.
    fn value_range(&self, runs: [&[Sample]; 2]) -> (f64, f64) {
        let quantities = self.quantities();
        let visible = runs.iter().flat_map(|run| run.iter());
        let visible = visible.filter(|s| s.rpm >= self.rpm.0 && s.rpm <= self.rpm.1);
        let values: Vec<f64> =
            visible.flat_map(|s| quantities.iter().map(move |q| q.of(s))).collect();
        if self.is_full() || values.is_empty() {
            return (0.0, MAX_VALUE);
        }
        let low = values.iter().copied().fold(f64::MAX, f64::min);
        let high = values.iter().copied().fold(f64::MIN, f64::max);
        (((low / 2.0 - 0.5).floor() * 2.0).max(0.0), (high / 2.0 + 0.5).ceil() * 2.0)
    }

    fn handle_pointer(&mut self, ui: &Ui, response: &Response, transform: &PlotTransform) {
        let on_chart = response.hover_pos().filter(|p| transform.frame().contains(*p));
        let Some(pointer) = on_chart else {
            // Screenshots set the cursor from the command line, so only a real pointer clears it.
            if ui.input(|i| i.pointer.has_pointer()) {
                self.cursor = None;
            }
            return;
        };
        let rpm = transform.value_from_position(pointer).x;
        self.cursor = Some(rpm);
        let wheel = ui.input(|i| i.smooth_scroll_delta.y);
        if wheel != 0.0 {
            self.zoom(rpm, (-f64::from(wheel) / 220.0).exp());
        }
        if response.dragged() && !self.is_full() {
            let (a, b) = self.rpm;
            let moved = f64::from(response.drag_delta().x) / transform.dpos_dvalue_x();
            self.set_range(a - moved, b - a);
        }
        if response.double_clicked() {
            self.show_all();
        }
    }

    fn zoom(&mut self, around: f64, factor: f64) {
        let (a, b) = self.rpm;
        let span = ((b - a) * factor).clamp(MIN_SPAN, FULL_RPM.1);
        self.set_range(around - (around - a) / (b - a) * span, span);
    }

    fn set_range(&mut self, start: f64, span: f64) {
        let start = start.clamp(0.0, FULL_RPM.1 - span);
        self.rpm = (start, start + span);
    }

    fn is_full(&self) -> bool {
        self.rpm == FULL_RPM
    }
}

/// egui_plot draws the grid, axes and curves. Zoom and pan stay in `ChartView`.
fn build_plot(unit: f32, rpm_span: f64, value_span: f64) -> Plot<'static> {
    let rpm_steps = [100.0, 200.0, 500.0, 1000.0];
    let rpm_step = rpm_steps.into_iter().find(|s| rpm_span / s <= 8.0).unwrap_or(2000.0);
    let value_step = if value_span > 16.0 { 5.0 } else { 2.0 };
    let style = |axis: AxisHints<'static>| {
        axis.tick_label_font(theme::regular(1.25 * unit))
            .tick_label_color(TEXT)
            .min_thickness(3.0 * unit)
            .formatter(|mark: GridMark, _: &RangeInclusive<f64>| format_number(mark.value, 0))
    };
    Plot::new("torque-power")
        .show_background(false)
        .show_crosshair(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_drag(false)
        .allow_boxed_zoom(false)
        .allow_axis_zoom_drag(false)
        .allow_double_click_reset(false)
        .label_formatter(|_| None)
        .grid_color(GRID)
        .grid_fade(0.0)
        .x_grid_spacer(move |input| even_marks(input, rpm_step))
        .y_grid_spacer(move |input| even_marks(input, value_step))
        .custom_x_axes(vec![style(AxisHints::new_x()).min_thickness(1.8 * unit)])
        .custom_y_axes(vec![
            style(AxisHints::new_y()),
            style(AxisHints::new_y())
                .placement(HPlacement::Right)
                // The right zero would collide with the last RPM label.
                .formatter(|mark: GridMark, _: &RangeInclusive<f64>| match mark.value {
                    0.0 => String::new(),
                    value => format_number(value, 0),
                }),
        ])
}

fn even_marks(input: GridInput, step: f64) -> Vec<GridMark> {
    let first = (input.bounds.0 / step).ceil() as i64;
    let last = (input.bounds.1 / step).floor() as i64;
    (first..=last).map(|i| GridMark { value: i as f64 * step, step_size: step }).collect()
}

/// egui has no pattern fill, so the hatch is a set of 45 degree lines cut to the rectangle.
fn add_hatch(shapes: &mut Vec<Shape>, r: Rect, spacing: f32, stroke: Stroke) {
    if !r.is_positive() {
        return;
    }
    let mut offset = -r.height();
    while offset < r.width() {
        let from = (-offset).max(0.0);
        let to = r.height().min(r.width() - offset);
        if to > from {
            let point = |u: f32| pos2(r.left() + offset + u, r.bottom() - u);
            shapes.push(Shape::line_segment([point(from), point(to)], stroke));
        }
        offset += spacing * std::f32::consts::SQRT_2;
    }
}
