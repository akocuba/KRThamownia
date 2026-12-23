use crate::build::application;
use crate::files::NewFile;
use hamownia_infrastructure::live::{
    OperatorRequest, Phase, QUEUE_CAPACITY, SessionState, SharedState, Storage, control,
};
use hamownia_infrastructure::serial::Ports;
use hamownia_infrastructure::session_file::SessionInfo;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime};

/// The measurement thread takes them every 20 ms, so more never wait.
const REQUEST_CAPACITY: usize = 16;

pub type CreateFile = dyn Fn(&SessionInfo) -> NewFile + Send + Sync;

/// A connection being made on the measurement thread.
pub struct Attempt {
    link: Link,
    opened: Receiver<Result<Opened, String>>,
}

struct Opened {
    file: PathBuf,
    started: String,
}

/// One session on the measurement thread, which alone owns the port.
pub struct Link {
    file: PathBuf,
    started: String,
    shared: Arc<SharedState>,
    state: SessionState,
    requests: SyncSender<OperatorRequest>,
    thread: JoinHandle<()>,
}

pub enum Progress {
    Waiting(Attempt),
    Connected(Link),
    /// Explains the reason to the operator.
    Failed(String),
}

impl Attempt {
    /// Opens the port, then creates the file. Without the file the session goes
    /// on, but it is not saved.
    pub fn start<P: Ports + Send + Sync + 'static>(
        ports: Arc<P>,
        port: String,
        create_file: Arc<CreateFile>,
    ) -> Self {
        let (requests, waiting) = sync_channel(REQUEST_CAPACITY);
        let (report, opened) = sync_channel(1);
        let shared = Arc::new(SharedState::default());
        let thread = {
            let shared = Arc::clone(&shared);
            thread::spawn(move || run(&*ports, &port, &*create_file, &shared, &waiting, &report))
        };
        let link = Link {
            file: PathBuf::new(),
            started: String::new(),
            shared,
            state: SessionState::default(),
            requests,
            thread,
        };
        Self { link, opened }
    }

    pub fn check(mut self) -> Progress {
        match self.opened.try_recv() {
            Ok(Ok(Opened { file, started })) => {
                self.link.file = file;
                self.link.started = started;
                Progress::Connected(self.link)
            }
            Ok(Err(reason)) => Progress::Failed(reason),
            Err(TryRecvError::Empty) => Progress::Waiting(self),
            Err(TryRecvError::Disconnected) => {
                Progress::Failed("błąd wewnętrzny programu".to_owned())
            }
        }
    }

    pub fn finish(self) {
        self.link.finish();
    }
}

fn run(
    ports: &impl Ports,
    port: &str,
    create_file: &CreateFile,
    shared: &SharedState,
    requests: &Receiver<OperatorRequest>,
    report: &SyncSender<Result<Opened, String>>,
) {
    let (port, info) = match ports.open(port) {
        Ok(opened) => opened,
        Err(error) => {
            // Without a receiver nobody waits for the reason any more.
            let _ = report.send(Err(error.0));
            return;
        }
    };
    let connected = Instant::now();
    let info = SessionInfo::new(application(), SystemTime::now(), Some(info));
    let file = create_file(&info);
    let started = describe_start(&info);
    let _ = report.send(Ok(Opened {
        file: file.path,
        started,
    }));
    let storage = (file.writer).map(|writer| Storage::start(writer, QUEUE_CAPACITY));
    let next_request = || match requests.try_recv() {
        Ok(request) => Some(request),
        Err(TryRecvError::Empty) => None,
        // The window is gone.
        Err(TryRecvError::Disconnected) => Some(OperatorRequest::Disconnect),
    };
    control(port, storage, shared, || connected.elapsed(), next_request);
}

/// The local hour and minute.
fn describe_start(info: &SessionInfo) -> String {
    let start = info.local_start().unwrap_or_default();
    let time = start
        .split_once(' ')
        .map(|(_, time)| time.replace('-', ":"));
    let minutes = time.and_then(|time| Some(time.get(..5)?.to_owned()));
    minutes.unwrap_or_else(|| "nieznanej godziny".to_owned())
}

impl Link {
    /// When the session began, for example `14:41`.
    pub fn started(&self) -> &str {
        &self.started
    }

    /// `None` when the file could not be created.
    pub fn file(&self) -> Option<&Path> {
        self.state.storage.has_file.then_some(&self.file)
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    /// Takes the newest state from the measurement thread.
    pub fn update(&mut self) {
        self.shared.read(&mut self.state);
    }

    /// Returns whether the request will be handled.
    pub fn send(&self, request: OperatorRequest) -> bool {
        self.requests.try_send(request).is_ok()
    }

    pub fn is_closed(&self) -> bool {
        matches!(self.state.phase, Phase::Closed(_))
    }

    /// The thread ended because of an error in the program. Check it before
    /// [`Link::update`], because a normal end comes after the last state.
    pub fn has_ended(&self) -> bool {
        self.thread.is_finished()
    }

    /// Stops the measurement, disconnects and waits until the file is saved.
    pub fn finish(self) {
        drop(self.requests);
        // An error of the thread has already lost the session.
        let _ = self.thread.join();
    }
}
