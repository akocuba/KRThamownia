//! Measurement rules independent of the device, storage and user interface.

mod calculation;
mod comparison;
mod drivetrain;
mod evaluation;
mod measurement;
mod readiness;
mod session;
mod units;

pub use calculation::{Calculation, Force, Power, Torque, calculate};
pub use comparison::{SettingDifference, choose_previous, find_differences};
pub use drivetrain::{Chain, Drivetrain, Gear, GearRatio};
pub use evaluation::{CalculatedReading, EvaluatedReading, MIN_SAMPLE_RPM, evaluate_reading};
pub use measurement::{Measurement, MeasurementStatus, Sample, SkippedCounts, StreamCounts};
pub use readiness::MAX_READING_AGE;
pub use session::{
    ByteRange, Command, DeviceCommand, DeviceFrame, DisconnectReason, Effect, Event, FrameDecision,
    FrameReport, LoadStatus, RESTART_STEP, Rejection, Session,
};
pub use units::{Grams, Meters, Rpm};

/// Identifies the rules that turn session inputs into results. Increase it with
/// every change that may give different results for the same session.
///
/// Algorithm 1 multiplied the torque on the pump by the speed of the engine.
/// Algorithm 2 requires a gear ratio and gives the torque on the engine shaft.
pub const ALGORITHM_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasurementError {
    InvalidRpm,
    InvalidArmLength,
    InvalidLoad,
    InvalidGear,
    InvalidChain,
    InvalidGearRatio,
    Overflow,
}
