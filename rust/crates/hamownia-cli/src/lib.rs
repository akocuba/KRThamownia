//! Command line access to the device and to recorded sessions. Texts for people
//! are in Polish, codes for scripts are in English.

mod build;
mod device;
mod failure;
mod json;
mod recalculation;
mod record;
mod recover;
mod text;

use clap::error::ErrorKind;
use clap::{ArgAction, Parser, Subcommand};
use failure::Failure;
use hamownia_core::{Chain, Gear, GearRatio, Meters};
use hamownia_infrastructure::replay::replay_session;
use hamownia_infrastructure::serial::Ports;
use hamownia_infrastructure::session_file::read_session;
use recalculation::{Drivetrain, Recalculation};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const HELP: &str = "{about}\n\nUżycie: {usage}\n\n{all-args}";
const DEVICES_USAGE: &str = "hamownia-cli devices [--json]";
const PROBE_USAGE: &str = "hamownia-cli probe [OPCJE] <PORT>";
const RECORD_USAGE: &str = "hamownia-cli record [OPCJE] <PORT> <PLIK>";
const RECOVER_USAGE: &str = "hamownia-cli recover [OPCJE] <PLIK> <KOPIA>";
const REPLAY_USAGE: &str = "hamownia-cli replay [OPCJE] <PLIK>";

#[derive(Parser)]
#[command(
    name = "hamownia-cli",
    version,
    about = "Nagrywanie i odtwarzanie sesji hamowni.",
    help_template = HELP,
    override_usage = "hamownia-cli <POLECENIE>",
    subcommand_help_heading = "Polecenia",
    disable_help_flag = true,
    disable_version_flag = true,
    disable_help_subcommand = true
)]
struct Arguments {
    #[command(subcommand)]
    operation: Operation,
    #[arg(short, long, global = true, action = ArgAction::Help, help = "Pokazuje pomoc", help_heading = "Opcje")]
    help: Option<bool>,
    #[arg(short = 'V', long, action = ArgAction::Version, help = "Pokazuje wersję", help_heading = "Opcje")]
    version: Option<bool>,
}

#[derive(Subcommand)]
enum Operation {
    #[command(
        about = "Wypisuje porty szeregowe. Żadnego nie otwiera.",
        help_template = HELP,
        override_usage = DEVICES_USAGE
    )]
    Devices {
        #[arg(long, help = "Podaje wynik jako JSON", help_heading = "Opcje")]
        json: bool,
    },
    #[command(
        about = "Słucha urządzenia do 15 s i podaje format danych. Niczego nie wysyła ani nie zapisuje.",
        help_template = HELP,
        override_usage = PROBE_USAGE
    )]
    Probe {
        #[arg(
            value_name = "PORT",
            help = "Port, np. COM3",
            help_heading = "Argumenty"
        )]
        port: String,
        #[arg(long, help = "Podaje wynik jako JSON", help_heading = "Opcje")]
        json: bool,
    },
    #[command(
        about = "Nagrywa dane z urządzenia do nowego pliku. Enter kończy nagranie.",
        help_template = HELP,
        override_usage = RECORD_USAGE
    )]
    Record {
        #[arg(
            value_name = "PORT",
            help = "Port, np. COM3",
            help_heading = "Argumenty"
        )]
        port: String,
        #[arg(
            value_name = "PLIK",
            help = "Nowy plik sesji .krt",
            help_heading = "Argumenty"
        )]
        file: PathBuf,
        #[arg(
            long,
            value_name = "SEKUNDY",
            value_parser = clap::value_parser!(u32).range(1..=86_400),
            help = "Kończy po tym czasie, od 1 do 86400 pełnych sekund. Wymagane bez terminala",
            help_heading = "Opcje"
        )]
        duration: Option<u32>,
        #[arg(
            long,
            value_name = "METRY",
            value_parser = parse_arm,
            allow_hyphen_values = true,
            help = "Wykonuje jeden pomiar z ramieniem o tej długości, np. 0.5. Start następuje sam po tarze, a --duration liczy się od Startu",
            help_heading = "Opcje"
        )]
        arm: Option<Meters>,
        #[arg(
            long,
            help = "Wysyła jedną tarę po tarze, którą płytka robi przy starcie",
            help_heading = "Opcje"
        )]
        tare: bool,
        #[arg(long, help = "Podaje wynik jako JSON", help_heading = "Opcje")]
        json: bool,
    },
    #[command(
        about = "Tworzy czytelną kopię przerwanego nagrania. Nie zmienia oryginału.",
        help_template = HELP,
        override_usage = RECOVER_USAGE
    )]
    Recover {
        #[arg(
            value_name = "PLIK",
            help = "Plik sesji .krt. Jego plik -journal musi leżeć obok",
            help_heading = "Argumenty"
        )]
        file: PathBuf,
        #[arg(
            value_name = "KOPIA",
            help = "Nowy plik sesji .krt",
            help_heading = "Argumenty"
        )]
        copy: PathBuf,
        #[arg(long, help = "Podaje wynik jako JSON", help_heading = "Opcje")]
        json: bool,
    },
    #[command(
        about = "Odtwarza zapisaną sesję i podaje wyniki. Nie zmienia pliku.",
        help_template = HELP,
        override_usage = REPLAY_USAGE
    )]
    Replay {
        #[arg(
            value_name = "PLIK",
            help = "Plik sesji .krt",
            help_heading = "Argumenty"
        )]
        file: PathBuf,
        #[arg(long, help = "Podaje wynik jako JSON", help_heading = "Opcje")]
        json: bool,
        #[arg(
            long,
            help = "Dodaje próbki i ocenę każdej odebranej linii",
            help_heading = "Opcje"
        )]
        details: bool,
        #[arg(
            long,
            value_name = "BIEG",
            value_parser = parse_gear,
            allow_hyphen_values = true,
            help = "Przelicza moment i moc na wał silnika dla biegu od 1 do 6",
            help_heading = "Opcje"
        )]
        gear: Option<Gear>,
        #[arg(
            long,
            value_name = "ZĘBY",
            value_parser = parse_chain,
            allow_hyphen_values = true,
            requires = "gear",
            conflicts_with = "ratio",
            help = "Zęby łańcucha na silniku i pompie, od 5 do 99. Tylko z --gear, bez tej opcji 14/52",
            help_heading = "Opcje"
        )]
        chain: Option<Chain>,
        #[arg(
            long,
            value_name = "PRZEŁOŻENIE",
            value_parser = parse_ratio,
            allow_hyphen_values = true,
            conflicts_with = "gear",
            help = "Zamiast --gear: obroty silnika na jeden obrót pompy, np. 13.2",
            help_heading = "Opcje"
        )]
        ratio: Option<GearRatio>,
    },
}

/// The failure names the argument, so the reason only has to exist.
fn parse_arm(text: &str) -> Result<Meters, String> {
    let value = text.parse().map_err(|_| "not a number".to_owned())?;
    Meters::new(value).map_err(|error| format!("{error:?}"))
}

fn parse_gear(text: &str) -> Result<Gear, String> {
    let number = text.parse().map_err(|_| "not a number".to_owned())?;
    Gear::new(number).map_err(|error| format!("{error:?}"))
}

/// The engine first, e.g. `14/52`.
fn parse_chain(text: &str) -> Result<Chain, String> {
    let teeth = |text: &str| text.parse().map_err(|_| "not a number".to_owned());
    let (engine, pump) = text.split_once('/').ok_or("no slash")?;
    Chain::new(teeth(engine)?, teeth(pump)?).map_err(|error| format!("{error:?}"))
}

fn parse_ratio(text: &str) -> Result<GearRatio, String> {
    let value = text.parse().map_err(|_| "not a number".to_owned())?;
    GearRatio::new(value).map_err(|error| format!("{error:?}"))
}

/// Runs the command given in the arguments of the process.
pub fn run(ports: &impl Ports) -> ExitCode {
    let arguments = match Arguments::try_parse() {
        Ok(arguments) => arguments,
        Err(error) if error.kind() == ErrorKind::DisplayHelp => return finish(&error.to_string()),
        Err(error) if error.kind() == ErrorKind::DisplayVersion => {
            return finish(&format!("hamownia-cli {}", build::version()));
        }
        Err(error) => {
            let failure = Failure::from_arguments(&error, requested_usage());
            return fail(&failure, json_was_requested());
        }
    };
    let (result, json) = match arguments.operation {
        Operation::Devices { json } => (device::list(ports, json), json),
        Operation::Probe { port, json } => (device::probe(ports, &port, json), json),
        Operation::Record {
            port,
            file,
            duration,
            arm,
            tare,
            json,
        } => {
            let request = record::Request {
                port,
                file,
                duration: duration.map(|seconds| Duration::from_secs(seconds.into())),
                arm,
                tare,
            };
            (record::record(ports, &request, json), json)
        }
        Operation::Recover { file, copy, json } => (recover::recover(&file, &copy, json), json),
        Operation::Replay {
            file,
            json,
            details,
            gear,
            chain,
            ratio,
        } => {
            let gear = gear.map(|gear| Drivetrain::Gear(gear, chain.unwrap_or_default()));
            let drivetrain = gear.or(ratio.map(Drivetrain::Ratio));
            (replay(&file, drivetrain, json, details), json)
        }
    };
    match result {
        Ok(output) => finish(&output),
        Err(failure) => fail(&failure, json),
    }
}

/// Only for invalid arguments, which leave no parsed command.
fn requested_usage() -> &'static str {
    match std::env::args().nth(1).as_deref() {
        Some("devices") => DEVICES_USAGE,
        Some("probe") => PROBE_USAGE,
        Some("record") => RECORD_USAGE,
        Some("recover") => RECOVER_USAGE,
        Some("replay") => REPLAY_USAGE,
        _ => "hamownia-cli <POLECENIE>",
    }
}

/// Only for invalid arguments, which leave no parsed value of the option.
/// Everything after `--` is a file name.
fn json_was_requested() -> bool {
    std::env::args_os()
        .take_while(|argument| argument != "--")
        .any(|argument| argument == "--json")
}

fn replay(
    file: &Path,
    drivetrain: Option<Drivetrain>,
    json: bool,
    details: bool,
) -> Result<String, Failure> {
    let recorded = read_session(file).map_err(|error| Failure::from_session_file(file, &error))?;
    let replay = replay_session(&recorded);
    let recalculation = drivetrain
        .map(|drivetrain| Recalculation::new(&recorded, &replay, drivetrain))
        .transpose()
        .map_err(|_| Failure::unusable_ratio())?;
    let recalculation = recalculation.as_ref();
    if json {
        json::render(&recorded, &replay, recalculation, details)
            .map_err(|error| Failure::from_output(&error))
    } else {
        text::render(&recorded, &replay, recalculation, details)
            .map_err(|error| Failure::from_output(&error))
    }
}

fn finish(output: &str) -> ExitCode {
    if write_to_stdout(output) {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// The exit code reports the failure even if the message cannot be written.
fn fail(failure: &Failure, json: bool) -> ExitCode {
    if json {
        write_to_stdout(&failure.to_json().to_string());
    } else {
        if let Some(report) = &failure.report {
            write_to_stdout(report);
        }
        write_to_stderr(&failure.message);
    }
    ExitCode::from(failure.exit_code)
}

/// Returns whether everything was written. Explains a failure on `stderr`,
/// unless the reader closed the pipe, e.g. after the lines it needed.
fn write_to_stdout(text: &str) -> bool {
    let mut stdout = io::stdout().lock();
    let written = writeln!(stdout, "{}", text.trim_end()).and_then(|()| stdout.flush());
    if let Err(error) = &written
        && error.kind() != io::ErrorKind::BrokenPipe
    {
        write_to_stderr(&format!("nie udało się zapisać wyniku ({error})"));
    }
    written.is_ok()
}

fn write_to_stderr(message: &str) {
    tell(&format!("Błąd: {message}"));
}

/// Shows the operator what happens during a longer operation.
fn tell(message: &str) {
    // Nothing else is left to report a failure of stderr itself.
    let _ = writeln!(io::stderr(), "{message}");
}
