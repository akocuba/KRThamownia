use super::columns::{Columns, SELECT_EVENTS, SELECT_EVENTS_WITHOUT_RATIO};
use super::record::{Entry, EntryProblem, EntrySequence, Record, Request, SessionInfo};
use super::result::{self, MeasurementResult};
use super::{
    APPLICATION_ID, SCHEMA_VERSION, SCHEMA_WITH_RATIO, SessionFileError, metadata, metadata_number,
};
use hamownia_core::Drivetrain;
use rusqlite::{Connection, OpenFlags};
use std::fs::File;
use std::path::Path;

#[derive(Debug, Clone, PartialEq)]
pub struct RecordedSession {
    pub info: SessionInfo,
    pub entries: Vec<Entry>,
    /// Missing for a measurement whose end was not saved. Schema 1 has none.
    pub results: Vec<MeasurementResult>,
}

impl RecordedSession {
    /// The recorded result of the measurement started by the same entry.
    pub fn result_of(&self, replayed: &MeasurementResult) -> Option<&MeasurementResult> {
        (self.results.iter()).find(|result| result.start_event == replayed.start_event)
    }

    /// What the measurement with this result was calculated with. `None` in files
    /// of schemas 1 and 2.
    pub fn drivetrain_of(&self, result: &MeasurementResult) -> Option<Drivetrain> {
        let index = usize::try_from(result.start_event).ok()?.checked_sub(1)?;
        match self.entries.get(index)?.record {
            Record::Requested {
                request: Request::Start(settings),
                ..
            } => settings.drivetrain,
            _ => None,
        }
    }

    /// Whether the end of the session was recorded. Otherwise later inputs may
    /// have been lost, and their number is unknown.
    pub fn is_closed(&self) -> bool {
        matches!(
            self.entries.last(),
            Some(Entry {
                record: Record::Disconnected(_),
                ..
            })
        )
    }
}

/// Reads a whole session without modifying the file or its journal.
pub fn read_session(path: &Path) -> Result<RecordedSession, SessionFileError> {
    let mut connection = open_for_reading(path)?;
    let transaction = connection.transaction()?;
    // Another application may use the same user_version, so it comes second.
    if metadata_number(&transaction, "application_id")? != APPLICATION_ID {
        return Err(SessionFileError::NotASession);
    }
    let found = metadata_number(&transaction, "user_version")?;
    if !(1..=SCHEMA_VERSION).contains(&found) {
        return Err(SessionFileError::UnsupportedSchema { found });
    }
    let info = metadata::read(&transaction)?;
    let has_ratio = found >= SCHEMA_WITH_RATIO;
    // Under algorithm 1 such a file would silently give a power that is too high.
    if has_ratio && info.algorithm_version < 2 {
        return Err(SessionFileError::InvalidMetadata);
    }
    let entries = read_entries(&transaction, has_ratio)?;
    let results = if found == 1 {
        Vec::new()
    } else {
        result::read(&transaction)?
    };
    Ok(RecordedSession {
        info,
        entries,
        results,
    })
}

/// Whether a measurement began without a known gear ratio.
pub(super) fn starts_without_ratio(entry: &Entry) -> bool {
    matches!(
        &entry.record,
        Record::Requested {
            request: Request::Start(settings),
            rejection: None,
        } if settings.drivetrain.is_none()
    )
}

pub fn open_for_reading(path: &Path) -> Result<Connection, SessionFileError> {
    // Reports a missing file or denied access with the system error.
    File::open(path).map_err(SessionFileError::File)?;
    // Immutable mode must not be used here. It ignores the journal and could
    // return changes that were never committed.
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    Ok(connection)
}

fn read_entries(connection: &Connection, has_ratio: bool) -> Result<Vec<Entry>, SessionFileError> {
    let mut sequence = EntrySequence::default();
    let mut entries = Vec::new();
    let mut statement = connection.prepare(if has_ratio {
        SELECT_EVENTS
    } else {
        SELECT_EVENTS_WITHOUT_RATIO
    })?;
    for columns in statement.query_map([], Columns::from_row)? {
        let number = sequence.next_number();
        let entry = columns?
            .decode(number, sequence.stream_length())
            .and_then(|entry| {
                if has_ratio && starts_without_ratio(&entry) {
                    return Err(EntryProblem::MissingRatio);
                }
                sequence.accept(&entry).map(|()| entry)
            })
            .map_err(|problem| SessionFileError::InvalidEntry { number, problem })?;
        entries.push(entry);
    }
    if entries.is_empty() {
        return Err(SessionFileError::InvalidEntry {
            number: 1,
            problem: EntryProblem::MissingConnection,
        });
    }
    Ok(entries)
}
