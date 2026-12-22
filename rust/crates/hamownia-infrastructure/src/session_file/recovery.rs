use super::reader::{RecordedSession, open_for_reading, read_session};
use super::{SessionFileError, metadata_number};
use rusqlite::{Connection, OpenFlags};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct RecoveredSession {
    pub session: RecordedSession,
    /// Whether an interrupted transaction was rolled back in the copy.
    pub rolled_back: bool,
}

#[derive(Debug)]
pub enum RecoveryError {
    /// The source cannot be read even after the recovery.
    Source(SessionFileError),
    /// This file would have to be replaced.
    Exists(PathBuf),
    /// The copy could not be written.
    Copy(io::Error),
}

impl From<SessionFileError> for RecoveryError {
    fn from(error: SessionFileError) -> Self {
        Self::Source(error)
    }
}

impl From<rusqlite::Error> for RecoveryError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Source(error.into())
    }
}

/// Creates a readable copy of the session. The source and its journal stay
/// unchanged. The copy gets its name only after it was checked, so an
/// interrupted recovery leaves no file that looks complete.
pub fn recover_session(source: &Path, target: &Path) -> Result<RecoveredSession, RecoveryError> {
    let partial_path = with_suffix(target, ".partial");
    // A journal of an older file would be applied to the new one.
    for path in [target, &journal_of(target), &partial_path] {
        if path.symlink_metadata().is_ok() {
            return Err(RecoveryError::Exists(path.to_owned()));
        }
    }
    let partial = PartialCopy(partial_path);
    let rolled_back = copy_consistently(source, &partial.0)?;
    if rolled_back {
        roll_back(&partial.0)?;
    }
    let session = read_session(&partial.0)?;
    fs::rename(&partial.0, target).map_err(RecoveryError::Copy)?;
    Ok(RecoveredSession {
        session,
        rolled_back,
    })
}

/// Returns whether the journal was needed and copied too.
fn copy_consistently(source: &Path, copy: &Path) -> Result<bool, RecoveryError> {
    let mut connection = open_for_reading(source)?;
    // The first read starts a transaction. Until its end no program can change
    // the file, even if a recording is still in progress.
    let reading = connection.transaction()?;
    let interrupted = match metadata_number(&reading, "application_id") {
        Ok(_) => false,
        Err(SessionFileError::NeedsRecovery) => true,
        Err(error) => return Err(error.into()),
    };
    if interrupted {
        copy_new(&journal_of(source), &journal_of(copy)).map_err(RecoveryError::Copy)?;
    }
    copy_new(source, copy).map_err(RecoveryError::Copy)?;
    Ok(interrupted)
}

fn roll_back(path: &Path) -> Result<(), RecoveryError> {
    // The first read of a writable connection rolls the transaction back.
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    metadata_number(&connection, "application_id")?;
    Ok(())
}

fn copy_new(source: &Path, copy: &Path) -> io::Result<()> {
    let mut target = OpenOptions::new().write(true).create_new(true).open(copy)?;
    io::copy(&mut File::open(source)?, &mut target)?;
    target.sync_all()
}

fn journal_of(path: &Path) -> PathBuf {
    with_suffix(path, "-journal")
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path);
    name.push(suffix);
    name.into()
}

/// Removes what is left of the copy, usually after a failure.
struct PartialCopy(PathBuf);

impl Drop for PartialCopy {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
        let _ = fs::remove_file(journal_of(&self.0));
    }
}
