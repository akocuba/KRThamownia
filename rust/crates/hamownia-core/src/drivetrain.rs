use crate::MeasurementError;

/// Teeth of the clutch gears between the engine shaft and the gearbox.
const PRIMARY: (u8, u8) = (19, 75);
/// Teeth of gears 1 to 6, from the homologation card of the TM K9 engine.
const GEARBOX: [(u8, u8); 6] = [(13, 33), (16, 29), (18, 27), (22, 27), (22, 23), (27, 25)];

/// Revolutions of the engine shaft per one revolution of the pump. Finite and
/// strictly positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GearRatio(f64);

impl GearRatio {
    pub fn new(value: f64) -> Result<Self, MeasurementError> {
        if value.is_finite() && value > 0.0 {
            Ok(Self(value))
        } else {
            Err(MeasurementError::InvalidGearRatio)
        }
    }

    pub fn value(self) -> f64 {
        self.0
    }
}

/// Gear of the motorcycle gearbox, from 1 to 6.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gear(u8);

impl Gear {
    pub fn new(number: u8) -> Result<Self, MeasurementError> {
        if (1..=6).contains(&number) {
            Ok(Self(number))
        } else {
            Err(MeasurementError::InvalidGear)
        }
    }

    pub fn number(self) -> u8 {
        self.0
    }

    /// ```
    /// use hamownia_core::{Chain, Gear, MeasurementError};
    /// let ratio = Gear::new(6)?.ratio(Chain::default());
    /// assert!((ratio.value() - 13.576).abs() < 0.001);
    /// # Ok::<(), MeasurementError>(())
    /// ```
    pub fn ratio(self, chain: Chain) -> GearRatio {
        let gearbox = GEARBOX[usize::from(self.0 - 1)];
        let pairs = [(chain.engine, chain.pump), PRIMARY, gearbox];
        let product = |teeth: [u8; 3]| teeth.into_iter().map(f64::from).product::<f64>();
        GearRatio(
            product(pairs.map(|(_, driven)| driven)) / product(pairs.map(|(driving, _)| driving)),
        )
    }
}

/// Teeth of the chain sprockets on the engine and on the pump, from 5 to 99.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chain {
    engine: u8,
    pump: u8,
}

impl Chain {
    pub fn new(engine: u8, pump: u8) -> Result<Self, MeasurementError> {
        if [engine, pump].iter().all(|teeth| (5..=99).contains(teeth)) {
            Ok(Self { engine, pump })
        } else {
            Err(MeasurementError::InvalidChain)
        }
    }

    pub fn engine(self) -> u8 {
        self.engine
    }

    pub fn pump(self) -> u8 {
        self.pump
    }
}

/// The sprockets used on the stand.
impl Default for Chain {
    fn default() -> Self {
        Self {
            engine: 14,
            pump: 52,
        }
    }
}

/// What connects the engine with the pump during a measurement.
///
/// The ratio alone decides about the results. A recorded one stays in force also
/// when the teeth known to the program are corrected later.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Drivetrain {
    selection: Option<(Gear, Chain)>,
    ratio: GearRatio,
}

impl Drivetrain {
    pub fn from_gear(gear: Gear, chain: Chain) -> Self {
        Self::recorded(gear, chain, gear.ratio(chain))
    }

    /// For a ratio measured on the stand.
    pub fn from_ratio(ratio: GearRatio) -> Self {
        Self {
            selection: None,
            ratio,
        }
    }

    /// Keeps the ratio used at that time.
    pub fn recorded(gear: Gear, chain: Chain, ratio: GearRatio) -> Self {
        Self {
            selection: Some((gear, chain)),
            ratio,
        }
    }

    /// `None` when only the ratio is known.
    pub fn selection(self) -> Option<(Gear, Chain)> {
        self.selection
    }

    pub fn ratio(self) -> GearRatio {
        self.ratio
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratios_match_the_values_counted_by_hand() {
        let ratio = |gear, engine, pump| {
            let chain = Chain::new(engine, pump).unwrap();
            Gear::new(gear).unwrap().ratio(chain).value()
        };
        for (gear, expected) in [
            (1, 37.218045),
            (2, 26.574248),
            (3, 21.992481),
            (4, 17.993848),
            (5, 15.328093),
            (6, 13.575606),
        ] {
            let actual = ratio(gear, 14, 52);
            assert!((actual - expected).abs() < 1e-6, "{gear}: {actual}");
        }
        assert!((ratio(6, 15, 52) - 12.670565).abs() < 1e-6);
        assert_eq!(Chain::default(), Chain::new(14, 52).unwrap());
    }

    #[test]
    fn accepts_only_existing_gears_and_possible_sprockets() {
        for (number, valid) in [(0, false), (1, true), (6, true), (7, false)] {
            assert_eq!(Gear::new(number).is_ok(), valid, "{number}");
        }
        for (teeth, valid) in [(4, false), (5, true), (99, true), (100, false)] {
            assert_eq!(Chain::new(teeth, 52).is_ok(), valid, "{teeth}");
            assert_eq!(Chain::new(14, teeth).is_ok(), valid, "{teeth}");
        }
        for value in [0.0, -13.5, f64::NAN, f64::INFINITY] {
            assert_eq!(
                GearRatio::new(value),
                Err(MeasurementError::InvalidGearRatio)
            );
        }
    }
}
