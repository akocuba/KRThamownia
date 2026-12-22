use crate::MeasurementError;

/// Finite, non-negative revolutions per minute.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rpm(f64);

impl Rpm {
    /// Usable in constants, where the caller guarantees a valid value.
    pub(crate) const fn from_valid(value: f64) -> Self {
        Self(value)
    }

    pub fn new(value: f64) -> Result<Self, MeasurementError> {
        if value.is_finite() && value >= 0.0 {
            Ok(Self(value))
        } else {
            Err(MeasurementError::InvalidRpm)
        }
    }

    pub fn value(self) -> f64 {
        self.0
    }
}

/// Finite, signed sensor reading in grams.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grams(f64);

impl Grams {
    pub fn new(value: f64) -> Result<Self, MeasurementError> {
        if value.is_finite() {
            Ok(Self(value))
        } else {
            Err(MeasurementError::InvalidLoad)
        }
    }

    pub fn value(self) -> f64 {
        self.0
    }
}

/// Finite, strictly positive lever arm length in meters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Meters(f64);

impl Meters {
    pub fn new(value: f64) -> Result<Self, MeasurementError> {
        if value.is_finite() && value > 0.0 {
            Ok(Self(value))
        } else {
            Err(MeasurementError::InvalidArmLength)
        }
    }

    pub fn value(self) -> f64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_finite_inputs() {
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(Rpm::new(value), Err(MeasurementError::InvalidRpm));
            assert_eq!(Grams::new(value), Err(MeasurementError::InvalidLoad));
            assert_eq!(Meters::new(value), Err(MeasurementError::InvalidArmLength));
        }
    }

    #[test]
    fn zero_is_valid_for_speed_but_not_arm_length() {
        assert_eq!(Rpm::new(0.0).unwrap().value(), 0.0);
        assert_eq!(Rpm::new(-1.0), Err(MeasurementError::InvalidRpm));
        for value in [0.0, -0.5] {
            assert_eq!(Meters::new(value), Err(MeasurementError::InvalidArmLength));
        }
    }
}
