//! Which measurements are compared and what makes their results differ.

use crate::{Chain, Drivetrain, Gear, MeasurementStatus, Meters};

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
    Gear { shown: Gear, reference: Gear },
    Chain { shown: Chain, reference: Chain },
}

/// Compares the settings of the shown measurement and of its reference. The gear
/// and the chain are compared only when both measurements have them.
pub fn find_differences(
    shown: (Meters, Option<Drivetrain>),
    reference: (Meters, Option<Drivetrain>),
) -> Vec<SettingDifference> {
    let ((shown, drivetrain), (reference, other)) = (shown, reference);
    let arm = (shown != reference).then_some(SettingDifference::Arm { shown, reference });
    let selections =
        (drivetrain.and_then(Drivetrain::selection)).zip(other.and_then(Drivetrain::selection));
    let gear = selections
        .map(|((shown, _), (reference, _))| (shown, reference))
        .filter(|(shown, reference)| shown != reference)
        .map(|(shown, reference)| SettingDifference::Gear { shown, reference });
    let chain = selections
        .map(|((_, shown), (_, reference))| (shown, reference))
        .filter(|(shown, reference)| shown != reference)
        .map(|(shown, reference)| SettingDifference::Chain { shown, reference });
    [arm, gear, chain].into_iter().flatten().collect()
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
    fn every_different_setting_is_found_on_its_own() {
        let settings = |arm, gear, engine| {
            let (gear, chain) = (Gear::new(gear).unwrap(), Chain::new(engine, 52).unwrap());
            let drivetrain = Drivetrain::from_gear(gear, chain);
            (Meters::new(arm).unwrap(), Some(drivetrain))
        };
        let reference = settings(0.5, 5, 15);
        let arm = SettingDifference::Arm {
            shown: Meters::new(0.51).unwrap(),
            reference: reference.0,
        };
        let gear = SettingDifference::Gear {
            shown: Gear::new(6).unwrap(),
            reference: Gear::new(5).unwrap(),
        };
        let chain = SettingDifference::Chain {
            shown: Chain::new(14, 52).unwrap(),
            reference: Chain::new(15, 52).unwrap(),
        };
        for (shown, expected) in [
            (settings(0.50, 5, 15), vec![]),
            (settings(0.51, 5, 15), vec![arm]),
            (settings(0.5, 6, 15), vec![gear]),
            (settings(0.5, 5, 14), vec![chain]),
            (settings(0.51, 6, 14), vec![arm, gear, chain]),
        ] {
            assert_eq!(find_differences(shown, reference), expected);
        }
        let without_gear = (settings(0.51, 6, 14).0, None);
        assert_eq!(find_differences(without_gear, reference), [arm]);
    }
}
