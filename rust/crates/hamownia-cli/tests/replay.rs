//! The `replay` command run as a separate process.
#![cfg(test)]

#[path = "../../hamownia-infrastructure/tests/common/mod.rs"]
mod common;
#[path = "../../hamownia-infrastructure/tests/scenarios/mod.rs"]
mod scenarios;

use common::TestDirectory;
use hamownia_core::{
    ALGORITHM_VERSION, Chain, DeviceCommand, Drivetrain, Gear, GearRatio, Meters, Rejection, Rpm,
};
use hamownia_infrastructure::session_file::{
    ApplicationInfo, Entry, MeasurementResult, PortInfo, Record, Request, SessionId, SessionInfo,
    SessionWriter, StartSettings, UsbId,
};
use scenarios::Scenario;
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime};

struct Outcome {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Outcome {
    fn json(&self) -> Value {
        assert_eq!(self.stderr, "");
        serde_json::from_str(&self.stdout).unwrap()
    }
}

fn run<A: AsRef<OsStr>>(arguments: impl IntoIterator<Item = A>) -> Outcome {
    let output = Command::new(env!("CARGO_BIN_EXE_hamownia-cli"))
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    Outcome {
        code: output.status.code(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// Replays the file and checks that it is the only one and stays the same.
fn replay(file: &Path, options: &[&str]) -> Outcome {
    let before = fs::read(file).unwrap();
    let files = || fs::read_dir(file.parent().unwrap()).unwrap().count();
    let count = files();
    let mut arguments = vec![OsStr::new("replay"), file.as_os_str()];
    arguments.extend(options.iter().map(OsStr::new));
    let outcome = run(arguments);
    assert_eq!(fs::read(file).unwrap(), before);
    assert_eq!(files(), count);
    outcome
}

fn save(directory: &TestDirectory, scenario: &Scenario) -> PathBuf {
    let path = directory.file(&format!("{} ąę.krt", scenario.name));
    scenario.write(&path).unwrap();
    path
}

fn info() -> SessionInfo {
    let application = ApplicationInfo {
        version: "0.1.0".to_owned(),
        commit: Some("abc1234".to_owned()),
        dirty: Some(true),
        profile: "release".to_owned(),
    };
    let port = PortInfo {
        name: "COM3".to_owned(),
        baud_rate: 115_200,
        dtr: true,
        usb_id: Some(UsbId {
            vendor: 0x2341,
            product: 0x0043,
        }),
    };
    let started_at = SystemTime::UNIX_EPOCH + Duration::from_millis(1_709_251_199_999);
    SessionInfo::new(application, started_at, Some(port))
}

#[test]
fn disturbed_session_succeeds_and_reports_its_quality() {
    let directory = TestDirectory::new();
    let file = save(&directory, &scenarios::disturbed().unwrap());
    let text = replay(&file, &[]);
    assert_eq!((text.code, text.stderr.as_str()), (Some(0), ""));
    for expected in [
        "Zapis: zamknięty, utrata połączenia po 2,600 s",
        "Pomiar 1: przerwany, restart urządzenia",
        "Ramki rozszerzone: 6 (w tym powtórzone 1, sprzeczne 1)",
        "Błędne linie: 1",
        "Niezgodność formatu, linie RPM/G wśród ramek rozszerzonych: 1",
        "Brakujące numery SEQ: 2 (mogą to być te same ramki co linie wyżej, nie sumować)",
        "Odrzucone polecenie: Start po 0,420 s, brak świeżego odczytu (zdarzenie 12)",
        "Napęd: przełożenie 1\n",
        "Maks. moment na silniku: 4,90 N·m przy 3000 RPM, na pompie 4,90 N·m",
        "Maks. moc: 2,09 KM przy 3000 RPM",
        "Bez uwzględnienia strat w napędzie",
        "Pomiar 2: przerwany, utrata połączenia",
        "Ustawienia i decyzje: zgodne z zapisem",
    ] {
        assert!(
            text.stdout.contains(expected),
            "{expected}\n{}",
            text.stdout
        );
    }
    assert!(!text.stdout.contains("Odebrane linie"));

    let outcome = replay(&file, &["--json"]);
    assert_eq!(outcome.code, Some(0));
    let response = outcome.json();
    assert_eq!(response["schema_version"], 3);
    assert_eq!(response["session"]["closed"], true);
    assert_eq!(response["session"]["disconnect_reason"], "connection_lost");
    assert_eq!(
        response["session"]["unfinished_line"],
        json!({ "start": 548, "end": 564 })
    );
    let first = &response["measurements"][0];
    assert_eq!(first["status"], "device_restarted");
    assert_eq!(
        first["stream"],
        json!({
            "frames": 6,
            "repeated_frames": 1,
            "conflicting_frames": 1,
            "invalid_lines": 1,
            "legacy_readings": 0,
            "format_mismatches": 1,
            "missing_sequence_numbers": 2,
        })
    );
    assert_eq!(
        response["session"]["rejected_requests"],
        json!([
            { "event": 7, "at_us": 210_000, "request": "start", "reason": "awaiting_confirmation" },
            { "event": 12, "at_us": 420_000, "request": "start", "reason": "no_fresh_reading" },
            { "event": 23, "at_us": 1_660_000, "request": "tare", "reason": "measurement_active" },
        ])
    );
    assert_eq!(first["max_power"]["rpm"], 3000.0);
    assert_eq!(first["max_power"]["event"], 15);
    assert_eq!(first.get("samples"), None);
    assert_eq!(response.get("lines"), None);
}

#[test]
fn details_add_samples_and_the_assessment_of_every_line() {
    let directory = TestDirectory::new();
    let file = save(&directory, &scenarios::disturbed().unwrap());
    let response = replay(&file, &["--json", "--details"]).json();
    let sample = &response["measurements"][0]["samples"][1];
    assert_eq!(
        (&sample["event"], &sample["elapsed_us"], &sample["load_g"]),
        (&json!(18), &json!(700_000), &json!(-900.0))
    );
    let torque = sample["torque_nm"].as_f64().unwrap();
    assert!((torque - 4.4129925).abs() <= 1e-9);

    let lines = response["lines"].as_array().unwrap();
    let decisions: Vec<_> = lines
        .iter()
        .filter_map(|line| line.get("decision")?.as_str())
        .collect();
    assert_eq!(
        decisions,
        [
            "outside_measurement",
            "outside_measurement",
            "outside_measurement",
            "sampled",
            "sampled",
            "repeated",
            "conflicting",
            "load_unavailable",
            "device_restarted",
            "outside_measurement",
            "sampled",
        ]
    );
    assert_eq!(
        lines[5],
        json!({
            "event": 16,
            "at_us": 1_000_000,
            "bytes": { "start": 168, "end": 213 },
            "kind": "invalid",
            "error": "invalid_encoding",
            "field": null,
        })
    );
    assert_eq!(lines[9]["state"], "stale");
    assert_eq!(lines[9]["load_g"], Value::Null);
    assert_eq!(lines[10]["format_mismatch"], true);

    let text = replay(&file, &["--details"]).stdout;
    for expected in [
        "0,700 s: 3200 RPM, -900 g, 8,83 N, na pompie 4,41 N·m, na silniku 4,41 N·m, 2,01 KM, SEQ 6, zdarzenie 18",
        "Zdarzenie 16, 1,000 s, bajty 168-212: błędna linia, nieprawidłowe znaki od bajtu 6 linii",
        "RPM/G, 3100 RPM, -950 g, niezgodność formatu",
        "Zdarzenie 15, 0,800 s, bajty 124-167: SEQ 3, 3000 RPM, -1000 g, próbka",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
}

#[test]
fn unclosed_session_is_reported_without_guessing() {
    let directory = TestDirectory::new();
    let file = save(&directory, &scenarios::unclosed().unwrap());
    let text = replay(&file, &[]);
    assert_eq!(text.code, Some(0));
    for expected in [
        "Zapis: niezamknięty, ostatnie zdarzenie po 0,700 s",
        "Nie wiadomo, czy dalszych danych brakuje",
        "Pomiar 1: zakończony",
        "Pomiar 2: przerwany, przyczyna nieznana",
        "koniec niezapisany",
    ] {
        assert!(
            text.stdout.contains(expected),
            "{expected}\n{}",
            text.stdout
        );
    }
    let response = replay(&file, &["--json"]).json();
    assert_eq!(response["session"]["closed"], false);
    assert_eq!(response["session"]["disconnect_reason"], Value::Null);
    assert_eq!(response["measurements"][0]["status"], "stopped");
    assert_eq!(response["measurements"][1]["status"], "interrupted");
    assert_eq!(response["measurements"][1]["ended_at_us"], Value::Null);
    assert_eq!(response["measurements"][1]["sample_count"], 2);
}

/// Saves the scenario as if the rules had given another result at that time.
fn save_with_results(
    directory: &TestDirectory,
    scenario: &Scenario,
    entries: &[Entry],
    change: impl FnOnce(&mut Vec<MeasurementResult>),
) -> PathBuf {
    let path = directory.file(&format!("{}.krt", SessionId::new_random()));
    let mut results = scenario.results().to_vec();
    change(&mut results);
    let mut writer = SessionWriter::create(&path, &info()).unwrap();
    writer.append(entries, &results).unwrap();
    path
}

#[test]
fn original_result_is_compared_with_the_replayed_one() {
    let directory = TestDirectory::new();
    let scenario = scenarios::typical().unwrap();
    let same = save(&directory, &scenario);
    let text = replay(&same, &[]).stdout;
    assert!(text.ends_with("  Wynik pierwotny: zgodny\n"), "{text}");
    let response = replay(&same, &["--json"]).json();
    let original = &response["measurements"][0]["original"];
    assert_eq!(original["matches"], true);
    assert_eq!(original["start_event"], 5);
    assert_eq!(original["max_power"]["bytes"]["start"], 126);
    assert_eq!(response["unmatched_results"], json!([]));

    // As if the threshold had been above 300 RPM.
    let file = save_with_results(&directory, &scenario, scenario.entries(), |results| {
        let result = &mut results[0];
        result.samples.remove(0);
        result.skipped.below_threshold = 2;
        result.max_torque = result.max_power;
    });
    let outcome = replay(&file, &[]);
    assert_eq!(outcome.code, Some(0));
    let expected = "  Maks. moc: 2,09 KM przy 3000 RPM
  Bez uwzględnienia strat w napędzie
  Wynik pierwotny: RÓŻNI SIĘ
    Próbki: zapisano 1, odtworzono 2
    Poniżej progu: zapisano 2, odtworzono 1
    Maks. moment: zapisano 4,90 N·m przy 3000 RPM, odtworzono 24,52 N·m przy 300 RPM
    Różne próbki: 1, pierwsza po 0,300 s
";
    assert!(outcome.stdout.ends_with(expected), "{}", outcome.stdout);
    let response = replay(&file, &["--json"]).json();
    let original = &response["measurements"][0]["original"];
    assert_eq!(original["matches"], false);
    assert_eq!(original["sample_count"], 1);
    assert_eq!(original["differing_samples"], 1);
    assert_eq!(original["skipped"]["below_threshold"], 2);

    // A difference hidden by rounding is still visible.
    let file = save_with_results(&directory, &scenario, scenario.entries(), |results| {
        let maximum = results[0].samples.last_mut().unwrap();
        maximum.power = 2.0941;
        results[0].max_power = Some(*maximum);
    });
    let text = replay(&file, &[]).stdout;
    let expected = "Maks. moc: zapisano 2,0941 KM przy 3000 RPM, odtworzono 2,0943938";
    assert!(text.contains(expected), "{text}");
    let file = save_with_results(&directory, &scenario, scenario.entries(), |results| {
        results[0].ended_at = Some(Duration::from_micros(900_300));
        let mut maximum = results[0].max_torque.unwrap();
        maximum.source.start += 1;
        results[0].samples[0] = maximum;
        results[0].max_torque = Some(maximum);
    });
    let text = replay(&file, &[]).stdout;
    for expected in [
        "    Koniec: zapisano 0,9003 s, odtworzono 0,9 s\n",
        "przy 300 RPM, bajty 83-126, odtworzono",
    ] {
        assert!(text.contains(expected), "{text}");
    }
}

#[test]
fn missing_and_unmatched_results_are_named() {
    let directory = TestDirectory::new();
    let scenario = scenarios::unclosed().unwrap();
    let file = save(&directory, &scenario);
    let text = replay(&file, &[]).stdout;
    let (first, second) = text.split_once("Pomiar 2").unwrap();
    assert!(first.contains("Wynik pierwotny: zgodny"), "{text}");
    assert!(second.contains("Wynik pierwotny: brak w pliku"), "{text}");
    let response = replay(&file, &["--json"]).json();
    assert_eq!(response["measurements"][1]["original"], Value::Null);

    // Without the ready frame the current rules reject the first Start.
    let mut entries = scenario.entries().to_vec();
    entries[2].record = Record::BytesReceived(b"\n".to_vec());
    let file = save_with_results(&directory, &scenario, &entries, |_| {});
    let text = replay(&file, &[]).stdout;
    let expected = "Zapisany wynik bez odpowiednika w odtworzeniu, Start w zdarzeniu 5: zakończony
  Próbki: 1
  Napęd: przełożenie 1
  Maks. moment na silniku: 4,90 N·m przy 3000 RPM
  Maks. moc: 2,09 KM przy 3000 RPM
";
    assert!(text.ends_with(expected), "{text}");
    let response = replay(&file, &["--json"]).json();
    let unmatched = &response["unmatched_results"][0];
    assert_eq!(unmatched["start_event"], 5);
    assert_eq!(unmatched["matches"], Value::Null);
    let text = replay(&file, &["--gear", "6"]).stdout;
    let expected = "

Nie przeliczono zapisanych wyników bez odpowiednika w odtworzeniu
Przeliczono dla 6. biegu";
    assert!(text.contains(expected), "{text}");
}

#[test]
fn unmatched_result_in_json_has_the_gear_of_its_start() {
    let directory = TestDirectory::new();
    let scenario = scenarios::geared().unwrap();
    let whole = replay(&save(&directory, &scenario), &["--json"]).json();
    // Without the ready frame the current rules reject the first Start.
    let mut entries = scenario.entries().to_vec();
    entries[3].record = Record::BytesReceived(b"\n".to_vec());
    let file = save_with_results(&directory, &scenario, &entries, |_| {});
    let response = replay(&file, &["--json"]).json();
    let [unmatched] = &response["unmatched_results"].as_array().unwrap()[..] else {
        panic!("{response}");
    };
    let measurement = &whole["measurements"][0];
    assert_eq!(unmatched["gear"], 6);
    for field in ["gear", "chain", "gear_ratio", "status", "sample_count"] {
        assert_eq!(unmatched[field], measurement[field], "{field}");
    }
    let power = |report: &Value| report["max_power"]["power_km"].clone();
    assert_eq!(power(unmatched), power(measurement));

    // The same in a file that knows no gears.
    let mut content = fs::read(schema_2()).unwrap();
    for ready in ["MS:1000;SEQ:10;STATE:OK", "MS:1200;SEQ:11;STATE:OK"] {
        let found = |bytes: &[u8]| bytes == ready.as_bytes();
        let start = content.windows(ready.len()).position(found).unwrap();
        content[start..start + 2].copy_from_slice(b"XX");
    }
    let file = directory.file("old.krt");
    fs::write(&file, content).unwrap();
    let response = replay(&file, &["--json"]).json();
    let unmatched = &response["unmatched_results"][0];
    assert_eq!(unmatched["max_power"]["power_km"], 37.699088773403574);
    for field in ["gear", "chain", "gear_ratio"] {
        assert_eq!(unmatched.get(field), Some(&Value::Null), "{field}");
    }
}

/// Recorded at 0.6 m with negative and positive loads.
fn schema_2() -> &'static Path {
    Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../hamownia-infrastructure/tests/files/schema-2.krt"
    ))
}

#[test]
fn gear_gives_the_torque_and_power_on_the_engine() {
    let checked = "  Maks. moment na pompie: 44,13 N·m przy 3000 RPM
  Moc: nieznana bez biegu, zapisano 37,70 KM przy 9000 RPM
  Wynik pierwotny: zgodny
";
    let plain = replay(schema_2(), &[]).stdout;
    assert!(plain.ends_with(checked), "{plain}");
    let response = replay(schema_2(), &["--json"]).json();
    assert_eq!(response.get("recalculated"), None);

    for (options, title, torque, power) in [
        (
            &["--gear", "6"][..],
            "6. biegu, łańcuch 14/52, przełożenie 13,576",
            "3,25",
            "2,78",
        ),
        (
            &["--gear", "5"],
            "5. biegu, łańcuch 14/52, przełożenie 15,328",
            "2,88",
            "2,46",
        ),
        (
            &["--chain", "15/52", "--gear", "6"],
            "6. biegu, łańcuch 15/52, przełożenie 12,671",
            "3,48",
            "2,98",
        ),
        (&["--ratio", "13.2"], "przełożenia 13,2", "3,34", "2,86"),
    ] {
        let text = replay(schema_2(), options).stdout;
        let expected = format!(
            "
Przeliczono dla {title}. Plik bez zmian
  Bez uwzględnienia strat w napędzie
  Pomiar 1
    Maks. moment na silniku: {torque} N·m przy 3000 RPM, na pompie 44,13 N·m
    Maks. moc: {power} KM przy 9000 RPM
"
        );
        assert_eq!(text, format!("{plain}{expected}"));
    }

    let details = replay(schema_2(), &["--gear", "6", "--details"]).stdout;
    for expected in [
        "0,401 s: 9000 RPM, -5000 g, 49,03 N, na pompie 29,42 N·m, SEQ 13",
        "0,401 s: 9000 RPM, 2,17 N·m, 2,78 KM, SEQ 13\n",
        "0,601 s: 12000 RPM, 1,08 N·m, 1,85 KM, SEQ 14\n",
    ] {
        assert!(details.contains(expected), "{expected}\n{details}");
    }
}

#[test]
fn recalculated_json_keeps_the_recorded_values_apart() {
    let options = ["--json", "--details", "--gear", "6"];
    let response = replay(schema_2(), &options).json();
    assert_eq!(response["schema_version"], 3);
    let recalculated = &response["recalculated"];
    assert_eq!(recalculated["gear"], 6);
    assert_eq!(
        recalculated["chain"],
        json!({ "engine_teeth": 14, "pump_teeth": 52 })
    );
    let close = |value: &Value, expected: f64| {
        let value = value.as_f64().unwrap();
        assert!((value - expected).abs() < 1e-6, "{value} != {expected}");
    };
    close(&recalculated["gear_ratio"], 13.575606);
    let measurement = &recalculated["measurements"][0];
    assert_eq!(measurement["number"], 1);
    assert_eq!(measurement["samples"].as_array().unwrap().len(), 3);
    assert_eq!(measurement["max_torque"], measurement["samples"][0]);
    let maximum = &measurement["max_power"];
    assert_eq!(maximum["load_g"], -5000.0);
    close(&maximum["torque_nm"], 2.167119);
    close(&maximum["pump_torque_nm"], 29.41995);
    close(&maximum["power_km"], 2.776973);
    // The meaning of the earlier fields stays.
    let maximum = &response["measurements"][0]["max_power"];
    close(&maximum["torque_nm"], 29.41995);
    close(&maximum["power_km"], 37.699089);

    let response = replay(schema_2(), &["--json", "--ratio", "13.2"]).json();
    let recalculated = &response["recalculated"];
    assert_eq!(recalculated["gear"], Value::Null);
    assert_eq!(recalculated["chain"], Value::Null);
    assert_eq!(recalculated["gear_ratio"], 13.2);
    assert_eq!(recalculated["measurements"][0].get("samples"), None);
}

#[test]
fn recalculation_explains_missing_samples_and_many_measurements() {
    let directory = TestDirectory::new();
    let file = save(&directory, &scenarios::legacy().unwrap());
    let text = replay(&file, &["--gear", "6"]).stdout;
    let expected = "\n\nNic nie przeliczono: nagranie nie zawiera pomiaru\n";
    assert!(text.ends_with(expected), "{text}");
    let response = replay(&file, &["--gear", "6", "--json"]).json();
    assert_eq!(response["recalculated"]["measurements"], json!([]));

    let file = save(&directory, &scenarios::disturbed().unwrap());
    let text = replay(&file, &["--gear", "6"]).stdout;
    for expected in [
        "  To samo przełożenie dla wszystkich pomiarów: 2\n",
        "  Pomiar 1, w pliku: przełożenie 1\n    Maks. moment na silniku: 0,36 N·m",
        "  Pomiar 2",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }

    let mut run = Scenario::with_arm("empty", 0.5).unwrap();
    run.receive(100, b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n");
    run.start(200);
    run.receive(300, b"RPM:299.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    run.request(400, Request::Stop);
    let text = replay(&save(&directory, &run), &["--gear", "6"]).stdout;
    let expected =
        "  Pomiar 1, w pliku: przełożenie 1: brak próbek, więc nie ma czego przeliczyć\n";
    assert!(text.ends_with(expected), "{text}");

    let outcome = replay(schema_2(), &["--ratio", "1e-320", "--json"]);
    assert_eq!(outcome.code, Some(2));
    assert_eq!(outcome.json()["error"]["context"]["argument"], "--ratio");
}

#[test]
fn every_scenario_succeeds_even_without_measurements() {
    let directory = TestDirectory::new();
    for scenario in scenarios::all().unwrap() {
        let outcome = replay(&save(&directory, &scenario), &["--json"]);
        assert_eq!(outcome.code, Some(0), "{}", scenario.name);
        let response = outcome.json();
        let measurements = response["measurements"].as_array().unwrap();
        assert_eq!(measurements.len(), scenario.live().measurements().len());
    }
}

#[test]
fn legacy_session_shows_usual_readings_and_the_rejected_start() {
    let directory = TestDirectory::new();
    let mut entries = scenarios::legacy().unwrap().entries().to_vec();
    let ended = entries.pop().unwrap();
    let rejected = |request, rejection| Entry {
        at: Duration::from_millis(350),
        record: Record::Requested {
            request,
            rejection: Some(rejection),
        },
    };
    // The recorded decision is shown even if the current rules differ.
    let arm = Request::SetArm(Meters::new(0.6).unwrap());
    entries.push(rejected(arm, Rejection::MeasurementActive));
    let fifth_gear = Drivetrain::from_gear(Gear::new(5).unwrap(), Chain::default());
    let gear = Request::SetDrivetrain(fifth_gear);
    entries.push(rejected(gear, Rejection::MeasurementActive));
    entries.push(ended);
    let file = directory.file("session.krt");
    let mut writer = SessionWriter::create(&file, &info()).unwrap();
    writer.append(&entries, &[]).unwrap();
    drop(writer);

    let response = replay(&file, &["--json", "--details"]).json();
    let session = &response["session"];
    assert_eq!(session["stream"]["legacy_readings"], 3);
    assert_eq!(session["stream"]["format_mismatches"], 0);
    assert_eq!(response["lines"][0]["format_mismatch"], false);
    assert_eq!(
        session["rejected_requests"],
        json!([
            { "event": 5, "at_us": 200_000, "request": "start", "reason": "no_fresh_reading" },
            { "event": 7, "at_us": 350_000, "request": "set_arm", "arm_m": 0.6, "reason": "measurement_active" },
            {
                "event": 8, "at_us": 350_000, "request": "set_drivetrain", "gear": 5,
                "chain": { "engine_teeth": 14, "pump_teeth": 52 }, "gear_ratio": fifth_gear.ratio().value(),
                "reason": "measurement_active",
            },
        ])
    );
    let text = replay(&file, &["--details"]).stdout;
    for expected in [
        "  Odczyty RPM/G: 3\n",
        "  Brakujące numery SEQ: 0\n",
        "Odrzucone polecenie: Start po 0,200 s, brak świeżego odczytu (zdarzenie 5)",
        "Odrzucone polecenie: ramię 0,6 m po 0,350 s, trwa pomiar (zdarzenie 7)",
        "Odrzucone polecenie: 5. bieg, łańcuch 14/52, przełożenie 15,328 po 0,350 s, trwa",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    assert!(!text.contains("iezgodność formatu"), "{text}");
}

#[test]
fn every_difference_from_the_record_is_shown() {
    let mut entries = scenarios::typical().unwrap().entries().to_vec();
    let ended = entries.pop().unwrap();
    let tare = Record::Requested {
        request: Request::Tare,
        rejection: None,
    };
    let reset_sent = Record::CommandSent {
        command: DeviceCommand::ResetRpm,
        succeeded: true,
    };
    entries.extend([tare, reset_sent].map(|record| Entry {
        at: Duration::from_millis(960),
        record,
    }));
    entries.push(ended);
    let Record::Requested { request, rejection } = &mut entries[3].record else {
        panic!("expected the Start request");
    };
    *request = Request::Start(StartSettings {
        arm: Some(Meters::new(0.7).unwrap()),
        drivetrain: Some(Drivetrain::from_ratio(GearRatio::new(13.2).unwrap())),
        min_sample_rpm: Rpm::new(250.0).unwrap(),
    });
    *rejection = Some(Rejection::ReadingTooOld);

    let directory = TestDirectory::new();
    let file = directory.file("session.krt");
    let mut info = info();
    info.algorithm_version = 9;
    let mut writer = SessionWriter::create(&file, &info).unwrap();
    writer.append(&entries, &[]).unwrap();
    drop(writer);

    let outcome = replay(&file, &["--json"]);
    assert_eq!(outcome.code, Some(0));
    let response = outcome.json();
    assert_eq!(response["session"]["id"], info.id.to_string());
    assert_eq!(response["session"]["application_commit"], "abc1234");
    assert_eq!(response["session"]["application_dirty"], true);
    assert_eq!(
        response["session"]["started_at_unix_ms"],
        1_709_251_199_999_u64
    );
    assert_eq!(
        response["session"]["port"],
        json!({ "name": "COM3", "baud_rate": 115_200, "dtr": true, "usb_id": "2341:0043" })
    );
    let text = replay(&file, &[]).stdout;
    for expected in [
        "  Początek: 2024-02-29 23:59:59 UTC\n",
        "  Port: COM3, 115200 b/s, DTR włączony, USB 2341:0043\n",
        "commit abc1234 ze zmianami lokalnymi, profil release, algorytm 9\n",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    let ratio = |value: f64| json!({ "gear": null, "chain": null, "gear_ratio": value });
    let difference = |kind: &str, event: Value, recorded: Value, replayed: Value| json!({ "kind": kind, "event": event, "recorded": recorded, "replayed": replayed });
    assert_eq!(
        response["replay"]["mismatches"],
        json!([
            difference(
                "algorithm_version",
                json!(null),
                json!(9),
                json!(ALGORITHM_VERSION)
            ),
            difference("start_arm_m", json!(5), json!(0.7), json!(0.5)),
            difference("start_drivetrain", json!(5), ratio(13.2), ratio(1.0)),
            difference("start_threshold_rpm", json!(5), json!(250.0), json!(300.0)),
            difference(
                "decision",
                json!(5),
                json!("reading_too_old"),
                json!("accepted")
            ),
            difference(
                "unexpected_send",
                json!(13),
                json!("reset_rpm"),
                json!(null)
            ),
            difference("missing_send_result", json!(12), json!(null), json!("tare")),
        ])
    );
    // The arm set earlier applies, not the one recorded with Start.
    assert_eq!(response["measurements"][0]["arm_m"], 0.5);

    let text = replay(&file, &[]).stdout;
    for expected in [
        "NIEZGODNE z zapisem",
        "Wersja algorytmu: zapisano 9, odtworzono 2",
        "Zdarzenie 5, ramię przy Starcie: zapisano 0,7 m, odtworzono 0,5 m",
        "Zdarzenie 5, napęd przy Starcie: zapisano przełożenie 13,2, odtworzono przełożenie 1",
        "Zdarzenie 5, próg przy Starcie: zapisano 250 RPM, odtworzono 300 RPM",
        "Zdarzenie 5, polecenie: zapisano odrzucone (odczyt zbyt stary), odtworzono przyjęte",
        "Zdarzenie 13, wysłanie bez żądania: reset RPM",
        "Zdarzenie 12, żądanie bez wyniku wysłania: tara",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
}

#[test]
fn unreadable_files_end_with_code_3_and_a_stable_error_code() {
    let directory = TestDirectory::new();
    let valid = save(&directory, &scenarios::typical().unwrap());

    let newer = directory.file("newer.krt");
    let mut content = fs::read(&valid).unwrap();
    // The SQLite header stores user_version as a big-endian number at byte 60.
    content[60..64].copy_from_slice(&4_u32.to_be_bytes());
    fs::write(&newer, content).unwrap();

    // Without application_id, stored at byte 68, it belongs to another application.
    let foreign = directory.file("foreign.krt");
    let mut content = fs::read(&valid).unwrap();
    content[68..72].fill(0);
    fs::write(&foreign, content).unwrap();

    let other = directory.file("other.krt");
    fs::write(&other, "RPM:3000.0;G:-1000.0\n".repeat(100)).unwrap();

    // A journal with a valid header left by an interrupted transaction.
    let interrupted = directory.file("interrupted.krt");
    fs::copy(&valid, &interrupted).unwrap();
    let journal = directory.file("interrupted.krt-journal");
    let mut header = vec![0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];
    header.resize(512, 0);
    fs::write(&journal, &header).unwrap();

    for (file, code) in [
        (&newer, "unsupported_schema"),
        (&foreign, "not_a_session"),
        (&other, "not_a_session"),
        (&interrupted, "recovery_required"),
    ] {
        let outcome = replay(file, &["--json"]);
        assert_eq!(outcome.code, Some(3), "{code}");
        let response = outcome.json();
        assert_eq!(response["schema_version"], 3);
        assert_eq!(response["error"]["code"], code);
        assert_eq!(response["error"]["context"]["path"], file.to_str().unwrap());
        let text = replay(file, &[]);
        assert_eq!((text.code, text.stdout.as_str()), (Some(3), ""));
        assert!(text.stderr.starts_with("Błąd: "), "{}", text.stderr);
    }
    assert_eq!(fs::read(&journal).unwrap(), header);

    let copy = directory.file("copy.krt");
    let paths = [interrupted.to_str().unwrap(), copy.to_str().unwrap()];
    let outcome = run(["recover", paths[0], paths[1], "--json"]);
    assert_eq!(outcome.code, Some(0));
    let recovery = &outcome.json()["recovery"];
    assert_eq!(recovery["file"], paths[1]);
    assert_eq!(recovery["rolled_back"], true);
    assert_eq!(recovery["closed"], true);
    assert_eq!(fs::read(&journal).unwrap(), header);
    assert_eq!(replay(&copy, &[]).code, Some(0));
    let second = directory.file("second.krt");
    let text = run(["recover", paths[0], second.to_str().unwrap()]);
    assert_eq!((text.code, text.stderr.as_str()), (Some(0), ""));
    assert!(text.stdout.contains("wycofany w kopii"), "{}", text.stdout);
    assert!(text.stdout.trim_end().ends_with(" s"), "{}", text.stdout);
    let content = fs::read(&copy).unwrap();
    let outcome = run(["recover", paths[0], paths[1], "--json"]);
    assert_eq!(outcome.code, Some(3));
    assert_eq!(outcome.json()["error"]["code"], "file_exists");
    assert_eq!(fs::read(&copy).unwrap(), content);
    let outcome = run(["recover", other.to_str().unwrap(), "new.krt", "--json"]);
    assert_eq!(outcome.json()["error"]["code"], "not_a_session");

    let missing = directory.file("missing.krt");
    let missing = missing.to_str().unwrap();
    let outcome = run(["replay", missing, "--json"]);
    assert_eq!(outcome.code, Some(3));
    assert_eq!(outcome.json()["error"]["code"], "file_not_found");
    assert!(!Path::new(missing).exists());
}

#[test]
fn invalid_arguments_end_with_code_2_without_waiting() {
    for (arguments, expected) in [
        (&["replay"][..], "brakuje argumentu <PLIK>"),
        (
            &["replay", "a.krt", "--unknown"],
            "nieznany argument --unknown",
        ),
        (&["replay", "a", "--gear", "0"], "argument --gear <BIEG>"),
        (&["replay", "a", "--gear", "7"], "argument --gear <BIEG>"),
        (&["replay", "a", "--ratio", "0"], "argument --ratio <"),
        (&["replay", "a", "--ratio", "-13"], "argument --ratio <"),
        (
            &["replay", "a", "--gear", "6", "--chain", "4/52"],
            "nieprawidłowy argument --chain <ZĘBY>",
        ),
        (
            &["replay", "a", "--gear", "6", "--chain", "14"],
            "nieprawidłowy argument --chain <ZĘBY>",
        ),
        (
            &["replay", "a", "--chain", "14/52"],
            "brakuje argumentu --gear <BIEG>",
        ),
        (
            &["replay", "a", "--gear", "6", "--ratio", "13.2"],
            "nie można podać razem --gear <BIEG> i --ratio <PRZEŁOŻENIE>",
        ),
        (
            &["replay", "a", "--gear", "6", "--gear", "5"],
            "powtórzony argument --gear <BIEG>.",
        ),
        (&["unknown"], "nieznane polecenie unknown"),
        (&[], "brakuje polecenia"),
    ] {
        let outcome = run(arguments);
        assert_eq!((outcome.code, outcome.stdout.as_str()), (Some(2), ""));
        assert!(outcome.stderr.contains(expected), "{}", outcome.stderr);
    }
    let outcome = run(["replay", "--json"]);
    assert_eq!(outcome.code, Some(2));
    let error = &outcome.json()["error"];
    assert_eq!(error["code"], "invalid_arguments");
    assert_eq!(error["context"]["argument"], "<PLIK>");
}

#[test]
fn file_named_like_an_option_keeps_the_text_format() {
    let outcome = run(["replay", "--", "--json"]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (Some(3), ""));
    assert!(
        outcome.stderr.contains("plik nie istnieje"),
        "{}",
        outcome.stderr
    );
    let outcome = run(["replay", "--unknown", "--", "--json"]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (Some(2), ""));
}

#[test]
fn unwritten_result_is_explained_unless_the_reader_closed_the_pipe() {
    let directory = TestDirectory::new();
    let file = save(&directory, &scenarios::typical().unwrap());
    let replay_into = |stdout: Stdio, options: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_hamownia-cli"));
        command.arg("replay").arg(&file).args(options);
        let output = command.stdout(stdout).output().unwrap();
        (
            output.status.code(),
            String::from_utf8(output.stderr).unwrap(),
        )
    };
    for options in [&[][..], &["--json"]] {
        let (code, stderr) = replay_into(refusing_output(&directory), options);
        assert_eq!(code, Some(1));
        assert!(
            stderr.starts_with("Błąd: nie udało się zapisać wyniku ("),
            "{stderr}"
        );

        let (reader, writer) = io::pipe().unwrap();
        drop(reader);
        assert_eq!(
            replay_into(writer.into(), options),
            (Some(1), String::new())
        );
    }
}

/// An output that rejects every write, like a full disk.
fn refusing_output(directory: &TestDirectory) -> Stdio {
    if cfg!(windows) {
        let path = directory.file("read-only.txt");
        fs::write(&path, "").unwrap();
        File::open(path).unwrap().into()
    } else {
        File::options()
            .write(true)
            .open("/dev/full")
            .unwrap()
            .into()
    }
}

#[test]
fn help_and_version_are_successful_calls() {
    let version = run(["--version"]);
    assert_eq!(version.code, Some(0));
    let expected = concat!(
        "hamownia-cli wersja ",
        env!("CARGO_PKG_VERSION"),
        ", commit "
    );
    assert!(version.stdout.starts_with(expected), "{}", version.stdout);
    let profile = if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    };
    assert!(
        version
            .stdout
            .trim_end()
            .ends_with(&format!(", profil {profile}")),
        "{}",
        version.stdout
    );
    for (arguments, expected) in [
        (&["--help"][..], "replay"),
        (&["replay", "--help"], "--details"),
    ] {
        let help = run(arguments);
        assert_eq!((help.code, help.stderr.as_str()), (Some(0), ""));
        assert!(help.stdout.contains(expected), "{}", help.stdout);
    }
}

/// A session recorded in 6th gear, and once without it.
#[test]
fn recorded_gear_gives_the_same_results_as_a_recalculation() {
    let directory = TestDirectory::new();
    let sixth_gear = Drivetrain::from_gear(Gear::new(6).unwrap(), Chain::default());
    let mut run = Scenario::with_arm("gear", 0.6).unwrap();
    run.request(20, Request::SetDrivetrain(sixth_gear));
    run.receive(100, b"RPM:0.0;G:0.0;MS:1000;SEQ:4;STATE:OK\r\n");
    run.start(200);
    run.receive(300, b"RPM:9000.0;G:-5000.0;MS:1200;SEQ:5;STATE:OK\r\n");
    run.request(400, Request::Stop);
    let file = save(&directory, &run);
    let text = replay(&file, &[]).stdout;
    let expected = "  Napęd: 6. bieg, łańcuch 14/52, przełożenie 13,576
  Próbki: 1 (pominięte: poniżej progu 0, bez świeżego obciążenia 0, błąd obliczeń 0)
  Maks. moment na silniku: 2,17 N·m przy 9000 RPM, na pompie 29,42 N·m
  Maks. moc: 2,78 KM przy 9000 RPM
  Bez uwzględnienia strat w napędzie
  Wynik pierwotny: zgodny
";
    assert!(text.replace("\n  Ramki rozszerzone: 1 (w tym powtórzone 0, sprzeczne 0)\n  Błędne linie: 0\n  Brakujące numery SEQ: 0\n  Próbki", "\n  Próbki").ends_with(expected), "{text}");

    // The gear given by mistake can be corrected without changing the file.
    let text = replay(&file, &["--gear", "5"]).stdout;
    for expected in [
        "Przeliczono dla 5. biegu, łańcuch 14/52, przełożenie 15,328. Plik bez zmian\n",
        "  Pomiar 1, w pliku: 6. bieg, łańcuch 14/52, przełożenie 13,576\n",
        "    Maks. moc: 2,46 KM przy 9000 RPM\n",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }

    let options = ["--json", "--details", "--gear", "6"];
    let response = replay(&file, &options).json();
    let measurement = &response["measurements"][0];
    assert_eq!(measurement["gear"], 6);
    assert_eq!(
        measurement["chain"],
        json!({ "engine_teeth": 14, "pump_teeth": 52 })
    );
    assert_eq!(measurement["gear_ratio"], sixth_gear.ratio().value());
    let sample = &measurement["samples"][0];
    let recalculated = &response["recalculated"]["measurements"][0]["samples"][0];
    for field in ["torque_nm", "pump_torque_nm", "power_km"] {
        assert_eq!(sample[field], recalculated[field], "{field}");
    }
    let old = replay(schema_2(), &options).json();
    let old_measurement = &old["measurements"][0];
    assert_eq!(old_measurement["gear_ratio"], Value::Null);
    assert_eq!(old_measurement["gear"], Value::Null);
    // The same reading in the file without a gear.
    let old_sample = &old["recalculated"]["measurements"][0]["samples"][1];
    for field in ["torque_nm", "pump_torque_nm", "power_km"] {
        assert_eq!(sample[field], old_sample[field], "{field}");
    }
}
