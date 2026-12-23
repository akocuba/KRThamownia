use crate::build::application;
use crate::screen::describe_file_error;
use hamownia_infrastructure::live::{
    OperatorRequest, Phase, QUEUE_CAPACITY, SessionState, SharedState, Storage, control,
};
use hamownia_infrastructure::serial::Ports;
use hamownia_infrastructure::session_file::{SessionInfo, SessionWriter};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Instant, SystemTime};

/// The measurement thread takes them every 20 ms, so more never wait.
const REQUEST_CAPACITY: usize = 16;

/// A connection being made on the measurement thread.
pub struct Attempt {
    link: Link,
    opened: Receiver<Result<(), String>>,
}

/// One session on the measurement thread, which alone owns the port.
pub struct Link {
    file: PathBuf,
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
    /// Opens the port, then creates the file.
    pub fn start<P: Ports + Send + Sync + 'static>(
        ports: Arc<P>,
        port: String,
        file: PathBuf,
    ) -> Self {
        let (requests, waiting) = sync_channel(REQUEST_CAPACITY);
        let (report, opened) = sync_channel(1);
        let shared = Arc::new(SharedState::default());
        let thread = {
            let (shared, file) = (Arc::clone(&shared), file.clone());
            thread::spawn(move || run(&*ports, &port, &file, &shared, &waiting, &report))
        };
        let link = Link {
            file,
            shared,
            state: SessionState::default(),
            requests,
            thread,
        };
        Self { link, opened }
    }

    pub fn check(self) -> Progress {
        match self.opened.try_recv() {
            Ok(Ok(())) => Progress::Connected(self.link),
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
    file: &Path,
    shared: &SharedState,
    requests: &Receiver<OperatorRequest>,
    report: &SyncSender<Result<(), String>>,
) {
    let opened = ports
        .open(port)
        .map_err(|error| error.0)
        .and_then(|(port, info)| {
            let connected = Instant::now();
            let info = SessionInfo::new(application(), SystemTime::now(), Some(info));
            let writer = SessionWriter::create(file, &info).map_err(|error| {
                format!("nie można utworzyć pliku ({})", describe_file_error(&error))
            })?;
            Ok((port, connected, writer))
        });
    let (port, connected, writer) = match opened {
        Ok(opened) => opened,
        Err(reason) => {
            // Without a receiver nobody waits for the reason any more.
            let _ = report.send(Err(reason));
            return;
        }
    };
    let _ = report.send(Ok(()));
    let storage = Storage::start(writer, QUEUE_CAPACITY);
    let next_request = || match requests.try_recv() {
        Ok(request) => Some(request),
        Err(TryRecvError::Empty) => None,
        // The window is gone.
        Err(TryRecvError::Disconnected) => Some(OperatorRequest::Disconnect),
    };
    control(
        port,
        Ok(storage),
        shared,
        || connected.elapsed(),
        next_request,
    );
}

impl Link {
    pub fn file(&self) -> &Path {
        &self.file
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
