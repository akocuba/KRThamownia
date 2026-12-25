use super::SessionFileError;
use hamownia_core::{
    ALGORITHM_VERSION, Command, DeviceCommand, DisconnectReason, Drivetrain, MIN_SAMPLE_RPM,
    Meters, Rejection, Rpm, Session,
};
use rusqlite::Connection;
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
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
    /// Computer clock at time zero of the session, in UTC. It may be wrong and
    /// never affects the results.
    pub started_at_unix_ms: u64,
    pub application: ApplicationInfo,
    pub algorithm_version: u32,
    /// `None` for a session that did not come from a serial port.
    pub port: Option<PortInfo>,
}

impl SessionInfo {
    /// A new session under the current rules. The identifier is random.
    pub fn new(
        application: ApplicationInfo,
        started_at: SystemTime,
        port: Option<PortInfo>,
    ) -> Self {
        let since_epoch = started_at.duration_since(UNIX_EPOCH).unwrap_or_default();
        Self {
            id: SessionId::new_random(),
            started_at_unix_ms: since_epoch.as_millis().try_into().unwrap_or(u64::MAX),
            application,
            algorithm_version: ALGORITHM_VERSION,
            port,
        }
    }

    /// The start in the time zone of this computer, in a form allowed in a file
    /// name: `2026-12-23 14-41-12`. Two sessions may share it when the clocks go
    /// back.
    pub fn local_start(&self) -> Result<String, SessionFileError> {
        // The standard library does not know time zones, but SQLite does.
        let connection = Connection::open_in_memory()?;
        let seconds = i64::try_from(self.started_at_unix_ms / 1000).unwrap_or(i64::MAX);
        let query = "SELECT strftime('%Y-%m-%d %H-%M-%S', ?1, 'unixepoch', 'localtime')";
        Ok(connection.query_row(query, [seconds], |row| row.get(0))?)
    }
}

/// The build of the program that wrote the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplicationInfo {
    pub version: String,
    /// `None` when the build could not read it from Git.
    pub commit: Option<String>,
    /// Whether the build contained changes missing from the commit.
    pub dirty: Option<bool>,
    /// The Cargo profile family, `debug` or `release`.
    pub profile: String,
}

/// The serial port and the settings requested when it was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    pub name: String,
    pub baud_rate: u32,
    pub dtr: bool,
    /// `None` when the system did not describe the port as a USB device.
    pub usb_id: Option<UsbId>,
}

/// Displayed as in system tools, e.g. `2341:0043`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsbId {
    pub vendor: u16,
    pub product: u16,
}

impl UsbId {
    /// Accepts exactly the displayed form.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let (vendor, product) = text.split_once(':')?;
        let id = Self {
            vendor: u16::from_str_radix(vendor, 16).ok()?,
            product: u16::from_str_radix(product, 16).ok()?,
        };
        (id.to_string() == text).then_some(id)
    }
}

impl fmt::Display for UsbId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:04X}:{:04X}", self.vendor, self.product)
    }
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
    SetDrivetrain(Drivetrain),
    Start(StartSettings),
    Stop,
    Tare,
    ResetRpm,
}

impl Request {
    pub fn command(&self) -> Command {
        match *self {
            Self::SetArm(arm) => Command::SetArm(arm),
            Self::SetDrivetrain(drivetrain) => Command::SetDrivetrain(drivetrain),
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
    /// `None` for a rejected Start and in files of schemas 1 and 2.
    pub drivetrain: Option<Drivetrain>,
    pub min_sample_rpm: Rpm,
}

impl StartSettings {
    /// Combines the settings of the session with the current sampling rules.
    pub fn current(session: &Session) -> Self {
        Self {
            arm: session.arm(),
            drivetrain: session.drivetrain(),
            min_sample_rpm: MIN_SAMPLE_RPM,
        }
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
    /// An accepted Start without a gear ratio, so the power is unknown.
    MissingRatio,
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
