//! Torque and power against RPM, in the order of the samples and without any
//! smoothing.

use crate::cursor::{Pointer, find_nearest};
use crate::paint::{announce, put};
use crate::screen::rounded;
use crate::theme::{self, GRID, PANEL, POWER, TEXT, TORQUE, YELLOW};
use crate::viewport::{Range, Series, USUAL_RPM, Viewport};
use eframe::egui::{
    Align2, Color32, PointerButton, Pos2, Rect, Response, Shape, Stroke, StrokeKind, Ui, UiBuilder,
    pos2, vec2,
};
use egui_plot::{
    AxisHints, GridMark, HPlacement, Line, LineStyle, Plot, PlotBounds, PlotPoint, PlotPoints,
    PlotTransform, Points,
};
use hamownia_infrastructure::live::CurvePoint;
use std::ops::RangeInclusive;

/// The end of the axis of torque and power without samples.
const EMPTY_VALUES: f64 = 5.0;
/// The axes of samples show at least this much, so that noise stays small.
const LEAST_RPM: f64 = 2000.0;
const LEAST_VALUES: f64 = 1.0;
/// The place above the highest number, as a part of the range. The line of a
/// curve that reaches this number is whole.
const ABOVE_VALUES: f64 = 0.01;
/// A small negative torque is only noise and does not need its own axis.
const NEGATIVE_NOISE: f64 = -0.5;
const MOST_INTERVALS: f64 = 8.0;
/// Points of the wheel that change the range about 2.7 times.
const WHEEL_TRAVEL: f32 = 220.0;

pub struct Chart<'a> {
    pub curve: &'a [CurvePoint],
    /// Drawn with dashed lines under the curve.
    pub reference: &'a [CurvePoint],
    /// Where the engine is now, when a measurement lasts but nothing is measured.
    pub unmeasured_until: Option<f64>,
    /// Shown instead of the curves.
    pub empty_note: Option<&'a str>,
}

/// The samples under the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// Where the pointer is.
    pub rpm: f64,
    pub shown: Option<CurvePoint>,
    pub reference: Option<CurvePoint>,
}

impl Chart<'_> {
    /// Fits the axes to what is visible. They may only grow from those `shown`
    /// before, so that they do not jump back in a measurement.
    pub fn choose_scale(&self, view: &Viewport, shown: Option<Scale>) -> Scale {
        let points = || self.curve.iter().chain(self.reference);
        if points().next().is_none() {
            let farthest = (self.unmeasured_until).map_or(USUAL_RPM, |rpm| rpm.max(USUAL_RPM));
            return Scale {
                rpm: Axis::new(0.0, farthest),
                value: Axis::new(0.0, EMPTY_VALUES),
                is_empty: true,
            };
        }
        let shown = shown.filter(|shown| !shown.is_empty);
        let rpm = (points().map(|point| point.rpm))
            .chain(self.unmeasured_until)
            .fold(LEAST_RPM, f64::max);
        // One scale for torque and power.
        let values = || visible_series(view).flat_map(|(_, value)| points().map(value));
        let lowest = values().fold(0.0, f64::min);
        let low = if lowest < NEGATIVE_NOISE { lowest } else { 0.0 };
        let high = values().fold(LEAST_VALUES, f64::max);
        Scale {
            rpm: Axis::grow(shown.map(|shown| shown.rpm), 0.0, rpm),
            value: Axis::grow(shown.map(|shown| shown.value), low, high),
            is_empty: false,
        }
    }

    /// Returns the samples under the pointer, if it is over the chart.
    pub fn draw(
        &self,
        ui: &mut Ui,
        area: Rect,
        u: f32,
        scale: Scale,
        view: &mut Viewport,
    ) -> Option<Reading> {
        let value = scale.value;
        let whole = scale.rpm.high;
        let range = view.range(whole);
        let rpm = Axis::exact(range);
        // The names of the axes are above the plot and below it.
        let plot_area =
            Rect::from_min_max(area.min + vec2(0.0, 2.3 * u), area.max - vec2(0.0, 1.5 * u));
        // Taken before the curves, so that these shapes lie under them.
        let under = ui.painter().add(Shape::Noop);
        let mut inside = ui.new_child(UiBuilder::new().max_rect(plot_area));
        let reference = reference_lines(self.reference, u, view);
        let points = reference_points(self.reference, u, view);
        let lines = self.lines(0.42 * u, view);
        let shown = build_plot(u, rpm, value).show(&mut inside, |plot| {
            plot.set_plot_bounds(PlotBounds::from_min_max(
                [rpm.low, value.low],
                [
                    rpm.high,
                    value.high + ABOVE_VALUES * (value.high - value.low),
                ],
            ));
            for line in reference.into_iter().chain(lines) {
                plot.line(line);
            }
            for points in points {
                plot.points(points);
            }
        });
        let position =
            |rpm, value| (shown.transform).position_from_point(&PlotPoint::new(rpm, value));
        let frame =
            Rect::from_two_pos(position(rpm.low, value.low), position(rpm.high, value.high));

        let line = Stroke::new(1.0, GRID);
        let mut shapes = vec![Shape::rect_stroke(frame, 0.0, line, StrokeKind::Middle)];
        for rpm in rpm.lines() {
            shapes.push(Shape::vline(position(rpm, 0.0).x, frame.y_range(), line));
        }
        for value in value.lines() {
            shapes.push(Shape::hline(frame.x_range(), position(0.0, value).y, line));
        }
        for (from, to) in self.gaps() {
            let band = position(from, 0.0).x..=position(to, 0.0).x;
            let band = Rect::from_x_y_ranges(band, frame.y_range()).intersect(frame);
            let stroke = Stroke::new(0.15 * u, YELLOW.gamma_multiply(0.7));
            add_stripes(&mut shapes, band, 1.2 * u, stroke);
        }
        ui.painter().set(under, Shape::Vec(shapes));

        if let Some(last) = self.curve.last().filter(|last| range.contains(last.rpm)) {
            for (color, value) in visible_series(view) {
                let ring = Stroke::new(0.16 * u, PANEL);
                (ui.painter()).circle(position(last.rpm, value(last)), 0.5 * u, color, ring);
            }
        }
        let reading = self.read(&shown.response, &shown.transform, range, view, u);
        if let Some(reading) = &reading {
            let x = position(reading.rpm, 0.0).x;
            (ui.painter()).vline(x, frame.y_range(), Stroke::new(0.1 * u, TEXT));
            for point in [reading.reference, reading.shown].into_iter().flatten() {
                for (color, value) in visible_series(view) {
                    let ring = Stroke::new(0.2 * u, color);
                    (ui.painter()).circle(position(point.rpm, value(&point)), 0.5 * u, PANEL, ring);
                }
            }
        }
        let text = |ui: &mut Ui, at, align, text: &str, font| {
            let galley = ui.painter().layout_no_wrap(text.to_owned(), font, TEXT);
            put(ui, at, align, text, galley);
        };
        let font = theme::regular(1.25 * u);
        text(
            ui,
            area.left_top(),
            Align2::LEFT_TOP,
            "Moment [N·m]",
            font.clone(),
        );
        text(
            ui,
            area.right_top(),
            Align2::RIGHT_TOP,
            "Moc [KM]",
            font.clone(),
        );
        let below = pos2(frame.center().x, area.bottom());
        text(ui, below, Align2::CENTER_BOTTOM, "RPM", font);
        if let Some(note) = self.empty_note {
            let at = frame.center_top() + vec2(0.0, 1.6 * u);
            text(ui, at, Align2::CENTER_CENTER, note, theme::bold(1.4 * u));
        }
        announce(ui, frame, "Wykres momentu i mocy");
        change_range(ui, &shown.response, &shown.transform, whole, view);
        reading
    }

    fn read(
        &self,
        response: &Response,
        transform: &PlotTransform,
        range: Range,
        view: &Viewport,
        u: f32,
    ) -> Option<Reading> {
        let pointer = point_over(response, transform)?;
        let at = transform.value_from_position(pointer);
        let pointer = Pointer {
            rpm: at.x.clamp(range.low, range.high),
            value: at.y,
        };
        let tolerance = f64::from(u) / transform.dpos_dvalue_x();
        let find = |curve| find_nearest(curve, pointer, range, view, tolerance);
        Some(Reading {
            rpm: pointer.rpm,
            shown: find(self.curve),
            reference: find(self.reference),
        })
    }

    fn lines(&self, width: f32, view: &Viewport) -> Vec<Line<'static>> {
        let parts = unbroken_parts(self.curve).flat_map(|part| draw_part(part, view));
        parts.map(|line| line.width(width)).collect()
    }

    /// RPM between which nothing was measured, from the lower to the higher.
    fn gaps(&self) -> Vec<(f64, f64)> {
        let ends = self.curve.windows(2).filter_map(|pair| match pair {
            [before, after] if after.starts_line => Some((before.rpm, after.rpm)),
            _ => None,
        });
        let last = self.curve.last().map(|point| point.rpm);
        ends.chain(last.zip(self.unmeasured_until))
            .map(|(from, to)| (from.min(to), from.max(to)))
            .collect()
    }
}

/// A drag that began on the chart is reported also outside of it.
fn point_over(response: &Response, transform: &PlotTransform) -> Option<Pos2> {
    (response.hover_pos()).filter(|pointer| transform.frame().contains(*pointer))
}

/// The wheel zooms, a drag moves and a double click shows everything. The next
/// pass already has the new range.
fn change_range(
    ui: &Ui,
    response: &Response,
    transform: &PlotTransform,
    whole: f64,
    view: &mut Viewport,
) {
    let before = view.clone();
    // Not when an open list or a question covers the chart.
    if let Some(pointer) = point_over(response, transform) {
        let wheel = ui.input(|input| input.smooth_scroll_delta().y);
        if wheel != 0.0 {
            let rpm = transform.value_from_position(pointer).x;
            view.zoom(whole, rpm, f64::from(-wheel / WHEEL_TRAVEL).exp());
        }
    }
    if response.dragged_by(PointerButton::Primary) {
        let moved = f64::from(response.drag_delta().x) / transform.dpos_dvalue_x();
        view.shift(whole, -moved);
    }
    if response.double_clicked() {
        view.show_all();
    }
    if *view != before {
        ui.request_repaint();
    }
}

type Value = fn(&CurvePoint) -> f64;

fn visible_series(view: &Viewport) -> impl Iterator<Item = (Color32, Value)> {
    let torque: Value = |point| point.torque;
    let power: Value = |point| point.power;
    [
        (Series::Torque, TORQUE, torque),
        (Series::Power, POWER, power),
    ]
    .into_iter()
    .filter(|(series, ..)| view.shows(*series))
    .map(|(_, color, value)| (color, value))
}

fn draw_part(part: &[CurvePoint], view: &Viewport) -> impl Iterator<Item = Line<'static>> {
    visible_series(view).map(|(color, value)| {
        let points = part.iter().map(|point| [point.rpm, value(point)]);
        Line::new("", PlotPoints::from_iter(points)).color(color)
    })
}

fn reference_lines(curve: &[CurvePoint], u: f32, view: &Viewport) -> Vec<Line<'static>> {
    let style = LineStyle::Dashed { length: 0.9 * u };
    let parts = unbroken_parts(curve).filter(|part| part.len() > 1);
    let parts = parts.flat_map(|part| draw_part(part, view));
    parts
        .map(|line| line.width(0.24 * u).style(style))
        .collect()
}

/// Samples without a line on any side. A line of one point would be too small.
fn reference_points(curve: &[CurvePoint], u: f32, view: &Viewport) -> Vec<Points<'static>> {
    let alone = || {
        unbroken_parts(curve)
            .filter(|part| part.len() == 1)
            .flatten()
    };
    let points = visible_series(view).map(|(color, value)| {
        let points = alone().map(|point| [point.rpm, value(point)]);
        Points::new("", PlotPoints::from_iter(points))
            .color(color)
            .radius(0.35 * u)
    });
    points.collect()
}

/// Both axes of the chart when everything is visible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scale {
    rpm: Axis,
    /// Torque and power.
    value: Axis,
    /// Without samples the ranges are only usual ones.
    is_empty: bool,
}

impl Scale {
    pub fn shows(&self, rpm: f64, view: &Viewport) -> bool {
        view.range(self.rpm.high).contains(rpm)
    }
}

/// From one line of the grid to another.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Axis {
    low: f64,
    high: f64,
    step: f64,
}

impl Axis {
    fn new(low: f64, high: f64) -> Self {
        let step = choose_step(high - low);
        Self {
            low: (low / step).floor() * step,
            high: (high / step).ceil() * step,
            step,
        }
    }

    /// Keeps the axis that was `shown` as long as everything fits in it.
    fn grow(shown: Option<Self>, low: f64, high: f64) -> Self {
        match shown {
            Some(shown) if shown.low <= low && high <= shown.high => shown,
            Some(shown) => Self::new(low.min(shown.low), high.max(shown.high)),
            None => Self::new(low, high),
        }
    }

    /// Begins and ends between the lines of the grid, too.
    fn exact(range: Range) -> Self {
        Self {
            low: range.low,
            high: range.high,
            step: choose_step(range.high - range.low),
        }
    }

    /// Where the grid has its lines.
    fn lines(self) -> impl Iterator<Item = f64> {
        // Adding zero takes the sign from a negative one.
        let first = (self.low / self.step - 0.01).ceil() + 0.0;
        let numbers = std::iter::successors(Some(first), |number| Some(number + 1.0));
        numbers
            .map(move |number| number * self.step)
            .take_while(move |line| *line <= self.high + 0.01 * self.step)
    }

    fn describe(self, line: f64) -> String {
        rounded(line, usize::from(self.step < 1.0))
    }
}

/// 1, 2 or 5 with zeros, so that the numbers on the axis stay round.
fn choose_step(range: f64) -> f64 {
    let smallest = range / MOST_INTERVALS;
    let power = 10_f64.powf(smallest.log10().floor());
    let steps = [1.0, 2.0, 5.0].map(|step| step * power);
    let step = steps.into_iter().find(|step| *step >= smallest);
    step.unwrap_or(10.0 * power)
}

fn unbroken_parts(curve: &[CurvePoint]) -> impl Iterator<Item = &[CurvePoint]> {
    curve.chunk_by(|_, next| !next.starts_line)
}

fn build_plot(u: f32, rpm: Axis, value: Axis) -> Plot<'static> {
    let style = |axis: AxisHints<'static>, width: f32| {
        axis.tick_label_font(theme::regular(1.25 * u))
            .tick_label_color(TEXT)
            .min_thickness(width * u)
    };
    // The number of the lowest line would meet the first number of RPM.
    let name_value = move |mark: GridMark, _: &RangeInclusive<f64>| {
        if mark.value == value.low {
            String::new()
        } else {
            value.describe(mark.value)
        }
    };
    let name_rpm = move |mark: GridMark, _: &RangeInclusive<f64>| rpm.describe(mark.value);
    // The right axis also leaves the place for a half of the last number of RPM.
    let right = style(AxisHints::new_y(), 3.2).placement(HPlacement::Right);
    Plot::new("curve")
        .show_background(false)
        .show_crosshair(false)
        .allow_zoom(false)
        .allow_drag(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .allow_axis_zoom_drag(false)
        .allow_double_click_reset(false)
        .label_formatter(|_| None)
        // Its lines would go beyond the highest number.
        .show_grid(false)
        .x_grid_spacer(move |_| mark_lines(rpm))
        .y_grid_spacer(move |_| mark_lines(value))
        .custom_x_axes(vec![style(AxisHints::new_x(), 1.8).formatter(name_rpm)])
        .custom_y_axes(vec![
            style(AxisHints::new_y(), 3.2).formatter(name_value),
            right.formatter(name_value),
        ])
}

fn mark_lines(axis: Axis) -> Vec<GridMark> {
    let marks = axis.lines().map(|value| GridMark {
        value,
        step_size: axis.step,
    });
    marks.collect()
}

/// Slanted lines cut to the band. egui cannot fill a shape with a pattern.
fn add_stripes(stripes: &mut Vec<Shape>, band: Rect, spacing: f32, stroke: Stroke) {
    if !band.is_positive() {
        return;
    }
    // Every line goes up to the right from `start` on the extended lower edge.
    let mut start = band.left() - band.height();
    while start < band.right() {
        let from = start.max(band.left());
        let to = (start + band.height()).min(band.right());
        let point = |x: f32| pos2(x, band.bottom() - (x - start));
        if from < to {
            stripes.push(Shape::line_segment([point(from), point(to)], stroke));
        }
        start += spacing;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::tests::draw_shapes;
    use crate::theme::Look;
    use eframe::egui::{
        Context, Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput, TouchPhase,
    };
    use eframe::epaint::ColorMode;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use std::time::Duration;

    fn point(rpm: f64, starts_line: bool) -> CurvePoint {
        CurvePoint {
            elapsed: Duration::ZERO,
            rpm,
            torque: 1.0,
            power: 1.0,
            starts_line,
        }
    }

    fn chart(curve: &[CurvePoint], unmeasured_until: Option<f64>) -> Chart<'_> {
        Chart {
            curve,
            reference: &[],
            unmeasured_until,
            empty_note: None,
        }
    }

    #[test]
    fn curve_is_drawn_in_unbroken_parts() {
        let curve = [
            point(1.0, true),
            point(2.0, false),
            point(3.0, true),
            point(4.0, true),
            point(5.0, false),
        ];
        let parts: Vec<_> = unbroken_parts(&curve).map(<[_]>::len).collect();
        assert_eq!(parts, [2, 1, 2]);
        assert_eq!(unbroken_parts(&[]).count(), 0);
    }

    #[test]
    fn hatch_covers_every_break_of_the_line() {
        // The engine may also slow down while nothing is measured.
        let curve = [
            point(1000.0, true),
            point(2000.0, false),
            point(3000.0, true),
            point(2500.0, true),
        ];
        let gaps = [(2000.0, 3000.0), (2500.0, 3000.0)];
        assert_eq!(chart(&curve, None).gaps(), gaps);
        assert_eq!(chart(&curve, Some(4000.0)).gaps()[2], (2500.0, 4000.0));
        assert_eq!(chart(&[], Some(4000.0)).gaps(), []);
    }

    fn sample(rpm: f64, torque: f64, power: f64) -> CurvePoint {
        CurvePoint {
            torque,
            power,
            ..point(rpm, true)
        }
    }

    /// The ends of both axes: RPM, the lowest and the highest value.
    fn ends(scale: Scale) -> (f64, f64, f64) {
        assert_eq!(scale.rpm.low, 0.0);
        (scale.rpm.high, scale.value.low, scale.value.high)
    }

    fn scale_of(curve: &[CurvePoint]) -> (f64, f64, f64) {
        ends(chart(curve, None).choose_scale(&Viewport::default(), None))
    }

    #[test]
    fn axes_end_with_the_first_line_of_the_grid_above_the_samples() {
        assert_eq!(scale_of(&[]), (14_000.0, 0.0, 5.0));
        for (rpm, power, expected) in [
            (11_000.0, 2.17, (12_000.0, 0.0, 2.5)),
            (10_000.0, 2.0, (10_000.0, 0.0, 2.0)),
            (10_001.0, 2.01, (12_000.0, 0.0, 2.5)),
            (600.0, 0.03, (2000.0, 0.0, 1.0)),
            (2000.0, 1.0, (2000.0, 0.0, 1.0)),
            (14_350.0, 5.01, (16_000.0, 0.0, 6.0)),
            (17_000.0, 61.0, (20_000.0, 0.0, 70.0)),
        ] {
            assert_eq!(scale_of(&[sample(rpm, 0.02, power)]), expected);
            assert_eq!(scale_of(&[sample(rpm, power, 0.02)]), expected);
        }
        // A small negative torque is only noise.
        assert_eq!(scale_of(&[sample(600.0, -0.5, 0.0)]), (2000.0, 0.0, 1.0));
        let negative = scale_of(&[sample(600.0, -3.0, 61.0)]);
        assert_eq!(negative, (2000.0, -10.0, 70.0));
    }

    #[test]
    fn axes_cover_both_curves_but_only_the_visible_series() {
        let (low, high) = ([sample(9000.0, 1.0, 0.5)], [sample(15_000.0, 3.0, 8.0)]);
        for (curve, reference) in [(&low[..], &high[..]), (&high, &low), (&[], &high)] {
            let chart = Chart {
                reference,
                ..chart(curve, None)
            };
            let mut view = Viewport::default();
            assert_eq!(ends(chart.choose_scale(&view, None)), (16_000.0, 0.0, 8.0));
            view.toggle(Series::Power);
            assert_eq!(ends(chart.choose_scale(&view, None)), (16_000.0, 0.0, 3.0));
        }
    }

    #[test]
    fn axes_only_grow_in_a_measurement() {
        let view = Viewport::default();
        let mut shown = None;
        let mut follow = |curve: &[CurvePoint], unmeasured_until| {
            let scale = chart(curve, unmeasured_until).choose_scale(&view, shown);
            shown = Some(scale);
            ends(scale)
        };
        // The usual ranges make place for the first sample.
        assert_eq!(follow(&[], None), (14_000.0, 0.0, 5.0));
        assert_eq!(follow(&[], Some(15_000.0)), (16_000.0, 0.0, 5.0));
        let mut curve = vec![sample(1500.0, 1.41, 0.2)];
        assert_eq!(follow(&curve, None), (2000.0, 0.0, 1.6));
        // The engine slows down again while nothing is measured.
        assert_eq!(follow(&curve, Some(5000.0)), (5000.0, 0.0, 1.6));
        assert_eq!(follow(&curve, Some(3000.0)), (5000.0, 0.0, 1.6));
        // Without the axes shown before, this grid would end with 1.5.
        curve.push(sample(3000.0, -0.6, 0.2));
        assert_eq!(scale_of(&curve).2, 1.5);
        assert_eq!(follow(&curve, None), (5000.0, -1.0, 2.0));
        curve.push(sample(5100.0, 2.01, 0.2));
        assert_eq!(follow(&curve, None), (6000.0, -1.0, 2.5));
    }

    #[test]
    fn every_growth_ends_with_a_line_of_the_grid() {
        let mut shown = Axis::new(0.0, 1.0);
        for hundredths in 100..3000_u32 {
            let high = f64::from(hundredths) / 100.0;
            let next = Axis::grow(Some(shown), 0.0, high);
            assert_eq!(next, Axis::new(0.0, high));
            assert!(next.high >= shown.high && next.high >= high, "{high}");
            assert!(next.high - high < next.step, "{high}");
            shown = next;
        }
    }

    #[test]
    fn highest_line_of_a_curve_is_whole() {
        // Both the grid and the samples end with 2.
        let last = CurvePoint {
            starts_line: false,
            ..sample(6000.0, 2.0, 0.1)
        };
        let curve = [sample(1000.0, 2.0, 0.1), last];
        let mut look = Look::new(None);
        let mut harness = Harness::builder()
            .with_size(vec2(1280.0, 720.0))
            .build_ui(|ui| {
                if look.prepare(ui.ctx(), 12.8) {
                    draw(&chart(&curve, None), ui, 12.8, &mut Viewport::default());
                }
            });
        harness.run_steps(3);
        let mut lines = 0;
        let top = harness.get_by_label("Wykres momentu i mocy").rect().top();
        for clipped in &harness.output().shapes {
            // The grid ends with the highest number.
            if let Shape::LineSegment { points, .. } = &clipped.shape {
                assert!(points.iter().all(|point| point.y >= top - 0.01));
            }
            if let Shape::Path(path) = &clipped.shape
                && path.stroke.color == ColorMode::Solid(TORQUE)
            {
                let highest = path.points[0].y - path.stroke.width / 2.0;
                assert!(highest >= clipped.clip_rect.top(), "{highest}");
                lines += 1;
            }
        }
        assert_eq!(lines, 1);
    }

    #[test]
    fn numbers_of_a_small_scale_have_a_comma() {
        let curve = [sample(11_000.0, 2.17, 0.1)];
        let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
            draw(&chart(&curve, None), ui, u, &mut Viewport::default());
        });
        let texts = shapes.iter().filter_map(|shape| match shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        });
        let texts: Vec<_> = texts.collect();
        for number in ["0,5", "1,0", "1,5", "2,0", "2,5"] {
            let both = texts.iter().filter(|text| **text == number).count();
            assert_eq!(both, 2, "{number} {texts:?}");
        }
        assert!(texts.contains(&"12000") && !texts.contains(&"14000"));
    }

    fn draw(chart: &Chart, ui: &mut Ui, u: f32, view: &mut Viewport) -> Option<Reading> {
        let scale = chart.choose_scale(view, None);
        chart.draw(ui, ui.max_rect(), u, scale, view)
    }

    #[test]
    fn reference_is_dashed_and_its_single_sample_is_a_point() {
        let whole = [point(1000.0, true), point(6000.0, false)];
        let single = [point(3000.0, true)];
        let count = |curve: &[CurvePoint], reference: &[CurvePoint]| {
            let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
                let chart = Chart {
                    reference,
                    ..chart(curve, None)
                };
                draw(&chart, ui, u, &mut Viewport::default());
            });
            let is_power = |color: &Color32| *color == POWER;
            let dashes = (shapes.iter()).filter(
                |shape| matches!(shape, Shape::LineSegment { stroke, .. } if is_power(&stroke.color)),
            );
            let circles = (shapes.iter())
                .filter(|shape| matches!(shape, Shape::Circle(circle) if is_power(&circle.fill)));
            (dashes.count(), circles.count())
        };
        assert_eq!(count(&whole, &[]), (0, 1));
        let (dashes, circles) = count(&[], &whole);
        assert!(dashes > 10 && circles == 0, "{dashes} {circles}");
        assert_eq!(count(&[], &single), (0, 1));
    }

    /// The chart after these events, with what it says about the pointer.
    fn follow(
        chart: &Chart,
        view: &mut Viewport,
        events: impl IntoIterator<Item = Vec<Event>>,
    ) -> Option<Reading> {
        let window = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 720.0));
        let ctx = Context::default();
        let mut look = Look::new(None);
        let mut reading = None;
        let events = [vec![], vec![], vec![]].into_iter().chain(events);
        for (pass, events) in events.enumerate() {
            let input = RawInput {
                screen_rect: Some(window),
                time: Some(0.01 * pass as f64),
                events,
                ..RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                if look.prepare(ui.ctx(), 12.8) {
                    reading = draw(chart, ui, 12.8, view);
                }
            });
            output.textures_delta.clear();
        }
        reading
    }

    /// On a chart up to 12 000 RPM.
    fn at(rpm: f64) -> Pos2 {
        // The frame lies between the numbers of both axes.
        let share = rpm as f32 / 12_000.0;
        pos2(3.2 * 12.8 + share * (1280.0 - 6.4 * 12.8), 300.0)
    }

    fn move_to(rpm: f64) -> Vec<Event> {
        vec![Event::PointerMoved(at(rpm))]
    }

    fn press(rpm: f64, pressed: bool) -> Vec<Event> {
        vec![Event::PointerButton {
            pos: at(rpm),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }]
    }

    #[test]
    fn wheel_drag_and_double_click_change_the_range() {
        let curve = [point(1000.0, true), point(12_000.0, false)];
        let chart = chart(&curve, None);
        let mut view = Viewport::default();
        let wheel = |lines| {
            let turn = Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, lines),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            };
            let mut events = vec![move_to(8000.0), vec![turn]];
            // The wheel turns smoothly.
            events.extend(vec![vec![]; 60]);
            events
        };
        let before = follow(&chart, &mut view, [move_to(8000.0)]).unwrap();
        follow(&chart, &mut view, wheel(3.0));
        let near = view.range(12_000.0);
        assert!(near.low > 1000.0 && near.high < 11_500.0, "{near:?}");
        let after = follow(&chart, &mut view, [move_to(8000.0)]).unwrap();
        assert!((before.rpm - after.rpm).abs() < 5.0, "{before:?} {after:?}");

        let drag = |from, to| {
            [
                move_to(from),
                press(from, true),
                move_to(to),
                press(to, false),
            ]
        };
        follow(&chart, &mut view, drag(8000.0, 9000.0));
        let moved = view.range(12_000.0);
        assert!(moved.low < near.low - 300.0, "{near:?} {moved:?}");
        assert!((moved.high - moved.low - near.high + near.low).abs() < 0.01);

        follow(&chart, &mut view, wheel(-30.0));
        assert!(!view.is_zoomed());
        // Everything is visible, so there is nowhere to move.
        follow(&chart, &mut view, drag(8000.0, 9000.0));
        assert!(!view.is_zoomed());

        follow(&chart, &mut view, wheel(3.0));
        let click = [press(8000.0, true), press(8000.0, false)];
        let clicks = [move_to(8000.0)]
            .into_iter()
            .chain(click.clone())
            .chain(click);
        follow(&chart, &mut view, clicks);
        assert!(!view.is_zoomed());
    }

    #[test]
    fn pointer_reads_both_curves_and_nothing_outside() {
        let curve = [point(6900.0, true), point(7050.0, false)];
        let reference = [point(6990.0, true), point(12_000.0, false)];
        let chart = Chart {
            reference: &reference,
            ..chart(&curve, None)
        };
        let mut view = Viewport::default();
        let reading = follow(&chart, &mut view, [move_to(7000.0)]).unwrap();
        assert!((reading.rpm - 7000.0).abs() < 12.0, "{reading:?}");
        let found = [reading.shown, reading.reference].map(|point| point.map(|point| point.rpm));
        assert_eq!(found, [Some(7050.0), Some(6990.0)]);
        // On the numbers of the axis, not on the chart.
        let outside = vec![Event::PointerMoved(pos2(10.0, 300.0))];
        assert_eq!(follow(&chart, &mut view, [outside]), None);
        assert_eq!(follow(&chart, &mut view, []), None);
    }

    #[test]
    fn hidden_series_disappears_from_both_curves() {
        let curve = [point(1000.0, true), point(6000.0, false)];
        let reference = [
            point(2000.0, true),
            point(9000.0, false),
            point(9500.0, true),
        ];
        for (series, hidden, visible) in [
            (Series::Torque, TORQUE, POWER),
            (Series::Power, POWER, TORQUE),
        ] {
            let mut view = Viewport::default();
            view.toggle(series);
            let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
                let chart = Chart {
                    reference: &reference,
                    ..chart(&curve, None)
                };
                draw(&chart, ui, u, &mut view);
            });
            let count = |color: Color32| {
                let drawn = shapes.iter().filter(|shape| match shape {
                    Shape::LineSegment { stroke, .. } => stroke.color == color,
                    Shape::Circle(circle) => circle.fill == color,
                    Shape::Path(path) => path.stroke.color == ColorMode::Solid(color),
                    _ => false,
                });
                drawn.count()
            };
            assert_eq!(count(hidden), 0);
            // The dashes, the line, the single sample and the current point.
            assert!(count(visible) > 10);
        }
    }

    #[test]
    fn current_point_is_drawn_only_inside_the_range() {
        let mut view = Viewport::default();
        // From 4000 to 8000 RPM.
        view.zoom(14_000.0, 0.0, 4.0 / 14.0);
        view.shift(14_000.0, 4000.0);
        for (rpm, visible) in [
            (3999.0, false),
            (4000.0, true),
            (8000.0, true),
            (8001.0, false),
        ] {
            let curve = [point(rpm, true)];
            assert_eq!(
                chart(&curve, None)
                    .choose_scale(&view, None)
                    .shows(rpm, &view),
                visible,
                "{rpm}"
            );
            let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
                draw(&chart(&curve, None), ui, u, &mut view);
            });
            let drawn = shapes.iter().any(|shape| matches!(shape, Shape::Circle(_)));
            assert_eq!(drawn, visible, "{rpm}");
        }
    }

    #[test]
    fn whole_axis_begins_with_zero_without_a_sign() {
        let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
            draw(&chart(&[], None), ui, u, &mut Viewport::default());
        });
        let texts = shapes.iter().filter_map(|shape| match shape {
            Shape::Text(text) => Some(text.galley.text()),
            _ => None,
        });
        let texts: Vec<_> = texts.collect();
        assert!(texts.contains(&"0") && !texts.contains(&"-0"), "{texts:?}");
    }

    #[test]
    fn grid_of_a_zoomed_chart_has_round_numbers() {
        let mut view = Viewport::default();
        view.zoom(14_000.0, 7000.0, 0.21);
        let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
            draw(&chart(&[], None), ui, u, &mut view);
        });
        let texts = shapes.iter().filter_map(|shape| match shape {
            Shape::Text(text) => text.galley.text().parse::<f64>().ok(),
            _ => None,
        });
        let numbers: Vec<_> = texts.filter(|number| *number > 100.0).collect();
        assert_eq!(numbers, [6000.0, 6500.0, 7000.0, 7500.0, 8000.0]);
    }

    #[test]
    fn stripes_stay_in_their_band() {
        for width in [0.5, 30.0, 700.0] {
            let band = Rect::from_min_size(pos2(100.0, 50.0), vec2(width, 300.0));
            let mut stripes = Vec::new();
            add_stripes(&mut stripes, band, 12.0, Stroke::new(1.0, Color32::WHITE));
            assert!(!stripes.is_empty());
            for stripe in stripes {
                let Shape::LineSegment { points, .. } = stripe else {
                    panic!("{stripe:?}");
                };
                for end in points {
                    assert!(band.expand(0.01).contains(end), "{end:?}");
                }
            }
        }
    }

    #[test]
    fn only_a_chart_with_a_break_is_hatched() {
        let count = |curve: &[CurvePoint], until| {
            let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
                draw(&chart(curve, until), ui, u, &mut Viewport::default());
            });
            let color = YELLOW.gamma_multiply(0.7);
            let stripes = shapes.iter().filter(
                |shape| matches!(shape, Shape::LineSegment { stroke, .. } if stroke.color == color),
            );
            stripes.count()
        };
        let whole = [point(1000.0, true), point(6000.0, false)];
        let broken = [point(1000.0, true), point(6000.0, true)];
        assert_eq!(count(&whole, None), 0);
        assert!(count(&broken, None) > 10);
        assert!(count(&whole, Some(9000.0)) > 10);
    }
}
