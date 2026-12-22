//! Measurement rules independent of the device, storage and user interface.

mod calculation;
mod evaluation;
mod measurement;
mod readiness;
mod session;
mod units;

pub use calculation::{Calculation, Force, Power, Torque, calculate};
pub use evaluation::{CalculatedReading, EvaluatedReading, evaluate_reading};
pub use measurement::{Measurement, MeasurementStatus, Sample, SkippedCounts, StreamCounts};
pub use session::{
    ByteRange, Command, DeviceCommand, DeviceFrame, DisconnectReason, Effect, Event, FrameDecision,
    FrameReport, LoadStatus, Rejection, Session,
};
pub use units::{Grams, Meters, Rpm};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasurementError {
    InvalidRpm,
    InvalidArmLength,
    InvalidLoad,
    Overflow,
}
