use crate::drivetrain;
use crate::recalculation::Recalculation;
use hamownia_core::{
    DeviceCommand, DisconnectReason, Drivetrain, FrameDecision, LoadStatus, Measurement,
    MeasurementError, MeasurementStatus, Rejection, Sample, StreamCounts,
};
use hamownia_infrastructure::arduino_protocol::{Field, FrameError, Message};
use hamownia_infrastructure::raw_stream::{RawCounts, RawLine};
use hamownia_infrastructure::replay::{Mismatch, Replay, ReplayedLine};
use hamownia_infrastructure::session_file::{
    ApplicationInfo, MeasurementResult, Record, RecordedSession, Request, ResultSample,
};
use std::fmt::{self, Write};
use std::time::Duration;

pub fn render(
    recorded: &RecordedSession,
    replay: &Replay,
    recalculation: Option<&Recalculation>,
    details: bool,
) -> Result<String, fmt::Error> {
    let mut out = String::new();
    write_session(&mut out, recorded, replay)?;
    for (measurement, replayed) in replay.results() {
        let original = recorded.result_of(&replayed);
        write_measurement(&mut out, measurement, original, replay, details)?;
        write_comparison(&mut out, original, &replayed)?;
    }
    for original in replay.unmatched_results(recorded) {
        write_unmatched(&mut out, recorded, original)?;
    }
    if let Some(recalculation) = recalculation {
        recalculation.write_text(&mut out, details)?;
    }
    if details {
        writeln!(out, "\nOdebrane linie")?;
        for line in replay.lines() {
            write_line(&mut out, line, replay)?;
        }
    }
    Ok(out)
}

fn write_session(out: &mut String, recorded: &RecordedSession, replay: &Replay) -> fmt::Result {
    let info = &recorded.info;
    let session = replay.session();
    let last_at = recorded.entries.last().map(|entry| entry.at);
    let last_at = seconds(last_at.unwrap_or_default());
    writeln!(out, "Sesja {}", info.id)?;
    writeln!(
        out,
        "  Początek: {} UTC",
        utc_date_time(info.started_at_unix_ms)
    )?;
    if let Some(port) = &info.port {
        write!(out, "  Port: {}, {} b/s", port.name, port.baud_rate)?;
        write!(
            out,
            ", DTR {}",
            if port.dtr {
                "włączony"
            } else {
                "wyłączony"
            }
        )?;
        match port.usb_id {
            Some(id) => writeln!(out, ", USB {id}")?,
            None => writeln!(out)?,
        }
    }
    writeln!(
        out,
        "  Zapisana przez: {}, algorytm {}",
        describe_build(&info.application),
        info.algorithm_version
    )?;
    match session.disconnect_reason() {
        Some(DisconnectReason::Requested) => {
            writeln!(out, "  Zapis: zamknięty, rozłączenie po {last_at} s")?;
        }
        Some(DisconnectReason::ConnectionLost) => {
            writeln!(out, "  Zapis: zamknięty, utrata połączenia po {last_at} s")?;
        }
        None => {
            writeln!(
                out,
                "  Zapis: niezamknięty, ostatnie zdarzenie po {last_at} s"
            )?;
            writeln!(
                out,
                "  Uwaga: brak zapisanego końca sesji. Nie wiadomo, czy dalszych danych brakuje."
            )?;
        }
    }
    write_counts(out, session.counts(), replay)?;
    let raw = replay.raw_counts();
    if !raw.is_empty() {
        writeln!(out, "  Surowe dane: {}", describe_raw_data(&raw))?;
    }
    if let Some(range) = replay.unfinished_line() {
        writeln!(out, "  Niedokończona linia: {} B", range.end - range.start)?;
    }
    writeln!(out, "  Liczba pomiarów: {}", session.measurements().len())?;

    write_rejected_requests(out, recorded)?;

    if replay.mismatches().is_empty() {
        writeln!(out, "  Ustawienia i decyzje: zgodne z zapisem")?;
    } else {
        writeln!(
            out,
            "  Ustawienia i decyzje: NIEZGODNE z zapisem. Wyniki według algorytmu {} i odtworzonych ustawień",
            replay.algorithm()
        )?;
        for mismatch in replay.mismatches() {
            write_mismatch(out, mismatch)?;
        }
    }
    Ok(())
}

/// Shows the decisions made during the recording. Different current decisions
/// are listed as mismatches.
fn write_rejected_requests(out: &mut String, recorded: &RecordedSession) -> fmt::Result {
    for (entry, number) in recorded.entries.iter().zip(1..) {
        let Record::Requested {
            request,
            rejection: Some(rejection),
        } = &entry.record
        else {
            continue;
        };
        let request = match request {
            Request::SetArm(arm) => format!("ramię {} m", decimal(arm.value())),
            Request::SetDrivetrain(new) => drivetrain::describe(*new),
            Request::Start(_) => "Start".to_owned(),
            Request::Stop => "Stop".to_owned(),
            Request::Tare => "tara".to_owned(),
            Request::ResetRpm => "reset RPM".to_owned(),
        };
        writeln!(
            out,
            "  Odrzucone polecenie: {request} po {} s, {} (zdarzenie {number})",
            seconds(entry.at),
            describe_rejection(*rejection)
        )?;
    }
    Ok(())
}

fn write_mismatch(out: &mut String, mismatch: &Mismatch) -> fmt::Result {
    match *mismatch {
        Mismatch::AlgorithmVersion { recorded, current } => writeln!(
            out,
            "    Wersja algorytmu: zapisano {recorded}, odtworzono {current}"
        ),
        Mismatch::Decision {
            entry,
            recorded,
            replayed,
        } => {
            let label = |decision: Option<Rejection>| match decision {
                None => "przyjęte".to_owned(),
                Some(rejection) => format!("odrzucone ({})", describe_rejection(rejection)),
            };
            writeln!(
                out,
                "    Zdarzenie {entry}, polecenie: zapisano {}, odtworzono {}",
                label(recorded),
                label(replayed)
            )
        }
        Mismatch::StartArm {
            entry,
            recorded,
            replayed,
        } => {
            let label = |arm: Option<hamownia_core::Meters>| {
                arm.map_or("brak".to_owned(), |arm| {
                    format!("{} m", decimal(arm.value()))
                })
            };
            writeln!(
                out,
                "    Zdarzenie {entry}, ramię przy Starcie: zapisano {}, odtworzono {}",
                label(recorded),
                label(replayed)
            )
        }
        Mismatch::StartDrivetrain {
            entry,
            recorded,
            replayed,
        } => {
            let label = |drivetrain: Option<Drivetrain>| {
                drivetrain.map_or("brak".to_owned(), drivetrain::describe)
            };
            writeln!(
                out,
                "    Zdarzenie {entry}, napęd przy Starcie: zapisano {}, odtworzono {}",
                label(recorded),
                label(replayed)
            )
        }
        Mismatch::StartThreshold {
            entry,
            recorded,
            current,
        } => writeln!(
            out,
            "    Zdarzenie {entry}, próg przy Starcie: zapisano {} RPM, odtworzono {} RPM",
            decimal(recorded.value()),
            decimal(current.value())
        ),
        Mismatch::UnexpectedSend { entry, command } => writeln!(
            out,
            "    Zdarzenie {entry}, wysłanie bez żądania: {}",
            describe_command(command)
        ),
        Mismatch::MissingSendResult { entry, command } => writeln!(
            out,
            "    Zdarzenie {entry}, żądanie bez wyniku wysłania: {}",
            describe_command(command)
        ),
    }
}

fn write_measurement(
    out: &mut String,
    measurement: &Measurement,
    original: Option<&MeasurementResult>,
    replay: &Replay,
    details: bool,
) -> fmt::Result {
    let status = describe_status(measurement.status());
    writeln!(out, "\nPomiar {}: {status}", measurement.number())?;
    let end = match measurement.ended_at() {
        Some(at) => format!("koniec {} s", seconds(at)),
        None => "koniec niezapisany".to_owned(),
    };
    writeln!(
        out,
        "  Start {} s, {end}, ramię {} m",
        seconds(measurement.started_at()),
        decimal(measurement.arm().value())
    )?;
    write_drivetrain(out, measurement)?;
    write_counts(out, measurement.counts(), replay)?;
    write_sample_counts(out, measurement)?;
    if measurement.drivetrain().is_some() {
        write_maxima(out, measurement)?;
    } else if let Some(torque) = measurement.max_torque() {
        let calculation = &torque.reading.calculation;
        let value = rounded(calculation.pump_torque.newton_meters(), 2);
        let rpm = decimal(torque.reading.rpm.value());
        writeln!(out, "  Maks. moment na pompie: {value} N·m przy {rpm} RPM")?;
        write_unknown_power(out, original)?;
    } else {
        write_no_samples(out)?;
    }
    if details {
        for sample in measurement.samples() {
            write_sample(out, measurement, sample, replay)?;
        }
    }
    Ok(())
}

/// The speed is measured on the engine and the torque on the pump, so the
/// recorded power is too high by the gear ratio, which is not in the file.
fn write_unknown_power(out: &mut String, original: Option<&MeasurementResult>) -> fmt::Result {
    write!(out, "  Moc: nieznana bez biegu")?;
    if let Some(power) = original.and_then(|original| original.max_power) {
        let power = describe_maximum(rounded(power.power, 2), "KM", power);
        write!(out, ", zapisano {power}")?;
    }
    writeln!(out)
}

pub fn write_drivetrain(out: &mut String, measurement: &Measurement) -> fmt::Result {
    match measurement.drivetrain() {
        Some(drivetrain) => writeln!(out, "  Napęd: {}", drivetrain::describe(drivetrain)),
        None => Ok(()),
    }
}

pub fn write_result(out: &mut String, measurement: &Measurement) -> fmt::Result {
    write_sample_counts(out, measurement)?;
    write_maxima(out, measurement)
}

/// Only for a known gear.
fn write_maxima(out: &mut String, measurement: &Measurement) -> fmt::Result {
    if let (Some(torque), Some(power)) = (measurement.max_torque(), measurement.max_power()) {
        writeln!(
            out,
            "  Maks. moment na silniku: {} N·m przy {} RPM, na pompie {} N·m",
            rounded(torque.reading.calculation.torque.newton_meters(), 2),
            decimal(torque.reading.rpm.value()),
            rounded(torque.reading.calculation.pump_torque.newton_meters(), 2)
        )?;
        writeln!(
            out,
            "  Maks. moc: {} KM przy {} RPM",
            rounded(power.reading.calculation.power.metric_horsepower(), 2),
            decimal(power.reading.rpm.value())
        )?;
        writeln!(out, "  Bez uwzględnienia strat w napędzie")
    } else {
        write_no_samples(out)
    }
}

fn write_no_samples(out: &mut String) -> fmt::Result {
    writeln!(out, "  Brak próbek, więc nie ma wartości maksymalnych")
}

fn write_sample_counts(out: &mut String, measurement: &Measurement) -> fmt::Result {
    let skipped = measurement.skipped();
    writeln!(
        out,
        "  Próbki: {} (pominięte: poniżej progu {}, bez świeżego obciążenia {}, błąd obliczeń {})",
        measurement.samples().len(),
        skipped.below_threshold,
        skipped.load_unavailable,
        skipped.calculation_failed
    )
}

/// Compares the result calculated during the recording with the replayed one.
fn write_comparison(
    out: &mut String,
    original: Option<&MeasurementResult>,
    replayed: &MeasurementResult,
) -> fmt::Result {
    let Some(original) = original else {
        return writeln!(out, "  Wynik pierwotny: brak w pliku");
    };
    if original.matches(replayed) {
        return writeln!(out, "  Wynik pierwotny: zgodny");
    }
    writeln!(out, "  Wynik pierwotny: RÓŻNI SIĘ")?;
    let mut write_pair = |label: &str, original: String, replayed: String| {
        if original == replayed {
            return Ok(());
        }
        writeln!(
            out,
            "    {label}: zapisano {original}, odtworzono {replayed}"
        )
    };
    let status = |result: &MeasurementResult| describe_status(result.status).to_owned();
    write_pair("Status", status(original), status(replayed))?;
    let end = |result: &MeasurementResult, exact: bool| match result.ended_at {
        None => "brak".to_owned(),
        Some(at) if exact => format!("{} s", decimal(at.as_secs_f64())),
        Some(at) => format!("{} s", seconds(at)),
    };
    let (a, b) = describe_apart(|exact| (end(original, exact), end(replayed, exact)));
    if original.ended_at != replayed.ended_at {
        write_pair("Koniec", a, b)?;
    }
    for ((label, original), (_, replayed)) in totals(original).into_iter().zip(totals(replayed)) {
        write_pair(label, original.to_string(), replayed.to_string())?;
    }
    let torque = |sample: ResultSample| (sample.torque, "N·m");
    let power = |sample: ResultSample| (sample.power, "KM");
    let (a, b) = describe_maxima(original.max_torque, replayed.max_torque, torque);
    write_pair("Maks. moment", a, b)?;
    let (a, b) = describe_maxima(original.max_power, replayed.max_power, power);
    write_pair("Maks. moc", a, b)?;
    let differing = original.differing_samples(replayed);
    if let Some(first) = differing.first() {
        writeln!(
            out,
            "    Różne próbki: {}, pierwsza po {} s",
            differing.len(),
            seconds(first.elapsed)
        )?;
    }
    Ok(())
}

/// The current rules reject the Start of this measurement.
fn write_unmatched(
    out: &mut String,
    recorded: &RecordedSession,
    original: &MeasurementResult,
) -> fmt::Result {
    writeln!(
        out,
        "\nZapisany wynik bez odpowiednika w odtworzeniu, Start w zdarzeniu {}: {}",
        original.start_event,
        describe_status(original.status)
    )?;
    writeln!(out, "  Próbki: {}", original.samples.len())?;
    if let Some(torque) = original.max_torque {
        let torque = describe_maximum(rounded(torque.torque, 2), "N·m", torque);
        match (recorded.drivetrain_of(original), original.max_power) {
            (Some(drivetrain), Some(power)) => {
                let power = describe_maximum(rounded(power.power, 2), "KM", power);
                writeln!(out, "  Napęd: {}", drivetrain::describe(drivetrain))?;
                writeln!(out, "  Maks. moment na silniku: {torque}")?;
                writeln!(out, "  Maks. moc: {power}")?;
            }
            _ => {
                writeln!(out, "  Maks. moment na pompie: {torque}")?;
                write_unknown_power(out, Some(original))?;
            }
        }
    }
    Ok(())
}

fn totals(result: &MeasurementResult) -> [(&'static str, u64); 10] {
    let (counts, skipped) = (&result.counts, &result.skipped);
    [
        ("Próbki", result.samples.len() as u64),
        ("Poniżej progu", skipped.below_threshold),
        ("Bez świeżego obciążenia", skipped.load_unavailable),
        ("Błąd obliczeń", skipped.calculation_failed),
        ("Ramki rozszerzone", counts.frames),
        ("Powtórzone", counts.repeated),
        ("Sprzeczne", counts.conflicting),
        ("Błędne linie", counts.invalid_lines),
        ("Linie RPM/G", counts.legacy_readings),
        ("Brakujące numery SEQ", counts.missing),
    ]
}

/// Different values do not look the same because of rounding.
fn describe_apart(describe: impl Fn(bool) -> (String, String)) -> (String, String) {
    let short = describe(false);
    if short.0 == short.1 {
        describe(true)
    } else {
        short
    }
}

fn describe_maxima(
    original: Option<ResultSample>,
    replayed: Option<ResultSample>,
    value: impl Fn(ResultSample) -> (f64, &'static str),
) -> (String, String) {
    let describe = |sample: Option<ResultSample>, exact: bool| {
        sample.map_or("brak".to_owned(), |sample| {
            let (value, unit) = value(sample);
            let value = if exact {
                decimal(value)
            } else {
                rounded(value, 2)
            };
            describe_maximum(value, unit, sample)
        })
    };
    let (a, b) = describe_apart(|exact| (describe(original, exact), describe(replayed, exact)));
    match (original, replayed) {
        // The same value in another frame.
        (Some(first), Some(second)) if a == b && first.source != second.source => (
            format!("{a}, bajty {}-{}", first.source.start, first.source.end),
            format!("{b}, bajty {}-{}", second.source.start, second.source.end),
        ),
        _ => (a, b),
    }
}

fn describe_maximum(value: String, unit: &str, sample: ResultSample) -> String {
    format!("{value} {unit} przy {} RPM", decimal(sample.rpm))
}

pub fn describe_status(status: MeasurementStatus) -> &'static str {
    match status {
        MeasurementStatus::Active => "przerwany, przyczyna nieznana",
        MeasurementStatus::Stopped => "zakończony",
        MeasurementStatus::ConnectionLost => "przerwany, utrata połączenia",
        MeasurementStatus::DeviceRestarted => "przerwany, restart urządzenia",
    }
}

fn write_counts(out: &mut String, counts: &StreamCounts, replay: &Replay) -> fmt::Result {
    writeln!(
        out,
        "  Ramki rozszerzone: {} (w tym powtórzone {}, sprzeczne {})",
        counts.frames, counts.repeated, counts.conflicting
    )?;
    writeln!(out, "  Błędne linie: {}", counts.invalid_lines)?;
    if counts.legacy_readings > 0 {
        let label = if replay.session().counts().mixes_formats() {
            "Niezgodność formatu, linie RPM/G wśród ramek rozszerzonych"
        } else {
            "Odczyty RPM/G"
        };
        writeln!(out, "  {label}: {}", counts.legacy_readings)?;
    }
    write!(out, "  Brakujące numery SEQ: {}", counts.missing)?;
    if counts.missing > 0 && counts.invalid_lines + counts.legacy_readings > 0 {
        // A damaged frame is an invalid line and also leaves its number missing.
        write!(
            out,
            " (mogą to być te same ramki co linie wyżej, nie sumować)"
        )?;
    }
    writeln!(out)
}

fn write_sample(
    out: &mut String,
    measurement: &Measurement,
    sample: &Sample,
    replay: &Replay,
) -> fmt::Result {
    let calculation = &sample.reading.calculation;
    write!(
        out,
        "    {} s: {} RPM, {} g, {} N, na pompie {} N·m",
        seconds(sample.elapsed),
        decimal(sample.reading.rpm.value()),
        decimal(calculation.load.value()),
        rounded(calculation.force.newtons(), 2),
        rounded(calculation.pump_torque.newton_meters(), 2)
    )?;
    if measurement.drivetrain().is_some() {
        write!(
            out,
            ", na silniku {} N·m, {} KM",
            rounded(calculation.torque.newton_meters(), 2),
            rounded(calculation.power.metric_horsepower(), 2)
        )?;
    }
    write!(out, ", SEQ {}", sample.sequence)?;
    match replay.entry_of(sample.source) {
        Some(entry) => writeln!(out, ", zdarzenie {entry}"),
        None => writeln!(out),
    }
}

fn write_line(out: &mut String, replayed: &ReplayedLine, replay: &Replay) -> fmt::Result {
    let source = replayed.line.source;
    write!(
        out,
        "  Zdarzenie {}, {} s, bajty {}-{}: ",
        replayed.entry,
        seconds(replayed.at),
        source.start,
        source.end.saturating_sub(1)
    )?;
    match replayed.line.content {
        Ok(Message::Frame(frame)) => {
            let load = match frame.load {
                LoadStatus::Fresh(load) => format!("{} g", decimal(load.value())),
                LoadStatus::Stale => "STALE".to_owned(),
                LoadStatus::Taring => "TARING".to_owned(),
            };
            write!(
                out,
                "SEQ {}, {} RPM, {load}",
                frame.sequence,
                decimal(frame.rpm.value())
            )?;
            match replayed.report {
                Some(report) => writeln!(out, ", {}", describe_decision(report.decision)),
                // Only a frame after the recorded end of the session has no report.
                None => writeln!(out),
            }
        }
        Ok(Message::LegacyReading { rpm, load }) => writeln!(
            out,
            "RPM/G, {} RPM, {} g{}",
            decimal(rpm.value()),
            decimal(load.value()),
            if replay.session().counts().mixes_formats() {
                ", niezgodność formatu"
            } else {
                ""
            }
        ),
        Ok(Message::Confirmation(command)) => {
            writeln!(out, "potwierdzenie: {}", describe_command(command))
        }
        Ok(Message::Raw(RawLine::Edges {
            first_number,
            count,
            first_at_us,
        })) => writeln!(
            out,
            "surowe zbocza od numeru {first_number}, liczba {count}, zegar płytki {first_at_us} µs"
        ),
        Ok(Message::Raw(RawLine::Load {
            number,
            at_us,
            value,
        })) => writeln!(
            out,
            "surowa waga numer {number}: {value}, zegar płytki {at_us} µs"
        ),
        Ok(Message::Raw(RawLine::Zero {
            at_us,
            value,
            units_per_gram,
        })) => writeln!(
            out,
            "zero po tarze: {value}, {} na gram, zegar płytki {at_us} µs",
            decimal(units_per_gram)
        ),
        Err(error) => writeln!(out, "błędna linia, {}", describe_line_error(error)),
    }
}

/// The same words are used by `record` and `probe`.
pub fn describe_raw_data(counts: &RawCounts) -> String {
    let RawCounts {
        edges,
        lost_edges,
        loads,
        lost_loads,
        zeros,
        damaged_lines,
    } = counts;
    format!(
        "zbocza {edges} (utracone {lost_edges}), odczyty wagi {loads} (utracone {lost_loads}), tary {zeros}, uszkodzone linie {damaged_lines}"
    )
}

fn describe_rejection(rejection: Rejection) -> &'static str {
    match rejection {
        Rejection::NotConnected => "brak połączenia",
        Rejection::MeasurementActive => "trwa pomiar",
        Rejection::NoActiveMeasurement => "brak trwającego pomiaru",
        Rejection::ArmNotSet => "nieustawione ramię",
        Rejection::DrivetrainNotSet => "nie podano biegu",
        Rejection::AwaitingConfirmation => "oczekiwanie na potwierdzenie tary lub resetu",
        Rejection::NoFreshReading => "brak świeżego odczytu",
        Rejection::ReadingTooOld => "odczyt zbyt stary",
    }
}

fn describe_command(command: DeviceCommand) -> &'static str {
    match command {
        DeviceCommand::Tare => "tara",
        DeviceCommand::ResetRpm => "reset RPM",
    }
}

fn describe_decision(decision: FrameDecision) -> String {
    match decision {
        FrameDecision::Sampled => "próbka".to_owned(),
        FrameDecision::OutsideMeasurement => "poza pomiarem".to_owned(),
        FrameDecision::BelowThreshold => "poniżej progu".to_owned(),
        FrameDecision::LoadUnavailable => "brak świeżego obciążenia".to_owned(),
        FrameDecision::CalculationFailed(error) => {
            format!("błąd obliczeń ({})", describe_value_error(error))
        }
        FrameDecision::Repeated => "powtórzona".to_owned(),
        FrameDecision::Conflicting => "sprzeczna z poprzednią o tym samym SEQ".to_owned(),
        FrameDecision::DeviceRestarted => "restart urządzenia".to_owned(),
    }
}

fn describe_line_error(error: FrameError) -> String {
    match error {
        FrameError::LineTooLong => "za długa".to_owned(),
        FrameError::InvalidEncoding { position } => {
            format!("nieprawidłowe znaki od bajtu {position} linii")
        }
        FrameError::MissingCarriageReturn => "brak CR na końcu".to_owned(),
        FrameError::MissingField(field) => format!("brak pola {}", field_name(field)),
        FrameError::UnexpectedField { expected } => {
            format!("inne pole zamiast {}", field_name(expected))
        }
        FrameError::InvalidNumber(field) => {
            format!("nieprawidłowa liczba w polu {}", field_name(field))
        }
        FrameError::ExtraField => "nadmiarowe pole".to_owned(),
        FrameError::UnsupportedState => "nieznany STATE".to_owned(),
        FrameError::DamagedRawData => "uszkodzone surowe dane".to_owned(),
        FrameError::Measurement(error) => describe_value_error(error).to_owned(),
    }
}

fn describe_value_error(error: MeasurementError) -> &'static str {
    match error {
        MeasurementError::InvalidRpm => "niedozwolone RPM",
        MeasurementError::InvalidArmLength => "niedozwolona długość ramienia",
        MeasurementError::InvalidLoad => "niedozwolone obciążenie",
        MeasurementError::InvalidGear => "niedozwolony bieg",
        MeasurementError::InvalidChain => "niedozwolone zęby łańcucha",
        MeasurementError::InvalidGearRatio => "niedozwolone przełożenie",
        MeasurementError::Overflow => "wynik poza zakresem liczb",
    }
}

fn field_name(field: Field) -> &'static str {
    match field {
        Field::Rpm => "RPM",
        Field::Grams => "G",
        Field::DeviceMs => "MS",
        Field::Sequence => "SEQ",
        Field::State => "STATE",
    }
}

/// The same words are used by `--version`.
pub fn describe_build(application: &ApplicationInfo) -> String {
    let commit = application.commit.as_deref().unwrap_or("nieznany");
    let changes = match application.dirty {
        Some(true) => " ze zmianami lokalnymi",
        Some(false) => "",
        None => ", zmiany lokalne nieznane",
    };
    format!(
        "wersja {}, commit {commit}{changes}, profil {}",
        application.version, application.profile
    )
}

/// Calendar date and time without a time zone library. Days are counted in
/// 400-year cycles of the Gregorian calendar, with years starting in March.
fn utc_date_time(unix_ms: u64) -> String {
    let total_seconds = unix_ms / 1000;
    let (days, second) = (total_seconds / 86_400, total_seconds % 86_400);
    let shifted = days + 719_468;
    let (cycle, day_of_cycle) = (shifted / 146_097, shifted % 146_097);
    let year_of_cycle =
        (day_of_cycle - day_of_cycle / 1460 + day_of_cycle / 36_524 - day_of_cycle / 146_096) / 365;
    let day_of_year =
        day_of_cycle - (365 * year_of_cycle + year_of_cycle / 4 - year_of_cycle / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = cycle * 400 + year_of_cycle + u64::from(month <= 2);
    let (hour, minute) = (second / 3600, second / 60 % 60);
    format!(
        "{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{:02}",
        second % 60
    )
}

pub fn seconds(time: Duration) -> String {
    rounded(time.as_secs_f64(), 3)
}

pub fn rounded(value: f64, places: usize) -> String {
    format!("{value:.places$}").replace('.', ",")
}

/// Shows every significant digit, so a value near a limit is not misleading.
pub fn decimal(value: f64) -> String {
    value.to_string().replace('.', ",")
}

#[cfg(test)]
mod tests {
    use super::utc_date_time;

    #[test]
    fn dates_include_leap_days_and_year_ends() {
        for (unix_ms, expected) in [
            (0, "1970-01-01 00:00:00"),
            (951_782_400_000, "2000-02-29 00:00:00"),
            (1_709_251_199_999, "2024-02-29 23:59:59"),
            (1_709_251_200_000, "2024-03-01 00:00:00"),
            (1_798_761_599_000, "2026-12-31 23:59:59"),
            (1_798_761_600_000, "2027-01-01 00:00:00"),
        ] {
            assert_eq!(utc_date_time(unix_ms), expected);
        }
    }
}
