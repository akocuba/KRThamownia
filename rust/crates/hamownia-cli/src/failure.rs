use crate::json::SCHEMA_VERSION;
use clap::error::{ContextKind, ErrorKind};
use hamownia_infrastructure::serial::PortError;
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
    /// What was achieved despite the failure, for people.
    pub report: Option<String>,
}

impl Failure {
    /// `usage` shows the correct call.
    pub fn from_arguments(error: &clap::Error, usage: &str) -> Self {
        let argument = [ContextKind::InvalidArg, ContextKind::InvalidSubcommand]
            .iter()
            .find_map(|kind| error.get(*kind))
            .map(|value| value.to_string());
        // A repeated argument conflicts with itself.
        let other = (error.get(ContextKind::PriorArg))
            .map(|value| value.to_string())
            .filter(|other| argument.as_ref() != Some(other));
        let problem = match error.kind() {
            ErrorKind::MissingRequiredArgument => "brakuje argumentu",
            ErrorKind::MissingSubcommand | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand => {
                "brakuje polecenia"
            }
            ErrorKind::InvalidSubcommand => "nieznane polecenie",
            ErrorKind::UnknownArgument => "nieznany argument",
            ErrorKind::ArgumentConflict if other.is_some() => "nie można podać razem",
            ErrorKind::ArgumentConflict => "powtórzony argument",
            _ => "nieprawidłowy argument",
        };
        let name = argument.as_deref().unwrap_or_default();
        let name = other.map_or(name.to_owned(), |other| format!("{name} i {other}"));
        let separator = if name.is_empty() { "" } else { " " };
        Self {
            exit_code: 2,
            code: "invalid_arguments",
            message: format!(
                "{problem}{separator}{name}. Poprawne wywołanie: {usage}. Pomoc: hamownia-cli --help"
            ),
            context: json!({ "argument": argument }),
            report: None,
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
                "zapis został przerwany i plik wymaga odzyskania. Plik i jego dziennik pozostały bez zmian. Czytelną kopię utworzy hamownia-cli recover PLIK KOPIA".to_owned(),
            ),
            SessionFileError::InvalidEntry { number, problem } => {
                context["event"] = json!(number);
                (
                    "invalid_event",
                    format!("zdarzenie {number} jest nieprawidłowe: {}", describe(*problem)),
                )
            }
            SessionFileError::InvalidResult { start_event } => {
                context["event"] = json!(start_event);
                (
                    "invalid_result",
                    format!("wynik pomiaru rozpoczętego w zdarzeniu {start_event} jest nieprawidłowy"),
                )
            }
            SessionFileError::InvalidMetadata => (
                "invalid_metadata",
                "nieprawidłowe dane o pochodzeniu sesji".to_owned(),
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
            report: None,
        }
    }

    pub fn from_output(error: &dyn Display) -> Self {
        Self {
            exit_code: 1,
            code: "output_failed",
            message: format!("nie udało się przygotować wyniku ({error})"),
            context: json!({}),
            report: None,
        }
    }

    /// The options contradict the way the program was started.
    pub fn missing_duration() -> Self {
        Self {
            exit_code: 2,
            code: "invalid_arguments",
            message: "bez terminala nie da się zakończyć nagrania klawiszem Enter. Podaj czas, np. --duration 60".to_owned(),
            context: json!({ "argument": "--duration" }),
            report: None,
        }
    }

    /// Without it the power would be too high by an unknown gear ratio.
    pub fn missing_gear() -> Self {
        Self::missing_argument(
            "--gear",
            "pomiar z --arm wymaga biegu. Podaj też bieg, np. --arm 0.60 --gear 6",
        )
    }

    pub fn missing_arm() -> Self {
        Self::missing_argument(
            "--arm",
            "bieg i przełożenie dotyczą pomiaru. Podaj też ramię, np. --arm 0.60 --gear 6",
        )
    }

    fn missing_argument(argument: &str, message: &str) -> Self {
        Self {
            exit_code: 2,
            code: "invalid_arguments",
            message: message.to_owned(),
            context: json!({ "argument": argument }),
            report: None,
        }
    }

    /// Only an absurdly small ratio exceeds the range of numbers.
    pub fn unusable_ratio() -> Self {
        Self {
            exit_code: 2,
            code: "invalid_arguments",
            message: "to przełożenie daje wynik poza zakresem liczb".to_owned(),
            context: json!({ "argument": "--ratio" }),
            report: None,
        }
    }

    pub fn file(code: &'static str, path: &Path, problem: &str) -> Self {
        Self {
            exit_code: 3,
            code,
            message: format!("{}: {problem}", path.display()),
            context: json!({ "path": path.to_string_lossy() }),
            report: None,
        }
    }

    pub fn device(code: &'static str, message: String, context: Value) -> Self {
        Self {
            exit_code: 4,
            code,
            message,
            context,
            report: None,
        }
    }

    pub fn from_port(name: &str, error: &PortError) -> Self {
        Self::device(
            "port_unavailable",
            format!(
                "nie można otworzyć portu {name} ({}). Może go nie być albo używa go inny program. Lista portów: hamownia-cli devices",
                error.0
            ),
            json!({ "port": name }),
        )
    }

    /// Adds what was recorded before the failure.
    pub fn with_recording(mut self, context: Value, report: String) -> Self {
        self.context = context;
        self.report = Some(report);
        self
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
        EntryProblem::MissingRatio => "pomiar bez zapisanego przełożenia, więc moc jest nieznana",
    }
}
