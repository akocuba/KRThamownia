//! The command `record`.

use crate::device::{announce_connection, describe_format, format_code, microseconds};
use crate::failure::Failure;
use crate::json::{self, SCHEMA_VERSION};
use crate::text::{
    decimal, describe_raw_data, describe_status, seconds, write_drivetrain, write_result,
};
use crate::{build, tell};
use hamownia_core::{Grams, Measurement, MeasurementStatus, StreamCounts};
use hamownia_infrastructure::live::{
    self, LineFormat, MeasurementSettings, Notice, Progress, QUEUE_CAPACITY, READINESS_LIMIT,
    RecordingEnd, RecordingOptions, RecordingReport, Saved, Storage, StorageFailure,
    StorageOutcome, TareRequest,
};
use hamownia_infrastructure::recording::Recording;
use hamownia_infrastructure::serial::Ports;
use hamownia_infrastructure::session_file::{SessionFileError, SessionInfo, SessionWriter};
use serde_json::{Value, json};
use std::fmt::{self, Write};
use std::io::{self, BufRead, IsTerminal};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

/// Several minutes of messages.
const MESSAGE_CAPACITY: usize = 100;

pub struct Request {
    pub port: String,
    pub file: PathBuf,
    pub duration: Option<Duration>,
    /// Makes one measurement.
    pub measurement: Option<MeasurementSettings>,
    pub tare: bool,
}

pub fn record(ports: &impl Ports, request: &Request, json: bool) -> Result<String, Failure> {
    let interactive = io::stdin().is_terminal();
    if request.duration.is_none() && !interactive {
        return Err(Failure::missing_duration());
    }
    // Connecting restarts the board, so a wrong path is reported before that.
    check_new_file(&request.file)?;
    announce_connection(&request.port);
    let (messages, display) = start_display();
    let (mut port, port_info) = ports
        .open(&request.port)
        .map_err(|error| Failure::from_port(&request.port, &error))?;
    let connected = Instant::now();
    let info = SessionInfo::new(build::application(), SystemTime::now(), Some(port_info));
    let writer = SessionWriter::create(&request.file, &info)
        .map_err(|error| creation_failure(&request.file, &error))?;

    let mut recording = Recording::new(Storage::start(writer, QUEUE_CAPACITY));
    let options = RecordingOptions {
        duration: request.duration,
        measurement: request.measurement,
        tare: request.tare,
    };
    if interactive {
        let _ = messages.try_send("Nagrywam. Enter kończy nagranie.".to_owned());
    }
    let stop = watch_stdin(interactive);
    let report = live::record(
        &mut port,
        &mut recording,
        options,
        || connected.elapsed(),
        || stop.load(Ordering::Relaxed),
        |notice| {
            // A full queue means that nothing has been shown for a long time.
            let _ = messages.try_send(describe_notice(&notice));
        },
    );
    // Release the port before waiting for the disk.
    drop(port);
    let counts = *recording.session().counts();
    let measurement = recording.session().measurements().last().cloned();
    let outcome = recording.into_store().finish();
    let result_saved =
        (measurement.as_ref()).and_then(|measurement| is_result_saved(measurement, &outcome));
    // The file is complete, so now the display may take as long as it needs.
    drop(messages);
    let _ = display.join();
    let result = Outcome {
        file: &request.file,
        info: &info,
        report,
        counts,
        measurement: request.measurement.map(|_| measurement),
        result_saved,
        saved: outcome.saved,
    };
    let text = result
        .to_text()
        .map_err(|error| Failure::from_output(&error))?;
    match result.failure(outcome.failure.as_ref()) {
        Some(failure) => Err(failure.with_recording(result.to_json(), text)),
        None if json => {
            let recording = result.to_json();
            Ok(json!({ "schema_version": SCHEMA_VERSION, "recording": recording }).to_string())
        }
        None => Ok(text),
    }
}

pub fn check_new_file(file: &Path) -> Result<(), Failure> {
    // Also true for a broken link, which must not be replaced either.
    if file.symlink_metadata().is_ok() {
        return Err(file_exists(file));
    }
    let directory = file.parent().filter(|path| !path.as_os_str().is_empty());
    if directory.is_some_and(|path| !path.is_dir()) {
        let problem = "nie można utworzyć pliku, bo katalog nie istnieje";
        return Err(Failure::file("file_not_created", file, problem));
    }
    Ok(())
}

pub fn file_exists(file: &Path) -> Failure {
    let problem = "plik już istnieje i pozostał bez zmian. Podaj nową nazwę";
    Failure::file("file_exists", file, problem)
}

fn creation_failure(file: &Path, error: &SessionFileError) -> Failure {
    match error {
        SessionFileError::File(cause) if cause.kind() == io::ErrorKind::AlreadyExists => {
            file_exists(file)
        }
        _ => {
            let problem = format!("nie można utworzyć pliku ({})", describe_write_error(error));
            Failure::file("file_not_created", file, &problem)
        }
    }
}

fn describe_write_error(error: &SessionFileError) -> String {
    match error {
        SessionFileError::File(cause) => cause.to_string(),
        SessionFileError::Database(cause) => cause.clone(),
        other => format!("{other:?}"),
    }
}

/// Returns a flag set by the first line of the input. Its end counts as Enter
/// only in a terminal. A script may run the program with a closed input.
fn watch_stdin(interactive: bool) -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    // The thread may wait for input until the program ends.
    thread::spawn(move || {
        let mut line = Vec::new();
        let result = io::stdin().lock().read_until(b'\n', &mut line);
        if matches!(result, Ok(count) if count > 0) || interactive {
            flag.store(true, Ordering::Relaxed);
        }
    });
    stop
}

/// Shows messages on a separate thread. Selecting text in a Windows console
/// stops every program that writes to it, and the reception must go on.
fn start_display() -> (SyncSender<String>, JoinHandle<()>) {
    let (sender, receiver) = sync_channel::<String>(MESSAGE_CAPACITY);
    let display = thread::spawn(move || {
        for message in receiver {
            tell(&message);
        }
    });
    (sender, display)
}

fn describe_notice(notice: &Notice) -> String {
    match notice {
        Notice::Progress { at, progress } => {
            let Progress {
                bytes,
                recognized_lines,
                invalid_lines,
                raw,
                last_line,
            } = progress;
            let raw = if raw.is_empty() {
                String::new()
            } else {
                let lost = raw.lost_edges + raw.lost_loads;
                format!(", zbocza: {}, utracone surowe: {lost}", raw.edges)
            };
            let last_line = String::from_utf8_lossy(last_line);
            format!(
                "{} s: {bytes} B, rozpoznane linie: {recognized_lines}, błędne: {invalid_lines}{raw}, ostatnia: {}",
                at.as_secs(),
                last_line.escape_debug()
            )
        }
        Notice::SilenceBegan { measuring } => {
            let lasting = if *measuring { "Pomiar" } else { "Nagranie" };
            format!("Uwaga: urządzenie nie przysyła danych. {lasting} trwa.")
        }
        Notice::SilenceEnded(silence) => format!("Dane wróciły po {} s.", tenths(*silence)),
        Notice::LoadAllowed {
            load,
            format: LineFormat::Extended,
        } => format!(
            "Tara zakończona. G wynosi {}. Można obciążyć.",
            describe_load(*load)
        ),
        Notice::LoadAllowed {
            load,
            format: LineFormat::RpmG,
        } => format!(
            "Minął czas tary. G wynosi {}, bez obciążenia powinno być bliskie 0. Można obciążyć.",
            describe_load(*load)
        ),
        Notice::LoadForbidden => {
            "Uwaga: urządzenie mogło się zrestartować i tarować. Odciąż tensometr i poczekaj na komunikat.".to_owned()
        }
        Notice::MeasurementStarted => "Pomiar rozpoczęty.".to_owned(),
        Notice::TareSent => "Wysłano tarę. Nie obciążaj.".to_owned(),
        Notice::TareNotSent => "Uwaga: nie udało się wysłać tary. Nagranie trwa.".to_owned(),
        Notice::TareUnconfirmed => {
            "Uwaga: urządzenie nie potwierdziło tary przez 5 s. Nie obciążaj.".to_owned()
        }
    }
}

fn describe_load(load: Grams) -> String {
    // Rounded like in the firmware, but without a negative zero.
    format!("{:.1}", load.value())
        .replace("-0.0", "0.0")
        .replace('.', ",")
}

fn tenths(time: Duration) -> String {
    format!("{:.1}", time.as_secs_f64()).replace('.', ",")
}

/// `None` when the storage thread was still writing at the end of the program.
fn is_result_saved(measurement: &Measurement, storage: &StorageOutcome) -> Option<bool> {
    let unfinished = matches!(
        storage.failure,
        Some(StorageFailure::Overloaded { unfinished: true })
    );
    // An active measurement has no result yet.
    let may_be_saved_later = unfinished && measurement.ended_at().is_some();
    match storage.saved.results {
        0 if may_be_saved_later => None,
        results => Some(results > 0),
    }
}

struct Outcome<'a> {
    file: &'a Path,
    info: &'a SessionInfo,
    report: RecordingReport,
    counts: StreamCounts,
    /// `None` when no measurement was requested, `Some(None)` when it did not start.
    measurement: Option<Option<Measurement>>,
    /// `None` when unknown or without a measurement.
    result_saved: Option<bool>,
    saved: Saved,
}

impl Outcome<'_> {
    /// A file without all data matters more than the reason of its end.
    fn failure(&self, storage: Option<&StorageFailure>) -> Option<Failure> {
        let saved = format!(
            "Zapisano do zdarzenia {}, {} s. Późniejszych danych nie ma",
            self.saved.number,
            tenths(self.saved.at)
        );
        let failure = match storage {
            Some(StorageFailure::Write(error)) => Failure::file(
                "write_failed",
                self.file,
                &format!("błąd zapisu ({}). {saved}", describe_write_error(error)),
            ),
            Some(StorageFailure::Overloaded { unfinished: false }) => Failure::file(
                "storage_overloaded",
                self.file,
                &format!("zapis nie nadążał za danymi. {saved}"),
            ),
            Some(StorageFailure::Overloaded { unfinished: true }) => Failure::file(
                "storage_overloaded",
                self.file,
                &format!(
                    "zapis nie nadążał za danymi i nie skończył się w 10 s. Zapisano co najmniej do zdarzenia {}, {} s",
                    self.saved.number,
                    tenths(self.saved.at)
                ),
            ),
            Some(StorageFailure::Internal) => {
                let mut failure = Failure::file(
                    "internal_error",
                    self.file,
                    &format!("błąd wewnętrzny wątku zapisu. {saved}"),
                );
                failure.exit_code = 5;
                failure
            }
            None if self.report.end == RecordingEnd::ConnectionLost => {
                let message = format!(
                    "utrata połączenia po {} s. Dane do tej chwili są w pliku",
                    tenths(self.report.ended_at)
                );
                Failure::device("connection_lost", message, Value::Null)
            }
            None if self.report.progress.bytes == 0 => {
                let message = "urządzenie nie przysłało żadnych danych".to_owned();
                Failure::device("no_data", message, Value::Null)
            }
            None => match self.report.end {
                RecordingEnd::DeviceRestarted => {
                    let message = format!(
                        "płytka zrestartowała się po {} s i przerwała pomiar. Dane do tej chwili są w pliku",
                        tenths(self.report.ended_at)
                    );
                    Failure::device("device_restarted", message, Value::Null)
                }
                RecordingEnd::NotReady => {
                    let reason = match (self.report.tare, self.format()) {
                        (TareRequest::SendingFailed, _) => "Nie udało się wysłać tary",
                        (TareRequest::Sent, Some(LineFormat::Extended)) => {
                            "Urządzenie nie potwierdziło tary (TARE_OK)"
                        }
                        _ => {
                            "Potrzebne są dwie kolejne ramki STATE:OK po tarze, a format RPM/G ich nie ma"
                        }
                    };
                    let message = format!(
                        "przez {} s nie było warunków do Startu. {reason}. Odebrane dane są w pliku",
                        READINESS_LIMIT.as_secs()
                    );
                    Failure::device("not_ready", message, Value::Null)
                }
                _ => return None,
            },
        };
        Some(failure)
    }

    fn to_json(&self) -> Value {
        let report = &self.report;
        let mut recording = json!({
            "path": self.file.to_string_lossy(),
            "session_id": self.info.id.to_string(),
            "port": self.info.port.as_ref().map(json::Port::from),
            "closed": self.saved.closed,
            "end": match report.end {
                RecordingEnd::DurationReached => "duration_reached",
                RecordingEnd::Requested => "requested",
                RecordingEnd::ConnectionLost => "connection_lost",
                RecordingEnd::NotReady => "not_ready",
                RecordingEnd::DeviceRestarted => "device_restarted",
                RecordingEnd::StorageStopped => "storage_stopped",
            },
            "ended_at_us": microseconds(report.ended_at),
            "saved_event": self.saved.number,
            "saved_at_us": microseconds(self.saved.at),
            "bytes": report.progress.bytes,
            "recognized_lines": report.progress.recognized_lines,
            "invalid_lines": report.progress.invalid_lines,
            "raw_data": json::raw_data(&report.progress.raw),
            "format": if self.counts.mixes_formats() {
                Some("mixed")
            } else {
                self.format().map(format_code)
            },
            "silences": report.silences,
            "tare": match report.tare {
                TareRequest::NotRequested => "not_requested",
                TareRequest::NotReached => "not_reached",
                TareRequest::SendingFailed => "sending_failed",
                TareRequest::Sent => "sent",
                TareRequest::Confirmed => "confirmed",
            },
            "load_allowed": report.load_allowed,
        });
        if let Some(measurement) = &self.measurement {
            recording["measurement"] = measurement.as_ref().map_or(Value::Null, |measurement| {
                json::recorded_measurement(measurement, self.result_saved)
            });
        }
        recording
    }

    fn to_text(&self) -> Result<String, fmt::Error> {
        let mut out = String::new();
        let report = &self.report;
        writeln!(out, "Nagranie {}", self.file.display())?;
        writeln!(out, "  Sesja: {}", self.info.id)?;
        let end = match report.end {
            RecordingEnd::DurationReached => "upłynął podany czas",
            RecordingEnd::Requested => "na żądanie",
            RecordingEnd::ConnectionLost => "utrata połączenia",
            RecordingEnd::NotReady => "brak gotowości do pomiaru",
            RecordingEnd::DeviceRestarted => "restart płytki",
            RecordingEnd::StorageStopped => "błąd zapisu",
        };
        writeln!(out, "  Koniec: {end}, po {} s", seconds(report.ended_at))?;
        let state = if self.saved.closed {
            "zamknięty"
        } else {
            "niezamknięty"
        };
        writeln!(out, "  Zapis: {state}, zdarzenia: {}", self.saved.number)?;
        let format = if self.counts.mixes_formats() {
            "mieszany"
        } else {
            self.format().map_or("nieustalony", describe_format)
        };
        writeln!(out, "  Format: {format}")?;
        let progress = &report.progress;
        writeln!(
            out,
            "  Odebrano: {} B, rozpoznane linie: {}, błędne: {}",
            progress.bytes, progress.recognized_lines, progress.invalid_lines
        )?;
        if !progress.raw.is_empty() {
            let raw = describe_raw_data(&progress.raw);
            writeln!(out, "  Surowe dane: {raw}")?;
        }
        if progress.bytes > 0 && progress.recognized_lines == 0 {
            writeln!(out, "  Uwaga: 0 rozpoznanych linii. Bajty są w pliku.")?;
        }
        if report.silences > 0 {
            writeln!(out, "  Uwaga: przerwy w danych: {}", report.silences)?;
        }
        if let Some(tare) = self.describe_tare() {
            writeln!(out, "  Tara na żądanie: {tare}")?;
        }
        if let Some(Some(measurement)) = &self.measurement {
            self.write_measurement(&mut out, measurement)?;
        } else if !report.load_allowed {
            writeln!(out, "  Uwaga: nie potwierdzono końca tary.")?;
        }
        if self.measurement == Some(None) {
            writeln!(out, "  Pomiar: nie rozpoczął się")?;
        }
        Ok(out)
    }

    fn write_measurement(&self, out: &mut String, measurement: &Measurement) -> fmt::Result {
        let status = match measurement.status() {
            // Only a failure of the storage leaves it without an end.
            MeasurementStatus::Active => "przerwany, błąd zapisu",
            status => describe_status(status),
        };
        writeln!(
            out,
            "\nPomiar: {status}\n  Start {} s, ramię {} m",
            seconds(measurement.started_at()),
            decimal(measurement.arm().value())
        )?;
        write_drivetrain(out, measurement)?;
        write_result(out, measurement)?;
        match self.result_saved {
            Some(true) => {}
            Some(false) => writeln!(out, "  Uwaga: wynik niezapisany")?,
            None => writeln!(
                out,
                "  Uwaga: nie wiadomo, czy wynik jest zapisany. Sprawdź plik przez replay"
            )?,
        }
        Ok(())
    }

    fn describe_tare(&self) -> Option<&'static str> {
        Some(match (self.report.tare, self.format()) {
            (TareRequest::NotRequested, _) => return None,
            (TareRequest::NotReached, _) => "nie wysłano, bo nie potwierdzono końca tary ze startu",
            (TareRequest::SendingFailed, _) => "nie udało się wysłać",
            (TareRequest::Confirmed, _) => "potwierdzona przez urządzenie",
            (TareRequest::Sent, Some(LineFormat::RpmG)) => {
                "Wysłano `t`. Ten format nie potwierdza tary, sprawdź G. Pewna tara to odciążenie i ponowne połączenie."
            }
            (TareRequest::Sent, _) => "wysłano, ale urządzenie jej nie potwierdziło",
        })
    }

    fn format(&self) -> Option<LineFormat> {
        if self.counts.frames > 0 {
            Some(LineFormat::Extended)
        } else {
            (self.counts.legacy_readings > 0).then_some(LineFormat::RpmG)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamownia_core::{Drivetrain, GearRatio, Meters};
    use hamownia_infrastructure::live::{Progress, TareRequest};
    use hamownia_infrastructure::recording::MemoryStore;
    use hamownia_infrastructure::session_file::Request as Command;

    #[test]
    fn incomplete_file_is_reported_with_the_last_saved_event() {
        let info = SessionInfo::new(build::application(), SystemTime::UNIX_EPOCH, None);
        // Missing data matters more than the reason of the end.
        let ends = [RecordingEnd::StorageStopped, RecordingEnd::ConnectionLost];
        let write = StorageFailure::Write(SessionFileError::Database("disk is full".to_owned()));
        let lost = "do zdarzenia 57, 12,0 s. Późniejszych danych nie ma";
        for (storage, exit_code, code, parts) in [
            (write, 3, "write_failed", ["disk is full", lost]),
            (
                StorageFailure::Overloaded { unfinished: false },
                3,
                "storage_overloaded",
                ["nie nadążał", lost],
            ),
            (
                StorageFailure::Overloaded { unfinished: true },
                3,
                "storage_overloaded",
                [
                    "nie skończył się w 10 s",
                    "co najmniej do zdarzenia 57, 12,0 s",
                ],
            ),
            (
                StorageFailure::Internal,
                5,
                "internal_error",
                ["wątku zapisu", lost],
            ),
        ] {
            for end in ends {
                let outcome = Outcome {
                    file: Path::new("a.krt"),
                    info: &info,
                    report: RecordingReport {
                        end,
                        ended_at: Duration::from_secs(13),
                        progress: Progress::default(),
                        silences: 0,
                        tare: TareRequest::NotRequested,
                        load_allowed: false,
                    },
                    counts: StreamCounts::default(),
                    measurement: None,
                    result_saved: None,
                    saved: Saved {
                        number: 57,
                        at: Duration::from_secs(12),
                        results: 0,
                        closed: false,
                    },
                };
                let failure = outcome.failure(Some(&storage)).unwrap();
                assert_eq!(failure.exit_code, exit_code);
                assert_eq!(failure.to_json()["error"]["code"], code);
                for part in parts {
                    assert!(failure.message.contains(part), "{}", failure.message);
                }
                assert_eq!(outcome.to_json()["closed"], false);
                assert!(outcome.to_text().unwrap().contains("Zapis: niezamknięty"));
            }
        }
    }

    /// One sample after the Start, optionally with the Stop.
    fn measurement(stopped: bool) -> Measurement {
        let mut recording = Recording::new(MemoryStore::default());
        let at = Duration::from_millis;
        let frame = |ms: u32, sequence: u32| {
            format!("RPM:3000.0;G:-1000.0;MS:{ms};SEQ:{sequence};STATE:OK\r\n")
        };
        let arm = Command::SetArm(Meters::new(0.5).unwrap());
        recording.request(at(0), arm).unwrap().unwrap();
        let gear = Drivetrain::from_ratio(GearRatio::new(10.0).unwrap());
        let gear = Command::SetDrivetrain(gear);
        recording.request(at(0), gear).unwrap().unwrap();
        recording
            .receive(at(100), frame(1000, 1).as_bytes())
            .unwrap();
        recording.start(at(200)).unwrap().unwrap();
        recording
            .receive(at(300), frame(1200, 2).as_bytes())
            .unwrap();
        if stopped {
            recording.request(at(400), Command::Stop).unwrap().unwrap();
        }
        recording.session().measurements()[0].clone()
    }

    #[test]
    fn saved_result_is_reported_apart_from_the_end_of_the_file() {
        let info = SessionInfo::new(build::application(), SystemTime::UNIX_EPOCH, None);
        let overloaded = |unfinished| StorageFailure::Overloaded { unfinished };
        let unsaved = "Uwaga: wynik niezapisany";
        let unknown = "Uwaga: nie wiadomo, czy wynik jest zapisany";
        for (stopped, results, unfinished, expected, warning) in [
            // Only the end of the session did not fit in the queue.
            (true, 1, false, Some(true), None),
            (true, 1, true, Some(true), None),
            (true, 0, false, Some(false), Some(unsaved)),
            (true, 0, true, None, Some(unknown)),
            (false, 0, true, Some(false), Some(unsaved)),
        ] {
            let measurement = measurement(stopped);
            let storage = StorageOutcome {
                saved: Saved {
                    number: 6,
                    at: Duration::from_millis(400),
                    results,
                    closed: false,
                },
                failure: Some(overloaded(unfinished)),
            };
            let outcome = Outcome {
                file: Path::new("a.krt"),
                info: &info,
                report: RecordingReport {
                    end: RecordingEnd::StorageStopped,
                    ended_at: Duration::from_millis(400),
                    progress: Progress::default(),
                    silences: 0,
                    tare: TareRequest::NotRequested,
                    load_allowed: true,
                },
                counts: StreamCounts::default(),
                result_saved: is_result_saved(&measurement, &storage),
                measurement: Some(Some(measurement)),
                saved: storage.saved,
            };
            let json = outcome.to_json();
            assert_eq!(json["measurement"]["result_saved"], json!(expected));
            let text = outcome.to_text().unwrap();
            for text_of_warning in [unsaved, unknown] {
                assert_eq!(
                    text.contains(text_of_warning),
                    warning == Some(text_of_warning),
                    "{text}"
                );
            }
        }
    }

    #[test]
    fn silence_is_described_with_what_goes_on() {
        for (measuring, text) in [
            (
                false,
                "Uwaga: urządzenie nie przysyła danych. Nagranie trwa.",
            ),
            (true, "Uwaga: urządzenie nie przysyła danych. Pomiar trwa."),
        ] {
            assert_eq!(describe_notice(&Notice::SilenceBegan { measuring }), text);
        }
    }

    #[test]
    fn measurement_without_a_normal_end_is_a_failure_of_the_device() {
        let info = SessionInfo::new(build::application(), SystemTime::UNIX_EPOCH, None);
        for (end, code, part) in [
            (RecordingEnd::NotReady, "not_ready", "przez 30 s"),
            (
                RecordingEnd::DeviceRestarted,
                "device_restarted",
                "po 13,0 s",
            ),
        ] {
            let mut outcome = Outcome {
                file: Path::new("a.krt"),
                info: &info,
                report: RecordingReport {
                    end,
                    ended_at: Duration::from_secs(13),
                    progress: Progress {
                        bytes: 1,
                        ..Progress::default()
                    },
                    silences: 0,
                    tare: TareRequest::NotRequested,
                    load_allowed: false,
                },
                counts: StreamCounts::default(),
                measurement: Some(None),
                result_saved: None,
                saved: Saved {
                    number: 57,
                    at: Duration::from_secs(13),
                    results: 0,
                    closed: true,
                },
            };
            let failure = outcome.failure(None).unwrap();
            assert_eq!(failure.exit_code, 4);
            assert_eq!(failure.to_json()["error"]["code"], code);
            assert!(failure.message.contains(part), "{}", failure.message);
            assert_eq!(outcome.to_json()["measurement"], Value::Null);
            let text = outcome.to_text().unwrap();
            assert!(text.contains("Pomiar: nie rozpoczął się"), "{text}");
            if end == RecordingEnd::NotReady {
                outcome.counts.frames = 1;
                for (tare, reason) in [
                    (TareRequest::Sent, "nie potwierdziło tary (TARE_OK)"),
                    (TareRequest::SendingFailed, "Nie udało się wysłać tary"),
                    (TareRequest::Confirmed, "dwie kolejne ramki"),
                ] {
                    outcome.report.tare = tare;
                    let message = outcome.failure(None).unwrap().message;
                    assert!(message.contains(reason), "{message}");
                }
            }
        }
    }
}
