use super::state::StorageState;
use crate::live::storage::{Saved, Storage, StorageFailure};
use crate::recording::EntryStore;
use crate::session_file::{Entry, MeasurementResult, SessionFileError};
use std::collections::VecDeque;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::Duration;

/// Remembers a storage failure instead of returning it. After the failure
/// nothing more is stored, because a later entry would hide the missing ones.
#[derive(Debug)]
pub struct TolerantStore {
    /// `None` once the storage has ended.
    storage: Option<Storage>,
    has_file: bool,
    /// Never cleared, also when entries accepted earlier are saved later.
    failed: bool,
    /// Known only after the storage has ended.
    cause: Option<Arc<StorageFailure>>,
    saved: Saved,
    /// Number of the last accepted entry.
    accepted: u64,
    /// Numbers and times of the accepted entries that are not saved yet.
    waiting: VecDeque<(u64, Duration)>,
}

impl TolerantStore {
    /// An error means that there is no file at all.
    pub fn new(storage: Result<Storage, SessionFileError>) -> Self {
        let (storage, error) = match storage {
            Ok(storage) => (Some(storage), None),
            Err(error) => (None, Some(StorageFailure::Write(error))),
        };
        let saved = storage.as_ref().map(Storage::saved).unwrap_or_default();
        Self {
            has_file: storage.is_some(),
            storage,
            failed: error.is_some(),
            cause: error.map(Arc::new),
            saved,
            accepted: saved.number,
            waiting: VecDeque::new(),
        }
    }

    pub fn state(&mut self, at: Duration) -> StorageState {
        if let Some(storage) = &mut self.storage {
            self.saved = storage.saved();
            // Without the end of the session the thread ends only after a failure.
            if storage.check().is_err() {
                self.finish();
            }
        }
        while (self.waiting.front()).is_some_and(|(number, _)| *number <= self.saved.number) {
            self.waiting.pop_front();
        }
        StorageState {
            has_file: self.has_file,
            saved_until: self.saved.at,
            saved_measurements: self.saved.results,
            waiting: (self.waiting.front()).map(|(_, since)| at.saturating_sub(*since)),
            failed: self.failed,
            cause: self.cause.clone(),
            closed: self.saved.closed,
        }
    }

    /// Waits until everything accepted is saved. Later entries are not stored.
    pub fn finish(&mut self) {
        if let Some(storage) = self.storage.take() {
            let outcome = storage.finish();
            self.saved = outcome.saved;
            self.failed |= outcome.failure.is_some();
            self.cause = outcome.failure.map(Arc::new);
        }
    }

    /// Returns whether the item was accepted.
    fn pass<E>(&mut self, store: impl FnOnce(&mut Storage) -> Result<(), E>) -> bool {
        if self.failed {
            return false;
        }
        self.failed = !(self.storage.as_mut()).is_some_and(|storage| store(storage).is_ok());
        !self.failed
    }
}

impl EntryStore for TolerantStore {
    type Error = Infallible;

    fn store(&mut self, entry: Entry) -> Result<(), Infallible> {
        let at = entry.at;
        if self.pass(|storage| storage.store(entry)) {
            self.accepted += 1;
            self.waiting.push_back((self.accepted, at));
        }
        Ok(())
    }

    fn store_result(&mut self, result: MeasurementResult) -> Result<(), Infallible> {
        self.pass(|storage| storage.store_result(result));
        Ok(())
    }
}
