//! The commands `record`, `probe` and `devices` run as separate processes. The
//! program comes from `examples/test_port.rs` and reads scripts instead of ports.
#![cfg(test)]

#[path = "../../hamownia-infrastructure/tests/common/mod.rs"]
mod common;

use common::TestDirectory;
use hamownia_core::DisconnectReason;
use hamownia_infrastructure::session_file::{
    Record, RecordedSession, SessionFileError, read_session, recover_session,
};
use serde_json::Value;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

const RPM_G: &str = r"RPM:0.0;G:0.3\r\n";

struct Outcome {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Cargo builds examples only with a complete `cargo test`. A run limited to
/// this file would check an old program, so it is brought up to date first.
fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "--quiet", "--locked", "--example", "test_port"]);
        if !cfg!(debug_assertions) {
            build.arg("--release");
        }
        let status = build.current_dir(env!("CARGO_MANIFEST_DIR")).status();
        assert!(status.unwrap().success());
        let name = format!("test_port{}", std::env::consts::EXE_SUFFIX);
        let directory = Path::new(env!("CARGO_BIN_EXE_hamownia-cli")).with_file_name("examples");
        directory.join(name)
    })
}

/// Runs the program with an input that ends at once.
fn run(arguments: &[&str]) -> Outcome {
    let mut child = start(arguments);
    drop(child.stdin.take());
    let output = child.wait_with_output().unwrap();
    Outcome {
        code: output.status.code(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

fn start(arguments: &[&str]) -> Child {
    start_with_messages(arguments, Stdio::piped())
}

fn start_with_messages(arguments: &[&str], messages: impl Into<Stdio>) -> Child {
    Command::new(program())
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(messages)
        .spawn()
        .unwrap()
}

fn wait_until(what: &str, condition: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !condition() {
        assert!(Instant::now() < deadline, "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

struct Bench {
    directory: TestDirectory,
    port: String,
    file: String,
}

impl Bench {
    fn new(script: &str) -> Self {
        let directory = TestDirectory::new();
        let port = directory.file("port.txt");
        fs::write(&port, script).unwrap();
        let text = |path: PathBuf| path.to_str().unwrap().to_owned();
        let file = text(directory.file("nagranie ąę.krt"));
        Self {
            port: text(port),
            file,
            directory,
        }
    }

    fn record(&self, options: &[&str]) -> Outcome {
        run(&[&["record", &self.port, &self.file], options].concat())
    }

    fn session(&self) -> RecordedSession {
        read_session(Path::new(&self.file)).unwrap()
    }

    fn was_connected(&self) -> bool {
        self.directory.file("port.sent").exists()
    }
}

/// The same line every 50 ms.
fn lines(from_ms: u64, to_ms: u64, line: &str) -> String {
    (from_ms..to_ms)
        .step_by(50)
        .fold(String::new(), |mut script, at| {
            writeln!(script, "{at} data {line}").unwrap();
            script
        })
}

fn received(session: &RecordedSession) -> Vec<u8> {
    let chunks = session
        .entries
        .iter()
        .filter_map(|entry| match &entry.record {
            Record::BytesReceived(bytes) => Some(bytes.as_slice()),
            _ => None,
        });
    chunks.collect::<Vec<_>>().concat()
}

fn json(outcome: &Outcome) -> Value {
    serde_json::from_str(&outcome.stdout).unwrap()
}

#[test]
fn recording_with_a_closed_input_lasts_the_whole_time() {
    let bench = Bench::new(&lines(100, 5000, RPM_G));
    let outcome = bench.record(&["--duration", "2", "--json"]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let recording = &json(&outcome)["recording"];
    assert_eq!(recording["end"], "duration_reached");
    assert_eq!(recording["closed"], true);
    assert_eq!(recording["format"], "rpm_g");
    assert_eq!(recording["load_allowed"], false);
    assert_eq!(recording["port"]["usb_id"], "1A86:7523");

    let session = bench.session();
    assert_eq!(session.info.id.to_string(), recording["session_id"]);
    assert_eq!(session.info.application.profile, "debug");
    assert_eq!(recording["saved_event"], session.entries.len());
    let bytes = received(&session);
    assert_eq!(recording["bytes"], bytes.len());
    let expected = RPM_G.replace(r"\r\n", "\r\n");
    assert_eq!(
        bytes,
        expected.repeat(bytes.len() / expected.len()).as_bytes()
    );
    let last = session.entries.last().unwrap();
    assert!(last.at >= Duration::from_secs(2));
    assert_eq!(
        last.record,
        Record::Disconnected(DisconnectReason::Requested)
    );
    // The messages go to stderr, so that stdout holds only the JSON.
    assert!(outcome.stderr.starts_with("Odciąż tensometr."));
}

#[test]
fn line_on_the_input_ends_the_recording_early() {
    let bench = Bench::new(&lines(0, 20_000, RPM_G));
    let mut child = start(&["record", &bench.port, &bench.file, "--duration", "15"]);
    // After the start, which may first build the program.
    let started = Instant::now();
    thread::sleep(Duration::from_millis(700));
    child.stdin.as_mut().unwrap().write_all(b"\n").unwrap();
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(started.elapsed() < Duration::from_secs(8));
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains("Koniec: na żądanie"), "{text}");
    assert!(text.contains("nie potwierdzono końca tary"), "{text}");
    assert!(bench.session().is_closed());
}

/// Selecting text in a Windows console stops every program that writes to it.
#[test]
fn blocked_messages_do_not_stop_the_recording() {
    let frames = (0..60).fold(String::new(), |mut script, sequence| {
        let at = 1000 + 50 * sequence;
        writeln!(
            script,
            r"{at} data RPM:0.0;G:0.3;MS:{at};SEQ:{sequence};STATE:OK\r\n"
        )
        .unwrap();
        script
    });
    let bench = Bench::new(&frames);
    let (mut shown, messages) = io::pipe().unwrap();
    let mut other_messages = messages.try_clone().unwrap();
    let arguments = ["record", &bench.port, &bench.file, "--duration", "3"];
    let mut child = start_with_messages(&arguments, messages);
    drop(child.stdin.take());
    wait_until("no file", || Path::new(&bench.file).exists());
    // Nobody reads the pipe, so it is full before the first notice after 1 s.
    let filling = thread::spawn(move || other_messages.write_all(&[b' '; 1 << 20]).unwrap());
    wait_until("the recording did not end in time", || {
        read_session(Path::new(&bench.file)).is_ok_and(|session| session.is_closed())
    });
    assert!(!filling.is_finished());
    let session = bench.session();
    assert!(session.entries.last().unwrap().at < Duration::from_millis(3500));
    let times: Vec<_> = session
        .entries
        .iter()
        .skip(1)
        .map(|entry| entry.at)
        .collect();
    assert!(
        times
            .windows(2)
            .all(|pair| pair[1] - pair[0] < Duration::from_millis(500))
    );

    let mut text = String::new();
    shown.read_to_string(&mut text).unwrap();
    filling.join().unwrap();
    assert_eq!(child.wait().unwrap().code(), Some(0));
    assert!(text.contains("Można obciążyć"));
}

#[test]
fn wrong_options_are_reported_before_connecting() {
    let bench = Bench::new("");
    for (options, expected) in [
        (&[][..], "--duration 60"),
        (&["--duration", "0"], "--duration"),
        (&["--duration", "1.5"], "--duration"),
        (&["--duration", "86401"], "--duration"),
        (&["--unknown"], "hamownia-cli record [OPCJE] <PORT> <PLIK>"),
    ] {
        let outcome = bench.record(options);
        assert_eq!(outcome.code, Some(2), "{options:?}");
        assert!(outcome.stderr.contains(expected), "{}", outcome.stderr);
        assert!(!bench.was_connected() && !Path::new(&bench.file).exists());
    }
    // The longest duration is valid, so the recording begins.
    let mut child = start(&["record", &bench.port, &bench.file, "--duration", "86400"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !Path::new(&bench.file).exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(Path::new(&bench.file).exists());
}

#[test]
fn existing_file_stays_unchanged_and_the_port_closed() {
    let bench = Bench::new(&lines(0, 3000, RPM_G));
    fs::write(&bench.file, b"precious").unwrap();
    let outcome = bench.record(&["--duration", "1", "--json"]);
    assert_eq!(outcome.code, Some(3));
    assert_eq!(json(&outcome)["error"]["code"], "file_exists");
    assert_eq!(fs::read(&bench.file).unwrap(), b"precious");
    assert!(!bench.was_connected());

    let missing = bench.directory.file("brak").join("a.krt");
    let file = missing.to_str().unwrap();
    let outcome = run(&["record", &bench.port, file, "--duration", "1", "--json"]);
    assert_eq!(outcome.code, Some(3));
    assert_eq!(json(&outcome)["error"]["code"], "file_not_created");
    assert!(!bench.was_connected());
}

#[test]
fn unavailable_port_leaves_no_file() {
    let mut bench = Bench::new("");
    bench.port.push_str(".missing");
    let outcome = bench.record(&["--duration", "1", "--json"]);
    assert_eq!(outcome.code, Some(4));
    assert_eq!(json(&outcome)["error"]["code"], "port_unavailable");
    assert!(!Path::new(&bench.file).exists());
}

#[test]
fn lost_connection_keeps_the_data_and_its_reason() {
    let bench = Bench::new(&[&lines(0, 500, RPM_G), "520 unplug"].concat());
    let outcome = bench.record(&["--duration", "15", "--json"]);
    assert_eq!(outcome.code, Some(4));
    let error = &json(&outcome)["error"];
    assert_eq!(error["code"], "connection_lost");
    assert_eq!(error["context"]["recognized_lines"], 10);
    let session = bench.session();
    assert_eq!(
        session.entries.last().unwrap().record,
        Record::Disconnected(DisconnectReason::ConnectionLost)
    );
    fs::remove_file(&bench.file).unwrap();

    let outcome = bench.record(&["--duration", "15"]);
    assert!(
        outcome.stdout.contains("rozpoznane linie: 10"),
        "{}",
        outcome.stdout
    );
    assert!(outcome.stderr.contains("Błąd: utrata połączenia po 0,5 s"));
}

#[test]
fn silent_device_ends_with_code_4_and_a_closed_file() {
    let bench = Bench::new("");
    let outcome = bench.record(&["--duration", "1", "--json"]);
    assert_eq!(outcome.code, Some(4));
    assert_eq!(json(&outcome)["error"]["code"], "no_data");
    assert!(bench.session().is_closed());
}

#[test]
fn unknown_data_is_recorded_successfully_with_a_warning() {
    let bench = Bench::new(&lines(0, 900, r"boot v1\r\n"));
    let outcome = bench.record(&["--duration", "1"]);
    assert_eq!(outcome.code, Some(0));
    assert!(outcome.stdout.contains("0 rozpoznanych linii"));
    assert_eq!(received(&bench.session()), b"boot v1\r\n".repeat(18));
}

#[test]
fn requested_tare_is_sent_and_kept_in_the_file() {
    let frame = |sequence: u32, state: &str| {
        let device_ms = sequence * 200;
        format!(r"data RPM:0.0;G:0.3;MS:{device_ms};SEQ:{sequence};STATE:{state}\r\n")
    };
    let script = [
        format!("100 {}", frame(1, "TARING")),
        r"200 data TARE_OK\r\n".to_owned(),
        format!("300 {}", frame(2, "OK")),
        format!("500 {}", frame(3, "OK")),
        format!("t+100 {}", frame(4, "TARING")),
        r"t+300 data TARE_OK\r\n".to_owned(),
        format!("t+400 {}", frame(5, "OK")),
        format!("t+600 {}", frame(6, "OK")),
    ];
    let bench = Bench::new(&script.join("\n"));
    let outcome = bench.record(&["--duration", "2", "--tare", "--json"]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let sent = fs::read(bench.directory.file("port.sent")).unwrap();
    assert_eq!(sent, b"t");
    let recording = &json(&outcome)["recording"];
    assert_eq!(recording["tare"], "confirmed");
    let allowed = outcome.stderr.find("Można obciążyć").unwrap();
    assert!(outcome.stderr.find("Wysłano tarę").unwrap() < allowed);
    let replayed = run(&["replay", &bench.file, "--json"]);
    assert_eq!(
        json(&replayed)["replay"]["mismatches"],
        serde_json::json!([])
    );
}

#[test]
fn killed_program_loses_at_most_the_last_batch() {
    let directory = TestDirectory::new();
    let kills: Vec<_> = (0..20)
        .map(|index: u64| {
            let port = directory.file(&format!("{index}.txt"));
            fs::write(&port, lines(0, 20_000, RPM_G)).unwrap();
            let file = directory.file(&format!("{index}.krt"));
            thread::spawn(move || {
                let arguments = [port.to_str().unwrap(), file.to_str().unwrap()];
                let mut child = start(&["record", arguments[0], arguments[1], "--duration", "20"]);
                wait_until("no file", || file.exists());
                let recorded = Duration::from_millis(2500 + 53 * index);
                thread::sleep(recorded);
                child.kill().unwrap();
                child.wait().unwrap();
                (file, recorded)
            })
        })
        .collect();
    let mut readable = 0;
    for kill in kills {
        let (file, recorded) = kill.join().unwrap();
        let session = match read_session(&file) {
            Ok(session) => {
                readable += 1;
                session
            }
            // Killed during a commit.
            Err(SessionFileError::NeedsRecovery) => {
                let copy = file.with_extension("recovered.krt");
                recover_session(&file, &copy).unwrap().session
            }
            Err(error) => panic!("{error:?}"),
        };
        assert!(!session.is_closed());
        let last = session.entries.last().unwrap().at;
        // One batch, and time for a commit on a busy computer.
        let limit = Duration::from_millis(1900);
        assert!(last + limit >= recorded, "{last:?} of {recorded:?}");
        let line = RPM_G.replace(r"\r\n", "\r\n");
        assert_eq!(received(&session).len() % line.len(), 0);
    }
    assert!(readable >= 10, "{readable}");
}

#[test]
fn probe_reports_the_format_without_sending() {
    let bench = Bench::new(&lines(300, 6000, RPM_G));
    let outcome = run(&["probe", &bench.port]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let expected = "Format RPM/G, rozpoznane linie: ";
    assert!(outcome.stdout.starts_with(expected), "{}", outcome.stdout);
    assert!(outcome.stdout.contains(", błędne: 0, pierwsza po 0,3"));
    assert!(outcome.stdout.trim_end().ends_with(" s, CR LF"));
    assert_eq!(fs::read(bench.directory.file("port.sent")).unwrap(), b"");
    assert_eq!(fs::read_dir(&bench.directory.0).unwrap().count(), 2);
}

#[test]
fn probe_without_data_ends_with_code_4() {
    let bench = Bench::new("");
    let outcome = run(&["probe", &bench.port, "--json"]);
    assert_eq!(outcome.code, Some(4));
    assert_eq!(json(&outcome)["error"]["code"], "no_data");
}

#[test]
fn empty_list_of_ports_is_a_success() {
    let outcome = run(&["devices"]);
    assert_eq!(outcome.code, Some(0));
    assert_eq!(outcome.stdout, "Nie znaleziono portów\n");
    let outcome = run(&["devices", "--json"]);
    assert_eq!(json(&outcome)["ports"], serde_json::json!([]));
}
