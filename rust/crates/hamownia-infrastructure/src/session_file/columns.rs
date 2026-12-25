use super::record::{Entry, EntryProblem, Record, Request, StartSettings};
use hamownia_core::{
    Chain, DeviceCommand, DisconnectReason, Drivetrain, Gear, GearRatio, Meters, Rejection, Rpm,
};
use rusqlite::{Row, Statement};
use std::time::Duration;

pub(super) const CREATE_TABLE: &str = "
CREATE TABLE events (
    number INTEGER PRIMARY KEY,
    at_us INTEGER NOT NULL,
    kind TEXT NOT NULL,
    stream_position INTEGER,
    bytes BLOB,
    arm_m REAL,
    gear INTEGER,
    chain_engine_teeth INTEGER,
    chain_pump_teeth INTEGER,
    gear_ratio REAL,
    min_sample_rpm REAL,
    rejection TEXT,
    device_command TEXT,
    succeeded INTEGER,
    disconnect_reason TEXT
) STRICT;
";

pub(super) const INSERT_EVENT: &str = "
INSERT INTO events (number, at_us, kind, stream_position, bytes, arm_m, min_sample_rpm,
    rejection, device_command, succeeded, disconnect_reason,
    gear, chain_engine_teeth, chain_pump_teeth, gear_ratio)
VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)";

pub(super) const SELECT_EVENTS: &str = "
SELECT number, at_us, kind, stream_position, bytes, arm_m, min_sample_rpm,
    rejection, device_command, succeeded, disconnect_reason,
    gear, chain_engine_teeth, chain_pump_teeth, gear_ratio
FROM events ORDER BY number";

/// Schemas 1 and 2 have no gear ratio.
pub(super) const SELECT_EVENTS_WITHOUT_RATIO: &str = "
SELECT number, at_us, kind, stream_position, bytes, arm_m, min_sample_rpm,
    rejection, device_command, succeeded, disconnect_reason, NULL, NULL, NULL, NULL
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
    gear: Option<i64>,
    chain_engine_teeth: Option<i64>,
    chain_pump_teeth: Option<i64>,
    gear_ratio: Option<f64>,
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
            Record::Connected => Kind::Connected,
            Record::BytesReceived(bytes) => {
                let position = stream_position.try_into();
                columns.stream_position = Some(position.map_err(|_| EntryProblem::InvalidValues)?);
                columns.bytes = Some(bytes.clone());
                Kind::BytesReceived
            }
            Record::Requested { request, rejection } => {
                columns.rejection = rejection.map(|r| rejection_name(r).to_owned());
                match request {
                    Request::SetArm(arm) => {
                        columns.arm_m = Some(arm.value());
                        Kind::SetArm
                    }
                    Request::SetDrivetrain(drivetrain) => {
                        columns.set_drivetrain(*drivetrain);
                        Kind::SetDrivetrain
                    }
                    Request::Start(settings) => {
                        columns.arm_m = settings.arm.map(Meters::value);
                        if let Some(drivetrain) = settings.drivetrain {
                            columns.set_drivetrain(drivetrain);
                        }
                        columns.min_sample_rpm = Some(settings.min_sample_rpm.value());
                        Kind::Start
                    }
                    Request::Stop => Kind::Stop,
                    Request::Tare => Kind::Tare,
                    Request::ResetRpm => Kind::ResetRpm,
                }
            }
            Record::CommandSent { command, succeeded } => {
                columns.device_command = Some(device_command_name(*command).to_owned());
                columns.succeeded = Some(i64::from(*succeeded));
                Kind::CommandSent
            }
            Record::Disconnected(reason) => {
                columns.disconnect_reason = Some(disconnect_reason_name(*reason).to_owned());
                Kind::Disconnected
            }
        };
        columns.kind = kind_name(kind).to_owned();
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
        Some(match find_kind(&self.kind)? {
            Kind::Connected => Record::Connected,
            Kind::BytesReceived => Record::BytesReceived(self.bytes.clone()?),
            Kind::SetArm => self.requested(Request::SetArm(self.arm()??))?,
            Kind::SetDrivetrain => self.requested(Request::SetDrivetrain(self.drivetrain()??))?,
            Kind::Start => self.requested(Request::Start(StartSettings {
                arm: self.arm()?,
                drivetrain: self.drivetrain()?,
                min_sample_rpm: Rpm::new(self.min_sample_rpm?).ok()?,
            }))?,
            Kind::Stop => self.requested(Request::Stop)?,
            Kind::Tare => self.requested(Request::Tare)?,
            Kind::ResetRpm => self.requested(Request::ResetRpm)?,
            Kind::CommandSent => Record::CommandSent {
                command: find_device_command(self.device_command.as_deref()?)?,
                succeeded: self.succeeded? != 0,
            },
            Kind::Disconnected => {
                Record::Disconnected(find_disconnect_reason(self.disconnect_reason.as_deref()?)?)
            }
        })
    }

    /// The outer `None` means an invalid length, the inner one a missing length.
    fn arm(&self) -> Option<Option<Meters>> {
        self.arm_m.map(Meters::new).transpose().ok()
    }

    fn set_drivetrain(&mut self, drivetrain: Drivetrain) {
        self.gear_ratio = Some(drivetrain.ratio().value());
        if let Some((gear, chain)) = drivetrain.selection() {
            self.gear = Some(gear.number().into());
            self.chain_engine_teeth = Some(chain.engine().into());
            self.chain_pump_teeth = Some(chain.pump().into());
        }
    }

    /// Like [`Self::arm`]. A gear without its chain or ratio does not survive
    /// the comparison in [`Self::decode`].
    fn drivetrain(&self) -> Option<Option<Drivetrain>> {
        let Some(ratio) = self.gear_ratio else {
            return Some(None);
        };
        let ratio = GearRatio::new(ratio).ok()?;
        let teeth = (self.gear, self.chain_engine_teeth, self.chain_pump_teeth);
        let (Some(gear), Some(engine), Some(pump)) = teeth else {
            return Some(Some(Drivetrain::from_ratio(ratio)));
        };
        let small = |number: i64| u8::try_from(number).ok();
        let gear = Gear::new(small(gear)?).ok()?;
        let chain = Chain::new(small(engine)?, small(pump)?).ok()?;
        Some(Some(Drivetrain::recorded(gear, chain, ratio)))
    }

    fn requested(&self, request: Request) -> Option<Record> {
        let rejection = match self.rejection.as_deref() {
            None => None,
            Some(name) => Some(find_rejection(name)?),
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
            self.gear,
            self.chain_engine_teeth,
            self.chain_pump_teeth,
            self.gear_ratio,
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
            gear: row.get(11)?,
            chain_engine_teeth: row.get(12)?,
            chain_pump_teeth: row.get(13)?,
            gear_ratio: row.get(14)?,
        })
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Connected,
    BytesReceived,
    SetArm,
    SetDrivetrain,
    Start,
    Stop,
    Tare,
    ResetRpm,
    CommandSent,
    Disconnected,
}

/// Defines both directions from one list. A variant missing from the list does
/// not compile, so every value that can be written can also be read.
macro_rules! stored_names {
    ($type:ident, $name_of:ident, $find:ident, { $($variant:ident => $name:literal,)+ }) => {
        fn $name_of(value: $type) -> &'static str {
            match value {
                $($type::$variant => $name,)+
            }
        }

        fn $find(name: &str) -> Option<$type> {
            match name {
                $($name => Some($type::$variant),)+
                _ => None,
            }
        }
    };
}

stored_names!(Kind, kind_name, find_kind, {
    Connected => "connected",
    BytesReceived => "bytes_received",
    SetArm => "set_arm",
    SetDrivetrain => "set_drivetrain",
    Start => "start",
    Stop => "stop",
    Tare => "tare",
    ResetRpm => "reset_rpm",
    CommandSent => "command_sent",
    Disconnected => "disconnected",
});

stored_names!(Rejection, rejection_name, find_rejection, {
    NotConnected => "not_connected",
    MeasurementActive => "measurement_active",
    NoActiveMeasurement => "no_active_measurement",
    ArmNotSet => "arm_not_set",
    DrivetrainNotSet => "drivetrain_not_set",
    AwaitingConfirmation => "awaiting_confirmation",
    NoFreshReading => "no_fresh_reading",
    ReadingTooOld => "reading_too_old",
});

stored_names!(DeviceCommand, device_command_name, find_device_command, {
    Tare => "tare",
    ResetRpm => "reset_rpm",
});

stored_names!(DisconnectReason, disconnect_reason_name, find_disconnect_reason, {
    Requested => "requested",
    ConnectionLost => "connection_lost",
});
