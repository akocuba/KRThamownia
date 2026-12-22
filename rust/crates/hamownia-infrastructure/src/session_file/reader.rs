use super::columns::{Columns, SELECT_EVENTS};
use super::record::{Entry, EntrySequence, Record, SessionId, SessionInfo};
use super::{APPLICATION_ID, SCHEMA_VERSION, SessionFileError};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::fs::File;
use std::path::Path;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq)]
pub struct RecordedSession {
    pub info: SessionInfo,
    pub entries: Vec<Entry>,
}

impl RecordedSession {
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
    // Reports a missing file or denied access with the system error.
    File::open(path).map_err(SessionFileError::File)?;
    // Immutable mode must not be used here. It ignores the journal and could
    // return changes that were never committed.
    let mut connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let transaction = connection.transaction()?;
    let read_number = |pragma| transaction.pragma_query_value(None, pragma, |row| row.get(0));
    // Another application may use the same user_version, so it comes second.
    if read_number("application_id")? != APPLICATION_ID {
        return Err(SessionFileError::NotASession);
    }
    let found = read_number("user_version")?;
    if found != SCHEMA_VERSION {
        return Err(SessionFileError::UnsupportedSchema { found });
    }
    let info = read_info(&transaction)?;
    let entries = read_entries(&transaction)?;
    Ok(RecordedSession { info, entries })
}

fn read_info(connection: &Connection) -> Result<SessionInfo, SessionFileError> {
    let (id, application_version, application_commit, algorithm_version) = connection
        .query_row(
            "SELECT session_id, application_version, application_commit, algorithm_version
             FROM session",
            [],
            |row| {
                let id: String = row.get(0)?;
                let algorithm_version: i64 = row.get(3)?;
                Ok((id, row.get(1)?, row.get(2)?, algorithm_version))
            },
        )
        .optional()?
        .ok_or(SessionFileError::InvalidMetadata)?;
    Ok(SessionInfo {
        id: SessionId(Uuid::parse_str(&id).map_err(|_| SessionFileError::InvalidMetadata)?),
        application_version,
        application_commit,
        algorithm_version: algorithm_version
            .try_into()
            .map_err(|_| SessionFileError::InvalidMetadata)?,
    })
}

fn read_entries(connection: &Connection) -> Result<Vec<Entry>, SessionFileError> {
    let mut sequence = EntrySequence::default();
    let mut entries = Vec::new();
    let mut statement = connection.prepare(SELECT_EVENTS)?;
    for columns in statement.query_map([], Columns::from_row)? {
        let number = sequence.next_number();
        let entry = columns?
            .decode(number, sequence.stream_length())
            .and_then(|entry| sequence.accept(&entry).map(|()| entry))
            .map_err(|problem| SessionFileError::InvalidEntry { number, problem })?;
        entries.push(entry);
    }
    if entries.is_empty() {
        return Err(SessionFileError::InvalidEntry {
            number: 1,
            problem: super::EntryProblem::MissingConnection,
        });
    }
    Ok(entries)
}
