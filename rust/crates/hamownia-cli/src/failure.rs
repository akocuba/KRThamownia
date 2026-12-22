use crate::json::SCHEMA_VERSION;
use clap::error::{ContextKind, ErrorKind};
use hamownia_infrastructure::session_file::{EntryProblem, SessionFileError};
use serde_json::{Value, json};
use std::fmt::Display;
use std::io;
use std::path::Path;

/// Why a command did not finish.
pub struct Failure {
    pub exit_code: u8,
    /// Stable identifier for scripts, unlike the message.
    code: &'static str,
    pub message: String,
    context: Value,
}

impl Failure {
    pub fn from_arguments(error: &clap::Error) -> Self {
        let argument = [ContextKind::InvalidArg, ContextKind::InvalidSubcommand]
            .iter()
            .find_map(|kind| error.get(*kind))
            .map(|value| value.to_string());
        let problem = match error.kind() {
            ErrorKind::MissingRequiredArgument => "brakuje argumentu",
            ErrorKind::MissingSubcommand | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
                "brakuje polecenia"
            }
            ErrorKind::InvalidSubcommand => "nieznane polecenie",
            ErrorKind::UnknownArgument => "nieznany argument",
            ErrorKind::ArgumentConflict => "powtórzony argument",
            _ => "nieprawidłowy argument",
        };
        let name = argument.as_deref().unwrap_or_default();
        let separator = if name.is_empty() { "" } else { " " };
        Self {
            exit_code: 2,
            code: "invalid_arguments",
            message: format!(
                "{problem}{separator}{name}. Poprawne wywołanie: hamownia-cli replay [OPCJE] <PLIK>. Pomoc: hamownia-cli --help"
            ),
            context: json!({ "argument": argument }),
        }
    }

    pub fn from_session_file(path: &Path, error: &SessionFileError) -> Self {
        let mut context = json!({ "path": path.to_string_lossy() });
        let (code, problem) = match error {
            SessionFileError::File(cause) if cause.kind() == io::ErrorKind::NotFound => {
                ("file_not_found", "plik nie istnieje".to_owned())
            }
            SessionFileError::File(cause) => (
                "file_unreadable",
                format!("nie można otworzyć pliku ({cause})"),
            ),
            SessionFileError::NotASession => {
                ("not_a_session", "to nie jest plik sesji".to_owned())
            }
            SessionFileError::UnsupportedSchema { found } => {
                context["found_schema"] = json!(found);
                (
                    "unsupported_schema",
                    format!("ta wersja programu nie obsługuje schematu {found}"),
                )
            }
            SessionFileError::NeedsRecovery => (
                "recovery_required",
                "zapis został przerwany i plik wymaga odzyskania. Plik i jego dziennik pozostały bez zmian".to_owned(),
            ),
            SessionFileError::InvalidEntry { number, problem } => {
                context["event"] = json!(number);
                (
                    "invalid_event",
                    format!("zdarzenie {number} jest nieprawidłowe: {}", describe(*problem)),
                )
            }
            SessionFileError::InvalidMetadata => (
                "invalid_metadata",
                "nieprawidłowy identyfikator lub wersje w pliku".to_owned(),
            ),
            SessionFileError::Database(cause) => {
                ("database_error", format!("błąd odczytu bazy ({cause})"))
            }
        };
        Self {
            exit_code: 3,
            code,
            message: format!("{}: {problem}", path.display()),
            context,
        }
    }

    pub fn from_output(error: &dyn Display) -> Self {
        Self {
            exit_code: 1,
            code: "output_failed",
            message: format!("nie udało się przygotować wyniku ({error})"),
            context: json!({}),
        }
    }

    pub fn to_json(&self) -> Value {
        json!({
            "schema_version": SCHEMA_VERSION,
            "error": {
                "code": self.code,
                "message": self.message,
                "context": self.context,
            },
        })
    }
}

fn describe(problem: EntryProblem) -> &'static str {
    match problem {
        EntryProblem::MissingConnection => "sesja nie zaczyna się od połączenia",
        EntryProblem::RepeatedConnection => "powtórzone połączenie",
        EntryProblem::AfterDisconnection => "występuje po rozłączeniu",
        EntryProblem::TimeDecreased => "czas się cofnął",
        EntryProblem::UnsupportedTime => "nieobsługiwana wartość czasu",
        EntryProblem::NumberGap => "brakuje wcześniejszego zdarzenia",
        EntryProblem::InvalidValues => "nieprawidłowe wartości",
    }
}
