//! Results calculated during the recording, kept next to the session inputs.

use super::SessionFileError;
use hamownia_core::{
    ByteRange, Measurement, MeasurementStatus, Sample, SkippedCounts, StreamCounts,
};
use rusqlite::{Connection, Row, Transaction};
use std::time::Duration;

pub(super) const CREATE_TABLES: &str = "
CREATE TABLE measurements (
    start_event INTEGER PRIMARY KEY,
    status TEXT NOT NULL,
    ended_at_us INTEGER NOT NULL,
    frames INTEGER NOT NULL,
    repeated INTEGER NOT NULL,
    conflicting INTEGER NOT NULL,
    missing INTEGER NOT NULL,
    invalid_lines INTEGER NOT NULL,
    legacy_readings INTEGER NOT NULL,
    below_threshold INTEGER NOT NULL,
    load_unavailable INTEGER NOT NULL,
    calculation_failed INTEGER NOT NULL,
    max_torque_sample INTEGER,
    max_power_sample INTEGER
) STRICT;
CREATE TABLE samples (
    start_event INTEGER NOT NULL,
    number INTEGER NOT NULL,
    elapsed_us INTEGER NOT NULL,
    rpm REAL NOT NULL,
    load_g REAL NOT NULL,
    torque_nm REAL NOT NULL,
    power_km REAL NOT NULL,
    stream_start INTEGER NOT NULL,
    stream_end INTEGER NOT NULL,
    PRIMARY KEY (start_event, number)
) STRICT, WITHOUT ROWID;
";

/// The result of one ended measurement. In a file it stays as calculated during
/// the recording, whatever the current rules are.
#[derive(Debug, Clone, PartialEq)]
pub struct MeasurementResult {
    /// Number of the entry with the accepted Start. Unlike the position of the
    /// measurement, it does not depend on the current rules.
    pub start_event: u64,
    pub status: MeasurementStatus,
    /// `None` only for an active measurement, which is never stored.
    pub ended_at: Option<Duration>,
    pub counts: StreamCounts,
    pub skipped: SkippedCounts,
    pub samples: Vec<ResultSample>,
    /// `None` for a measurement without samples.
    pub max_torque: Option<ResultSample>,
    pub max_power: Option<ResultSample>,
}

/// Units: RPM, g with the sign of the reading, N·m, metric horsepower.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResultSample {
    pub elapsed: Duration,
    pub rpm: f64,
    pub load: f64,
    pub torque: f64,
    pub power: f64,
    /// The frame's bytes in the session stream.
    pub source: ByteRange,
}

impl MeasurementResult {
    pub fn new(start_event: u64, measurement: &Measurement) -> Self {
        Self {
            start_event,
            status: measurement.status(),
            ended_at: measurement.ended_at(),
            counts: *measurement.counts(),
            skipped: *measurement.skipped(),
            samples: measurement
                .samples()
                .iter()
                .map(ResultSample::from)
                .collect(),
            max_torque: measurement.max_torque().map(ResultSample::from),
            max_power: measurement.max_power().map(ResultSample::from),
        }
    }

    /// Whether both results agree within the numerical tolerances. The number of
    /// the measurement in the session is not a part of the result.
    pub fn matches(&self, other: &Self) -> bool {
        let same_maximum = |a: Option<ResultSample>, b: Option<ResultSample>| match (a, b) {
            (Some(a), Some(b)) => a.matches(&b),
            (a, b) => a.is_none() && b.is_none(),
        };
        self.status == other.status
            && self.ended_at == other.ended_at
            && self.counts == other.counts
            && self.skipped == other.skipped
            && same_maximum(self.max_torque, other.max_torque)
            && same_maximum(self.max_power, other.max_power)
            && self.differing_samples(other).is_empty()
    }

    /// Samples of either result without an equal one in the other, in the order
    /// of the stream. A frame sampled in both with different values counts once.
    pub fn differing_samples(&self, other: &Self) -> Vec<ResultSample> {
        let mut differing = Vec::new();
        let mut left = self.samples.iter().peekable();
        let mut right = other.samples.iter().peekable();
        loop {
            let (a, b) = match (left.peek(), right.peek()) {
                (Some(a), Some(b)) if a.source.start < b.source.start => (left.next(), None),
                (Some(a), Some(b)) if a.source.start > b.source.start => (None, right.next()),
                (None, None) => return differing,
                _ => (left.next(), right.next()),
            };
            match (a, b) {
                (Some(a), Some(b)) if a.matches(b) => {}
                (Some(sample), _) | (None, Some(sample)) => differing.push(*sample),
                (None, None) => {}
            }
        }
    }
}

impl ResultSample {
    pub fn matches(&self, other: &Self) -> bool {
        // The tolerances are described in docs/architecture.md.
        let read = |a: f64, b: f64| (a - b).abs() <= 1e-9;
        let calculated =
            |a: f64, b: f64| (a - b).abs() <= 1e-9_f64.max(1e-12 * a.abs().max(b.abs()));
        self.source == other.source
            && self.elapsed.abs_diff(other.elapsed) <= Duration::from_micros(1)
            && read(self.rpm, other.rpm)
            && read(self.load, other.load)
            && calculated(self.torque, other.torque)
            && calculated(self.power, other.power)
    }
}

impl From<&Sample> for ResultSample {
    fn from(sample: &Sample) -> Self {
        let calculation = &sample.reading.calculation;
        Self {
            elapsed: sample.elapsed,
            rpm: sample.reading.rpm.value(),
            load: calculation.load.value(),
            torque: calculation.torque.newton_meters(),
            power: calculation.power.metric_horsepower(),
            source: sample.source,
        }
    }
}

pub(super) fn insert(
    transaction: &Transaction<'_>,
    result: &MeasurementResult,
) -> Result<(), SessionFileError> {
    let invalid = || SessionFileError::InvalidResult {
        start_event: result.start_event,
    };
    let integer = |value: u64| i64::try_from(value).map_err(|_| invalid());
    let micros = |time: Duration| i64::try_from(time.as_micros()).map_err(|_| invalid());
    let start_event = integer(result.start_event)?;
    let number_of = |maximum: Option<ResultSample>| {
        let position = |sample| {
            (1..)
                .zip(&result.samples)
                .find(|(_, other)| **other == sample)
        };
        maximum
            .map(|sample| {
                position(sample)
                    .map(|(number, _)| number)
                    .ok_or_else(invalid)
            })
            .transpose()
    };
    let max_torque: Option<i64> = number_of(result.max_torque)?;
    let max_power: Option<i64> = number_of(result.max_power)?;
    let (counts, skipped) = (&result.counts, &result.skipped);
    transaction.execute(
        "INSERT INTO measurements VALUES
            (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        rusqlite::params![
            start_event,
            status_name(result.status).ok_or_else(invalid)?,
            micros(result.ended_at.ok_or_else(invalid)?)?,
            integer(counts.frames)?,
            integer(counts.repeated)?,
            integer(counts.conflicting)?,
            integer(counts.missing)?,
            integer(counts.invalid_lines)?,
            integer(counts.legacy_readings)?,
            integer(skipped.below_threshold)?,
            integer(skipped.load_unavailable)?,
            integer(skipped.calculation_failed)?,
            max_torque,
            max_power,
        ],
    )?;
    let mut statement =
        transaction.prepare("INSERT INTO samples VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)")?;
    for (number, sample) in (1_i64..).zip(&result.samples) {
        statement.execute(rusqlite::params![
            start_event,
            number,
            micros(sample.elapsed)?,
            sample.rpm,
            sample.load,
            sample.torque,
            sample.power,
            integer(sample.source.start)?,
            integer(sample.source.end)?,
        ])?;
    }
    Ok(())
}

/// All results in the order of their Start.
pub(super) fn read(connection: &Connection) -> Result<Vec<MeasurementResult>, SessionFileError> {
    let mut samples = connection.prepare(
        "SELECT elapsed_us, rpm, load_g, torque_nm, power_km, stream_start, stream_end
         FROM samples WHERE start_event = ?1 ORDER BY number",
    )?;
    let mut measurements = connection.prepare(
        "SELECT start_event, status, ended_at_us, frames, repeated, conflicting, missing,
             invalid_lines, legacy_readings, below_threshold, load_unavailable,
             calculation_failed, max_torque_sample, max_power_sample
         FROM measurements ORDER BY start_event",
    )?;
    let mut rows = measurements.query([])?;
    let mut results = Vec::new();
    while let Some(row) = rows.next()? {
        let start_event: i64 = row.get(0)?;
        let samples = samples
            .query_map([start_event], read_sample)?
            .collect::<rusqlite::Result<Option<Vec<_>>>>()?;
        let result = match samples {
            Some(samples) => read_result(row, samples)?,
            None => None,
        };
        results.push(result.ok_or(SessionFileError::InvalidResult {
            start_event: start_event.unsigned_abs(),
        })?);
    }
    Ok(results)
}

/// `None` means a value out of range.
fn read_result(
    row: &Row<'_>,
    samples: Vec<ResultSample>,
) -> rusqlite::Result<Option<MeasurementResult>> {
    let mut numbers = [0_u64; 11];
    for (number, column) in numbers.iter_mut().zip([0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]) {
        let Ok(value) = u64::try_from(row.get::<_, i64>(column)?) else {
            return Ok(None);
        };
        *number = value;
    }
    let [
        start_event,
        ended_at,
        frames,
        repeated,
        conflicting,
        missing,
        invalid_lines,
        legacy_readings,
        below_threshold,
        load_unavailable,
        calculation_failed,
    ] = numbers;
    let maximum = |number: Option<i64>| match number {
        None => samples.is_empty().then_some(None),
        Some(number) => {
            let index = usize::try_from(number).ok()?.checked_sub(1)?;
            samples.get(index).copied().map(Some)
        }
    };
    let status = find_status(&row.get::<_, String>(1)?);
    let maxima = (maximum(row.get(12)?), maximum(row.get(13)?));
    let (Some(status), (Some(max_torque), Some(max_power))) = (status, maxima) else {
        return Ok(None);
    };
    Ok(Some(MeasurementResult {
        start_event,
        status,
        ended_at: Some(Duration::from_micros(ended_at)),
        counts: StreamCounts {
            frames,
            legacy_readings,
            invalid_lines,
            repeated,
            conflicting,
            missing,
        },
        skipped: SkippedCounts {
            below_threshold,
            load_unavailable,
            calculation_failed,
        },
        samples,
        max_torque,
        max_power,
    }))
}

fn read_sample(row: &Row<'_>) -> rusqlite::Result<Option<ResultSample>> {
    let [elapsed, start, end]: [i64; 3] = [row.get(0)?, row.get(5)?, row.get(6)?];
    let [Ok(elapsed), Ok(start), Ok(end)] = [elapsed, start, end].map(u64::try_from) else {
        return Ok(None);
    };
    Ok(Some(ResultSample {
        elapsed: Duration::from_micros(elapsed),
        rpm: row.get(1)?,
        load: row.get(2)?,
        torque: row.get(3)?,
        power: row.get(4)?,
        source: ByteRange { start, end },
    }))
}

const STATUSES: [(MeasurementStatus, &str); 3] = [
    (MeasurementStatus::Stopped, "stopped"),
    (MeasurementStatus::ConnectionLost, "connection_lost"),
    (MeasurementStatus::DeviceRestarted, "device_restarted"),
];

fn status_name(status: MeasurementStatus) -> Option<&'static str> {
    STATUSES
        .iter()
        .find(|(known, _)| *known == status)
        .map(|(_, name)| *name)
}

fn find_status(name: &str) -> Option<MeasurementStatus> {
    STATUSES
        .iter()
        .find(|(_, known)| *known == name)
        .map(|(status, _)| *status)
}
