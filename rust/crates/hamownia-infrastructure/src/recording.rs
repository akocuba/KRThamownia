//! Records session inputs while the current rules are applied to them.

use crate::arduino_protocol::{DecodedLine, FrameDecoder};
use crate::session_file::{Entry, Record, Request, StartSettings};
use hamownia_core::{
    DeviceCommand, DisconnectReason, Effect, Event, FrameReport, Rejection, Session,
};
use std::convert::Infallible;
use std::time::Duration;

/// Takes session inputs in order. After an error the recording must end, because
/// a later entry would hide the missing one.
pub trait EntryStore {
    type Error;

    fn store(&mut self, entry: Entry) -> Result<(), Self::Error>;

    /// Reports an error of entries accepted earlier, also when nothing new is
    /// stored for a long time.
    fn check(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

/// Keeps the entries in memory.
impl EntryStore for Vec<Entry> {
    type Error = Infallible;

    fn store(&mut self, entry: Entry) -> Result<(), Infallible> {
        self.push(entry);
        Ok(())
    }
}

/// One live session. Every input goes to the store and to the session with the
/// same time, so that a replay of the stored entries repeats the decisions.
///
/// Received bytes are stored before they are interpreted. The store therefore
/// also gets damaged lines and the unfinished end of the stream.
#[derive(Debug)]
pub struct Recording<S> {
    store: S,
    session: Session,
    decoder: FrameDecoder,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReceivedLine {
    pub line: DecodedLine,
    /// Present for numbered frames only.
    pub report: Option<FrameReport>,
}

impl<S: EntryStore> Recording<S> {
    /// The store already holds [`Record::Connected`] or adds it on its own.
    pub fn new(store: S) -> Self {
        Self {
            store,
            session: Session::new(),
            decoder: FrameDecoder::default(),
        }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut S {
        &mut self.store
    }

    pub fn into_store(self) -> S {
        self.store
    }

    /// Stores exactly these bytes, then returns the lines they complete.
    pub fn receive(&mut self, at: Duration, bytes: &[u8]) -> Result<Vec<ReceivedLine>, S::Error> {
        let at = self.save(at, Record::BytesReceived(bytes.to_vec()))?;
        let lines = self.decoder.feed(bytes).into_iter();
        Ok(lines
            .map(|line| ReceivedLine {
                line,
                report: self.session.apply(at, line.event()),
            })
            .collect())
    }

    /// Stores the request with the decision of the session, which is returned.
    /// The caller carries out the effect and reports it with
    /// [`Recording::command_sent`].
    pub fn request(
        &mut self,
        at: Duration,
        request: Request,
    ) -> Result<Result<Option<Effect>, Rejection>, S::Error> {
        let decision = self
            .session
            .execute(stored_precision(at), request.command());
        let rejection = decision.err();
        self.save(at, Record::Requested { request, rejection })?;
        Ok(decision)
    }

    /// Requests Start with the arm length and sampling rules currently in force.
    pub fn start(&mut self, at: Duration) -> Result<Result<Option<Effect>, Rejection>, S::Error> {
        let settings = StartSettings::current(self.session.arm());
        self.request(at, Request::Start(settings))
    }

    /// Report the result before any bytes received after the write.
    pub fn command_sent(
        &mut self,
        at: Duration,
        command: DeviceCommand,
        succeeded: bool,
    ) -> Result<(), S::Error> {
        let at = self.save(at, Record::CommandSent { command, succeeded })?;
        self.session
            .apply(at, Event::CommandSent { command, succeeded });
        Ok(())
    }

    /// Closes the record. Nothing may follow.
    pub fn disconnect(&mut self, at: Duration, reason: DisconnectReason) -> Result<(), S::Error> {
        let at = self.save(at, Record::Disconnected(reason))?;
        self.session.apply(at, Event::Disconnected(reason));
        Ok(())
    }

    fn save(&mut self, at: Duration, record: Record) -> Result<Duration, S::Error> {
        let at = stored_precision(at);
        self.store.store(Entry { at, record })?;
        Ok(at)
    }
}

/// The file keeps whole microseconds. With a more precise time the live session
/// could accept a Start that the replay rejects.
fn stored_precision(at: Duration) -> Duration {
    at - Duration::from_nanos(u64::from(at.subsec_nanos() % 1000))
}
