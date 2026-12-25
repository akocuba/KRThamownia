use crate::device::microseconds;
use crate::drivetrain::DrivetrainReport;
use crate::recalculation::{self, Recalculation};
use hamownia_core::{
    ByteRange, DeviceCommand, DisconnectReason, FrameDecision, LoadStatus, MIN_SAMPLE_RPM,
    Measurement, MeasurementError, MeasurementStatus, Rejection, Sample, SkippedCounts,
    StreamCounts,
};
use hamownia_infrastructure::arduino_protocol::{Field, FrameError, Message};
use hamownia_infrastructure::raw_stream::{RawCounts, RawLine};
use hamownia_infrastructure::replay::{Mismatch, Replay, ReplayedLine};
use hamownia_infrastructure::session_file::{
    MeasurementResult, PortInfo, Record, RecordedSession, Request, ResultSample,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::time::Duration;

/// Increase it only for changes incompatible with existing readers.
pub const SCHEMA_VERSION: u32 = 3;

/// Units are part of field names. Times are whole microseconds.
#[derive(Serialize)]
struct Response {
    schema_version: u32,
    session: Session,
    replay: Comparison,
    measurements: Vec<MeasurementReport>,
    /// Recorded results of measurements that the current rules do not start.
    unmatched_results: Vec<UnmatchedResult>,
    /// Only for a gear given by the user.
    #[serde(skip_serializing_if = "Option::is_none")]
    recalculated: Option<recalculation::Report>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lines: Option<Vec<Line>>,
}

#[derive(Serialize)]
struct Session {
    id: String,
    /// The computer clock at the beginning, in UTC.
    started_at_unix_ms: u64,
    application_version: String,
    application_commit: Option<String>,
    application_dirty: Option<bool>,
    application_profile: String,
    algorithm_version: u32,
    /// `null` for a session that did not come from a serial port.
    port: Option<Port>,
    /// Without a recorded end, data after the last event may be missing.
    closed: bool,
    disconnect_reason: Option<&'static str>,
    last_event_at_us: u128,
    rejected_requests: Vec<RejectedRequest>,
    stream: Stream,
    raw_data: Option<RawData>,
    unfinished_line: Option<Bytes>,
}

#[derive(Serialize)]
pub struct Port {
    name: String,
    baud_rate: u32,
    dtr: bool,
    usb_id: Option<String>,
}

impl From<&PortInfo> for Port {
    fn from(port: &PortInfo) -> Self {
        Self {
            name: port.name.clone(),
            baud_rate: port.baud_rate,
            dtr: port.dtr,
            usb_id: port.usb_id.map(|id| id.to_string()),
        }
    }
}

/// The decision made during the recording.
#[derive(Serialize)]
struct RejectedRequest {
    event: usize,
    at_us: u128,
    request: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    arm_m: Option<f64>,
    #[serde(flatten)]
    drivetrain: Option<DrivetrainReport>,
    reason: &'static str,
}

#[derive(Serialize)]
struct Comparison {
    algorithm_version: u32,
    min_sample_rpm: f64,
    mismatches: Vec<Difference>,
}

#[derive(Serialize)]
struct Difference {
    kind: &'static str,
    event: Option<u64>,
    recorded: Value,
    replayed: Value,
}

#[derive(Serialize)]
struct Stream {
    frames: u64,
    repeated_frames: u64,
    conflicting_frames: u64,
    invalid_lines: u64,
    /// RPM/G lines in a session without numbered frames.
    legacy_readings: u64,
    /// RPM/G lines in a session with numbered frames.
    format_mismatches: u64,
    /// Overlaps with the lines above. A damaged frame is an invalid line and
    /// also leaves its number missing.
    missing_sequence_numbers: u64,
}

/// Data sent between frames. The program does not know what the device lost
/// before the first line and after the last one.
#[derive(Serialize)]
pub struct RawData {
    edges: u64,
    lost_edges: u64,
    load_readings: u64,
    lost_load_readings: u64,
    zeros: u64,
    /// Also counted as invalid lines. Their content is counted as lost when the
    /// next line shows the gap.
    damaged_lines: u64,
}

#[derive(Serialize)]
struct MeasurementReport {
    number: usize,
    status: &'static str,
    arm_m: f64,
    #[serde(flatten)]
    drivetrain: DrivetrainReport,
    started_at_us: u128,
    ended_at_us: Option<u128>,
    sample_count: usize,
    skipped: Skipped,
    stream: Stream,
    max_torque: Option<SampleReport>,
    max_power: Option<SampleReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    samples: Option<Vec<SampleReport>>,
    /// `None` when the file has no result of this measurement.
    original: Option<Original>,
}

/// A result calculated during the recording.
#[derive(Serialize)]
struct Original {
    start_event: u64,
    /// `None` when the current rules do not start this measurement.
    matches: Option<bool>,
    status: &'static str,
    ended_at_us: Option<u128>,
    sample_count: usize,
    differing_samples: Option<usize>,
    skipped: Skipped,
    stream: Stream,
    max_torque: Option<OriginalSample>,
    max_power: Option<OriginalSample>,
}

/// There is no measurement next to it that would tell its gear.
#[derive(Serialize)]
struct UnmatchedResult {
    #[serde(flatten)]
    drivetrain: DrivetrainReport,
    #[serde(flatten)]
    result: Original,
}

#[derive(Serialize)]
struct OriginalSample {
    elapsed_us: u128,
    rpm: f64,
    load_g: f64,
    torque_nm: f64,
    power_km: f64,
    bytes: Bytes,
}

#[derive(Serialize)]
struct Skipped {
    below_threshold: u64,
    load_unavailable: u64,
    calculation_failed: u64,
}

#[derive(Serialize)]
struct SampleReport {
    event: Option<u64>,
    elapsed_us: u128,
    rpm: f64,
    load_g: f64,
    force_n: f64,
    pump_torque_nm: f64,
    /// On the engine shaft. Without a gear ratio the same as on the pump, and
    /// the power is then too high.
    torque_nm: f64,
    power_km: f64,
    device_ms: u32,
    sequence: u32,
    bytes: Bytes,
}

/// `end` is exclusive.
#[derive(Serialize)]
struct Bytes {
    start: u64,
    end: u64,
}

#[derive(Serialize)]
struct Line {
    event: u64,
    at_us: u128,
    bytes: Bytes,
    #[serde(flatten)]
    content: LineContent,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LineContent {
    Frame {
        rpm: f64,
        load_g: Option<f64>,
        state: &'static str,
        device_ms: u32,
        sequence: u32,
        decision: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<&'static str>,
    },
    LegacyReading {
        rpm: f64,
        load_g: f64,
        format_mismatch: bool,
    },
    Confirmation {
        command: &'static str,
    },
    RawEdges {
        first_number: u16,
        count: u16,
        first_at_device_us: u32,
    },
    RawLoad {
        number: u16,
        at_device_us: u32,
        value: i32,
    },
    RawZero {
        at_device_us: u32,
        value: i32,
        units_per_gram: f64,
    },
    Invalid {
        error: &'static str,
        field: Option<&'static str>,
    },
}

pub fn render(
    recorded: &RecordedSession,
    replay: &Replay,
    recalculation: Option<&Recalculation>,
    details: bool,
) -> Result<String, serde_json::Error> {
    let session = replay.session();
    let info = &recorded.info;
    let last_at = recorded.entries.last().map(|entry| entry.at);
    serde_json::to_string_pretty(&Response {
        schema_version: SCHEMA_VERSION,
        session: Session {
            id: info.id.to_string(),
            started_at_unix_ms: info.started_at_unix_ms,
            application_version: info.application.version.clone(),
            application_commit: info.application.commit.clone(),
            application_dirty: info.application.dirty,
            application_profile: info.application.profile.clone(),
            algorithm_version: info.algorithm_version,
            port: info.port.as_ref().map(Port::from),
            closed: recorded.is_closed(),
            disconnect_reason: session.disconnect_reason().map(disconnect_code),
            last_event_at_us: last_at.unwrap_or_default().as_micros(),
            rejected_requests: rejected_requests(recorded),
            stream: stream(session.counts(), replay),
            raw_data: raw_data(&replay.raw_counts()),
            unfinished_line: replay.unfinished_line().map(bytes),
        },
        replay: Comparison {
            algorithm_version: replay.algorithm(),
            min_sample_rpm: MIN_SAMPLE_RPM.value(),
            mismatches: replay.mismatches().iter().map(difference).collect(),
        },
        measurements: replay
            .results()
            .map(|(measurement, replayed)| {
                let original = recorded
                    .result_of(&replayed)
                    .map(|original| original_report(original, Some(&replayed), replay));
                measurement_report(measurement, original, replay, details)
            })
            .collect(),
        unmatched_results: replay
            .unmatched_results(recorded)
            .map(|original| UnmatchedResult {
                drivetrain: recorded.drivetrain_of(original).into(),
                result: original_report(original, None, replay),
            })
            .collect(),
        recalculated: recalculation.map(|recalculation| recalculation.report(details)),
        lines: details.then(|| {
            let lines = replay.lines().iter();
            lines.map(|replayed| line(replayed, replay)).collect()
        }),
    })
}

fn measurement_report(
    measurement: &Measurement,
    original: Option<Original>,
    replay: &Replay,
    details: bool,
) -> MeasurementReport {
    let sample = |sample: &Sample| sample_report(sample, replay);
    MeasurementReport {
        number: measurement.number(),
        status: status_code(measurement.status()),
        arm_m: measurement.arm().value(),
        drivetrain: measurement.drivetrain().into(),
        started_at_us: measurement.started_at().as_micros(),
        ended_at_us: measurement.ended_at().as_ref().map(Duration::as_micros),
        sample_count: measurement.samples().len(),
        skipped: skipped(measurement.skipped()),
        stream: stream(measurement.counts(), replay),
        max_torque: measurement.max_torque().map(sample),
        max_power: measurement.max_power().map(sample),
        samples: details.then(|| measurement.samples().iter().map(sample).collect()),
        original,
    }
}

/// The measurement of `record`, in the units and names used by `replay`.
/// `saved` is `None` when the program does not know.
pub fn recorded_measurement(measurement: &Measurement, saved: Option<bool>) -> Value {
    let sample = |sample: Option<&Sample>| sample.map(|sample| original_sample(sample.into()));
    let DrivetrainReport {
        gear,
        chain,
        gear_ratio,
    } = measurement.drivetrain().into();
    json!({
        "status": status_code(measurement.status()),
        "arm_m": measurement.arm().value(),
        "gear": gear,
        "chain": chain,
        "gear_ratio": gear_ratio,
        "started_at_us": microseconds(measurement.started_at()),
        "ended_at_us": measurement.ended_at().map(microseconds),
        "sample_count": measurement.samples().len(),
        "skipped": skipped(measurement.skipped()),
        "max_torque": sample(measurement.max_torque()),
        "max_power": sample(measurement.max_power()),
        "result_saved": saved,
    })
}

fn original_report(
    original: &MeasurementResult,
    replayed: Option<&MeasurementResult>,
    replay: &Replay,
) -> Original {
    Original {
        start_event: original.start_event,
        matches: replayed.map(|replayed| original.matches(replayed)),
        status: status_code(original.status),
        ended_at_us: original.ended_at.as_ref().map(Duration::as_micros),
        sample_count: original.samples.len(),
        differing_samples: replayed.map(|replayed| original.differing_samples(replayed).len()),
        skipped: skipped(&original.skipped),
        stream: stream(&original.counts, replay),
        max_torque: original.max_torque.map(original_sample),
        max_power: original.max_power.map(original_sample),
    }
}

fn original_sample(sample: ResultSample) -> OriginalSample {
    OriginalSample {
        elapsed_us: sample.elapsed.as_micros(),
        rpm: sample.rpm,
        load_g: sample.load,
        torque_nm: sample.torque,
        power_km: sample.power,
        bytes: bytes(sample.source),
    }
}

fn skipped(counts: &SkippedCounts) -> Skipped {
    Skipped {
        below_threshold: counts.below_threshold,
        load_unavailable: counts.load_unavailable,
        calculation_failed: counts.calculation_failed,
    }
}

fn sample_report(sample: &Sample, replay: &Replay) -> SampleReport {
    let calculation = &sample.reading.calculation;
    SampleReport {
        event: replay.entry_of(sample.source),
        elapsed_us: sample.elapsed.as_micros(),
        rpm: sample.reading.rpm.value(),
        load_g: calculation.load.value(),
        force_n: calculation.force.newtons(),
        pump_torque_nm: calculation.pump_torque.newton_meters(),
        torque_nm: calculation.torque.newton_meters(),
        power_km: calculation.power.metric_horsepower(),
        device_ms: sample.device_ms,
        sequence: sample.sequence,
        bytes: bytes(sample.source),
    }
}

fn line(replayed: &ReplayedLine, replay: &Replay) -> Line {
    let content = match replayed.line.content {
        Ok(Message::Frame(frame)) => {
            let decision = replayed.report.map(|report| report.decision);
            let (load_g, state) = match frame.load {
                LoadStatus::Fresh(load) => (Some(load.value()), "ok"),
                LoadStatus::Stale => (None, "stale"),
                LoadStatus::Taring => (None, "taring"),
            };
            LineContent::Frame {
                rpm: frame.rpm.value(),
                load_g,
                state,
                device_ms: frame.device_ms,
                sequence: frame.sequence,
                decision: decision.map(decision_code),
                error: match decision {
                    Some(FrameDecision::CalculationFailed(error)) => Some(value_code(error)),
                    _ => None,
                },
            }
        }
        Ok(Message::LegacyReading { rpm, load }) => LineContent::LegacyReading {
            rpm: rpm.value(),
            load_g: load.value(),
            format_mismatch: replay.session().counts().mixes_formats(),
        },
        Ok(Message::Confirmation(command)) => LineContent::Confirmation {
            command: command_code(command),
        },
        Ok(Message::Raw(raw)) => raw_content(raw),
        Err(error) => {
            let (error, field) = line_error_code(error);
            LineContent::Invalid {
                error,
                field: field.map(field_code),
            }
        }
    };
    Line {
        event: replayed.entry,
        at_us: replayed.at.as_micros(),
        bytes: bytes(replayed.line.source),
        content,
    }
}

fn raw_content(raw: RawLine) -> LineContent {
    match raw {
        RawLine::Edges {
            first_number,
            count,
            first_at_us,
        } => LineContent::RawEdges {
            first_number,
            count,
            first_at_device_us: first_at_us,
        },
        RawLine::Load {
            number,
            at_us,
            value,
        } => LineContent::RawLoad {
            number,
            at_device_us: at_us,
            value,
        },
        RawLine::Zero {
            at_us,
            value,
            units_per_gram,
        } => LineContent::RawZero {
            at_device_us: at_us,
            value,
            units_per_gram,
        },
    }
}

/// `None` when the device sent no such data, for example with an older sketch.
pub fn raw_data(counts: &RawCounts) -> Option<RawData> {
    (!counts.is_empty()).then_some(RawData {
        edges: counts.edges,
        lost_edges: counts.lost_edges,
        load_readings: counts.loads,
        lost_load_readings: counts.lost_loads,
        zeros: counts.zeros,
        damaged_lines: counts.damaged_lines,
    })
}

fn difference(mismatch: &Mismatch) -> Difference {
    let (kind, event, recorded, replayed) = match *mismatch {
        Mismatch::AlgorithmVersion { recorded, current } => {
            ("algorithm_version", None, json!(recorded), json!(current))
        }
        Mismatch::Decision {
            entry,
            recorded,
            replayed,
        } => {
            let code =
                |rejection: Option<Rejection>| json!(rejection.map_or("accepted", rejection_code));
            ("decision", Some(entry), code(recorded), code(replayed))
        }
        Mismatch::StartArm {
            entry,
            recorded,
            replayed,
        } => (
            "start_arm_m",
            Some(entry),
            json!(recorded.map(|arm| arm.value())),
            json!(replayed.map(|arm| arm.value())),
        ),
        Mismatch::StartDrivetrain {
            entry,
            recorded,
            replayed,
        } => (
            "start_drivetrain",
            Some(entry),
            json!(DrivetrainReport::from(recorded)),
            json!(DrivetrainReport::from(replayed)),
        ),
        Mismatch::StartThreshold {
            entry,
            recorded,
            current,
        } => (
            "start_threshold_rpm",
            Some(entry),
            json!(recorded.value()),
            json!(current.value()),
        ),
        Mismatch::UnexpectedSend { entry, command } => (
            "unexpected_send",
            Some(entry),
            json!(command_code(command)),
            Value::Null,
        ),
        Mismatch::MissingSendResult { entry, command } => (
            "missing_send_result",
            Some(entry),
            Value::Null,
            json!(command_code(command)),
        ),
    };
    Difference {
        kind,
        event,
        recorded,
        replayed,
    }
}

fn rejected_requests(recorded: &RecordedSession) -> Vec<RejectedRequest> {
    let numbered = recorded.entries.iter().zip(1..);
    numbered
        .filter_map(|(entry, event)| {
            let Record::Requested {
                request,
                rejection: Some(rejection),
            } = &entry.record
            else {
                return None;
            };
            let drivetrain = match request {
                Request::SetDrivetrain(drivetrain) => Some(Some(*drivetrain).into()),
                _ => None,
            };
            let (request, arm_m) = match request {
                Request::SetArm(arm) => ("set_arm", Some(arm.value())),
                Request::SetDrivetrain(_) => ("set_drivetrain", None),
                Request::Start(_) => ("start", None),
                Request::Stop => ("stop", None),
                Request::Tare => ("tare", None),
                Request::ResetRpm => ("reset_rpm", None),
            };
            Some(RejectedRequest {
                event,
                at_us: entry.at.as_micros(),
                request,
                arm_m,
                drivetrain,
                reason: rejection_code(*rejection),
            })
        })
        .collect()
}

fn stream(counts: &StreamCounts, replay: &Replay) -> Stream {
    let (legacy_readings, format_mismatches) = if replay.session().counts().mixes_formats() {
        (0, counts.legacy_readings)
    } else {
        (counts.legacy_readings, 0)
    };
    Stream {
        frames: counts.frames,
        repeated_frames: counts.repeated,
        conflicting_frames: counts.conflicting,
        invalid_lines: counts.invalid_lines,
        legacy_readings,
        format_mismatches,
        missing_sequence_numbers: counts.missing,
    }
}

fn bytes(range: ByteRange) -> Bytes {
    Bytes {
        start: range.start,
        end: range.end,
    }
}

fn status_code(status: MeasurementStatus) -> &'static str {
    match status {
        // Only an unclosed session leaves a measurement without an end.
        MeasurementStatus::Active => "interrupted",
        MeasurementStatus::Stopped => "stopped",
        MeasurementStatus::ConnectionLost => "connection_lost",
        MeasurementStatus::DeviceRestarted => "device_restarted",
    }
}

fn disconnect_code(reason: DisconnectReason) -> &'static str {
    match reason {
        DisconnectReason::Requested => "requested",
        DisconnectReason::ConnectionLost => "connection_lost",
    }
}

fn command_code(command: DeviceCommand) -> &'static str {
    match command {
        DeviceCommand::Tare => "tare",
        DeviceCommand::ResetRpm => "reset_rpm",
    }
}

fn rejection_code(rejection: Rejection) -> &'static str {
    match rejection {
        Rejection::NotConnected => "not_connected",
        Rejection::MeasurementActive => "measurement_active",
        Rejection::NoActiveMeasurement => "no_active_measurement",
        Rejection::ArmNotSet => "arm_not_set",
        Rejection::DrivetrainNotSet => "drivetrain_not_set",
        Rejection::AwaitingConfirmation => "awaiting_confirmation",
        Rejection::NoFreshReading => "no_fresh_reading",
        Rejection::ReadingTooOld => "reading_too_old",
    }
}

fn decision_code(decision: FrameDecision) -> &'static str {
    match decision {
        FrameDecision::Sampled => "sampled",
        FrameDecision::OutsideMeasurement => "outside_measurement",
        FrameDecision::BelowThreshold => "below_threshold",
        FrameDecision::LoadUnavailable => "load_unavailable",
        FrameDecision::CalculationFailed(_) => "calculation_failed",
        FrameDecision::Repeated => "repeated",
        FrameDecision::Conflicting => "conflicting",
        FrameDecision::DeviceRestarted => "device_restarted",
    }
}

fn line_error_code(error: FrameError) -> (&'static str, Option<Field>) {
    match error {
        FrameError::LineTooLong => ("line_too_long", None),
        FrameError::InvalidEncoding { .. } => ("invalid_encoding", None),
        FrameError::MissingCarriageReturn => ("missing_carriage_return", None),
        FrameError::MissingField(field) => ("missing_field", Some(field)),
        FrameError::UnexpectedField { expected } => ("unexpected_field", Some(expected)),
        FrameError::InvalidNumber(field) => ("invalid_number", Some(field)),
        FrameError::ExtraField => ("extra_field", None),
        FrameError::UnsupportedState => ("unsupported_state", None),
        FrameError::DamagedRawData => ("damaged_raw_data", None),
        FrameError::Measurement(error) => (value_code(error), None),
    }
}

fn value_code(error: MeasurementError) -> &'static str {
    match error {
        MeasurementError::InvalidRpm => "invalid_rpm",
        MeasurementError::InvalidArmLength => "invalid_arm_length",
        MeasurementError::InvalidLoad => "invalid_load",
        MeasurementError::InvalidGear => "invalid_gear",
        MeasurementError::InvalidChain => "invalid_chain",
        MeasurementError::InvalidGearRatio => "invalid_gear_ratio",
        MeasurementError::Overflow => "overflow",
    }
}

fn field_code(field: Field) -> &'static str {
    match field {
        Field::Rpm => "rpm",
        Field::Grams => "g",
        Field::DeviceMs => "ms",
        Field::Sequence => "seq",
        Field::State => "state",
    }
}
