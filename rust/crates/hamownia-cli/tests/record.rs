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
use std::io::{self, Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// For recordings ended by an event, not by the time.
const LONGEST: [&str; 2] = ["--duration", "86400"];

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
    let mut program = start(arguments);
    drop(program.0.stdin.take());
    program.finish()
}

fn start(arguments: &[&str]) -> Running {
    start_with_messages(arguments, Stdio::piped())
}

fn start_with_messages(arguments: &[&str], messages: impl Into<Stdio>) -> Running {
    let child = Command::new(program())
        .args(arguments)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(messages)
        .spawn();
    Running(child.unwrap())
}

/// A program that does not outlive its test.
struct Running(Child);

impl Running {
    fn press_enter(&mut self) {
        let input = self.0.stdin.as_mut().unwrap();
        input.write_all(b"\n").unwrap();
    }

    /// Waits until the program ends by itself.
    fn finish(mut self) -> Outcome {
        let stdout = read_all(self.0.stdout.take());
        let stderr = read_all(self.0.stderr.take());
        let mut status = None;
        wait_until("the program did not end", || {
            status = self.0.try_wait().unwrap();
            status.is_some()
        });
        Outcome {
            code: status.and_then(|status| status.code()),
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // It fails when the program has already ended.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn read_all(source: Option<impl Read + Send + 'static>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut source) = source {
            source.read_to_string(&mut text).unwrap();
        }
        text
    })
}

/// The time only ends a test that hangs. The speed of the computer must not
/// decide about a result, so rules about time have tests with a simulated clock.
fn wait_until(what: &str, mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(120);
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

    /// Presses Enter when the file contains all the bytes.
    fn record_until_saved(&self, expected: &[u8], options: &[&str]) -> Outcome {
        let arguments = [&["record", &self.port, &self.file], &LONGEST[..], options];
        let mut program = start(&arguments.concat());
        self.wait_until_saved(expected);
        program.press_enter();
        program.finish()
    }

    fn wait_until_saved(&self, expected: &[u8]) {
        wait_until("the data were not saved", || {
            // Reading too often would hold up the commits.
            thread::sleep(Duration::from_millis(50));
            read_session(Path::new(&self.file)).is_ok_and(|session| {
                let bytes = received(&session);
                bytes.windows(expected.len()).any(|part| part == expected)
            })
        });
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
fn summary_describes_the_saved_file() {
    let bench = Bench::new(&lines(0, 500, RPM_G));
    let expected = RPM_G.replace(r"\r\n", "\r\n").repeat(10);
    let outcome = bench.record_until_saved(expected.as_bytes(), &["--json"]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let recording = &json(&outcome)["recording"];
    assert_eq!(recording["end"], "requested");
    assert_eq!(recording["closed"], true);
    assert_eq!(recording["format"], "rpm_g");
    assert_eq!(recording["port"]["usb_id"], "1A86:7523");

    let session = bench.session();
    assert_eq!(session.info.id.to_string(), recording["session_id"]);
    assert_eq!(session.info.application.profile, "debug");
    assert_eq!(recording["saved_event"], session.entries.len());
    let bytes = received(&session);
    assert_eq!(recording["bytes"], bytes.len());
    assert_eq!(bytes, expected.as_bytes());
    assert_eq!(
        session.entries.last().unwrap().record,
        Record::Disconnected(DisconnectReason::Requested)
    );
    // The messages go to stderr, so that stdout holds only the JSON.
    assert!(outcome.stderr.starts_with("Odciąż tensometr."));
}

#[test]
fn line_on_the_input_ends_the_recording_early() {
    // TARING never ends, so the summary does not depend on the time either.
    let taring = "RPM:0.0;G:0.0;MS:200;SEQ:1;STATE:TARING";
    let bench = Bench::new(&format!(r"0 data {taring}\r\n"));
    // Without Enter it would last a day.
    let outcome = bench.record_until_saved(format!("{taring}\r\n").as_bytes(), &[]);
    assert_eq!(outcome.code, Some(0));
    let text = outcome.stdout;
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
    let arguments = [&["record", &bench.port, &bench.file], &LONGEST[..]].concat();
    let mut program = start_with_messages(&arguments, messages);
    wait_until("no file", || Path::new(&bench.file).exists());
    // Nobody reads the pipe, so it is full before the first notice after 1 s.
    let filling = thread::spawn(move || other_messages.write_all(&[b' '; 1 << 20]).unwrap());
    bench.wait_until_saved(b"SEQ:59;STATE:OK\r\n");
    program.press_enter();
    wait_until("the recording did not end", || {
        read_session(Path::new(&bench.file)).is_ok_and(|session| session.is_closed())
    });
    assert!(!filling.is_finished());
    let mut text = String::new();
    shown.read_to_string(&mut text).unwrap();
    filling.join().unwrap();
    assert_eq!(program.finish().code, Some(0));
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
    let arguments = [&["record", &bench.port, &bench.file], &LONGEST[..]].concat();
    let _program = start(&arguments);
    wait_until("no file", || Path::new(&bench.file).exists());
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
    let outcome = bench.record(&[&LONGEST[..], &["--json"]].concat());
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

    let outcome = bench.record(&LONGEST);
    assert!(
        outcome.stdout.contains("rozpoznane linie: 10"),
        "{}",
        outcome.stdout
    );
    assert!(outcome.stderr.contains("Błąd: utrata połączenia po "));
}

#[test]
fn silent_device_is_recorded_the_whole_time_despite_a_closed_input() {
    let bench = Bench::new("");
    let outcome = bench.record(&["--duration", "2", "--json"]);
    assert_eq!(outcome.code, Some(4));
    let error = &json(&outcome)["error"];
    assert_eq!(error["code"], "no_data");
    assert_eq!(error["context"]["end"], "duration_reached");
    assert_eq!(error["context"]["load_allowed"], false);
    let session = bench.session();
    assert!(session.is_closed());
    assert!(session.entries.last().unwrap().at >= Duration::from_secs(2));
}

#[test]
fn unknown_data_is_recorded_successfully_with_a_warning() {
    let bench = Bench::new(&lines(0, 900, r"boot v1\r\n"));
    let expected = b"boot v1\r\n".repeat(18);
    let outcome = bench.record_until_saved(&expected, &[]);
    assert_eq!(outcome.code, Some(0));
    assert!(outcome.stdout.contains("0 rozpoznanych linii"));
    assert_eq!(received(&bench.session()), expected);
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
    let outcome = bench.record_until_saved(b"SEQ:6;STATE:OK\r\n", &["--tare", "--json"]);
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
fn killed_program_keeps_every_committed_batch() {
    let directory = TestDirectory::new();
    let kills: Vec<_> = (0..20)
        .map(|index: u64| {
            let port = directory.file(&format!("{index}.txt"));
            fs::write(&port, lines(0, 20_000, RPM_G)).unwrap();
            let file = directory.file(&format!("{index}.krt"));
            thread::spawn(move || {
                let arguments = [port.to_str().unwrap(), file.to_str().unwrap()];
                let program = start(&[&["record"], &arguments[..], &LONGEST].concat());
                let mut committed = 1;
                wait_until("no committed data", || {
                    // Reading too often would hold up the commits.
                    thread::sleep(Duration::from_millis(100));
                    if let Ok(session) = read_session(&file) {
                        committed = session.entries.len();
                    }
                    committed > 1
                });
                // Different moments of the next batch and its commit.
                thread::sleep(Duration::from_millis(53 * index));
                drop(program);
                (file, committed)
            })
        })
        .collect();
    for kill in kills {
        let (file, committed) = kill.join().unwrap();
        let session = match read_session(&file) {
            Ok(session) => session,
            // Killed during a commit.
            Err(SessionFileError::NeedsRecovery) => {
                let copy = file.with_extension("recovered.krt");
                recover_session(&file, &copy).unwrap().session
            }
            Err(error) => panic!("{error:?}"),
        };
        assert!(!session.is_closed());
        // The time between commits has its own test with the storage.
        assert!(session.entries.len() >= committed);
        let line = RPM_G.replace(r"\r\n", "\r\n");
        assert_eq!(received(&session).len() % line.len(), 0);
    }
}

/// Two OK frames, then the samples 300 RPM / -5000 g and 3000 RPM / -1000 g.
const MEASUREMENT: &str = r"100 data RPM:0.0;G:0.0;MS:1000;SEQ:10;STATE:OK\r\n
300 data RPM:0.0;G:0.0;MS:1200;SEQ:11;STATE:OK\r\n
500 data RPM:300.0;G:-5000.0;MS:1400;SEQ:12;STATE:OK\r\n
700 data RPM:3000.0;G:-1000.0;MS:1600;SEQ:13;STATE:OK\r\n
";
const LAST_SAMPLE: &[u8] = b"SEQ:13;STATE:OK\r\n";
const RESULT: &str =
    "  Próbki: 2 (pominięte: poniżej progu 0, bez świeżego obciążenia 0, błąd obliczeń 0)
  Maks. moment na silniku: 1,81 N·m przy 300 RPM, na pompie 24,52 N·m
  Maks. moc: 0,15 KM przy 3000 RPM
  Bez uwzględnienia strat w napędzie
";

fn assert_replayed(file: &str, status: &str, original: &str) {
    let replayed = run(&["replay", file]);
    assert_eq!(replayed.code, Some(0), "{}", replayed.stderr);
    let text = replayed.stdout;
    assert!(text.contains(&format!("Pomiar 1: {status}\n")), "{text}");
    let expected = format!("{RESULT}  Wynik pierwotny: {original}\n");
    assert!(text.ends_with(&expected), "{text}");
}

#[test]
fn measurement_ended_with_enter_agrees_with_its_replay() {
    let bench = Bench::new(MEASUREMENT);
    let outcome = bench.record_until_saved(LAST_SAMPLE, &["--arm", "0.5", "--gear", "6"]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let allowed = outcome.stderr.find("Można obciążyć").unwrap();
    assert!(outcome.stderr.find("Pomiar rozpoczęty").unwrap() > allowed);
    let text = outcome.stdout;
    assert!(text.contains("Pomiar: zakończony\n"), "{text}");
    assert!(text.contains("ramię 0,5 m"), "{text}");
    let gear = "  Napęd: 6. bieg, łańcuch 14/52, przełożenie 13,576\n";
    assert!(text.contains(gear), "{text}");
    assert!(text.ends_with(RESULT), "{text}");
    assert_replayed(&bench.file, "zakończony", "zgodny");

    fs::remove_file(&bench.file).unwrap();
    let outcome = bench.record_until_saved(LAST_SAMPLE, &["--arm", "0.5", "--gear", "6", "--json"]);
    let measurement = &json(&outcome)["recording"]["measurement"];
    assert_eq!(measurement["status"], "stopped");
    assert_eq!(measurement["sample_count"], 2);
    assert_eq!(measurement["gear"], 6);
    assert_eq!(measurement["chain"]["pump_teeth"], 52);
    let ratio = measurement["gear_ratio"].as_f64().unwrap();
    assert!((ratio - 13.575606).abs() < 1e-6, "{ratio}");
    let power = measurement["max_power"]["power_km"].as_f64().unwrap();
    assert!((power - 0.154276).abs() < 1e-6, "{power}");
    assert_eq!(measurement["max_torque"]["rpm"], 300.0);
    assert_eq!(measurement["max_power"]["rpm"], 3000.0);
    assert_eq!(measurement["result_saved"], true);
}

#[test]
fn time_of_a_measurement_counts_from_its_start() {
    // Ready only after the given second.
    let script = MEASUREMENT
        .replace("100 data", "1500 data")
        .replace("300 data RPM:0", "1700 data RPM:0");
    let bench = Bench::new(&script);
    let outcome = bench.record(&["--duration", "1", "--arm", "0.5", "--gear", "6", "--json"]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let recording = &json(&outcome)["recording"];
    assert_eq!(recording["end"], "duration_reached");
    let measurement = &recording["measurement"];
    let at = |name: &str| measurement[name].as_u64().unwrap();
    assert!(at("ended_at_us") >= at("started_at_us") + 1_000_000);
}

#[test]
fn interrupted_measurement_ends_with_code_4_and_a_saved_result() {
    let restart = r"900 data RPM:0.0;G:0.0;MS:200;SEQ:0;STATE:TARING\r\n";
    for (last, code, message, status) in [
        (
            "900 unplug",
            "connection_lost",
            "utrata połączenia po ",
            "przerwany, utrata połączenia",
        ),
        (
            restart,
            "device_restarted",
            "płytka zrestartowała się po ",
            "przerwany, restart urządzenia",
        ),
    ] {
        let bench = Bench::new(&[MEASUREMENT, last].concat());
        let options = [&LONGEST[..], &["--arm", "0.5", "--gear", "6"]].concat();
        let outcome = bench.record(&options);
        assert_eq!(outcome.code, Some(4));
        assert!(outcome.stderr.contains(message), "{}", outcome.stderr);
        assert!(outcome.stdout.contains(&format!("Pomiar: {status}\n")));
        assert!(outcome.stdout.ends_with(RESULT), "{}", outcome.stdout);
        assert_replayed(&bench.file, status, "zgodny");

        fs::remove_file(&bench.file).unwrap();
        let outcome = bench.record(&[&options[..], &["--json"]].concat());
        let error = &json(&outcome)["error"];
        assert_eq!(error["code"], code);
        assert_eq!(error["context"]["measurement"]["result_saved"], true);
    }
}

#[test]
fn write_failure_ends_the_measurement_and_shows_its_unsaved_result() {
    let bench = Bench::new(&[MEASUREMENT, &lines(900, 120_000, r"RPM:0.0;G:0.0\r\n")].concat());
    let arguments = [
        "record",
        &bench.port,
        &bench.file,
        "--arm",
        "0.5",
        "--gear",
        "6",
    ];
    let program = start(&[&arguments[..], &LONGEST].concat());
    bench.wait_until_saved(LAST_SAMPLE);
    // The database cannot create its journal in place of a directory.
    let journal = format!("{}-journal", bench.file);
    wait_until("the journal was always in use", || {
        fs::create_dir(&journal).is_ok()
    });
    let outcome = program.finish();
    assert_eq!(outcome.code, Some(3), "{}", outcome.stderr);
    assert!(outcome.stderr.contains("błąd zapisu ("));
    let text = outcome.stdout;
    assert!(text.contains("Pomiar: przerwany, błąd zapisu\n"), "{text}");
    let expected = format!("{RESULT}  Uwaga: wynik niezapisany\n");
    assert!(text.ends_with(&expected), "{text}");

    fs::remove_dir(&journal).unwrap();
    assert_replayed(&bench.file, "przerwany, przyczyna nieznana", "brak w pliku");
}

#[test]
fn killed_measurement_keeps_its_bytes_without_a_result() {
    let bench = Bench::new(MEASUREMENT);
    let arguments = [
        "record",
        &bench.port,
        &bench.file,
        "--arm",
        "0.5",
        "--gear",
        "6",
    ];
    let program = start(&[&arguments[..], &LONGEST].concat());
    bench.wait_until_saved(LAST_SAMPLE);
    drop(program);
    let copy = bench.directory.file("kopia.krt");
    let copy = copy.to_str().unwrap();
    let recovered = run(&["recover", &bench.file, copy]);
    assert_eq!(recovered.code, Some(0), "{}", recovered.stderr);
    assert_replayed(copy, "przerwany, przyczyna nieznana", "brak w pliku");
}

#[test]
fn wrong_arm_is_reported_before_connecting() {
    let bench = Bench::new(MEASUREMENT);
    for arm in ["0", "-0.5", "0,5", "nan", "inf", "pół", ""] {
        let outcome = bench.record(&["--duration", "1", "--arm", arm, "--json"]);
        assert_eq!(outcome.code, Some(2), "{arm}");
        let error = &json(&outcome)["error"];
        assert_eq!(error["code"], "invalid_arguments");
        assert_eq!(error["context"]["argument"], "--arm <METRY>");
        assert!(!bench.was_connected() && !Path::new(&bench.file).exists());
    }
}

/// A power without a gear would be about 13 times too high.
#[test]
fn measurement_needs_both_the_arm_and_the_gear_before_connecting() {
    let bench = Bench::new(MEASUREMENT);
    for (options, argument) in [
        (&["--arm", "0.60"][..], "--gear"),
        (&["--gear", "6"], "--arm"),
        (&["--ratio", "13.2"], "--arm"),
        (&["--gear", "6", "--chain", "15/52"], "--arm"),
        (&["--arm", "0.60", "--gear", "7"], "--gear <BIEG>"),
        (
            &["--arm", "0.60", "--gear", "6", "--chain", "4/52"],
            "--chain <ZĘBY>",
        ),
    ] {
        let outcome = bench.record(&[&["--duration", "1", "--json"], options].concat());
        assert_eq!(outcome.code, Some(2), "{options:?}");
        let error = &json(&outcome)["error"];
        assert_eq!(error["code"], "invalid_arguments");
        assert_eq!(error["context"]["argument"], argument, "{options:?}");
        assert!(!bench.was_connected() && !Path::new(&bench.file).exists());
    }
}

#[test]
fn chain_and_ratio_of_the_measurement_are_recorded() {
    for (options, title) in [
        (
            &["--gear", "6", "--chain", "15/52"][..],
            "6. bieg, łańcuch 15/52, przełożenie 12,671",
        ),
        (&["--ratio", "13.2"], "przełożenie 13,2"),
    ] {
        let bench = Bench::new(MEASUREMENT);
        let options = [&["--arm", "0.5"], options].concat();
        let outcome = bench.record_until_saved(LAST_SAMPLE, &options);
        let expected = format!("  Napęd: {title}\n");
        assert!(outcome.stdout.contains(&expected), "{}", outcome.stdout);
        let replayed = run(&["replay", &bench.file]).stdout;
        assert!(replayed.contains(&expected), "{replayed}");
        assert!(replayed.contains("Wynik pierwotny: zgodny"), "{replayed}");
    }
}

#[test]
fn probe_reports_the_format_without_sending() {
    let bench = Bench::new(&lines(300, 6000, RPM_G));
    let outcome = run(&["probe", &bench.port]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let expected = "Format RPM/G, rozpoznane linie: ";
    assert!(outcome.stdout.starts_with(expected), "{}", outcome.stdout);
    // The times have tests with a simulated clock.
    assert!(outcome.stdout.contains(", błędne: 0, pierwsza po "));
    assert!(outcome.stdout.trim_end().ends_with(" s"));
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

/// Records and replays a whole saved output of the sketch. Its first line has
/// the counts of raw data: edges, lost edges, load readings and zeros.
fn check_raw_data(saved: &str) {
    let (counts, stream) = saved.split_once('\n').unwrap();
    let counts = counts.split_whitespace().skip(1).step_by(2);
    let [edges, lost_edges, loads, zeros] = counts
        .map(|count| count.parse::<u64>().unwrap())
        .collect::<Vec<_>>()[..]
    else {
        panic!("wrong counts");
    };
    let script = stream.lines().fold(String::new(), |mut script, line| {
        let (at_us, line) = line.split_once(' ').unwrap();
        let at = at_us.parse::<u64>().unwrap() / 1000;
        writeln!(script, r"{at} data {line}\r\n").unwrap();
        script
    });
    let bench = Bench::new(&script);
    let last_line = stream.lines().last().unwrap().split_once(' ').unwrap().1;
    let outcome = bench.record_until_saved(
        last_line.as_bytes(),
        &["--arm", "0.60", "--gear", "6", "--json"],
    );
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let expected = serde_json::json!({
        "edges": edges,
        "lost_edges": lost_edges,
        "load_readings": loads,
        "lost_load_readings": 0,
        "zeros": zeros,
        "damaged_lines": 0,
    });
    let recording = &json(&outcome)["recording"];
    assert_eq!(recording["raw_data"], expected);
    assert_eq!(recording["invalid_lines"], 0);
    assert_eq!(recording["measurement"]["arm_m"], 0.6);
    assert!(recording["measurement"]["sample_count"].as_u64().unwrap() > 5);

    let replayed = json(&run(&["replay", &bench.file, "--json", "--details"]));
    assert_eq!(replayed["session"]["raw_data"], expected);
    assert_eq!(replayed["session"]["stream"]["invalid_lines"], 0);
    assert_eq!(replayed["measurements"][0]["original"]["matches"], true);
    let lines = replayed["lines"].as_array().unwrap();
    let count = |kind: &str| lines.iter().filter(|line| line["kind"] == kind).count() as u64;
    assert_eq!((count("raw_load"), count("raw_zero")), (loads, zeros));
    let summary = format!(
        "  Surowe dane: zbocza {edges} (utracone {lost_edges}), odczyty wagi {loads} (utracone 0), tary {zeros}, uszkodzone linie 0\n"
    );
    let text = run(&["replay", &bench.file, "--details"]).stdout;
    assert!(text.contains(&summary), "{text}");
    assert!(
        text.contains("surowe zbocza od numeru 0, liczba "),
        "{text}"
    );
}

#[test]
fn raw_data_of_the_sketch_at_full_speed_is_complete() {
    check_raw_data(include_str!(
        "../../../../tests/firmware/raw_full_speed.txt"
    ));
}

#[test]
fn raw_data_lost_on_the_board_is_counted() {
    check_raw_data(include_str!("../../../../tests/firmware/raw_overflow.txt"));
}

#[test]
fn probe_counts_raw_data_apart_from_other_lines() {
    let frame = r"RPM:0.0;G:0.0;MS:200;SEQ:1;STATE:OK\r\n";
    let raw = r"100 data W01C207BFB120 -182344*BE\r\nP0A3F-07BFA480*00\r\n";
    let bench = Bench::new(&format!("{raw}\n{}", lines(200, 6000, frame)));
    let outcome = run(&["probe", &bench.port]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
    let summary = "Surowe dane: zbocza 0 (utracone 0), odczyty wagi 1 (utracone 0), tary 0, uszkodzone linie 1";
    assert!(outcome.stdout.contains(summary), "{}", outcome.stdout);
    assert!(
        outcome.stdout.contains(", błędne: 1, "),
        "{}",
        outcome.stdout
    );
}
