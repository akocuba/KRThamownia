use crate::{Calculation, GearRatio, Grams, MeasurementError, Meters, Rpm, calculate};

/// Lowest speed accepted for a sample. It matches the Python application
/// during the pilot.
pub const MIN_SAMPLE_RPM: Rpm = Rpm::from_valid(300.0);

/// One speed reading and the quantities calculated for that same reading.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalculatedReading {
    pub rpm: Rpm,
    pub calculation: Calculation,
}

/// The preview and the sampling decision share a single calculation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EvaluatedReading {
    reading: CalculatedReading,
    accepted: bool,
}

/// Evaluates a fresh reading, also outside a measurement for the preview.
/// A speed below 300 RPM still produces a preview. Calculation errors
/// propagate at any speed, including below the sampling threshold.
///
/// ```
/// use hamownia_core::{evaluate_reading, Grams, MeasurementError, Meters, Rpm};
/// let (rpm, load, arm) = (Rpm::new(299.0)?, Grams::new(-1000.0)?, Meters::new(0.5)?);
/// let result = evaluate_reading(rpm, load, arm, None)?;
/// assert!(result.sample().is_none());
/// assert!((result.preview().calculation.torque.newton_meters() - 4.903325).abs() <= 1e-9);
/// # Ok::<(), MeasurementError>(())
/// ```
pub fn evaluate_reading(
    rpm: Rpm,
    load: Grams,
    arm: Meters,
    ratio: Option<GearRatio>,
) -> Result<EvaluatedReading, MeasurementError> {
    let calculation = calculate(rpm, load, arm, ratio)?;
    Ok(EvaluatedReading {
        reading: CalculatedReading { rpm, calculation },
        accepted: rpm.value() >= MIN_SAMPLE_RPM.value(),
    })
}

impl EvaluatedReading {
    /// Returns the computed reading regardless of sample eligibility.
    pub fn preview(&self) -> &CalculatedReading {
        &self.reading
    }

    /// Returns the same reading only if accepted for this measurement.
    pub fn sample(&self) -> Option<&CalculatedReading> {
        self.accepted.then_some(&self.reading)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_exact_threshold_without_rounding() {
        let arm = Meters::new(0.5).unwrap();
        let load = Grams::new(-1000.0).unwrap();
        for (speed, accepted) in [(299.0, false), (299.9, false), (300.0, true), (301.0, true)] {
            let rpm = Rpm::new(speed).unwrap();
            let evaluated = evaluate_reading(rpm, load, arm, None).unwrap();
            assert_eq!(
                evaluated.preview().calculation,
                calculate(rpm, load, arm, None).unwrap()
            );
            assert_eq!(evaluated.sample().is_some(), accepted, "{speed} RPM");
        }
    }

    #[test]
    fn propagates_overflow_on_both_sides_of_the_threshold() {
        let load = Grams::new(f64::MAX).unwrap();
        let arm = Meters::new(0.5).unwrap();
        for speed in [299.0, 300.0] {
            assert_eq!(
                evaluate_reading(Rpm::new(speed).unwrap(), load, arm, None),
                Err(MeasurementError::Overflow)
            );
        }
    }
}
