//! One recorded session per SQLite file with the `.krt` extension.
//!
//! The file holds session inputs in order, never calculated results.
//! SQL and library types stay inside this module.

mod columns;
mod reader;
mod record;
mod writer;

pub use reader::{RecordedSession, read_session};
pub use record::{Entry, EntryProblem, Record, Request, SessionId, SessionInfo, StartSettings};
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
    /// The session identifier or versions cannot be interpreted.
    InvalidMetadata,
    /// Any other database failure, described by SQLite.
    Database(String),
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
