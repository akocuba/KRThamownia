//! The measurement drawn next to the shown one, as chosen by the operator.

use crate::screen::{Maxima, decimal, describe_peak};
use hamownia_core::{
    Gear, MeasurementStatus, SettingDifference, choose_previous, find_differences,
};
use hamownia_infrastructure::live::{CurvePoint, MeasurementSummary, SessionState};
use std::sync::Arc;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Choice {
    /// The last earlier measurement of the session that was stopped and has samples.
    #[default]
    Previous,
    /// The number of a measurement of the current session.
    InSession(usize),
    Kept(Kept),
    Off,
}

/// A saved measurement of a session that is no longer on the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Kept {
    measurement: MeasurementSummary,
    curve: Arc<[CurvePoint]>,
    /// The local start of its session, for example `14:41`.
    session: String,
}

/// What the choice means for the measurement that is shown now.
#[derive(Debug, Clone, PartialEq)]
pub enum Comparison {
    Off,
    /// There is no previous measurement yet.
    Missing,
    /// The chosen measurement is the shown one.
    Same,
    With {
        measurement: MeasurementSummary,
        curve: Arc<[CurvePoint]>,
    },
}

impl Choice {
    /// Everything that can be chosen now. The newest measurements come first.
    pub fn list(&self, state: Option<&SessionState>) -> Vec<Self> {
        let ended = state.into_iter().flat_map(|state| &state.measurements);
        let ended = ended.filter(|measurement| {
            measurement.status != MeasurementStatus::Active && measurement.samples > 0
        });
        let kept = matches!(self, Self::Kept(_)).then(|| self.clone());
        [Self::Previous, Self::Off]
            .into_iter()
            .chain(ended.rev().map(|ended| Self::InSession(ended.number)))
            .chain(kept)
            .collect()
    }

    pub fn find(&self, state: Option<&SessionState>) -> Comparison {
        let measurements = state.map_or(&[][..], |state| &state.measurements);
        let earlier = measurements.split_last().map_or(&[][..], |(_, rest)| rest);
        let compare_with = |index: usize| {
            let curve = state.and_then(|state| state.earlier_curves.get(index));
            match (earlier.get(index), curve) {
                (Some(measurement), Some(curve)) => Comparison::With {
                    measurement: *measurement,
                    curve: Arc::clone(curve),
                },
                _ => Comparison::Same,
            }
        };
        match self {
            Self::Off => Comparison::Off,
            Self::Previous => {
                let earlier = earlier.iter().map(|one| (one.status, one.samples));
                choose_previous(earlier).map_or(Comparison::Missing, compare_with)
            }
            Self::InSession(number) => compare_with(number - 1),
            Self::Kept(kept) => Comparison::With {
                measurement: kept.measurement,
                curve: Arc::clone(&kept.curve),
            },
        }
    }

    /// Has to be called before a new session replaces this one. Only a saved
    /// measurement stays, because the operator has agreed to lose the others.
    pub fn leave_session(&mut self, state: &SessionState, session: &str) {
        let Self::InSession(number) = *self else {
            return;
        };
        let index = number - 1;
        *self = match state.measurements.get(index) {
            Some(measurement) if state.is_saved(measurement) => Self::Kept(Kept {
                measurement: *measurement,
                curve: (state.earlier_curves.get(index))
                    .map_or_else(|| state.curve.as_slice().into(), Arc::clone),
                session: session.to_owned(),
            }),
            _ => Self::Previous,
        };
    }

    /// The name in the list.
    pub fn name(&self, state: Option<&SessionState>) -> String {
        match self {
            Self::Previous => "Poprzedni pomiar".to_owned(),
            Self::InSession(number) => state
                .and_then(|state| state.measurements.get(number - 1))
                .map(name_measurement)
                .unwrap_or_default(),
            Self::Kept(kept) => {
                let name = name_measurement(&kept.measurement);
                format!("{name}, sesja z {}", kept.session)
            }
            Self::Off => "Bez porównania".to_owned(),
        }
    }

    /// The name when it is chosen. Tells also which measurement is the previous one.
    pub fn describe(&self, state: Option<&SessionState>, comparison: &Comparison) -> String {
        match (self, comparison) {
            (Self::Previous, Comparison::With { measurement, .. }) => {
                format!("Poprzedni: {}", name_measurement(measurement))
            }
            (Self::Previous, _) => "Poprzedni pomiar: jeszcze go nie ma".to_owned(),
            _ => self.name(state),
        }
    }
}

impl Comparison {
    pub fn curve(&self) -> &[CurvePoint] {
        match self {
            Self::With { curve, .. } => curve,
            _ => &[],
        }
    }

    pub fn measurement(&self) -> Option<MeasurementSummary> {
        match self {
            Self::With { measurement, .. } => Some(*measurement),
            _ => None,
        }
    }

    /// The results of the reference, without a title of their own.
    pub fn maxima(&self) -> Option<Maxima> {
        match self {
            Self::With { measurement, .. } => Some(Maxima {
                title: String::new(),
                torque: describe_peak(measurement.max_torque, "N·m"),
                power: describe_peak(measurement.max_power, "KM"),
            }),
            Self::Same => Some(Maxima {
                title: String::new(),
                torque: "To ten sam pomiar".to_owned(),
                power: String::new(),
            }),
            Self::Off | Self::Missing => None,
        }
    }

    /// Why the curves may differ although the engine is the same.
    pub fn warnings(&self, state: Option<&SessionState>) -> Vec<String> {
        let shown = state.and_then(|state| state.measurements.last());
        let settings = |one: &MeasurementSummary| (one.arm, one.drivetrain);
        let differences = (shown.zip(self.measurement()))
            .map(|(shown, reference)| find_differences(settings(shown), settings(&reference)));
        (differences.into_iter().flatten())
            .map(describe_difference)
            .collect()
    }
}

fn describe_difference(difference: SettingDifference) -> String {
    match difference {
        SettingDifference::Arm { shown, reference } => {
            let [shown, reference] = [shown, reference].map(|arm| decimal(arm.value()));
            format!("Różne ramię: {shown} m i {reference} m")
        }
        SettingDifference::Gear { shown, reference } => {
            let [shown, reference] = [shown, reference].map(Gear::number);
            format!("Różny bieg: {shown} i {reference}")
        }
        SettingDifference::Chain { shown, reference } => {
            let [shown, reference] =
                [shown, reference].map(|chain| format!("{}/{}", chain.engine(), chain.pump()));
            format!("Różny łańcuch: {shown} i {reference}")
        }
    }
}

fn name_measurement(measurement: &MeasurementSummary) -> String {
    let interrupted = match measurement.status {
        MeasurementStatus::Active | MeasurementStatus::Stopped => "",
        MeasurementStatus::ConnectionLost | MeasurementStatus::DeviceRestarted => ", przerwany",
    };
    format!("Pomiar {}{interrupted}", measurement.number)
}

#[cfg(test)]
mod tests {
    use super::*;
    use MeasurementStatus::{Active, DeviceRestarted, Stopped};
    use hamownia_core::{Chain, Drivetrain, Meters};
    use std::time::Duration;

    /// Every measurement has its number as the torque of all its samples.
    fn session(measurements: &[(MeasurementStatus, usize)]) -> SessionState {
        let curve = |number: usize, samples: usize| {
            let point = |index: usize| CurvePoint {
                elapsed: Duration::ZERO,
                rpm: 1000.0 + index as f64,
                torque: number as f64,
                power: 1.0,
                starts_line: index == 0,
            };
            (0..samples).map(point).collect::<Vec<_>>()
        };
        let summaries = (1..).zip(measurements);
        let summaries = summaries.map(|(number, (status, samples))| MeasurementSummary {
            number,
            arm: Meters::new(0.5).unwrap(),
            drivetrain: None,
            status: *status,
            samples: *samples,
            max_torque: None,
            max_power: None,
        });
        let mut curves: Vec<_> = (1..)
            .zip(measurements)
            .map(|(number, (_, samples))| curve(number, *samples))
            .collect();
        SessionState {
            measurements: summaries.collect(),
            curve: curves.pop().unwrap_or_default(),
            earlier_curves: curves.into_iter().map(Into::into).collect(),
            ..SessionState::default()
        }
    }

    fn compared(choice: &Choice, state: &SessionState) -> Option<usize> {
        match choice.find(Some(state)) {
            Comparison::With { measurement, curve } => {
                assert_eq!(curve.len(), measurement.samples);
                assert!((curve.iter()).all(|point| point.torque == measurement.number as f64));
                Some(measurement.number)
            }
            _ => None,
        }
    }

    #[test]
    fn previous_measurement_is_compared_from_the_second_one() {
        let choice = Choice::default();
        assert_eq!(choice.find(None), Comparison::Missing);
        let title = |state| choice.describe(state, &choice.find(state));
        assert_eq!(title(None), "Poprzedni pomiar: jeszcze go nie ma");
        for (measurements, expected) in [
            (&[][..], None),
            (&[(Active, 3)], None),
            (&[(Stopped, 64)], None),
            (&[(Stopped, 64), (Active, 0)], Some(1)),
            (&[(Stopped, 64), (Stopped, 28), (Active, 3)], Some(2)),
            (&[(Stopped, 64), (Stopped, 1), (Active, 3)], Some(2)),
            (&[(Stopped, 64), (Stopped, 0), (Active, 3)], Some(1)),
            (
                &[(Stopped, 64), (DeviceRestarted, 500), (Active, 3)],
                Some(1),
            ),
        ] {
            let state = session(measurements);
            assert_eq!(compared(&choice, &state), expected, "{measurements:?}");
        }
        let state = session(&[(Stopped, 64), (Active, 0)]);
        assert_eq!(title(Some(&state)), "Poprzedni: Pomiar 1");
    }

    #[test]
    fn chosen_measurement_stays_until_the_choice_changes() {
        let first = Choice::InSession(1);
        for measurements in [
            &[(Stopped, 64), (Active, 3)][..],
            &[(Stopped, 64), (Stopped, 28)],
            &[(Stopped, 64), (Stopped, 28), (Active, 3)],
        ] {
            assert_eq!(compared(&first, &session(measurements)), Some(1));
            assert_eq!(compared(&Choice::Off, &session(measurements)), None);
        }
        let interrupted = session(&[(Stopped, 64), (DeviceRestarted, 500), (Active, 3)]);
        let second = Choice::InSession(2);
        assert_eq!(compared(&second, &interrupted), Some(2));
        assert_eq!(second.name(Some(&interrupted)), "Pomiar 2, przerwany");
    }

    #[test]
    fn shown_measurement_becomes_the_reference_with_the_next_start() {
        let second = Choice::InSession(2);
        let state = session(&[(Stopped, 64), (Stopped, 28)]);
        let comparison = second.find(Some(&state));
        assert_eq!(comparison, Comparison::Same);
        assert_eq!(comparison.maxima().unwrap().torque, "To ten sam pomiar");
        assert_eq!(comparison.curve(), []);
        let state = session(&[(Stopped, 64), (Stopped, 28), (Active, 0)]);
        assert_eq!(compared(&second, &state), Some(2));
    }

    #[test]
    fn only_ended_measurements_with_samples_can_be_chosen() {
        let list = |choice: &Choice, state| -> Vec<_> {
            let choices = choice.list(state);
            choices.iter().map(|one| one.name(state)).collect()
        };
        let always = ["Poprzedni pomiar", "Bez porównania"];
        assert_eq!(list(&Choice::Previous, None), always);
        let state = session(&[
            (Stopped, 64),
            (Stopped, 0),
            (DeviceRestarted, 1),
            (Active, 9),
        ]);
        let expected = [&always[..], &["Pomiar 3, przerwany", "Pomiar 1"]].concat();
        assert_eq!(list(&Choice::Previous, Some(&state)), expected);
    }

    #[test]
    fn only_a_saved_choice_stays_after_the_session() {
        let mut state = session(&[(Stopped, 64), (Stopped, 28)]);
        state.storage.saved_measurements = 1;
        // The first one is saved. The second one is only on the screen.
        let mut saved = Choice::InSession(1);
        saved.leave_session(&state, "14:41");
        let mut lost = Choice::InSession(2);
        lost.leave_session(&state, "14:41");
        assert_eq!(lost, Choice::Previous);

        let next = session(&[(Active, 3)]);
        assert_eq!(saved.name(Some(&next)), "Pomiar 1, sesja z 14:41");
        assert_eq!(saved.list(Some(&next)).last(), Some(&saved));
        for state in [None, Some(&next)] {
            assert_eq!(saved.find(state).curve().len(), 64);
        }
        // Also through one more session, but not when the choice changes.
        saved.leave_session(&next, "15:00");
        assert_eq!(saved.name(None), "Pomiar 1, sesja z 14:41");
        assert_eq!(Choice::Previous.list(Some(&next)).len(), 2);

        // The last measurement has its curve in another place.
        state.storage.saved_measurements = 2;
        let mut last = Choice::InSession(2);
        last.leave_session(&state, "14:41");
        assert_eq!(last.find(None).curve(), state.curve);
        for mut other in [Choice::Previous, Choice::Off] {
            let before = other.clone();
            other.leave_session(&state, "14:41");
            assert_eq!(other, before);
        }
    }

    #[test]
    fn different_settings_are_warnings() {
        let mut state = session(&[(Stopped, 64), (Active, 3)]);
        let warnings =
            |state: &SessionState| Choice::Previous.find(Some(state)).warnings(Some(state));
        for (arm, gear, engine, expected) in [
            (0.5, 5, 15, &[][..]),
            (0.51, 5, 15, &["Różne ramię: 0,51 m i 0,5 m"]),
            (0.5, 6, 15, &["Różny bieg: 6 i 5"]),
            (0.5, 5, 14, &["Różny łańcuch: 14/52 i 15/52"]),
            (
                0.51,
                6,
                15,
                &["Różne ramię: 0,51 m i 0,5 m", "Różny bieg: 6 i 5"],
            ),
        ] {
            let set = |one: &mut MeasurementSummary, arm, gear, engine| {
                one.arm = Meters::new(arm).unwrap();
                let (gear, chain) = (Gear::new(gear).unwrap(), Chain::new(engine, 52).unwrap());
                one.drivetrain = Some(Drivetrain::from_gear(gear, chain));
            };
            set(&mut state.measurements[0], 0.5, 5, 15);
            set(&mut state.measurements[1], arm, gear, engine);
            assert_eq!(warnings(&state), expected);
        }
        let off = Choice::Off.find(Some(&state));
        assert!(off.warnings(Some(&state)).is_empty());
    }
}
