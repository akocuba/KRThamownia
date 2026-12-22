use super::record::{Entry, EntryProblem, Record, Request, StartSettings};
use hamownia_core::{DeviceCommand, DisconnectReason, Meters, Rejection, Rpm};
use rusqlite::{Row, Statement};
use std::time::Duration;

pub(super) const CREATE_TABLES: &str = "
CREATE TABLE session (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    session_id TEXT NOT NULL,
    application_version TEXT NOT NULL,
    application_commit TEXT,
    algorithm_version INTEGER NOT NULL
) STRICT;
CREATE TABLE events (
    number INTEGER PRIMARY KEY,
    at_us INTEGER NOT NULL,
    kind TEXT NOT NULL,
    stream_position INTEGER,
    bytes BLOB,
    arm_m REAL,
    min_sample_rpm REAL,
    rejection TEXT,
    device_command TEXT,
    succeeded INTEGER,
    disconnect_reason TEXT
) STRICT;
";

pub(super) const INSERT_EVENT: &str = "
INSERT INTO events (number, at_us, kind, stream_position, bytes, arm_m, min_sample_rpm,
    rejection, device_command, succeeded, disconnect_reason)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)";

pub(super) const SELECT_EVENTS: &str = "
SELECT number, at_us, kind, stream_position, bytes, arm_m, min_sample_rpm,
    rejection, device_command, succeeded, disconnect_reason
FROM events ORDER BY number";

/// One row of `events`. Columns that do not apply to the kind are `None`.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Columns {
    number: i64,
    at_us: i64,
    kind: String,
    stream_position: Option<i64>,
    bytes: Option<Vec<u8>>,
    arm_m: Option<f64>,
    min_sample_rpm: Option<f64>,
    rejection: Option<String>,
    device_command: Option<String>,
    succeeded: Option<i64>,
    disconnect_reason: Option<String>,
}

impl Columns {
    pub(super) fn encode(
        entry: &Entry,
        number: u64,
        stream_position: u64,
    ) -> Result<Self, EntryProblem> {
        if !entry.at.subsec_nanos().is_multiple_of(1000) {
            return Err(EntryProblem::UnsupportedTime);
        }
        let mut columns = Self {
            number: number.try_into().map_err(|_| EntryProblem::InvalidValues)?,
            at_us: (entry.at.as_micros().try_into()).map_err(|_| EntryProblem::UnsupportedTime)?,
            ..Self::default()
        };
        let kind = match &entry.record {
            Record::Connected => "connected",
            Record::BytesReceived(bytes) => {
                let position = stream_position.try_into();
                columns.stream_position = Some(position.map_err(|_| EntryProblem::InvalidValues)?);
                columns.bytes = Some(bytes.clone());
                "bytes_received"
            }
            Record::Requested { request, rejection } => {
                columns.rejection = rejection.map(|r| rejection_name(r).to_owned());
                match request {
                    Request::SetArm(arm) => {
                        columns.arm_m = Some(arm.value());
                        "set_arm"
                    }
                    Request::Start(settings) => {
                        columns.arm_m = settings.arm.map(Meters::value);
                        columns.min_sample_rpm = Some(settings.min_sample_rpm.value());
                        "start"
                    }
                    Request::Stop => "stop",
                    Request::Tare => "tare",
                    Request::ResetRpm => "reset_rpm",
                }
            }
            Record::CommandSent { command, succeeded } => {
                columns.device_command = Some(device_command_name(*command).to_owned());
                columns.succeeded = Some(i64::from(*succeeded));
                "command_sent"
            }
            Record::Disconnected(reason) => {
                columns.disconnect_reason = Some(disconnect_reason_name(*reason).to_owned());
                "disconnected"
            }
        };
        columns.kind = kind.to_owned();
        Ok(columns)
    }

    /// Encoding the result again must give the same row. This detects misplaced
    /// values, a missing entry and a gap in the byte stream.
    pub(super) fn decode(&self, number: u64, stream_position: u64) -> Result<Entry, EntryProblem> {
        if i64::try_from(number) != Ok(self.number) {
            return Err(EntryProblem::NumberGap);
        }
        let at_us = u64::try_from(self.at_us).map_err(|_| EntryProblem::UnsupportedTime)?;
        let entry = Entry {
            at: Duration::from_micros(at_us),
            record: self.decode_record().ok_or(EntryProblem::InvalidValues)?,
        };
        if Self::encode(&entry, number, stream_position)? != *self {
            return Err(EntryProblem::InvalidValues);
        }
        Ok(entry)
    }

    fn decode_record(&self) -> Option<Record> {
        Some(match self.kind.as_str() {
            "connected" => Record::Connected,
            "bytes_received" => Record::BytesReceived(self.bytes.clone()?),
            "set_arm" => self.requested(Request::SetArm(self.arm()??))?,
            "start" => self.requested(Request::Start(StartSettings {
                arm: self.arm()?,
                min_sample_rpm: Rpm::new(self.min_sample_rpm?).ok()?,
            }))?,
            "stop" => self.requested(Request::Stop)?,
            "tare" => self.requested(Request::Tare)?,
            "reset_rpm" => self.requested(Request::ResetRpm)?,
            "command_sent" => Record::CommandSent {
                command: find_named(
                    [DeviceCommand::Tare, DeviceCommand::ResetRpm],
                    device_command_name,
                    self.device_command.as_deref()?,
                )?,
                succeeded: self.succeeded? != 0,
            },
            "disconnected" => Record::Disconnected(find_named(
                [
                    DisconnectReason::Requested,
                    DisconnectReason::ConnectionLost,
                ],
                disconnect_reason_name,
                self.disconnect_reason.as_deref()?,
            )?),
            _ => return None,
        })
    }

    /// The outer `None` means an invalid length, the inner one a missing length.
    fn arm(&self) -> Option<Option<Meters>> {
        self.arm_m.map(Meters::new).transpose().ok()
    }

    fn requested(&self, request: Request) -> Option<Record> {
        let rejection = match self.rejection.as_deref() {
            None => None,
            Some(name) => Some(find_named(REJECTIONS, rejection_name, name)?),
        };
        Some(Record::Requested { request, rejection })
    }

    pub(super) fn insert(&self, statement: &mut Statement<'_>) -> rusqlite::Result<usize> {
        statement.execute(rusqlite::params![
            self.number,
            self.at_us,
            self.kind,
            self.stream_position,
            self.bytes,
            self.arm_m,
            self.min_sample_rpm,
            self.rejection,
            self.device_command,
            self.succeeded,
            self.disconnect_reason,
        ])
    }

    pub(super) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            number: row.get(0)?,
            at_us: row.get(1)?,
            kind: row.get(2)?,
            stream_position: row.get(3)?,
            bytes: row.get(4)?,
            arm_m: row.get(5)?,
            min_sample_rpm: row.get(6)?,
            rejection: row.get(7)?,
            device_command: row.get(8)?,
            succeeded: row.get(9)?,
            disconnect_reason: row.get(10)?,
        })
    }
}

fn find_named<T: Copy, const N: usize>(
    values: [T; N],
    name_of: fn(T) -> &'static str,
    name: &str,
) -> Option<T> {
    values.into_iter().find(|&value| name_of(value) == name)
}

const REJECTIONS: [Rejection; 7] = [
    Rejection::NotConnected,
    Rejection::MeasurementActive,
    Rejection::NoActiveMeasurement,
    Rejection::ArmNotSet,
    Rejection::AwaitingConfirmation,
    Rejection::NoFreshReading,
    Rejection::ReadingTooOld,
];

fn rejection_name(rejection: Rejection) -> &'static str {
    match rejection {
        Rejection::NotConnected => "not_connected",
        Rejection::MeasurementActive => "measurement_active",
        Rejection::NoActiveMeasurement => "no_active_measurement",
        Rejection::ArmNotSet => "arm_not_set",
        Rejection::AwaitingConfirmation => "awaiting_confirmation",
        Rejection::NoFreshReading => "no_fresh_reading",
        Rejection::ReadingTooOld => "reading_too_old",
    }
}

fn device_command_name(command: DeviceCommand) -> &'static str {
    match command {
        DeviceCommand::Tare => "tare",
        DeviceCommand::ResetRpm => "reset_rpm",
    }
}

fn disconnect_reason_name(reason: DisconnectReason) -> &'static str {
    match reason {
        DisconnectReason::Requested => "requested",
        DisconnectReason::ConnectionLost => "connection_lost",
    }
}
