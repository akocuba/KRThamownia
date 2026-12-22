use super::SessionFileError;
use super::record::{ApplicationInfo, PortInfo, SessionId, SessionInfo, UsbId};
use rusqlite::{Connection, OptionalExtension, Row, Transaction};
use uuid::Uuid;

pub(super) const CREATE_TABLE: &str = "
CREATE TABLE session (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    session_id TEXT NOT NULL,
    started_at_unix_ms INTEGER NOT NULL,
    application_version TEXT NOT NULL,
    application_commit TEXT,
    application_dirty INTEGER,
    application_profile TEXT NOT NULL,
    algorithm_version INTEGER NOT NULL,
    port_name TEXT,
    baud_rate INTEGER,
    dtr INTEGER,
    usb_id TEXT
) STRICT;
";

/// The only row of `session`, before its values are checked.
struct Columns {
    session_id: String,
    started_at_unix_ms: i64,
    application_version: String,
    application_commit: Option<String>,
    application_dirty: Option<i64>,
    application_profile: String,
    algorithm_version: i64,
    port_name: Option<String>,
    baud_rate: Option<i64>,
    dtr: Option<i64>,
    usb_id: Option<String>,
}

pub(super) fn insert(
    transaction: &Transaction<'_>,
    info: &SessionInfo,
) -> Result<(), SessionFileError> {
    let started_at =
        i64::try_from(info.started_at_unix_ms).map_err(|_| SessionFileError::InvalidMetadata)?;
    let application = &info.application;
    let port = info.port.as_ref();
    transaction.execute(
        "INSERT INTO session VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        rusqlite::params![
            info.id.to_string(),
            started_at,
            application.version,
            application.commit,
            application.dirty,
            application.profile,
            info.algorithm_version,
            port.map(|port| &port.name),
            port.map(|port| port.baud_rate),
            port.map(|port| port.dtr),
            port.and_then(|port| port.usb_id).map(|id| id.to_string()),
        ],
    )?;
    Ok(())
}

pub(super) fn read(connection: &Connection) -> Result<SessionInfo, SessionFileError> {
    connection
        .query_row(
            "SELECT session_id, started_at_unix_ms, application_version, application_commit,
                 application_dirty, application_profile, algorithm_version,
                 port_name, baud_rate, dtr, usb_id
             FROM session",
            [],
            Columns::from_row,
        )
        .optional()?
        .and_then(Columns::decode)
        .ok_or(SessionFileError::InvalidMetadata)
}

impl Columns {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            session_id: row.get(0)?,
            started_at_unix_ms: row.get(1)?,
            application_version: row.get(2)?,
            application_commit: row.get(3)?,
            application_dirty: row.get(4)?,
            application_profile: row.get(5)?,
            algorithm_version: row.get(6)?,
            port_name: row.get(7)?,
            baud_rate: row.get(8)?,
            dtr: row.get(9)?,
            usb_id: row.get(10)?,
        })
    }

    fn decode(self) -> Option<SessionInfo> {
        let port = match (self.port_name, self.baud_rate, self.dtr) {
            (Some(name), Some(baud_rate), Some(dtr)) => Some(PortInfo {
                name,
                baud_rate: baud_rate.try_into().ok()?,
                dtr: decode_flag(dtr)?,
                usb_id: match self.usb_id {
                    Some(text) => Some(UsbId::parse(&text)?),
                    None => None,
                },
            }),
            (None, None, None) if self.usb_id.is_none() => None,
            _ => return None,
        };
        Some(SessionInfo {
            id: SessionId(Uuid::parse_str(&self.session_id).ok()?),
            started_at_unix_ms: self.started_at_unix_ms.try_into().ok()?,
            application: ApplicationInfo {
                version: self.application_version,
                commit: self.application_commit,
                dirty: match self.application_dirty {
                    Some(value) => Some(decode_flag(value)?),
                    None => None,
                },
                profile: self.application_profile,
            },
            algorithm_version: self.algorithm_version.try_into().ok()?,
            port,
        })
    }
}

fn decode_flag(value: i64) -> Option<bool> {
    match value {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}
