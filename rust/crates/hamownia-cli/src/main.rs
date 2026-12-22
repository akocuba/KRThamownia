//! Command line access to recorded sessions. Texts for people are in Polish,
//! codes for scripts are in English.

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
    // Known before parsing, so that invalid arguments are also reported as JSON.
    let json = std::env::args_os().any(|argument| argument == "--json");
    match run() {
        Ok(output) => match writeln!(io::stdout(), "{}", output.trim_end()) {
            Ok(()) => ExitCode::SUCCESS,
            // The reader of the output may have closed it.
            Err(_) => ExitCode::from(1),
        },
        Err(failure) => {
            // The exit code reports the failure even if the message cannot be written.
            let _ = if json {
                writeln!(io::stdout(), "{}", failure.to_json())
            } else {
                writeln!(io::stderr(), "Błąd: {}", failure.message)
            };
            ExitCode::from(failure.exit_code)
        }
    }
}

fn run() -> Result<String, Failure> {
    let arguments = match Arguments::try_parse() {
        Ok(arguments) => arguments,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            return Ok(error.to_string());
        }
        Err(error) => return Err(Failure::from_arguments(&error)),
    };
    match arguments.operation {
        Operation::Replay {
            file,
            json,
            details,
        } => replay(&file, json, details),
    }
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
