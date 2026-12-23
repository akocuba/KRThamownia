use crate::recording::EntryStore;
use crate::session_file::{Entry, MeasurementResult, Record, SessionFileError, SessionWriter};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, TrySendError, sync_channel};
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

impl BatchWriter for Box<dyn BatchWriter> {
    fn append(
        &mut self,
        entries: &[Entry],
        results: &[MeasurementResult],
    ) -> Result<(), SessionFileError> {
        (**self).append(entries, results)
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

/// The committed part of the file, described by its last entry.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Saved {
    pub number: u64,
    pub at: Duration,
    pub results: u64,
    /// Whether the last entry is the end of the session.
    pub closed: bool,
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
            results: 0,
            closed: false,
        }));
        let progress = Arc::clone(&saved);
        Self {
            sender: Some(sender),
            thread: Some(thread::spawn(move || {
                let next = |wait: Option<Duration>| match wait {
                    Some(wait) => receiver.recv_timeout(wait),
                    None => receiver.recv().map_err(RecvTimeoutError::from),
                };
                write_batches(writer, next, Instant::now, &progress)
            })),
            saved,
        }
    }

    /// The part committed until now.
    pub fn saved(&self) -> Saved {
        *self.saved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits until everything accepted is saved.
    pub fn finish(mut self) -> StorageOutcome {
        // A missing sender means that an entry did not fit in the queue.
        let overloaded = self.sender.take().is_none();
        let unfinished =
            overloaded && !wait_until(|| self.is_thread_finished(), Instant::now, thread::sleep);
        let result = match self.thread.take() {
            Some(thread) if !unfinished => Some(thread.join()),
            _ => None,
        };
        let failure = match result {
            Some(Err(_panic)) => Some(StorageFailure::Internal),
            Some(Ok(Err(error))) => Some(StorageFailure::Write(error)),
            _ => overloaded.then_some(StorageFailure::Overloaded { unfinished }),
        };
        StorageOutcome {
            saved: self.saved(),
            failure,
        }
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

/// Returns whether the condition was met within [`OVERLOAD_WAIT`].
fn wait_until(
    condition: impl Fn() -> bool,
    now: impl Fn() -> Instant,
    sleep: impl Fn(Duration),
) -> bool {
    let deadline = now() + OVERLOAD_WAIT;
    while !condition() {
        if now() >= deadline {
            return false;
        }
        sleep(FINISH_POLL);
    }
    true
}

/// `next` waits for an item at most the given time, or without a limit.
fn write_batches(
    mut writer: impl BatchWriter,
    next: impl Fn(Option<Duration>) -> Result<Item, RecvTimeoutError>,
    now: impl Fn() -> Instant,
    saved: &Mutex<Saved>,
) -> Result<(), SessionFileError> {
    while let Ok(first) = next(None) {
        let deadline = now() + COMMIT_INTERVAL;
        let (mut entries, mut results) = (Vec::new(), Vec::new());
        let mut add = |item| match item {
            Item::Entry(entry) => entries.push(entry),
            Item::Result(result) => results.push(*result),
        };
        add(first);
        let ended = loop {
            match next(Some(deadline.saturating_duration_since(now()))) {
                Ok(item) if now() < deadline => add(item),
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
        saved.results += results.len() as u64;
        if let Some(last) = entries.last() {
            saved.at = last.at;
            saved.closed = matches!(last.record, Record::Disconnected(_));
        }
        if ended {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::sync::mpsc::{Sender, channel};

    /// Tells about the size of every batch.
    struct Batches(Sender<usize>);

    impl BatchWriter for Batches {
        fn append(
            &mut self,
            entries: &[Entry],
            _: &[MeasurementResult],
        ) -> Result<(), SessionFileError> {
            self.0.send(entries.len()).unwrap();
            Ok(())
        }
    }

    /// The clock moves only while the storage waits for the next entry. Returns
    /// the size of every batch and the time when the writer waited again.
    fn batches_of_entries_at(times_ms: &[u64]) -> Vec<(usize, u64)> {
        let start = Instant::now();
        let clock = Cell::new(Duration::ZERO);
        let entries = times_ms.iter().map(|at| Duration::from_millis(*at));
        let queue = RefCell::new(entries.collect::<VecDeque<_>>());
        let (sender, written) = channel();
        let batches = RefCell::new(Vec::new());
        let note_written = || {
            let at = u64::try_from(clock.get().as_millis()).unwrap();
            batches
                .borrow_mut()
                .extend(written.try_iter().map(|size| (size, at)));
        };
        let next = |wait: Option<Duration>| {
            note_written();
            let limit = wait.map(|wait| clock.get() + wait);
            let Some(at) = queue.borrow().front().copied() else {
                return Err(RecvTimeoutError::Disconnected);
            };
            if limit.is_some_and(|limit| at > limit) {
                clock.set(limit.unwrap());
                return Err(RecvTimeoutError::Timeout);
            }
            queue.borrow_mut().pop_front();
            clock.set(clock.get().max(at));
            Ok(Item::Entry(Entry {
                at,
                record: Record::BytesReceived(b"a".to_vec()),
            }))
        };
        let saved = Mutex::new(Saved {
            number: 1,
            at: Duration::ZERO,
            results: 0,
            closed: false,
        });
        write_batches(Batches(sender), next, || start + clock.get(), &saved).unwrap();
        note_written();
        assert_eq!(
            saved.into_inner().unwrap().number,
            1 + times_ms.len() as u64
        );
        batches.into_inner()
    }

    #[test]
    fn batch_is_committed_a_second_after_its_first_entry() {
        // The second counts from the first waiting entry, not from the last one.
        assert_eq!(
            batches_of_entries_at(&[500, 900, 1499, 1501, 9000]),
            [(3, 1500), (1, 2501), (1, 9000)]
        );
        assert_eq!(
            batches_of_entries_at(&[0, 1000, 1001]),
            [(2, 1000), (1, 1001)]
        );
    }

    #[test]
    fn overloaded_storage_is_awaited_for_ten_seconds() {
        for (finished_at, expected) in [(0, true), (9990, true), (10_010, false)] {
            let start = Instant::now();
            let clock = Cell::new(Duration::ZERO);
            let finished = || clock.get() >= Duration::from_millis(finished_at);
            let sleep = |time| clock.set(clock.get() + time);
            assert_eq!(
                wait_until(finished, || start + clock.get(), sleep),
                expected,
                "{finished_at}"
            );
            let ended = Duration::from_millis(finished_at.min(10_000));
            assert_eq!(clock.get(), ended);
        }
    }
}
