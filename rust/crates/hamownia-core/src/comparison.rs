//! Which measurements are compared and what makes their results differ.

use crate::{MeasurementStatus, Meters};

/// The position of the measurement to compare with the one that follows these,
/// given as their statuses and numbers of samples in order of Start.
///
/// An interrupted measurement may lack its most important part, so only the
/// operator can choose it.
pub fn choose_previous<I>(earlier: I) -> Option<usize>
where
    I: IntoIterator<Item = (MeasurementStatus, usize)>,
    I::IntoIter: ExactSizeIterator + DoubleEndedIterator,
{
    (earlier.into_iter())
        .rposition(|(status, samples)| status == MeasurementStatus::Stopped && samples > 0)
}

/// A setting that changes the results on its own. The curves may then differ for
/// another reason than the engine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SettingDifference {
    Arm { shown: Meters, reference: Meters },
}

/// Compares the settings of the shown measurement and of its reference.
pub fn find_difference(shown: Meters, reference: Meters) -> Option<SettingDifference> {
    (shown != reference).then_some(SettingDifference::Arm { shown, reference })
}

#[cfg(test)]
mod tests {
    use super::*;
    use MeasurementStatus::{Active, ConnectionLost, DeviceRestarted, Stopped};

    #[test]
    fn previous_is_the_last_stopped_measurement_with_samples() {
        for (earlier, expected) in [
            (&[][..], None),
            (&[(Stopped, 64)], Some(0)),
            (&[(Stopped, 64), (Stopped, 28)], Some(1)),
            (&[(Stopped, 64), (Stopped, 1)], Some(1)),
            (&[(Stopped, 64), (Stopped, 0)], Some(0)),
            (&[(Stopped, 64), (DeviceRestarted, 500)], Some(0)),
            (&[(Stopped, 64), (ConnectionLost, 500)], Some(0)),
            (&[(Stopped, 64), (Active, 500)], Some(0)),
            (&[(DeviceRestarted, 500), (Stopped, 0)], None),
        ] {
            let previous = choose_previous(earlier.iter().copied());
            assert_eq!(previous, expected, "{earlier:?}");
        }
    }

    #[test]
    fn only_another_arm_length_is_a_difference() {
        let meters = |value| Meters::new(value).unwrap();
        assert_eq!(find_difference(meters(0.5), meters(0.50)), None);
        let (shown, reference) = (meters(0.5), meters(0.51));
        let expected = SettingDifference::Arm { shown, reference };
        assert_eq!(find_difference(shown, reference), Some(expected));
    }
}
