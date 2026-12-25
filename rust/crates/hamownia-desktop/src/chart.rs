//! Torque and power against RPM, in the order of the samples and without any
//! smoothing.

use crate::cursor::{Pointer, find_nearest};
use crate::paint::{announce, put};
use crate::theme::{self, GRID, PANEL, POWER, TEXT, TORQUE, YELLOW};
use crate::viewport::{Range, Series, Viewport};
use eframe::egui::{
    Align2, Color32, PointerButton, Pos2, Rect, Response, Shape, Stroke, StrokeKind, Ui, UiBuilder,
    pos2, vec2,
};
use egui_plot::{
    AxisHints, GridInput, GridMark, HPlacement, Line, LineStyle, Plot, PlotBounds, PlotPoint,
    PlotPoints, PlotTransform, Points,
};
use hamownia_infrastructure::live::CurvePoint;
use std::ops::RangeInclusive;

/// The axes show at least this much. They grow only when a run goes beyond it.
const RPM_RANGE: f64 = 14_000.0;
const VALUE_RANGE: f64 = 5.0;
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
    pub fn shows(&self, rpm: f64, view: &Viewport) -> bool {
        view.range(self.rpm_axis().high).contains(rpm)
    }

    /// Returns the samples under the pointer, if it is over the chart.
    pub fn draw(&self, ui: &mut Ui, area: Rect, u: f32, view: &mut Viewport) -> Option<Reading> {
        let value = self.value_axis();
        let whole = self.rpm_axis().high;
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
                [rpm.high, value.high],
            ));
            for line in reference.into_iter().chain(lines) {
                plot.line(line);
            }
            for points in points {
                plot.points(points);
            }
        });
        let frame = *shown.transform.frame();
        let position =
            |rpm, value| (shown.transform).position_from_point(&PlotPoint::new(rpm, value));

        // The grid may lose its lines exactly at the edges.
        let edge = Stroke::new(1.0, GRID);
        let mut shapes = vec![Shape::rect_stroke(frame, 0.0, edge, StrokeKind::Middle)];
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

    fn rpm_axis(&self) -> Axis {
        let points = self.curve.iter().chain(self.reference);
        let points = points.map(|point| point.rpm);
        Axis::new(
            0.0,
            points
                .chain(self.unmeasured_until)
                .fold(RPM_RANGE, f64::max),
        )
    }

    /// One scale for torque and power.
    fn value_axis(&self) -> Axis {
        let points = || self.curve.iter().chain(self.reference);
        let values = || points().flat_map(|point| [point.torque, point.power]);
        let lowest = values().fold(0.0, f64::min);
        let low = if lowest < NEGATIVE_NOISE { lowest } else { 0.0 };
        Axis::new(low, values().fold(VALUE_RANGE, f64::max))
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

    /// Begins and ends between the lines of the grid, too.
    fn exact(range: Range) -> Self {
        Self {
            low: range.low,
            high: range.high,
            step: choose_step(range.high - range.low),
        }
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
            mark.value.to_string()
        }
    };
    let name_rpm = |mark: GridMark, _: &RangeInclusive<f64>| mark.value.to_string();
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
        .grid_color(GRID)
        .grid_fade(0.0)
        .x_grid_spacer(move |input| mark_lines(input, rpm.step))
        .y_grid_spacer(move |input| mark_lines(input, value.step))
        .custom_x_axes(vec![style(AxisHints::new_x(), 1.8).formatter(name_rpm)])
        .custom_y_axes(vec![
            style(AxisHints::new_y(), 3.2).formatter(name_value),
            right.formatter(name_value),
        ])
}

fn mark_lines(input: GridInput, step: f64) -> Vec<GridMark> {
    let mut marks = Vec::new();
    // Adding zero takes the sign from a negative one.
    let mut number = (input.bounds.0 / step - 0.01).ceil() + 0.0;
    while number * step <= input.bounds.1 + 0.01 * step {
        marks.push(GridMark {
            value: number * step,
            step_size: step,
        });
        number += 1.0;
    }
    marks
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

    #[test]
    fn axes_grow_with_the_run_to_a_round_number() {
        let axis = |low, high, step| Axis { low, high, step };
        assert_eq!(chart(&[], None).rpm_axis(), axis(0.0, 14_000.0, 2000.0));
        assert_eq!(chart(&[], None).value_axis(), axis(0.0, 5.0, 1.0));
        for (power, high) in [(5.0, 5.0), (5.01, 6.0)] {
            let curve = [CurvePoint {
                power,
                ..point(9000.0, true)
            }];
            assert_eq!(chart(&curve, None).value_axis(), axis(0.0, high, 1.0));
        }
        // The whole chart ends with a line of the grid.
        let slightly_beyond = [point(14_350.0, true)];
        let axis_beyond = chart(&slightly_beyond, None).rpm_axis();
        assert_eq!(axis_beyond, axis(0.0, 16_000.0, 2000.0));
        let curve = [
            CurvePoint {
                torque: -3.0,
                ..point(0.0, true)
            },
            CurvePoint {
                power: 61.0,
                ..point(17_000.0, false)
            },
        ];
        assert_eq!(chart(&curve, None).rpm_axis(), axis(0.0, 20_000.0, 5000.0));
        assert_eq!(chart(&curve, None).value_axis(), axis(-10.0, 70.0, 10.0));
    }

    #[test]
    fn both_curves_share_the_axes() {
        let high = |rpm, power| CurvePoint {
            power,
            ..point(rpm, true)
        };
        let (low, high) = ([high(9000.0, 5.0)], [high(15_000.0, 8.0)]);
        for (curve, reference) in [(&low, &high), (&high, &low)] {
            let chart = Chart {
                reference,
                ..chart(curve, None)
            };
            assert!(chart.rpm_axis().high >= 15_000.0);
            assert!(chart.value_axis().high >= 8.0);
        }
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
                chart.draw(ui, ui.max_rect(), u, &mut Viewport::default());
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
                    reading = chart.draw(ui, window, 12.8, view);
                }
            });
            output.textures_delta.clear();
        }
        reading
    }

    fn at(rpm: f64) -> Pos2 {
        // The frame lies between the numbers of both axes.
        let share = rpm as f32 / 14_000.0;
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
        let near = view.range(14_000.0);
        assert!(near.low > 1000.0 && near.high < 13_000.0, "{near:?}");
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
        let moved = view.range(14_000.0);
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
        let reference = [point(6990.0, true), point(9000.0, false)];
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
                chart.draw(ui, ui.max_rect(), u, &mut view);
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
            assert_eq!(chart(&curve, None).shows(rpm, &view), visible, "{rpm}");
            let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
                chart(&curve, None).draw(ui, ui.max_rect(), u, &mut view);
            });
            let drawn = shapes.iter().any(|shape| matches!(shape, Shape::Circle(_)));
            assert_eq!(drawn, visible, "{rpm}");
        }
    }

    #[test]
    fn whole_axis_begins_with_zero_without_a_sign() {
        let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
            chart(&[], None).draw(ui, ui.max_rect(), u, &mut Viewport::default());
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
            chart(&[], None).draw(ui, ui.max_rect(), u, &mut view);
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
                chart(curve, until).draw(ui, ui.max_rect(), u, &mut Viewport::default());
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
