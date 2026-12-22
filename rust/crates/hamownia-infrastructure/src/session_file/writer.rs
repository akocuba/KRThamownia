use super::columns::{CREATE_TABLES, Columns, INSERT_EVENT};
use super::record::{Entry, EntrySequence, Record, SessionInfo};
use super::{APPLICATION_ID, SCHEMA_VERSION, SessionFileError};
use rusqlite::{Connection, OpenFlags, Transaction};
use std::fs::OpenOptions;
use std::path::Path;
use std::time::Duration;

/// Appends inputs to a new session file.
#[derive(Debug)]
pub struct SessionWriter {
    connection: Connection,
    sequence: EntrySequence,
}

impl SessionWriter {
    /// Creates the file with its first entry, [`Record::Connected`] at time zero.
    /// Never replaces an existing file.
    pub fn create(path: &Path, info: &SessionInfo) -> Result<Self, SessionFileError> {
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(SessionFileError::File)?;
        let mut connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        connection.execute_batch("PRAGMA journal_mode = DELETE; PRAGMA synchronous = FULL;")?;

        let mut sequence = EntrySequence::default();
        let transaction = connection.transaction()?;
        transaction.execute_batch(CREATE_TABLES)?;
        transaction.execute(
            "INSERT INTO session VALUES (1, ?1, ?2, ?3, ?4)",
            rusqlite::params![
                info.id.to_string(),
                info.application_version,
                info.application_commit,
                info.algorithm_version,
            ],
        )?;
        let connected = Entry {
            at: Duration::ZERO,
            record: Record::Connected,
        };
        insert_entries(&transaction, &mut sequence, &[connected])?;
        transaction.pragma_update(None, "application_id", APPLICATION_ID)?;
        transaction.pragma_update(None, "user_version", SCHEMA_VERSION)?;
        transaction.commit()?;
        Ok(Self {
            connection,
            sequence,
        })
    }

    /// Stores all entries in one transaction, or none of them after an error.
    pub fn append(&mut self, entries: &[Entry]) -> Result<(), SessionFileError> {
        let mut sequence = self.sequence.clone();
        let transaction = self.connection.transaction()?;
        insert_entries(&transaction, &mut sequence, entries)?;
        transaction.commit()?;
        self.sequence = sequence;
        Ok(())
    }
}

fn insert_entries(
    transaction: &Transaction<'_>,
    sequence: &mut EntrySequence,
    entries: &[Entry],
) -> Result<(), SessionFileError> {
    let mut statement = transaction.prepare(INSERT_EVENT)?;
    for entry in entries {
        let number = sequence.next_number();
        let columns = Columns::encode(entry, number, sequence.stream_length())
            .and_then(|columns| sequence.accept(entry).map(|()| columns))
            .map_err(|problem| SessionFileError::InvalidEntry { number, problem })?;
        columns.insert(&mut statement)?;
    }
    Ok(())
}
