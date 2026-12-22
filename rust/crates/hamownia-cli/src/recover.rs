//! The command `recover`.

use crate::failure::Failure;
use crate::json::SCHEMA_VERSION;
use crate::record::{check_new_file, file_exists};
use crate::text::seconds;
use hamownia_infrastructure::session_file::{RecoveryError, recover_session};
use serde_json::json;
use std::path::Path;

pub fn recover(source: &Path, copy: &Path, json: bool) -> Result<String, Failure> {
    check_new_file(copy)?;
    let recovered = recover_session(source, copy).map_err(|error| match error {
        RecoveryError::Source(error) => Failure::from_session_file(source, &error),
        RecoveryError::Exists(path) => file_exists(&path),
        RecoveryError::Copy(error) => {
            let problem = format!("nie można utworzyć kopii ({error})");
            Failure::file("file_not_created", copy, &problem)
        }
    })?;
    let session = &recovered.session;
    // A readable session always contains its connection.
    let last_at = session.entries.last().map(|entry| entry.at);
    let last_at = last_at.unwrap_or_default();
    if json {
        let recovery = json!({
            "source": source.to_string_lossy(),
            "file": copy.to_string_lossy(),
            "rolled_back": recovered.rolled_back,
            "events": session.entries.len(),
            "last_event_us": u64::try_from(last_at.as_micros()).unwrap_or(u64::MAX),
            "closed": session.is_closed(),
        });
        return Ok(json!({ "schema_version": SCHEMA_VERSION, "recovery": recovery }).to_string());
    }
    let transaction = if recovered.rolled_back {
        "wycofany w kopii"
    } else {
        "brak, plik był czytelny"
    };
    let closed = if session.is_closed() {
        "zamknięty"
    } else {
        "niezamknięty, nie wiadomo, czy dalszych danych brakuje"
    };
    Ok(format!(
        "Kopia {}\n  Oryginał: {}, bez zmian. Zachowaj go razem z plikiem -journal, jeśli istnieje\n  \
         Niedokończony zapis: {transaction}\n  \
         Zapis: {closed}\n  Zdarzenia: {}, ostatnie po {} s",
        copy.display(),
        source.display(),
        session.entries.len(),
        seconds(last_at),
    ))
}
