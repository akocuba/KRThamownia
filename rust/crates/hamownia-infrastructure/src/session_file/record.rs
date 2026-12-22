use hamownia_core::{
    Command, DeviceCommand, DisconnectReason, MIN_SAMPLE_RPM, MeasurementError, Meters, Rejection,
    Rpm,
};
use std::fmt;
use std::time::Duration;
use uuid::Uuid;

/// Identifies a session in every copy of its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionId(pub(super) Uuid);

impl SessionId {
    pub fn new_random() -> Self {
        Self(Uuid::new_v4())
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub id: SessionId,
    pub application_version: String,
    /// `None` when the build did not provide it.
    pub application_commit: Option<String>,
    pub algorithm_version: u32,
}

/// One session input. Its number in the session is its position, counted from 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// Time since the session began, in whole microseconds.
    pub at: Duration,
    pub record: Record,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Record {
    /// Always the first entry.
    Connected,
    /// Exactly the bytes returned by one read, before any interpretation.
    BytesReceived(Vec<u8>),
    /// An operator request and the decision made at the time.
    Requested {
        request: Request,
        rejection: Option<Rejection>,
    },
    CommandSent {
        command: DeviceCommand,
        succeeded: bool,
    },
    /// Always the last entry. A file without it was not closed.
    Disconnected(DisconnectReason),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Request {
    SetArm(Meters),
    Start(StartSettings),
    Stop,
    Tare,
    ResetRpm,
}

impl Request {
    pub fn command(&self) -> Command {
        match *self {
            Self::SetArm(arm) => Command::SetArm(arm),
            Self::Start(_) => Command::Start,
            Self::Stop => Command::Stop,
            Self::Tare => Command::Tare,
            Self::ResetRpm => Command::ResetRpm,
        }
    }
}

/// Settings in force when Start was requested.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StartSettings {
    /// `None` only for a Start rejected because no arm length was set.
    pub arm: Option<Meters>,
    pub min_sample_rpm: Rpm,
}

impl StartSettings {
    /// Combines the given arm length with the current sampling rules.
    pub fn current(arm: Option<Meters>) -> Result<Self, MeasurementError> {
        Ok(Self {
            arm,
            min_sample_rpm: Rpm::new(MIN_SAMPLE_RPM)?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryProblem {
    /// The first entry is not a connection at time zero.
    MissingConnection,
    RepeatedConnection,
    AfterDisconnection,
    TimeDecreased,
    /// The time is not a whole number of microseconds or exceeds the file format.
    UnsupportedTime,
    /// An earlier entry is missing from the file.
    NumberGap,
    /// Unknown, missing, superfluous or out of range values.
    InvalidValues,
}

/// Checks the order of entries in the same way for writing and reading.
#[derive(Debug, Clone, Default)]
pub(super) struct EntrySequence {
    count: u64,
    last_at: Duration,
    disconnected: bool,
    stream_length: u64,
}

impl EntrySequence {
    pub(super) fn next_number(&self) -> u64 {
        self.count + 1
    }

    /// Number of bytes received in earlier entries.
    pub(super) fn stream_length(&self) -> u64 {
        self.stream_length
    }

    pub(super) fn accept(&mut self, entry: &Entry) -> Result<(), EntryProblem> {
        let is_connection = entry.record == Record::Connected;
        if self.count == 0 && !(is_connection && entry.at.is_zero()) {
            return Err(EntryProblem::MissingConnection);
        }
        if self.count > 0 && is_connection {
            return Err(EntryProblem::RepeatedConnection);
        }
        if self.disconnected {
            return Err(EntryProblem::AfterDisconnection);
        }
        if entry.at < self.last_at {
            return Err(EntryProblem::TimeDecreased);
        }
        self.count += 1;
        self.last_at = entry.at;
        match &entry.record {
            Record::BytesReceived(bytes) => self.stream_length += bytes.len() as u64,
            Record::Disconnected(_) => self.disconnected = true,
            _ => {}
        }
        Ok(())
    }
}
