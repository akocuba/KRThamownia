//! The real sample nearest to the pointer. Nothing is calculated between samples.

use crate::viewport::{Range, Series, Viewport};
use hamownia_infrastructure::live::CurvePoint;

/// The place of the pointer in the units of the axes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pointer {
    pub rpm: f64,
    /// Torque and power have a common scale.
    pub value: f64,
}

/// An engine passes the same RPM more than once. The nearest sample of every
/// such pass is a candidate, and among those as near as the nearest one, give
/// or take `tolerance` in RPM, the height of the pointer decides.
pub fn find_nearest(
    curve: &[CurvePoint],
    pointer: Pointer,
    range: Range,
    view: &Viewport,
    tolerance: f64,
) -> Option<CurvePoint> {
    let distance = |point: &CurvePoint| match range.contains(point.rpm) {
        true => (point.rpm - pointer.rpm).abs(),
        // Ends the pass, but is never chosen.
        false => f64::INFINITY,
    };
    let height = |point: &CurvePoint| {
        let series = [(Series::Torque, point.torque), (Series::Power, point.power)];
        let shown = series.into_iter().filter(|(series, _)| view.shows(*series));
        shown
            .map(|(_, value)| (value - pointer.value).abs())
            .fold(f64::INFINITY, f64::min)
    };
    let nearest = curve.iter().map(distance).min_by(f64::total_cmp)?;
    let farthest = (nearest.is_finite()).then_some(nearest + tolerance)?;
    let mut before = f64::INFINITY;
    // An engine that keeps the same RPM gives candidates of different heights.
    let mut steady = curve.chunk_by(|one, next| one.rpm == next.rpm).peekable();
    let candidates = std::iter::from_fn(|| {
        let samples = steady.next()?;
        let here = distance(samples.first()?);
        let after = (steady.peek().and_then(|next| next.first())).map_or(f64::INFINITY, distance);
        // Of two equally distant neighbors the earlier one.
        let is_nearest_in_pass = here < before && here <= after && here <= farthest;
        before = here;
        Some(if is_nearest_in_pass { samples } else { &[] })
    });
    candidates
        .flatten()
        // The first of equal ones.
        .min_by(|one, other| {
            (height(one).total_cmp(&height(other))).then(distance(one).total_cmp(&distance(other)))
        })
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const WHOLE: Range = Range {
        low: 0.0,
        high: 14_000.0,
    };
    /// About a unit of the window on the whole chart.
    const TOLERANCE: f64 = 200.0;

    /// Every sample comes a second after the previous one. Power is far below.
    fn curve(points: &[(f64, f64)]) -> Vec<CurvePoint> {
        let points = points.iter().enumerate();
        let points = points.map(|(index, &(rpm, torque))| CurvePoint {
            elapsed: Duration::from_secs(index as u64),
            rpm,
            torque,
            power: torque - 100.0,
            starts_line: index == 0,
        });
        points.collect()
    }

    fn find(points: &[(f64, f64)], rpm: f64, value: f64) -> Option<(f64, u64)> {
        let pointer = Pointer { rpm, value };
        let view = Viewport::default();
        find_nearest(&curve(points), pointer, WHOLE, &view, TOLERANCE)
            .map(|point| (point.rpm, point.elapsed.as_secs()))
    }

    #[test]
    fn nearest_real_sample_is_found() {
        let points = [(6900.0, 20.0), (7050.0, 21.0)];
        // Far above the curve the height changes nothing.
        for value in [0.0, 20.0, 35.0] {
            assert_eq!(find(&points, 7000.0, value), Some((7050.0, 1)));
            assert_eq!(find(&points, 6975.0, value), Some((6900.0, 0)));
            assert_eq!(find(&points, 13_000.0, value), Some((7050.0, 1)));
        }
        assert_eq!(find(&[(3000.0, 5.0)], 9000.0, 0.0), Some((3000.0, 0)));
        assert_eq!(find(&[], 7000.0, 20.0), None);
    }

    #[test]
    fn height_decides_when_the_engine_passes_the_same_rpm_again() {
        // The second pass is even a little farther from the pointer.
        for again in [7000.0, 7010.0] {
            let points = [
                (6000.0, 17.0),
                (7000.0, 18.2),
                (8000.0, 19.0),
                (again, 15.1),
                (6000.0, 14.0),
            ];
            assert_eq!(find(&points, 7000.0, 15.0), Some((again, 3)));
            assert_eq!(find(&points, 7000.0, 18.0), Some((7000.0, 1)));
        }
        // A pass that ended far away is not a candidate at any height.
        let points = [
            (5000.0, 10.0),
            (6000.0, 30.0),
            (5000.0, 10.0),
            (7000.0, 18.0),
        ];
        assert_eq!(find(&points, 7000.0, 30.0), Some((7000.0, 3)));
        // An engine that keeps its RPM under a growing load.
        let points = [
            (6000.0, 10.0),
            (7000.0, 12.0),
            (7000.0, 15.0),
            (7000.0, 18.0),
        ];
        assert_eq!(find(&points, 7100.0, 15.5), Some((7000.0, 2)));
        // The earlier of the same samples.
        let points = [(7000.0, 18.0), (8000.0, 19.0), (7000.0, 18.0)];
        assert_eq!(find(&points, 7000.0, 18.0), Some((7000.0, 0)));
    }

    #[test]
    fn leaving_the_chart_ends_a_pass() {
        let find = |points: &[(f64, f64)], range, rpm, value, tolerance| {
            let view = Viewport::default();
            find_nearest(
                &curve(points),
                Pointer { rpm, value },
                range,
                &view,
                tolerance,
            )
            .map(|point| (point.rpm, point.torque))
        };
        let range = |low, high| Range { low, high };
        // The engine returns from beyond the right edge a little closer to it.
        let points = [
            (7500.0, 18.0),
            (7930.0, 18.2),
            (8200.0, 18.5),
            (7950.0, 15.1),
            (7500.0, 14.0),
        ];
        for range in [range(4000.0, 8000.0), WHOLE] {
            let find = |value| find(&points, range, 7980.0, value, 65.0);
            assert_eq!(find(18.2), Some((7930.0, 18.2)));
            assert_eq!(find(15.1), Some((7950.0, 15.1)));
        }
        let points = [
            (7700.0, 19.0),
            (7880.0, 20.0),
            (8100.0, 20.5),
            (7890.0, 15.0),
            (7700.0, 14.0),
        ];
        for range in [range(5000.0, 8000.0), WHOLE] {
            let find = |value| find(&points, range, 7900.0, value, 49.0);
            assert_eq!(find(20.0), Some((7880.0, 20.0)));
            assert_eq!(find(15.0), Some((7890.0, 15.0)));
        }
        // The same behind the left edge, with more samples beyond it.
        let points = [
            (4500.0, 14.0),
            (4070.0, 15.1),
            (3900.0, 15.5),
            (3800.0, 17.0),
            (4050.0, 18.2),
            (4500.0, 18.0),
        ];
        for range in [range(4000.0, 8000.0), WHOLE] {
            let find = |value| find(&points, range, 4020.0, value, 65.0);
            assert_eq!(find(15.1), Some((4070.0, 15.1)));
            assert_eq!(find(18.2), Some((4050.0, 18.2)));
        }
    }

    #[test]
    fn steady_rpm_on_the_way_to_a_nearer_sample_is_not_a_pass() {
        let up = [(7000.0, 12.0), (7000.0, 15.0), (7050.0, 18.0)];
        let down = [(7050.0, 18.0), (7000.0, 15.0), (7000.0, 12.0)];
        for value in [12.0, 15.0, 18.0] {
            assert_eq!(find(&up, 7100.0, value), Some((7050.0, 2)));
            assert_eq!(find(&down, 7100.0, value), Some((7050.0, 0)));
        }
    }

    #[test]
    fn hidden_series_and_samples_beyond_the_chart_do_not_count() {
        let mut points = curve(&[(7000.0, 30.0), (8000.0, 25.0), (7000.0, 20.0)]);
        points[0].power = 10.0;
        points[2].power = 18.0;
        let pointer = Pointer {
            rpm: 7000.0,
            value: 11.0,
        };
        let mut view = Viewport::default();
        let find = |view: &Viewport, range| {
            find_nearest(&points, pointer, range, view, TOLERANCE)
                .map(|point| point.elapsed.as_secs())
        };
        assert_eq!(find(&view, WHOLE), Some(0));
        view.toggle(Series::Power);
        assert_eq!(find(&view, WHOLE), Some(2));
        let range = Range {
            low: 7500.0,
            high: 9000.0,
        };
        assert_eq!(find(&view, range), Some(1));
        let range = Range {
            low: 9000.0,
            high: 10_000.0,
        };
        assert_eq!(find(&view, range), None);
    }
}
