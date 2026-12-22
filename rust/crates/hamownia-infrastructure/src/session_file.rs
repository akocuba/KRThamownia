//! One recorded session per SQLite file with the `.krt` extension.
//!
//! The file holds session inputs in order, never calculated results.
//! SQL and library types stay inside this module.

mod columns;
mod metadata;
mod reader;
mod record;
mod recovery;
mod writer;

pub use reader::{RecordedSession, read_session};
pub use record::{
    ApplicationInfo, Entry, EntryProblem, PortInfo, Record, Request, SessionId, SessionInfo,
    StartSettings, UsbId,
};
pub use recovery::{RecoveredSession, RecoveryError, recover_session};
pub use writer::SessionWriter;

/// "HKRT" in ASCII. Tells a session file from other SQLite databases.
const APPLICATION_ID: i64 = 0x484B_5254;
const SCHEMA_VERSION: i64 = 1;

#[derive(Debug)]
pub enum SessionFileError {
    /// The file could not be created or opened.
    File(std::io::Error),
    /// Not a SQLite database, or a database of another application.
    NotASession,
    /// Written by a version of the application that uses another schema.
    UnsupportedSchema { found: i64 },
    /// An interrupted transaction must be rolled back first. Reading leaves both
    /// the file and its journal unchanged.
    NeedsRecovery,
    /// The entry violates the order or value rules of a session.
    InvalidEntry { number: u64, problem: EntryProblem },
    /// The session identifier, versions, start time or port cannot be interpreted.
    InvalidMetadata,
    /// Any other database failure, described by SQLite.
    Database(String),
}

/// Reads `application_id` or `user_version`.
fn metadata_number(
    connection: &rusqlite::Connection,
    pragma: &str,
) -> Result<i64, SessionFileError> {
    Ok(connection.pragma_query_value(None, pragma, |row| row.get(0))?)
}

impl From<rusqlite::Error> for SessionFileError {
    fn from(error: rusqlite::Error) -> Self {
        use rusqlite::ffi;
        match error.sqlite_error() {
            Some(cause) if cause.code == rusqlite::ErrorCode::NotADatabase => Self::NotASession,
            Some(cause)
                if [ffi::SQLITE_READONLY_ROLLBACK, ffi::SQLITE_READONLY_RECOVERY]
                    .contains(&cause.extended_code.get()) =>
            {
                Self::NeedsRecovery
            }
            _ => Self::Database(error.to_string()),
        }
    }
}
