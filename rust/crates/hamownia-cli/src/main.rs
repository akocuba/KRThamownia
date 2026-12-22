//! Command line access to recorded sessions. Texts for people are in Polish,
//! codes for scripts are in English.

mod build;
mod failure;
mod json;
mod text;

use clap::error::ErrorKind;
use clap::{ArgAction, Parser, Subcommand};
use failure::Failure;
use hamownia_infrastructure::replay::replay_session;
use hamownia_infrastructure::session_file::read_session;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "{about}\n\nUżycie: {usage}\n\n{all-args}";

#[derive(Parser)]
#[command(
    name = "hamownia-cli",
    version,
    about = "Praca z zapisanymi sesjami hamowni.",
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
        about = "Odtwarza zapisaną sesję i podaje wyniki. Nie zmienia pliku.",
        help_template = HELP,
        override_usage = "hamownia-cli replay [OPCJE] <PLIK>"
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
    },
}

fn main() -> ExitCode {
    let arguments = match Arguments::try_parse() {
        Ok(arguments) => arguments,
        Err(error) if error.kind() == ErrorKind::DisplayHelp => return finish(&error.to_string()),
        Err(error) if error.kind() == ErrorKind::DisplayVersion => {
            return finish(&format!("hamownia-cli {}", build::version()));
        }
        Err(error) => return fail(&Failure::from_arguments(&error), json_was_requested()),
    };
    let Operation::Replay {
        file,
        json,
        details,
    } = arguments.operation;
    match replay(&file, json, details) {
        Ok(output) => finish(&output),
        Err(failure) => fail(&failure, json),
    }
}

/// Only for invalid arguments, which leave no parsed value of the option.
/// Everything after `--` is a file name.
fn json_was_requested() -> bool {
    std::env::args_os()
        .take_while(|argument| argument != "--")
        .any(|argument| argument == "--json")
}

fn replay(file: &Path, json: bool, details: bool) -> Result<String, Failure> {
    let recorded = read_session(file).map_err(|error| Failure::from_session_file(file, &error))?;
    let replay = replay_session(&recorded);
    if json {
        json::render(&recorded, &replay, details).map_err(|error| Failure::from_output(&error))
    } else {
        text::render(&recorded, &replay, details).map_err(|error| Failure::from_output(&error))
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
    // Nothing else is left to report a failure of stderr itself.
    let _ = writeln!(io::stderr(), "Błąd: {message}");
}
