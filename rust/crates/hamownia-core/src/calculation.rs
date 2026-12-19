use crate::{Grams, MeasurementError, Meters, Rpm};

/// Force in newtons.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Force(f64);

impl Force {
    pub fn newtons(self) -> f64 {
        self.0
    }
}

/// Torque in newton-meters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Torque(f64);

impl Torque {
    pub fn newton_meters(self) -> f64 {
        self.0
    }
}

/// Power in metric horsepower (KM).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Power(f64);

impl Power {
    pub fn metric_horsepower(self) -> f64 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Calculation {
    pub load: Grams,
    pub force: Force,
    pub torque: Torque,
    pub power: Power,
}

/// Preserves the signed reading and uses its magnitude for force.
/// Returns an overflow error if any computed quantity is non-finite.
///
/// ```
/// use hamownia_core::{calculate, Grams, Meters, Rpm, MeasurementError};
/// let result = calculate(Rpm::new(3000.0)?, Grams::new(-1000.0)?, Meters::new(0.5)?)?;
/// assert_eq!(result.load.value(), -1000.0);
/// assert!((result.torque.newton_meters() - 4.903325).abs() < 1e-9);
/// # Ok::<(), MeasurementError>(())
/// ```
pub fn calculate(rpm: Rpm, load: Grams, arm: Meters) -> Result<Calculation, MeasurementError> {
    // Match measurement.py, including the order of floating-point operations.
    let force = load.value().abs() * 9.80665 / 1000.0;
    let torque = force * arm.value();
    let power = rpm.value() * torque / 7023.5;
    if !force.is_finite() || !torque.is_finite() || !power.is_finite() {
        return Err(MeasurementError::Overflow);
    }
    Ok(Calculation {
        load,
        force: Force(force),
        torque: Torque(torque),
        power: Power(power),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_close(actual: f64, expected: f64) {
        let tolerance = 1e-9_f64.max(1e-12 * actual.abs().max(expected.abs()));
        assert!(
            actual.is_finite() && (actual - expected).abs() <= tolerance,
            "{actual} != {expected}"
        );
    }

    #[test]
    fn matches_python_for_both_load_signs() {
        for grams in [-1000.0, 1000.0] {
            let result = calculate(
                Rpm::new(3000.0).unwrap(),
                Grams::new(grams).unwrap(),
                Meters::new(0.5).unwrap(),
            )
            .unwrap();
            assert_eq!(result.load.value(), grams);
            assert_close(result.force.newtons(), 9.80665);
            assert_close(result.torque.newton_meters(), 4.903325);
            assert_close(result.power.metric_horsepower(), 2.0943938207446426);
        }
    }

    #[test]
    fn stationary_load_produces_torque_but_no_power() {
        let result = calculate(
            Rpm::new(0.0).unwrap(),
            Grams::new(250.0).unwrap(),
            Meters::new(0.2).unwrap(),
        )
        .unwrap();
        assert_close(result.torque.newton_meters(), 0.4903325);
        assert_eq!(result.power.metric_horsepower(), 0.0);
    }

    #[test]
    fn doubling_arm_length_doubles_torque() {
        let rpm = Rpm::new(3000.0).unwrap();
        let load = Grams::new(-1000.0).unwrap();
        let short = calculate(rpm, load, Meters::new(0.5).unwrap()).unwrap();
        let long = calculate(rpm, load, Meters::new(1.0).unwrap()).unwrap();
        assert_close(
            long.torque.newton_meters(),
            2.0 * short.torque.newton_meters(),
        );
    }

    #[test]
    fn doubling_rpm_doubles_power() {
        let load = Grams::new(1000.0).unwrap();
        let arm = Meters::new(0.5).unwrap();
        let slow = calculate(Rpm::new(3000.0).unwrap(), load, arm).unwrap();
        let fast = calculate(Rpm::new(6000.0).unwrap(), load, arm).unwrap();
        assert_close(
            fast.power.metric_horsepower(),
            2.0 * slow.power.metric_horsepower(),
        );
    }

    #[test]
    fn zero_torque_at_positive_rpm_produces_no_power() {
        let result = calculate(
            Rpm::new(3000.0).unwrap(),
            Grams::new(0.0).unwrap(),
            Meters::new(0.5).unwrap(),
        )
        .unwrap();
        assert_eq!(result.torque.newton_meters(), 0.0);
        assert_eq!(result.power.metric_horsepower(), 0.0);
    }

    #[test]
    fn rejects_overflow_in_force_torque_or_power() {
        for (rpm, grams, arm) in [
            (1.0, f64::MAX, 1.0),
            (1.0, 1000.0, f64::MAX),
            (f64::MAX, 1000.0, 1.0),
        ] {
            assert_eq!(
                calculate(
                    Rpm::new(rpm).unwrap(),
                    Grams::new(grams).unwrap(),
                    Meters::new(arm).unwrap()
                ),
                Err(MeasurementError::Overflow)
            );
        }
    }
}
