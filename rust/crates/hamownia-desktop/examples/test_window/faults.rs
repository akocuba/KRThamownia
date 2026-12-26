//! Failures of the device and of the disk, one for each trial port, and a load
//! near the limit.

use crate::port::{Line, Lines, PORT_NAME, lines, lines_with_large_load};
use hamownia_desktop::NewFile;
use hamownia_infrastructure::live::BatchWriter;
use hamownia_infrastructure::session_file::{Entry, MeasurementResult, SessionFileError};
use std::io;
use std::thread;
use std::time::{Duration, Instant};

/// In the middle of the second run, so that the first one has a full result.
const DEVICE_FAILURE: Duration = Duration::from_secs(31);
const SILENCE: Duration = Duration::from_secs(5);
/// During the first run.
const DISK_FAILURE: Duration = Duration::from_secs(12);
const SLOW_SAVING: Duration = Duration::from_secs(8);

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fault {
    None,
    /// Not a failure. Every other port has a load below 5 kg.
    LargeLoad,
    Silence,
    Restart,
    LostPort,
    FailedStorage,
    NoFile,
    SlowStorage,
    NoData,
    OldFirmware,
    UnconfirmedTare,
    FailedTare,
    StaleLoad,
    ProgramError,
}

impl Fault {
    pub const ALL: [Self; 14] = [
        Self::None,
        Self::LargeLoad,
        Self::Silence,
        Self::Restart,
        Self::LostPort,
        Self::FailedStorage,
        Self::NoFile,
        Self::SlowStorage,
        Self::NoData,
        Self::OldFirmware,
        Self::UnconfirmedTare,
        Self::FailedTare,
        Self::StaleLoad,
        Self::ProgramError,
    ];

    pub fn port_name(self) -> String {
        let fault = match self {
            Self::None => return PORT_NAME.to_owned(),
            Self::LargeLoad => "duży nacisk",
            Self::Silence => "cisza",
            Self::Restart => "restart płytki",
            Self::LostPort => "utrata portu",
            Self::FailedStorage => "błąd zapisu",
            Self::NoFile => "bez pliku",
            Self::SlowStorage => "wolny zapis",
            Self::NoData => "brak danych",
            Self::OldFirmware => "stary program płytki",
            Self::UnconfirmedTare => "tara bez potwierdzenia",
            Self::FailedTare => "błąd wysyłki tary",
            Self::StaleLoad => "brak odczytu wagi",
            Self::ProgramError => "błąd programu",
        };
        format!("{PORT_NAME}, {fault}")
    }

    pub fn of_port(name: &str) -> Self {
        let named = Self::ALL
            .into_iter()
            .find(|fault| fault.port_name() == name);
        named.unwrap_or(Self::None)
    }

    /// What the device sends without any request. The port is lost when the lines end.
    pub fn lines(self) -> Lines {
        let before = |end| lines().take_while(move |(at, _)| *at < end);
        match self {
            Self::None
            | Self::FailedStorage
            | Self::NoFile
            | Self::SlowStorage
            | Self::UnconfirmedTare
            | Self::FailedTare
            | Self::StaleLoad => Box::new(lines()),
            Self::LargeLoad => Box::new(lines_with_large_load()),
            Self::Silence => Box::new(lines().filter(|(at, _)| !is_silence(*at))),
            Self::ProgramError => {
                Box::new(before(DEVICE_FAILURE).chain(std::iter::once_with(|| {
                    panic!("simulated error of the program")
                })))
            }
            Self::Restart => {
                // The first line was sent before the restart after the connection.
                let again = lines().skip(1);
                let again = again.map(|(at, line)| (DEVICE_FAILURE + at, line));
                Box::new(before(DEVICE_FAILURE).chain(again))
            }
            Self::LostPort => Box::new(before(DEVICE_FAILURE)),
            Self::NoData => Box::new(std::iter::once((Duration::MAX, Line::TareFinished))),
            Self::OldFirmware => Box::new(lines().filter_map(|(at, line)| match line {
                Line::Frame(frame) => Some((at, Line::Reading(frame))),
                _ => None,
            })),
        }
    }

    /// Whether the load cell gives nothing new at this time.
    pub fn is_load_stale(self, at: Duration) -> bool {
        self == Self::StaleLoad && is_silence(at)
    }

    pub fn apply_to(self, file: NewFile) -> NewFile {
        let writer = file.writer.and_then(|inner| match self {
            Self::NoFile => Err(disk_is_full()),
            Self::FailedStorage => Ok(boxed(FailingWriter {
                inner,
                started: Instant::now(),
            })),
            Self::SlowStorage => Ok(boxed(SlowWriter(inner))),
            _ => Ok(inner),
        });
        NewFile { writer, ..file }
    }
}

fn is_silence(at: Duration) -> bool {
    (DEVICE_FAILURE..DEVICE_FAILURE + SILENCE).contains(&at)
}

fn boxed(writer: impl BatchWriter + 'static) -> Box<dyn BatchWriter> {
    Box::new(writer)
}

fn disk_is_full() -> SessionFileError {
    SessionFileError::File(io::Error::other("próbny brak miejsca na dysku"))
}

struct FailingWriter {
    inner: Box<dyn BatchWriter>,
    started: Instant,
}

impl BatchWriter for FailingWriter {
    fn append(
        &mut self,
        entries: &[Entry],
        results: &[MeasurementResult],
    ) -> Result<(), SessionFileError> {
        if self.started.elapsed() >= DISK_FAILURE {
            return Err(disk_is_full());
        }
        self.inner.append(entries, results)
    }
}

struct SlowWriter(Box<dyn BatchWriter>);

impl BatchWriter for SlowWriter {
    fn append(
        &mut self,
        entries: &[Entry],
        results: &[MeasurementResult],
    ) -> Result<(), SessionFileError> {
        thread::sleep(SLOW_SAVING);
        self.0.append(entries, results)
    }
}
