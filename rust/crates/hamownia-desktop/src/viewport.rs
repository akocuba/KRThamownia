//! What the operator has chosen to see on the chart. It changes neither the
//! measurement nor what is saved.

use hamownia_infrastructure::settings::ChartSettings;

/// The closest look. A few samples would fill a narrower one.
const NARROWEST: f64 = 800.0;
/// The end of the chart without samples. A chosen range up to it stays also when
/// the samples of the next measurement end earlier.
pub const USUAL_RPM: f64 = 14_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Series {
    Torque,
    Power,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Viewport {
    /// `None` shows everything, also what comes later.
    zoomed: Option<Range>,
    /// Only one, so that something is always visible.
    hidden: Option<Series>,
    /// Without the plates of the numbers and the list of measurements.
    pub is_large: bool,
}

/// RPM on the chart. Both ends are visible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Range {
    pub low: f64,
    pub high: f64,
}

impl Range {
    pub fn contains(&self, rpm: f64) -> bool {
        (self.low..=self.high).contains(&rpm)
    }

    fn span(&self) -> f64 {
        self.high - self.low
    }

    /// Moves the range without a change of its width, so that it fits.
    fn fit(self, whole: f64) -> Self {
        let span = self.span().min(whole);
        let low = self.low.clamp(0.0, whole - span);
        Self {
            low,
            high: low + span,
        }
    }
}

impl Viewport {
    /// A new window always shows the whole range.
    pub fn restore(settings: ChartSettings) -> Self {
        let hidden = match (settings.shows_torque, settings.shows_power) {
            (false, true) => Some(Series::Torque),
            (true, false) => Some(Series::Power),
            _ => None,
        };
        Self {
            zoomed: None,
            hidden,
            is_large: settings.is_large,
        }
    }

    /// What stays for the next window.
    pub fn preferences(&self) -> ChartSettings {
        ChartSettings {
            shows_torque: self.shows(Series::Torque),
            shows_power: self.shows(Series::Power),
            is_large: self.is_large,
        }
    }

    /// `whole` is the end of the range that shows everything.
    pub fn range(&self, whole: f64) -> Range {
        let everything = Range {
            low: 0.0,
            high: whole,
        };
        (self.zoomed).map_or(everything, |range| range.fit(whole.max(USUAL_RPM)))
    }

    pub fn is_zoomed(&self) -> bool {
        self.zoomed.is_some()
    }

    /// The RPM under the pointer stay there. `scale` below 1 gives a closer look.
    pub fn zoom(&mut self, whole: f64, pointer: f64, scale: f64) {
        let range = self.range(whole);
        let span = (range.span() * scale).max(NARROWEST);
        // A closer look never shows more, also beyond the samples.
        if span >= whole && scale > 1.0 {
            self.zoomed = None;
            return;
        }
        let low = pointer - (pointer - range.low) * span / range.span();
        let high = low + span;
        self.zoomed = Some(Range { low, high }.fit(whole.max(range.high)));
    }

    /// Moves no farther beyond the ends of the whole range.
    pub fn shift(&mut self, whole: f64, rpm: f64) {
        if self.is_zoomed() {
            let range = self.range(whole);
            let (low, high) = (range.low + rpm, range.high + rpm);
            self.zoomed = Some(Range { low, high }.fit(whole.max(range.high)));
        }
    }

    pub fn show_all(&mut self) {
        self.zoomed = None;
    }

    pub fn shows(&self, series: Series) -> bool {
        self.hidden != Some(series)
    }

    /// The only visible one cannot be hidden.
    pub fn can_toggle(&self, series: Series) -> bool {
        self.hidden.is_none_or(|hidden| hidden == series)
    }

    pub fn toggle(&mut self, series: Series) {
        if self.can_toggle(series) {
            self.hidden = self.shows(series).then_some(series);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHOLE: f64 = 14_000.0;

    fn zoomed(low: f64, high: f64) -> Viewport {
        Viewport {
            zoomed: Some(Range { low, high }),
            ..Viewport::default()
        }
    }

    fn ends(view: &Viewport) -> (f64, f64) {
        let range = view.range(WHOLE);
        (range.low.round(), range.high.round())
    }

    #[test]
    fn next_window_remembers_everything_but_the_zoom() {
        for hidden in [None, Some(Series::Torque), Some(Series::Power)] {
            for is_large in [false, true] {
                let view = Viewport {
                    hidden,
                    is_large,
                    ..zoomed(4000.0, 8000.0)
                };
                let expected = Viewport {
                    zoomed: None,
                    ..view.clone()
                };
                assert_eq!(Viewport::restore(view.preferences()), expected);
            }
        }
    }

    #[test]
    fn everything_is_visible_until_the_first_zoom() {
        let view = Viewport::default();
        assert!(!view.is_zoomed());
        assert_eq!(ends(&view), (0.0, 14_000.0));
        // A run beyond the usual end widens it.
        assert_eq!(view.range(16_000.0).high, 16_000.0);
    }

    #[test]
    fn zoom_keeps_the_rpm_under_the_pointer() {
        let mut view = Viewport::default();
        view.zoom(WHOLE, 8000.0, 0.5);
        assert_eq!(ends(&view), (4000.0, 11_000.0));
        view.zoom(WHOLE, 8000.0, 0.5);
        assert_eq!(ends(&view), (6000.0, 9500.0));
        view.zoom(WHOLE, 8000.0, 2.0);
        assert_eq!(ends(&view), (4000.0, 11_000.0));
    }

    #[test]
    fn zoom_has_the_narrowest_range_and_ends_with_everything() {
        let mut view = zoomed(7600.0, 8400.0);
        view.zoom(WHOLE, 7700.0, 0.5);
        assert_eq!(ends(&view), (7600.0, 8400.0));
        let mut view = zoomed(7500.0, 8500.0);
        view.zoom(WHOLE, 8000.0, 0.5);
        assert_eq!(ends(&view), (7600.0, 8400.0));
        view.zoom(WHOLE, 8000.0, 100.0);
        assert_eq!(view, Viewport::default());
    }

    #[test]
    fn range_never_leaves_the_chart() {
        let mut view = zoomed(0.0, 4000.0);
        view.shift(WHOLE, -500.0);
        assert_eq!(ends(&view), (0.0, 4000.0));
        view.shift(WHOLE, 500.0);
        assert_eq!(ends(&view), (500.0, 4500.0));
        view.shift(WHOLE, 20_000.0);
        assert_eq!(ends(&view), (10_000.0, 14_000.0));
        // Near the end the pointer cannot keep its RPM.
        view.zoom(WHOLE, 14_000.0, 2.0);
        assert_eq!(ends(&view), (6000.0, 14_000.0));
        let mut whole = Viewport::default();
        whole.shift(WHOLE, 500.0);
        assert_eq!(whole, Viewport::default());
    }

    #[test]
    fn range_beyond_a_shorter_chart_moves_back_to_it() {
        // The compared run up to 16 000 RPM is no longer chosen.
        let view = zoomed(14_500.0, 15_500.0);
        assert_eq!(ends(&view), (13_000.0, 14_000.0));
        assert_eq!(view.range(16_000.0).low, 14_500.0);
    }

    #[test]
    fn chosen_range_stays_over_samples_that_end_earlier() {
        let ends = |view: &Viewport, whole| {
            let range = view.range(whole);
            (range.low.round(), range.high.round())
        };
        // Chosen in an earlier run. The next one has just begun.
        let chosen = zoomed(4000.0, 8000.0);
        for whole in [2000.0, 6000.0, WHOLE] {
            assert_eq!(ends(&chosen, whole), (4000.0, 8000.0));
        }
        let mut view = chosen.clone();
        view.zoom(2000.0, 6000.0, 0.5);
        assert_eq!(ends(&view, 2000.0), (5000.0, 7000.0));
        let mut view = chosen.clone();
        view.zoom(6000.0, 8000.0, 1.25);
        assert_eq!(ends(&view, 6000.0), (3000.0, 8000.0));
        // As much as the whole chart has.
        view.zoom(6000.0, 8000.0, 1.25);
        assert!(!view.is_zoomed());
        // It can come back to the samples, but not go farther from them.
        let mut view = chosen.clone();
        view.shift(6000.0, 500.0);
        assert_eq!(ends(&view, 6000.0), (4000.0, 8000.0));
        view.shift(6000.0, -2500.0);
        assert_eq!(ends(&view, 6000.0), (1500.0, 5500.0));
        view.shift(6000.0, 2500.0);
        assert_eq!(ends(&view, 6000.0), (2000.0, 6000.0));
    }

    #[test]
    fn both_ends_belong_to_the_range() {
        let range = zoomed(4000.0, 8000.0).range(WHOLE);
        let visible = [3999.0, 4000.0, 8000.0, 8001.0].map(|rpm| range.contains(rpm));
        assert_eq!(visible, [false, true, true, false]);
    }

    #[test]
    fn last_visible_series_cannot_be_hidden() {
        for (one, other) in [
            (Series::Torque, Series::Power),
            (Series::Power, Series::Torque),
        ] {
            let mut view = Viewport::default();
            assert!(view.can_toggle(one) && view.can_toggle(other));
            view.toggle(one);
            assert!(!view.shows(one) && view.shows(other));
            assert!(view.can_toggle(one) && !view.can_toggle(other));
            view.toggle(other);
            assert!(!view.shows(one) && view.shows(other));
            view.toggle(one);
            assert!(view.shows(one) && view.shows(other));
        }
    }
}
