use crate::{GearRatio, Grams, MeasurementError, Meters, Rpm};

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
    /// Measured by the load cell on the arm of the pump.
    pub pump_torque: Torque,
    /// On the engine shaft. Without a gear ratio the same as on the pump.
    pub torque: Torque,
    /// Too high by the unknown gear ratio when calculated without it.
    pub power: Power,
}

/// Preserves the signed reading and uses its magnitude for force.
/// The speed is measured on the engine shaft and the load on the pump, so the
/// gear ratio brings the torque to the shaft. Losses between them are ignored.
/// Returns an overflow error if any computed quantity is non-finite.
///
/// ```
/// use hamownia_core::{calculate, GearRatio, Grams, Meters, Rpm, MeasurementError};
/// let (rpm, load, arm) = (Rpm::new(3000.0)?, Grams::new(-1000.0)?, Meters::new(0.5)?);
/// let result = calculate(rpm, load, arm, Some(GearRatio::new(10.0)?))?;
/// assert_eq!(result.load.value(), -1000.0);
/// assert!((result.pump_torque.newton_meters() - 4.903325).abs() < 1e-9);
/// assert!((result.torque.newton_meters() - 0.4903325).abs() < 1e-9);
/// # Ok::<(), MeasurementError>(())
/// ```
pub fn calculate(
    rpm: Rpm,
    load: Grams,
    arm: Meters,
    ratio: Option<GearRatio>,
) -> Result<Calculation, MeasurementError> {
    // Without a ratio match measurement.py, including the order of floating-point
    // operations.
    let force = load.value().abs() * 9.80665 / 1000.0;
    let pump_torque = force * arm.value();
    let torque = ratio.map_or(pump_torque, |ratio| pump_torque / ratio.value());
    let power = rpm.value() * torque / 7023.5;
    if ![force, pump_torque, torque, power]
        .into_iter()
        .all(f64::is_finite)
    {
        return Err(MeasurementError::Overflow);
    }
    Ok(Calculation {
        load,
        force: Force(force),
        pump_torque: Torque(pump_torque),
        torque: Torque(torque),
        power: Power(power),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Chain, Gear};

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
                None,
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
            None,
        )
        .unwrap();
        assert_close(result.torque.newton_meters(), 0.4903325);
        assert_eq!(result.power.metric_horsepower(), 0.0);
    }

    #[test]
    fn doubling_arm_length_doubles_torque() {
        let rpm = Rpm::new(3000.0).unwrap();
        let load = Grams::new(-1000.0).unwrap();
        let short = calculate(rpm, load, Meters::new(0.5).unwrap(), None).unwrap();
        let long = calculate(rpm, load, Meters::new(1.0).unwrap(), None).unwrap();
        assert_close(
            long.torque.newton_meters(),
            2.0 * short.torque.newton_meters(),
        );
    }

    #[test]
    fn doubling_rpm_doubles_power() {
        let load = Grams::new(1000.0).unwrap();
        let arm = Meters::new(0.5).unwrap();
        let slow = calculate(Rpm::new(3000.0).unwrap(), load, arm, None).unwrap();
        let fast = calculate(Rpm::new(6000.0).unwrap(), load, arm, None).unwrap();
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
            None,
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
                    Meters::new(arm).unwrap(),
                    None,
                ),
                Err(MeasurementError::Overflow)
            );
        }
    }

    #[test]
    fn gear_ratio_brings_the_torque_and_power_to_the_engine() {
        let rpm = Rpm::new(9000.0).unwrap();
        let arm = Meters::new(0.6).unwrap();
        // The sign of the load does not change the result, as without a ratio.
        for grams in [-5000.0, 5000.0] {
            let load = Grams::new(grams).unwrap();
            let on_pump = calculate(rpm, load, arm, None).unwrap();
            assert_eq!(on_pump.pump_torque, on_pump.torque);
            assert!((on_pump.power.metric_horsepower() - 37.699089).abs() < 1e-6);
            for (gear, torque, power) in [
                (1, 0.790475, 1.012925),
                (2, 1.107085, 1.418632),
                (3, 1.337728, 1.714181),
                (4, 1.635000, 2.095110),
                (5, 1.919348, 2.459477),
                (6, 2.167119, 2.776973),
            ] {
                let ratio = Gear::new(gear).unwrap().ratio(Chain::default());
                let result = calculate(rpm, load, arm, Some(ratio)).unwrap();
                assert_eq!(result.load, load);
                assert_eq!(result.pump_torque, on_pump.torque);
                let actual = result.torque.newton_meters();
                assert!((actual - torque).abs() < 1e-6, "{gear}: {actual}");
                let actual = result.power.metric_horsepower();
                assert!((actual - power).abs() < 1e-6, "{gear}: {actual}");
            }
        }
    }

    #[test]
    fn engine_torque_and_speed_give_the_power() {
        let chain = Chain::new(15, 50).unwrap();
        for step in 0..3000_u32 {
            let part = f64::from(step) / 3000.0;
            let rpm = Rpm::new(16_000.0 * part).unwrap();
            let load = Grams::new(10_000.0 * (part * 97.0).sin()).unwrap();
            let arm = Meters::new(0.3 + part).unwrap();
            let ratio = Gear::new((step % 6) as u8 + 1).unwrap().ratio(chain);
            let result = calculate(rpm, load, arm, Some(ratio)).unwrap();
            let torque = result.torque.newton_meters();
            assert_close(
                result.power.metric_horsepower(),
                torque * rpm.value() / 7023.5,
            );
            assert_close(torque * ratio.value(), result.pump_torque.newton_meters());
            assert!(torque >= 0.0);
        }
    }

    #[test]
    fn rejects_overflow_caused_by_the_gear_ratio() {
        let ratio = GearRatio::new(f64::MIN_POSITIVE).unwrap();
        let load = Grams::new(1e9).unwrap();
        let arm = Meters::new(1.0).unwrap();
        assert_eq!(
            calculate(Rpm::new(0.0).unwrap(), load, arm, Some(ratio)),
            Err(MeasurementError::Overflow)
        );
    }
}
