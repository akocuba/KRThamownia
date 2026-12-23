//! Torque and power against RPM, in the order of the samples and without any
//! smoothing.

use crate::paint::{announce, put};
use crate::theme::{self, GRID, PANEL, POWER, TEXT, TORQUE, YELLOW};
use eframe::egui::{Align2, Rect, Shape, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2};
use egui_plot::{
    AxisHints, GridInput, GridMark, HPlacement, Line, LineStyle, Plot, PlotBounds, PlotPoint,
    PlotPoints, Points,
};
use hamownia_infrastructure::live::CurvePoint;
use std::ops::RangeInclusive;

/// The axes show at least this much. They grow only when a run goes beyond it.
const RPM_RANGE: f64 = 14_000.0;
const VALUE_RANGE: f64 = 35.0;
/// A small negative torque is only noise and does not need its own axis.
const NEGATIVE_NOISE: f64 = -0.5;
const MOST_INTERVALS: f64 = 8.0;

pub struct Chart<'a> {
    pub curve: &'a [CurvePoint],
    /// Drawn with dashed lines under the curve.
    pub reference: &'a [CurvePoint],
    /// Where the engine is now, when a measurement lasts but nothing is measured.
    pub unmeasured_until: Option<f64>,
    /// Shown instead of the curves.
    pub empty_note: Option<&'a str>,
}

impl Chart<'_> {
    pub fn draw(&self, ui: &mut Ui, area: Rect, u: f32) {
        let (rpm, value) = (self.rpm_axis(), self.value_axis());
        // The names of the axes are above the plot and below it.
        let plot_area =
            Rect::from_min_max(area.min + vec2(0.0, 2.3 * u), area.max - vec2(0.0, 1.5 * u));
        // Taken before the curves, so that these shapes lie under them.
        let under = ui.painter().add(Shape::Noop);
        let mut inside = ui.new_child(UiBuilder::new().max_rect(plot_area));
        let reference = reference_lines(self.reference, u);
        let points = reference_points(self.reference, u);
        let lines = self.lines(0.42 * u);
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

        if let Some(last) = self.curve.last() {
            for (value, color) in [(last.torque, TORQUE), (last.power, POWER)] {
                let ring = Stroke::new(0.16 * u, PANEL);
                (ui.painter()).circle(position(last.rpm, value), 0.5 * u, color, ring);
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
    }

    fn lines(&self, width: f32) -> Vec<Line<'static>> {
        let parts = unbroken_parts(self.curve).flat_map(draw_part);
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

fn draw_part(part: &[CurvePoint]) -> [Line<'static>; 2] {
    let line = |color, value: fn(&CurvePoint) -> f64| {
        let points = part.iter().map(|point| [point.rpm, value(point)]);
        Line::new("", PlotPoints::from_iter(points)).color(color)
    };
    [
        line(TORQUE, |point| point.torque),
        line(POWER, |point| point.power),
    ]
}

fn reference_lines(curve: &[CurvePoint], u: f32) -> Vec<Line<'static>> {
    let style = LineStyle::Dashed { length: 0.9 * u };
    let parts = unbroken_parts(curve).filter(|part| part.len() > 1);
    let parts = parts.flat_map(draw_part);
    parts
        .map(|line| line.width(0.24 * u).style(style))
        .collect()
}

/// Samples without a line on any side. A line of one point would be too small.
fn reference_points(curve: &[CurvePoint], u: f32) -> Vec<Points<'static>> {
    let alone = || {
        unbroken_parts(curve)
            .filter(|part| part.len() == 1)
            .flatten()
    };
    let points = |color, value: fn(&CurvePoint) -> f64| {
        let points = alone().map(|point| [point.rpm, value(point)]);
        Points::new("", PlotPoints::from_iter(points))
            .color(color)
            .radius(0.35 * u)
    };
    vec![
        points(TORQUE, |point| point.torque),
        points(POWER, |point| point.power),
    ]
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
    let mut number = (input.bounds.0 / step).round();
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
    use eframe::egui::Color32;

    fn point(rpm: f64, starts_line: bool) -> CurvePoint {
        CurvePoint {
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
        assert_eq!(chart(&[], None).value_axis(), axis(0.0, 35.0, 5.0));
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
        let (low, high) = ([high(9000.0, 35.0)], [high(15_000.0, 38.0)]);
        for (curve, reference) in [(&low, &high), (&high, &low)] {
            let chart = Chart {
                reference,
                ..chart(curve, None)
            };
            assert!(chart.rpm_axis().high >= 15_000.0);
            assert!(chart.value_axis().high >= 38.0);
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
                chart.draw(ui, ui.max_rect(), u);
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
                chart(curve, until).draw(ui, ui.max_rect(), u);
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
