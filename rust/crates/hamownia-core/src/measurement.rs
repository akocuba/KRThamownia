use crate::session::{ByteRange, FrameDecision};
use crate::{CalculatedReading, Drivetrain, EvaluatedReading, MeasurementError, Meters, calculate};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasurementStatus {
    Active,
    /// Ended by Stop or by an intentional disconnection.
    Stopped,
    ConnectionLost,
    DeviceRestarted,
}

/// One accepted reading together with its place in the measurement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// Measurement time, which follows the device clock after the first frame.
    pub elapsed: Duration,
    pub reading: CalculatedReading,
    pub device_ms: u32,
    pub sequence: u32,
    /// The frame's bytes in the session stream.
    pub source: ByteRange,
}

/// Lines received in a session or a measurement and problems with their numbering.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamCounts {
    /// Frames with a sequence number.
    pub frames: u64,
    /// Readings in the RPM/G format.
    pub legacy_readings: u64,
    pub invalid_lines: u64,
    /// Identical repetitions of the previous frame.
    pub repeated: u64,
    /// Frames reusing the previous sequence number with different content.
    pub conflicting: u64,
    /// Sequence numbers never observed. A measurement counts only gaps between
    /// two of its own frames.
    pub missing: u64,
}

impl StreamCounts {
    /// A device keeps one format during a connection. RPM/G lines received along
    /// with numbered frames are therefore a format mismatch, not usual readings.
    /// Use the counts of the whole session, not of a measurement.
    pub fn mixes_formats(&self) -> bool {
        self.frames > 0 && self.legacy_readings > 0
    }
}

/// New frames that did not become samples.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SkippedCounts {
    pub below_threshold: u64,
    pub load_unavailable: u64,
    pub calculation_failed: u64,
}

/// A numbered part of a session with a fixed arm length and gear ratio.
#[derive(Debug, Clone, PartialEq)]
pub struct Measurement {
    number: usize,
    arm: Meters,
    drivetrain: Option<Drivetrain>,
    started_at: Duration,
    ended_at: Option<Duration>,
    status: MeasurementStatus,
    elapsed: Option<Duration>,
    samples: Vec<Sample>,
    max_torque: Option<Sample>,
    max_power: Option<Sample>,
    pub(crate) counts: StreamCounts,
    skipped: SkippedCounts,
}

impl Measurement {
    pub(crate) fn start(
        number: usize,
        arm: Meters,
        drivetrain: Option<Drivetrain>,
        at: Duration,
    ) -> Self {
        Self {
            number,
            arm,
            drivetrain,
            started_at: at,
            ended_at: None,
            status: MeasurementStatus::Active,
            elapsed: None,
            samples: Vec::new(),
            max_torque: None,
            max_power: None,
            counts: StreamCounts::default(),
            skipped: SkippedCounts::default(),
        }
    }

    pub(crate) fn end(&mut self, at: Duration, status: MeasurementStatus) {
        self.ended_at = Some(at);
        self.status = status;
    }

    /// Counts a new frame and returns its measurement time. Frames that do not
    /// become samples also advance the clock.
    pub(crate) fn accept_frame(
        &mut self,
        at: Duration,
        device_step: Duration,
        missing: u32,
    ) -> Duration {
        self.counts.frames += 1;
        if self.has_clock() {
            self.counts.missing += u64::from(missing);
        }
        self.advance_clock(at, device_step)
    }

    /// Stores a sample or counts the reason for skipping the frame.
    pub(crate) fn assess(
        &mut self,
        evaluation: Option<Result<EvaluatedReading, MeasurementError>>,
        build_sample: impl FnOnce(CalculatedReading) -> Sample,
    ) -> FrameDecision {
        match evaluation {
            None => {
                self.skipped.load_unavailable += 1;
                FrameDecision::LoadUnavailable
            }
            Some(Err(error)) => {
                self.skipped.calculation_failed += 1;
                FrameDecision::CalculationFailed(error)
            }
            Some(Ok(evaluated)) => match evaluated.sample() {
                None => {
                    self.skipped.below_threshold += 1;
                    FrameDecision::BelowThreshold
                }
                Some(&reading) => {
                    self.add_sample(build_sample(reading));
                    FrameDecision::Sampled
                }
            },
        }
    }

    /// Whether a new frame has already arrived since Start.
    pub(crate) fn has_clock(&self) -> bool {
        self.elapsed.is_some()
    }

    /// The first new frame sets the clock from the receive time. Each later one
    /// adds the difference between device timestamps.
    fn advance_clock(&mut self, at: Duration, device_step: Duration) -> Duration {
        let elapsed = match self.elapsed {
            Some(elapsed) => elapsed + device_step,
            None => at.saturating_sub(self.started_at),
        };
        self.elapsed = Some(elapsed);
        elapsed
    }

    /// The same accepted samples with the torque and power on the engine shaft.
    /// The maxima are chosen again by the rule of a live measurement.
    pub fn recalculate(&self, drivetrain: Drivetrain) -> Result<Self, MeasurementError> {
        let mut recalculated = Self {
            drivetrain: Some(drivetrain),
            samples: Vec::with_capacity(self.samples.len()),
            max_torque: None,
            max_power: None,
            ..*self
        };
        for sample in &self.samples {
            let CalculatedReading { rpm, calculation } = sample.reading;
            let calculation = calculate(rpm, calculation.load, self.arm, Some(drivetrain.ratio()))?;
            recalculated.add_sample(Sample {
                reading: CalculatedReading { rpm, calculation },
                ..*sample
            });
        }
        Ok(recalculated)
    }

    /// An exact tie keeps the earlier sample as the maximum.
    fn add_sample(&mut self, sample: Sample) {
        let torque = |s: &Sample| s.reading.calculation.torque.newton_meters();
        let power = |s: &Sample| s.reading.calculation.power.metric_horsepower();
        if self.max_torque.is_none_or(|m| torque(&sample) > torque(&m)) {
            self.max_torque = Some(sample);
        }
        if self.max_power.is_none_or(|m| power(&sample) > power(&m)) {
            self.max_power = Some(sample);
        }
        self.samples.push(sample);
    }

    /// Position in the session, counted from 1.
    pub fn number(&self) -> usize {
        self.number
    }

    pub fn arm(&self) -> Meters {
        self.arm
    }

    /// `None` only under algorithm 1. The torque is then the one on the pump.
    pub fn drivetrain(&self) -> Option<Drivetrain> {
        self.drivetrain
    }

    /// Time since the beginning of the session.
    pub fn started_at(&self) -> Duration {
        self.started_at
    }

    /// Time since the beginning of the session, or `None` while active.
    pub fn ended_at(&self) -> Option<Duration> {
        self.ended_at
    }

    pub fn status(&self) -> MeasurementStatus {
        self.status
    }

    pub fn samples(&self) -> &[Sample] {
        &self.samples
    }

    /// `None` for a measurement without samples.
    pub fn max_torque(&self) -> Option<&Sample> {
        self.max_torque.as_ref()
    }

    /// `None` for a measurement without samples.
    pub fn max_power(&self) -> Option<&Sample> {
        self.max_power.as_ref()
    }

    pub fn counts(&self) -> &StreamCounts {
        &self.counts
    }

    pub fn skipped(&self) -> &SkippedCounts {
        &self.skipped
    }
}
