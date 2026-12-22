use crate::recording::EntryStore;
use crate::session_file::{Entry, MeasurementResult, SessionFileError, SessionWriter};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// At least ten seconds of chunks arriving every millisecond.
pub const QUEUE_CAPACITY: usize = 10_000;
/// The most that a killed program loses, counted from the first waiting entry.
const COMMIT_INTERVAL: Duration = Duration::from_secs(1);
/// How long a program that already lost data waits for the queued entries.
const OVERLOAD_WAIT: Duration = Duration::from_secs(10);
const FINISH_POLL: Duration = Duration::from_millis(10);

/// Commits batches. Each one is stored as a whole or not at all.
pub trait BatchWriter: Send + 'static {
    fn append(
        &mut self,
        entries: &[Entry],
        results: &[MeasurementResult],
    ) -> Result<(), SessionFileError>;
}

impl BatchWriter for SessionWriter {
    fn append(
        &mut self,
        entries: &[Entry],
        results: &[MeasurementResult],
    ) -> Result<(), SessionFileError> {
        Self::append(self, entries, results)
    }
}

/// Writes a session file on its own thread, so that a slow disk does not stop
/// the reception. After the first failure nothing more is written, because
/// a later entry would hide the missing ones.
#[derive(Debug)]
pub struct Storage {
    sender: Option<SyncSender<Item>>,
    thread: Option<JoinHandle<Result<(), SessionFileError>>>,
    saved: Arc<Mutex<Saved>>,
}

enum Item {
    Entry(Entry),
    Result(Box<MeasurementResult>),
}

/// The last committed entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Saved {
    pub number: u64,
    pub at: Duration,
}

/// The entry was not accepted. [`Storage::finish`] explains why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rejected;

/// The state of the file after the last write.
#[derive(Debug)]
pub struct StorageOutcome {
    pub saved: Saved,
    pub failure: Option<StorageFailure>,
}

#[derive(Debug)]
pub enum StorageFailure {
    Write(SessionFileError),
    /// The queue was full. The file has the entries accepted before that, unless
    /// `unfinished` says that saving them took too long.
    Overloaded {
        unfinished: bool,
    },
    /// The storage thread ended because of an error in the program.
    Internal,
}

impl Storage {
    /// The writer already holds the first entry, the connection.
    pub fn start(writer: impl BatchWriter, capacity: usize) -> Self {
        let (sender, receiver) = sync_channel(capacity);
        let saved = Arc::new(Mutex::new(Saved {
            number: 1,
            at: Duration::ZERO,
        }));
        let progress = Arc::clone(&saved);
        Self {
            sender: Some(sender),
            thread: Some(thread::spawn(move || {
                write_batches(writer, &receiver, &progress)
            })),
            saved,
        }
    }

    /// Waits until everything accepted is saved.
    pub fn finish(mut self) -> StorageOutcome {
        // A missing sender means that an entry did not fit in the queue.
        let overloaded = self.sender.take().is_none();
        let deadline = Instant::now() + OVERLOAD_WAIT;
        while overloaded && !self.is_thread_finished() && Instant::now() < deadline {
            thread::sleep(FINISH_POLL);
        }
        let unfinished = overloaded && !self.is_thread_finished();
        let result = match self.thread.take() {
            Some(thread) if !unfinished => Some(thread.join()),
            _ => None,
        };
        let failure = match result {
            Some(Err(_panic)) => Some(StorageFailure::Internal),
            Some(Ok(Err(error))) => Some(StorageFailure::Write(error)),
            _ => overloaded.then_some(StorageFailure::Overloaded { unfinished }),
        };
        let saved = *self.saved.lock().unwrap_or_else(PoisonError::into_inner);
        StorageOutcome { saved, failure }
    }

    fn send(&mut self, item: Item) -> Result<(), Rejected> {
        let sender = self.sender.as_ref().ok_or(Rejected)?;
        sender.try_send(item).map_err(|error| {
            if matches!(error, TrySendError::Full(_)) {
                self.sender = None;
            }
            Rejected
        })
    }

    fn is_thread_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl EntryStore for Storage {
    type Error = Rejected;

    fn store(&mut self, entry: Entry) -> Result<(), Rejected> {
        self.send(Item::Entry(entry))
    }

    fn store_result(&mut self, result: MeasurementResult) -> Result<(), Rejected> {
        self.send(Item::Result(Box::new(result)))
    }

    fn check(&mut self) -> Result<(), Rejected> {
        if self.is_thread_finished() {
            Err(Rejected)
        } else {
            Ok(())
        }
    }
}

fn write_batches(
    mut writer: impl BatchWriter,
    receiver: &Receiver<Item>,
    saved: &Mutex<Saved>,
) -> Result<(), SessionFileError> {
    while let Ok(first) = receiver.recv() {
        let deadline = Instant::now() + COMMIT_INTERVAL;
        let (mut entries, mut results) = (Vec::new(), Vec::new());
        let mut add = |item| match item {
            Item::Entry(entry) => entries.push(entry),
            Item::Result(result) => results.push(*result),
        };
        add(first);
        let ended = loop {
            match receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(item) if Instant::now() < deadline => add(item),
                Ok(item) => {
                    add(item);
                    break false;
                }
                Err(RecvTimeoutError::Timeout) => break false,
                Err(RecvTimeoutError::Disconnected) => break true,
            }
        };
        writer.append(&entries, &results)?;
        let mut saved = saved.lock().unwrap_or_else(PoisonError::into_inner);
        saved.number += entries.len() as u64;
        saved.at = entries.last().map_or(saved.at, |entry| entry.at);
        if ended {
            break;
        }
    }
    Ok(())
}
