//! What the window shows, as plain texts and switches that need no window.

use crate::gear;
use hamownia_core::{DisconnectReason, Drivetrain, MeasurementStatus, Meters, Rejection};
use hamownia_infrastructure::live::{
    CurvePoint, FailedRequest, Indication, LOAD_LIMIT, MeasurementSummary, NotReady, Peak, Phase,
    RequestedTare, SessionState, StorageFailure,
};
use hamownia_infrastructure::session_file::SessionFileError;
use std::time::Duration;

/// The storage normally saves everything within about a second.
const LATE_STORAGE: Duration = Duration::from_secs(3);
pub const NO_VALUE: &str = "–";
const READY: &str = "Gotowy";
const TARING: &str = "Nie obciążaj, trwa tara";
/// A lost digit of the device time looks the same as a restart.
const RESTARTED: &str = "przerwany: restart płytki albo uszkodzona linia";

/// The connection as seen by the window.
#[derive(Debug, Clone, Copy)]
pub enum Connection<'a> {
    None,
    /// A failed attempt does not clear the previous session from the screen.
    Connecting {
        previous: Option<&'a SessionState>,
        /// Whether it ended because of an error in the program.
        broken: bool,
    },
    Session(&'a SessionState),
    /// The measurement thread ended because of an error in the program.
    Broken(&'a SessionState),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub status: Message,
    /// The usual status, when a warning about the load took its place.
    pub displaced: Option<String>,
    /// Why the last Start or tare had no effect.
    pub failed_request: Option<String>,
    pub storage: Option<Message>,
    pub can_connect: bool,
    pub can_disconnect: bool,
    pub can_start: bool,
    pub can_stop: bool,
    pub can_tare: bool,
    /// During a measurement the arm field is locked and shows this text.
    pub locked_arm: Option<String>,
    /// The same for the choice of the gear.
    pub locked_gear: Option<String>,
    pub rpm: Number,
    pub torque: Number,
    pub power: Number,
    /// In kilograms.
    pub load: Number,
    pub load_limit: String,
    pub warns_of_load: bool,
    /// Of the last measurement.
    pub maxima: Option<Maxima>,
    pub measurements: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Good,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Number {
    pub now: String,
    /// Shown only when there is no current value.
    pub last: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Maxima {
    pub title: String,
    pub torque: String,
    pub power: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub settings: String,
    pub samples: String,
    pub torque: String,
    pub power: String,
    pub saved: Message,
}

/// `has_settings` tells whether the operator has given a correct arm and gear.
pub fn describe(connection: Connection<'_>, has_settings: bool) -> Screen {
    let (state, broken) = match connection {
        Connection::None => (None, false),
        Connection::Connecting { previous, broken } => (previous, broken),
        Connection::Session(state) => (Some(state), false),
        Connection::Broken(state) => (Some(state), true),
    };
    let connected = match connection {
        Connection::Session(state) if state.phase == Phase::Connected => Some(state),
        _ => None,
    };
    let active = connected.and_then(SessionState::active_measurement);
    let ready = connected.is_some_and(|state| state.readiness.is_ok());
    let number = |indication: fn(&SessionState) -> Indication, decimals| {
        let mut indication = state.map(indication).unwrap_or_default();
        if broken {
            indication.now = None;
        }
        describe_number(indication, decimals)
    };
    let warning = connected.and_then(|state| state.load_warning);
    let usual = describe_status(connection);
    let (status, displaced) = match warning {
        // The button allows a Start also without this word.
        Some(load) => {
            let displaced = (usual.text != READY).then_some(usual.text);
            (describe_load_warning(load), displaced)
        }
        None => (usual, None),
    };
    Screen {
        status,
        displaced,
        failed_request: connected
            .and_then(|state| state.failed_request)
            .map(describe_failed_request),
        // Nobody knows any more whether the saving works. The window still shows the file.
        storage: (state.filter(|state| !broken || state.storage.failed)).map(describe_storage),
        can_connect: match connection {
            Connection::None | Connection::Broken(_) => true,
            Connection::Connecting { .. } => false,
            Connection::Session(state) => matches!(state.phase, Phase::Closed(_)),
        },
        can_disconnect: connected.is_some(),
        can_start: ready && active.is_none() && has_settings,
        can_stop: active.is_some(),
        can_tare: connected.is_some_and(|state| state.tare_allowed),
        locked_arm: active.map(|measurement| decimal(measurement.arm.value())),
        locked_gear: (active.and_then(|measurement| measurement.drivetrain)).map(gear::describe),
        rpm: number(|state| state.rpm, 0),
        torque: number(|state| state.torque, 2),
        power: number(|state| state.power, 2),
        load: number(|state| state.load, 1),
        load_limit: format!("granica {} kg", decimal(LOAD_LIMIT)),
        warns_of_load: warning.is_some(),
        maxima: (state.and_then(|state| state.measurements.last()))
            .map(|measurement| describe_maxima(measurement, broken)),
        measurements: state.map_or_else(Vec::new, |state| {
            let rows = state.measurements.iter();
            rows.map(|measurement| describe_row(state, measurement, broken))
                .collect()
        }),
    }
}

fn describe_status(connection: Connection<'_>) -> Message {
    let state = match connection {
        Connection::None => return Message::new(Tone::Plain, "Wybierz port i kliknij Połącz"),
        Connection::Connecting { .. } => return Message::new(Tone::Plain, "Łączę…"),
        Connection::Broken(_) => {
            return Message::new(Tone::Error, "Błąd wewnętrzny programu, sesja przerwana");
        }
        Connection::Session(state) => state,
    };
    if state.phase == Phase::Connected
        && let Some(message) = describe_missing_data(state)
    {
        return message;
    }
    let interrupted = !state.was_ready_again
        && (state.measurements.last())
            .is_some_and(|last| last.status == MeasurementStatus::DeviceRestarted);
    match (state.phase, state.active_measurement(), state.readiness) {
        (Phase::Connected, Some(active), _) if state.load_missing => Message::new(
            Tone::Warning,
            format!("Pomiar {} trwa, brak odczytu wagi", active.number),
        ),
        (Phase::Connected, Some(active), _) => {
            Message::new(Tone::Good, format!("Pomiar {} trwa", active.number))
        }
        (Phase::Connected, None, Ok(())) => Message::new(Tone::Good, READY),
        (Phase::Connected, None, Err(_)) if state.old_firmware => Message::new(
            Tone::Error,
            "Ten program płytki nie pozwala na pomiar: nie potwierdza tary ani świeżości wagi",
        ),
        (Phase::Connected, None, Err(_)) if state.requested_tare.is_some() => {
            describe_requested_tare(state.requested_tare)
        }
        (Phase::Connected, None, Err(NotReady::Taring)) if interrupted => Message::new(
            Tone::Error,
            format!("Pomiar {RESTARTED}. Odciąż i poczekaj na tarę"),
        ),
        (Phase::Connected, None, Err(_)) if interrupted => {
            Message::new(Tone::Error, format!("Pomiar {RESTARTED}"))
        }
        (Phase::Connected, None, Err(NotReady::Taring)) => Message::new(Tone::Warning, TARING),
        (Phase::Connected, None, Err(reason)) => Message::new(
            Tone::Warning,
            format!("Niegotowy: {}", describe_reason(reason)),
        ),
        (Phase::Closing(_), ..) => Message::new(Tone::Plain, "Zapisuję…"),
        (Phase::Closed(DisconnectReason::Requested), ..) => Message::new(Tone::Plain, "Rozłączono"),
        (Phase::Closed(DisconnectReason::ConnectionLost), ..) => {
            Message::new(Tone::Error, "Utracono połączenie z płytką")
        }
    }
}

/// Red would mean that something has ended.
fn describe_load_warning(load: f64) -> Message {
    let what = if load >= LOAD_LIMIT {
        "osiągnął granicę"
    } else {
        "blisko granicy"
    };
    let (load, limit) = (rounded(load, 1), decimal(LOAD_LIMIT));
    let text = format!("Nacisk {what}: {load} z {limit} kg");
    Message::new(Tone::Warning, text)
}

fn describe_requested_tare(tare: Option<RequestedTare>) -> Message {
    if tare == Some(RequestedTare::Unconfirmed) {
        Message::new(Tone::Error, "Brak potwierdzenia tary. Odciąż i ponów Tarę")
    } else {
        Message::new(Tone::Warning, TARING)
    }
}

/// `None` while the device sends anything, also when it cannot be understood.
fn describe_missing_data(state: &SessionState) -> Option<Message> {
    let Some(last_data) = state.last_data else {
        return Some(if state.silent {
            Message::new(Tone::Error, "Płytka nie przysyła danych")
        } else {
            Message::new(Tone::Plain, "Czekam na dane płytki")
        });
    };
    let silence = tenths(state.at.saturating_sub(last_data));
    let continues = match state.active_measurement() {
        Some(_) => ". Pomiar trwa",
        None => "",
    };
    (state.silent).then(|| {
        let text = format!("Brak danych od {silence} s{continues}");
        Message::new(Tone::Error, text)
    })
}

fn describe_failed_request(request: FailedRequest) -> String {
    match request {
        FailedRequest::StartRejected(reason) => {
            format!("Start odrzucony: {}", describe_reason(reason))
        }
        FailedRequest::TareRejected(reason) => {
            format!("Tara odrzucona: {}", describe_reason(reason))
        }
        FailedRequest::TareNotSent => "Nie wysłano tary, ponów".to_owned(),
    }
}

fn describe_reason(reason: NotReady) -> &'static str {
    match reason {
        NotReady::Taring => "trwa tara",
        NotReady::Session(rejection) => match rejection {
            Rejection::NotConnected => "brak połączenia",
            Rejection::MeasurementActive => "trwa pomiar",
            Rejection::NoActiveMeasurement => "nie ma pomiaru",
            Rejection::ArmNotSet => "nie podano ramienia",
            Rejection::DrivetrainNotSet => "nie podano biegu",
            Rejection::AwaitingConfirmation => "płytka nie potwierdziła polecenia",
            Rejection::NoFreshReading => "nie ma świeżego odczytu wagi",
            Rejection::ReadingTooOld => "ostatni odczyt jest zbyt stary",
        },
    }
}

fn describe_storage(state: &SessionState) -> Message {
    let storage = &state.storage;
    if storage.failed {
        let cause = (storage.cause.as_deref())
            .map(|cause| format!(" ({})", describe_storage_failure(cause)))
            .unwrap_or_default();
        let text = if storage.has_file {
            let saved = tenths(storage.saved_until);
            format!("BŁĄD ZAPISU. W pliku dane do {saved} s{cause}")
        } else {
            format!("BEZ ZAPISU{cause}")
        };
        return Message::new(Tone::Error, text);
    }
    if storage.closed {
        return Message::new(Tone::Good, "Sesja zapisana");
    }
    match storage.waiting {
        Some(waiting) if waiting >= LATE_STORAGE => Message::new(
            Tone::Warning,
            format!("Zapis opóźniony, czeka {} s danych", tenths(waiting)),
        ),
        Some(waiting) => Message::new(
            Tone::Plain,
            format!("Zapis działa, czeka {} s danych", tenths(waiting)),
        ),
        None => Message::new(Tone::Plain, "Zapis działa"),
    }
}

/// Names the results that would disappear with this session. `None` when there
/// are no such results. `broken` means the same as [`Connection::Broken`].
pub fn describe_unsaved(state: &SessionState, broken: bool) -> Option<String> {
    // Nobody will end this measurement and save its result any more.
    let abandoned = (state.active_measurement()).filter(|last| broken && last.samples > 0);
    let number = |measurement: &MeasurementSummary| measurement.number.to_string();
    let ended: Vec<_> = state.unsaved_measurements().map(number).collect();
    let mut all = ended.clone();
    all.extend(abandoned.map(number));
    let several = all.len() > 1;
    let numbers = join_numbers(&all)?;
    let unconfirmed = join_numbers(&ended).filter(|_| is_saving_unknown(state, broken));
    let results = match unconfirmed {
        Some(ended_numbers) => {
            let doubt = if ended.len() > 1 {
                format!("Nie wiadomo, czy pomiary {ended_numbers} są zapisane.")
            } else {
                format!("Nie wiadomo, czy pomiar {ended_numbers} jest zapisany.")
            };
            if abandoned.is_some() {
                format!("Pomiary {numbers} znikną z ekranu. {doubt}")
            } else if several {
                format!("{doubt} Znikną z ekranu.")
            } else {
                format!("{doubt} Zniknie z ekranu.")
            }
        }
        None if several => format!("Pomiary {numbers} nie są zapisane i znikną z ekranu."),
        None => format!("Pomiar {numbers} nie jest zapisany i zniknie z ekranu."),
    };
    let saved = tenths(state.storage.saved_until);
    let file = match abandoned {
        _ if !state.storage.has_file => "Pliku sesji nie ma.".to_owned(),
        // The storage may still have saved what waited for it.
        Some(abandoned) if !state.storage.failed => format!(
            "W pliku są surowe dane co najmniej do {saved} s, ale bez wyniku pomiaru {}.",
            abandoned.number
        ),
        None if is_saving_unknown(state, broken) => {
            format!("W pliku są dane co najmniej do {saved} s.")
        }
        _ => format!("W pliku są dane do {saved} s."),
    };
    Some(format!("{results} {file}"))
}

/// After an error of the program the storage saves what waits for it, but nobody
/// tells the window whether that succeeded.
fn is_saving_unknown(state: &SessionState, broken: bool) -> bool {
    broken && state.storage.has_file && !state.storage.failed
}

/// "1, 2 i 3", or `None` without any numbers.
fn join_numbers(numbers: &[String]) -> Option<String> {
    let (last, others) = numbers.split_last()?;
    if others.is_empty() {
        return Some(last.clone());
    }
    Some(format!("{} i {last}", others.join(", ")))
}

fn describe_storage_failure(failure: &StorageFailure) -> String {
    match failure {
        StorageFailure::Write(error) => describe_file_error(error),
        StorageFailure::Overloaded { .. } => "zapis nie nadążał za danymi".to_owned(),
        StorageFailure::Internal => "błąd wewnętrzny programu".to_owned(),
    }
}

/// The explanation of the system or of SQLite, without a translation.
fn describe_file_error(error: &SessionFileError) -> String {
    match error {
        SessionFileError::File(cause) => cause.to_string(),
        SessionFileError::Database(cause) => cause.clone(),
        other => format!("{other:?}"),
    }
}

fn describe_number(indication: Indication, decimals: usize) -> Number {
    let text = |value| rounded(value, decimals);
    match indication {
        Indication {
            now: Some(value), ..
        } => Number {
            now: text(value),
            last: None,
        },
        Indication { now: None, last } => Number {
            now: NO_VALUE.to_owned(),
            last: last.map(|value| format!("ostatnio {}", text(value))),
        },
    }
}

fn describe_maxima(measurement: &MeasurementSummary, broken: bool) -> Maxima {
    let status = match measurement.status {
        MeasurementStatus::Active if broken => "przerwany: błąd programu",
        MeasurementStatus::Active => "trwa",
        MeasurementStatus::Stopped => "zakończony",
        MeasurementStatus::ConnectionLost => "przerwany: utrata połączenia",
        MeasurementStatus::DeviceRestarted => RESTARTED,
    };
    Maxima {
        title: format!("Pomiar {}, {status}", measurement.number),
        torque: describe_peak(measurement.max_torque, "N·m"),
        power: describe_peak(measurement.max_power, "KM"),
    }
}

fn describe_row(state: &SessionState, measurement: &MeasurementSummary, broken: bool) -> Row {
    let active = measurement.status == MeasurementStatus::Active;
    let saved = if active && !broken {
        Message::new(Tone::Plain, "trwa")
    } else if state.is_saved(measurement) {
        Message::new(Tone::Good, "zapisany")
    } else if !active && is_saving_unknown(state, broken) {
        Message::new(Tone::Warning, "zapis niepotwierdzony")
    } else if broken || state.storage.failed {
        Message::new(Tone::Error, "niezapisany")
    } else {
        Message::new(Tone::Plain, "czeka na zapis")
    };
    Row {
        title: format!("Pomiar {}", measurement.number),
        settings: describe_settings(measurement.drivetrain, measurement.arm),
        samples: match measurement.samples {
            0 => "bez próbek".to_owned(),
            count => format!("próbki: {count}"),
        },
        torque: describe_peak(measurement.max_torque, "N·m"),
        power: describe_peak(measurement.max_power, "KM"),
        saved,
    }
}

fn describe_settings(drivetrain: Option<Drivetrain>, arm: Meters) -> String {
    let arm = format!("ramię {} m", decimal(arm.value()));
    match drivetrain.map(gear::describe) {
        Some(gear) => format!("{gear}, {arm}"),
        None => arm,
    }
}

/// The same form as in `hamownia-cli replay`.
pub fn describe_peak(peak: Option<Peak>, unit: &str) -> String {
    match peak {
        Some(peak) => format!(
            "{} {unit} przy {} RPM",
            rounded(peak.value, 2),
            decimal(peak.rpm)
        ),
        None => NO_VALUE.to_owned(),
    }
}

/// One sample, with the time since Start.
pub fn describe_sample(sample: Option<&CurvePoint>) -> Maxima {
    let texts = sample.map(|sample| {
        [
            format!(
                "{} N·m przy {} RPM",
                rounded(sample.torque, 2),
                decimal(sample.rpm)
            ),
            format!(
                "{} KM po {} s",
                rounded(sample.power, 2),
                tenths(sample.elapsed)
            ),
        ]
    });
    let [torque, power] = texts.unwrap_or_else(|| [NO_VALUE, NO_VALUE].map(str::to_owned));
    Maxima {
        title: String::new(),
        torque,
        power,
    }
}

/// Whole tenths that have passed, so that saved data are never overstated.
fn tenths(time: Duration) -> String {
    let tenths = time.as_millis() / 100;
    format!("{},{}", tenths / 10, tenths % 10)
}

pub fn rounded(value: f64, decimals: usize) -> String {
    format!("{value:.decimals$}").replace('.', ",")
}

pub fn decimal(value: f64) -> String {
    value.to_string().replace('.', ",")
}

impl Message {
    fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hamownia_core::{Chain, Gear};
    use hamownia_infrastructure::live::StorageState;
    use std::sync::Arc;

    fn meters(value: f64) -> Meters {
        Meters::new(value).unwrap()
    }

    fn sixth_gear() -> Drivetrain {
        Drivetrain::from_gear(Gear::new(6).unwrap(), Chain::default())
    }

    fn ready() -> SessionState {
        SessionState {
            readiness: Ok(()),
            arm: Some(meters(0.5)),
            drivetrain: Some(sixth_gear()),
            last_data: Some(Duration::ZERO),
            storage: StorageState {
                has_file: true,
                ..StorageState::default()
            },
            ..SessionState::default()
        }
    }

    fn measurement(number: usize, status: MeasurementStatus) -> MeasurementSummary {
        MeasurementSummary {
            number,
            arm: meters(0.5),
            drivetrain: Some(sixth_gear()),
            status,
            samples: 2,
            max_torque: Some(Peak {
                value: 19.6133,
                rpm: 6000.0,
            }),
            max_power: Some(Peak {
                value: 24.4346,
                rpm: 10_000.5,
            }),
        }
    }

    fn describe_session(state: &SessionState) -> Screen {
        describe(Connection::Session(state), true)
    }

    fn message(tone: Tone, text: &str) -> Message {
        Message::new(tone, text)
    }

    #[test]
    fn status_and_start_button_follow_the_same_readiness() {
        for (readiness, text) in [
            (Ok(()), "Gotowy"),
            (Err(NotReady::Taring), "Nie obciążaj, trwa tara"),
            (
                Err(NotReady::Session(Rejection::NoFreshReading)),
                "Niegotowy: nie ma świeżego odczytu wagi",
            ),
            (
                Err(NotReady::Session(Rejection::ReadingTooOld)),
                "Niegotowy: ostatni odczyt jest zbyt stary",
            ),
        ] {
            let state = SessionState {
                readiness,
                ..ready()
            };
            let screen = describe_session(&state);
            assert_eq!(screen.status.text, text);
            assert_eq!(screen.can_start, readiness.is_ok(), "{text}");
            assert!(!screen.can_stop && screen.can_disconnect && !screen.can_connect);
        }
    }

    #[test]
    fn tare_button_follows_the_session_and_needs_no_arm() {
        let mut state = ready();
        assert!(!describe_session(&state).can_tare);
        state.tare_allowed = true;
        assert!(describe(Connection::Session(&state), false).can_tare);
        for connection in [
            Connection::None,
            Connection::Connecting {
                previous: Some(&state),
                broken: false,
            },
            Connection::Broken(&state),
        ] {
            assert!(!describe(connection, true).can_tare, "{connection:?}");
        }
        state.phase = Phase::Closing(DisconnectReason::Requested);
        assert!(!describe_session(&state).can_tare);
    }

    #[test]
    fn requested_tare_is_described_until_the_device_is_ready() {
        // An earlier restart is not the reason of this tare.
        let restarted = vec![measurement(1, MeasurementStatus::DeviceRestarted)];
        for measurements in [Vec::new(), restarted] {
            let mut state = SessionState {
                readiness: Err(NotReady::Taring),
                requested_tare: Some(RequestedTare::Awaited),
                measurements,
                ..ready()
            };
            let awaited = message(Tone::Warning, "Nie obciążaj, trwa tara");
            assert_eq!(describe_session(&state).status, awaited);
            state.requested_tare = Some(RequestedTare::Unconfirmed);
            let text = "Brak potwierdzenia tary. Odciąż i ponów Tarę";
            let screen = describe_session(&state);
            assert_eq!(screen.status, message(Tone::Error, text));
            assert!(!screen.can_start);
            state.silent = true;
            assert!(
                (describe_session(&state).status.text).starts_with("Brak danych od"),
                "{state:?}"
            );
        }
    }

    #[test]
    fn failed_start_and_tare_are_explained() {
        let active = NotReady::Session(Rejection::MeasurementActive);
        for (request, text) in [
            (
                FailedRequest::StartRejected(NotReady::Taring),
                "Start odrzucony: trwa tara",
            ),
            (
                FailedRequest::TareRejected(active),
                "Tara odrzucona: trwa pomiar",
            ),
            (FailedRequest::TareNotSent, "Nie wysłano tary, ponów"),
        ] {
            let state = SessionState {
                failed_request: Some(request),
                ..ready()
            };
            let shown = describe_session(&state).failed_request;
            assert_eq!(shown.as_deref(), Some(text));
        }
    }

    #[test]
    fn start_needs_a_correct_arm_and_gear_in_the_window() {
        let screen = describe(Connection::Session(&ready()), false);
        assert!(!screen.can_start);
    }

    #[test]
    fn active_measurement_locks_the_arm_and_allows_only_a_stop() {
        let state = SessionState {
            measurements: vec![measurement(1, MeasurementStatus::Active)],
            ..ready()
        };
        let screen = describe_session(&state);
        assert_eq!(screen.status, message(Tone::Good, "Pomiar 1 trwa"));
        assert!(screen.can_stop && !screen.can_start);
        assert_eq!(screen.locked_arm.as_deref(), Some("0,5"));
        assert_eq!(screen.locked_gear.as_deref(), Some("6. bieg, 14/52"));
        assert_eq!(screen.measurements[0].saved.text, "trwa");
        assert_eq!(screen.maxima.unwrap().title, "Pomiar 1, trwa");
        // A missing reading does not take the Stop away.
        let state = SessionState {
            readiness: Err(NotReady::Taring),
            ..state
        };
        assert!(describe_session(&state).can_stop);
    }

    #[test]
    fn old_value_is_never_shown_as_the_current_one() {
        let indication = |now| Indication {
            now,
            last: Some(20.1),
        };
        let mut state = ready();
        state.torque = indication(Some(20.1));
        let shown = describe_session(&state).torque;
        assert_eq!((shown.now.as_str(), shown.last), ("20,10", None));
        state.torque = indication(None);
        let shown = describe_session(&state).torque;
        let last = Some("ostatnio 20,10".to_owned());
        assert_eq!((shown.now.as_str(), shown.last), ("–", last));
        // Nobody measures any more after an error of the thread.
        state.torque = indication(Some(20.1));
        let shown = describe(Connection::Broken(&state), true).torque;
        assert_eq!(shown.now, "–");
    }

    /// As `Indicators` describes a load rounded to one decimal.
    fn loaded(load: f64) -> SessionState {
        SessionState {
            load: Indication {
                now: Some(load),
                last: Some(load),
            },
            load_warning: Some(load.abs()).filter(|load| *load >= 7.0),
            ..ready()
        }
    }

    #[test]
    fn warning_agrees_with_the_shown_load() {
        for (load, shown, text) in [
            (6.9, "6,9", None),
            (7.0, "7,0", Some("Nacisk blisko granicy: 7,0 z 9 kg")),
            (8.3, "8,3", Some("Nacisk blisko granicy: 8,3 z 9 kg")),
            (8.9, "8,9", Some("Nacisk blisko granicy: 8,9 z 9 kg")),
            (9.0, "9,0", Some("Nacisk osiągnął granicę: 9,0 z 9 kg")),
            (9.3, "9,3", Some("Nacisk osiągnął granicę: 9,3 z 9 kg")),
        ] {
            for (load, shown) in [(load, shown.to_owned()), (-load, format!("-{shown}"))] {
                let screen = describe_session(&loaded(load));
                assert_eq!(screen.load.now, shown);
                assert_eq!(screen.warns_of_load, text.is_some(), "{shown}");
                let status = match text {
                    Some(text) => message(Tone::Warning, text),
                    None => message(Tone::Good, "Gotowy"),
                };
                assert_eq!(screen.status, status);
                // Only the button tells about the readiness.
                assert!(screen.can_start && screen.displaced.is_none());
                assert_eq!(screen.load_limit, "granica 9 kg");
            }
        }
    }

    #[test]
    fn warning_keeps_every_other_state_below() {
        let not_ready = |rejection| Err(NotReady::Session(rejection));
        let interrupted = "Pomiar przerwany: restart płytki albo uszkodzona linia";
        let states = [
            (
                SessionState {
                    measurements: vec![measurement(2, MeasurementStatus::Active)],
                    ..loaded(7.4)
                },
                "Pomiar 2 trwa",
            ),
            (
                SessionState {
                    readiness: not_ready(Rejection::ArmNotSet),
                    ..loaded(7.4)
                },
                "Niegotowy: nie podano ramienia",
            ),
            (
                SessionState {
                    readiness: not_ready(Rejection::NoFreshReading),
                    ..loaded(7.4)
                },
                "Niegotowy: nie ma świeżego odczytu wagi",
            ),
            (
                SessionState {
                    readiness: Err(NotReady::Taring),
                    requested_tare: Some(RequestedTare::Awaited),
                    ..loaded(7.4)
                },
                "Nie obciążaj, trwa tara",
            ),
            (
                SessionState {
                    readiness: Err(NotReady::Taring),
                    requested_tare: Some(RequestedTare::Unconfirmed),
                    ..loaded(7.4)
                },
                "Brak potwierdzenia tary. Odciąż i ponów Tarę",
            ),
            (
                SessionState {
                    readiness: not_ready(Rejection::NoFreshReading),
                    measurements: vec![measurement(1, MeasurementStatus::DeviceRestarted)],
                    ..loaded(7.4)
                },
                interrupted,
            ),
        ];
        for (mut state, displaced) in states {
            state.failed_request = Some(FailedRequest::TareNotSent);
            state.storage.failed = true;
            let screen = describe_session(&state);
            assert_eq!(screen.status.text, "Nacisk blisko granicy: 7,4 z 9 kg");
            assert_eq!(screen.displaced.as_deref(), Some(displaced));
            assert_eq!(screen.can_stop, state.active_measurement().is_some());
            assert!(screen.failed_request.is_some() && screen.storage.is_some());
        }
    }

    #[test]
    fn warning_ends_with_the_connection() {
        let state = loaded(7.4);
        let mut closed = loaded(7.4);
        closed.phase = Phase::Closed(DisconnectReason::Requested);
        for connection in [
            Connection::Broken(&state),
            Connection::Session(&closed),
            Connection::Connecting {
                previous: Some(&closed),
                broken: false,
            },
        ] {
            let screen = describe(connection, true);
            assert!(!screen.status.text.starts_with("Nacisk"), "{connection:?}");
            assert!(!screen.warns_of_load && screen.displaced.is_none());
        }
        let load = describe(Connection::Broken(&state), true).load;
        assert_eq!(load.last.as_deref(), Some("ostatnio 7,4"));
    }

    #[test]
    fn rows_and_maxima_describe_every_measurement() {
        let empty = MeasurementSummary {
            samples: 0,
            max_torque: None,
            max_power: None,
            ..measurement(2, MeasurementStatus::DeviceRestarted)
        };
        let mut state = SessionState {
            measurements: vec![measurement(1, MeasurementStatus::Stopped), empty],
            ..ready()
        };
        state.storage.saved_measurements = 1;
        let screen = describe_session(&state);
        let first = &screen.measurements[0];
        assert_eq!(first.settings, "6. bieg, 14/52, ramię 0,5 m");
        assert_eq!(first.torque, "19,61 N·m przy 6000 RPM");
        assert_eq!(first.power, "24,43 KM przy 10000,5 RPM");
        assert_eq!(first.saved, message(Tone::Good, "zapisany"));
        let second = &screen.measurements[1];
        assert_eq!(
            (second.samples.as_str(), second.torque.as_str()),
            ("bez próbek", "–")
        );
        assert_eq!(second.saved, message(Tone::Plain, "czeka na zapis"));
        let maxima = screen.maxima.unwrap();
        let title = "Pomiar 2, przerwany: restart płytki albo uszkodzona linia";
        assert_eq!(
            (maxima.title.as_str(), maxima.torque.as_str()),
            (title, "–")
        );
    }

    #[test]
    fn error_of_the_program_leaves_the_measurement_without_a_result() {
        let measurements = vec![
            measurement(1, MeasurementStatus::Stopped),
            measurement(2, MeasurementStatus::Active),
        ];
        let mut state = SessionState {
            measurements,
            ..ready()
        };
        state.storage.saved_measurements = 1;
        state.storage.saved_until = Duration::from_millis(41_050);
        // Also while the operator already connects again.
        let connecting = Connection::Connecting {
            previous: Some(&state),
            broken: true,
        };
        for connection in [Connection::Broken(&state), connecting] {
            let screen = describe(connection, true);
            let title = "Pomiar 2, przerwany: błąd programu";
            assert_eq!(screen.maxima.unwrap().title, title);
            assert_eq!(screen.measurements[0].saved.text, "zapisany");
            let unsaved = message(Tone::Error, "niezapisany");
            assert_eq!(screen.measurements[1].saved, unsaved);
            // It may no longer be true that the saving works.
            assert_eq!(screen.storage, None);
        }
        let lost = "Pomiar 2 nie jest zapisany i zniknie z ekranu.";
        let question = |state: &SessionState| describe_unsaved(state, true).unwrap();
        assert_eq!(
            question(&state),
            format!(
                "{lost} W pliku są surowe dane co najmniej do 41,0 s, ale bez wyniku pomiaru 2."
            )
        );
        assert_eq!(describe_unsaved(&state, false), None);

        state.storage.failed = true;
        let shown = describe(Connection::Broken(&state), true).storage;
        let text = "BŁĄD ZAPISU. W pliku dane do 41,0 s";
        assert_eq!(shown, Some(message(Tone::Error, text)));
        assert_eq!(
            question(&state),
            format!("{lost} W pliku są dane do 41,0 s.")
        );

        state.storage.has_file = false;
        let shown = describe(Connection::Broken(&state), true).storage;
        assert_eq!(shown, Some(message(Tone::Error, "BEZ ZAPISU")));
        assert_eq!(question(&state), format!("{lost} Pliku sesji nie ma."));

        state.measurements[1].samples = 0;
        assert_eq!(describe_unsaved(&state, true), None);
    }

    #[test]
    fn error_of_the_program_leaves_an_ended_measurement_unconfirmed() {
        let mut state = SessionState {
            measurements: vec![
                measurement(1, MeasurementStatus::Stopped),
                measurement(2, MeasurementStatus::Stopped),
                measurement(3, MeasurementStatus::Stopped),
            ],
            ..ready()
        };
        state.storage.saved_measurements = 1;
        state.storage.saved_until = Duration::from_millis(40_500);
        let saved = |state: &SessionState| {
            let rows = describe(Connection::Broken(state), true).measurements;
            rows.into_iter().map(|row| row.saved).collect::<Vec<_>>()
        };
        let question = |state: &SessionState| describe_unsaved(state, true).unwrap();
        let unconfirmed = message(Tone::Warning, "zapis niepotwierdzony");
        let first = message(Tone::Good, "zapisany");
        assert_eq!(
            saved(&state),
            [first.clone(), unconfirmed.clone(), unconfirmed.clone()]
        );
        let file = "W pliku są dane co najmniej do 40,5 s.";
        assert_eq!(
            question(&state),
            format!("Nie wiadomo, czy pomiary 2 i 3 są zapisane. Znikną z ekranu. {file}")
        );
        // Without the error the storage will still tell.
        let waiting = message(Tone::Plain, "czeka na zapis");
        assert_eq!(describe_session(&state).measurements[1].saved, waiting);
        let text = describe_unsaved(&state, false).unwrap();
        assert!(text.starts_with("Pomiary 2 i 3 nie są zapisane"), "{text}");

        // The last one had no end, so it certainly has no result.
        state.measurements[2].status = MeasurementStatus::Active;
        let unsaved = message(Tone::Error, "niezapisany");
        assert_eq!(saved(&state), [first.clone(), unconfirmed, unsaved.clone()]);
        assert_eq!(
            question(&state),
            "Pomiary 2 i 3 znikną z ekranu. Nie wiadomo, czy pomiar 2 jest zapisany. \
             W pliku są surowe dane co najmniej do 40,5 s, ale bez wyniku pomiaru 3."
        );
        state.measurements.pop();
        assert_eq!(
            question(&state),
            format!("Nie wiadomo, czy pomiar 2 jest zapisany. Zniknie z ekranu. {file}")
        );

        // A known failure leaves no doubt.
        state.storage.failed = true;
        assert_eq!(saved(&state), [first.clone(), unsaved.clone()]);
        let lost = "Pomiar 2 nie jest zapisany i zniknie z ekranu.";
        assert_eq!(
            question(&state),
            format!("{lost} W pliku są dane do 40,5 s.")
        );
        state.storage.has_file = false;
        assert_eq!(saved(&state), [first, unsaved]);
        assert_eq!(question(&state), format!("{lost} Pliku sesji nie ma."));
    }

    #[test]
    fn storage_tells_what_is_really_in_the_file() {
        let seconds = |tenths: u64| Some(Duration::from_millis(100 * tenths));
        for (waiting, tone, text) in [
            (None, Tone::Plain, "Zapis działa"),
            (seconds(6), Tone::Plain, "Zapis działa, czeka 0,6 s danych"),
            (
                Some(Duration::from_millis(2999)),
                Tone::Plain,
                "Zapis działa, czeka 2,9 s danych",
            ),
            (
                seconds(30),
                Tone::Warning,
                "Zapis opóźniony, czeka 3,0 s danych",
            ),
        ] {
            let mut state = ready();
            state.storage.waiting = waiting;
            assert_eq!(
                describe_session(&state).storage,
                Some(message(tone, text)),
                "{waiting:?}"
            );
        }
        let mut state = ready();
        state.phase = Phase::Closed(DisconnectReason::Requested);
        state.storage.closed = true;
        let saved = message(Tone::Good, "Sesja zapisana");
        assert_eq!(describe_session(&state).storage, Some(saved));
    }

    #[test]
    fn storage_failure_stays_on_the_screen_and_allows_the_next_start() {
        let mut state = SessionState {
            measurements: vec![measurement(1, MeasurementStatus::Stopped)],
            ..ready()
        };
        state.storage.saved_until = Duration::from_millis(41_090);
        state.storage.failed = true;
        let screen = describe_session(&state);
        let text = "BŁĄD ZAPISU. W pliku dane do 41,0 s";
        assert_eq!(screen.storage, Some(message(Tone::Error, text)));
        assert_eq!(
            screen.measurements[0].saved,
            message(Tone::Error, "niezapisany")
        );
        assert!(screen.can_start);

        let error = SessionFileError::Database("disk full".to_owned());
        state.storage.cause = Some(Arc::new(StorageFailure::Write(error)));
        state.phase = Phase::Closed(DisconnectReason::Requested);
        let shown = describe_session(&state).storage.unwrap();
        assert_eq!(shown, message(Tone::Error, &format!("{text} (disk full)")));
    }

    #[test]
    fn missing_file_is_shown_from_the_beginning() {
        let error = SessionFileError::Database("disk full".to_owned());
        let mut state = ready();
        state.storage = StorageState {
            failed: true,
            cause: Some(Arc::new(StorageFailure::Write(error))),
            ..StorageState::default()
        };
        let screen = describe_session(&state);
        let text = "BEZ ZAPISU (disk full)";
        assert_eq!(screen.storage, Some(message(Tone::Error, text)));
        assert!(screen.can_start);
    }

    #[test]
    fn silence_is_described_by_its_length_and_the_measurement() {
        let mut state = ready();
        state.at = Duration::from_millis(6300);
        state.last_data = Some(Duration::from_millis(5300));
        assert_eq!(describe_session(&state).status.text, "Gotowy");
        state.silent = true;
        let text = "Brak danych od 1,0 s";
        assert_eq!(describe_session(&state).status, message(Tone::Error, text));
        state.measurements = vec![measurement(1, MeasurementStatus::Active)];
        let screen = describe_session(&state);
        assert_eq!(screen.status.text, "Brak danych od 1,0 s. Pomiar trwa");
        assert!(screen.can_stop);

        state = SessionState::default();
        let waiting = message(Tone::Plain, "Czekam na dane płytki");
        assert_eq!(describe_session(&state).status, waiting);
        state.silent = true;
        let text = "Płytka nie przysyła danych";
        assert_eq!(describe_session(&state).status, message(Tone::Error, text));
    }

    #[test]
    fn missing_load_is_a_warning_only_in_a_measurement_with_data() {
        let mut state = SessionState {
            measurements: vec![measurement(1, MeasurementStatus::Active)],
            load_missing: true,
            ..ready()
        };
        let screen = describe_session(&state);
        let missing = message(Tone::Warning, "Pomiar 1 trwa, brak odczytu wagi");
        assert_eq!(screen.status, missing);
        assert!(screen.can_stop);
        state.silent = true;
        let text = describe_session(&state).status.text;
        assert!(text.starts_with("Brak danych od"), "{text}");
    }

    #[test]
    fn restart_explains_the_interruption_and_what_to_do() {
        let mut state = ready();
        state.measurements = vec![measurement(1, MeasurementStatus::DeviceRestarted)];
        let interrupted = "Pomiar przerwany: restart płytki albo uszkodzona linia";
        for (readiness, text) in [
            (
                Err(NotReady::Taring),
                format!("{interrupted}. Odciąż i poczekaj na tarę"),
            ),
            (
                Err(NotReady::Session(Rejection::NoFreshReading)),
                interrupted.to_owned(),
            ),
            (Ok(()), "Gotowy".to_owned()),
        ] {
            state.readiness = readiness;
            assert_eq!(describe_session(&state).status.text, text);
        }
    }

    #[test]
    fn old_firmware_explains_why_there_is_no_start() {
        let state = SessionState {
            old_firmware: true,
            readiness: Err(NotReady::Taring),
            ..ready()
        };
        let screen = describe_session(&state);
        assert!(
            screen
                .status
                .text
                .starts_with("Ten program płytki nie pozwala")
        );
        assert!(!screen.can_start);
    }

    #[test]
    fn only_results_missing_from_the_file_need_a_question() {
        let stopped = |number| measurement(number, MeasurementStatus::Stopped);
        let empty = MeasurementSummary {
            samples: 0,
            ..stopped(3)
        };
        let mut state = ready();
        state.storage.saved_until = Duration::from_millis(41_050);
        for (measurements, saved, expected) in [
            (vec![], 0, None),
            (vec![empty], 0, None),
            (vec![stopped(1), stopped(2)], 2, None),
            (
                vec![stopped(1), stopped(2)],
                1,
                Some("Pomiar 2 nie jest zapisany i zniknie z ekranu. W pliku są dane do 41,0 s."),
            ),
            (
                vec![stopped(1), stopped(2)],
                0,
                Some("Pomiary 1 i 2 nie są zapisane i znikną z ekranu. W pliku są dane do 41,0 s."),
            ),
        ] {
            state.measurements = measurements;
            state.storage.saved_measurements = saved;
            assert_eq!(describe_unsaved(&state, false).as_deref(), expected);
        }
        state.measurements = vec![stopped(1), stopped(2), empty, stopped(4)];
        state.storage = StorageState::default();
        assert_eq!(
            describe_unsaved(&state, false).unwrap(),
            "Pomiary 1, 2 i 4 nie są zapisane i znikną z ekranu. Pliku sesji nie ma."
        );
    }

    #[test]
    fn connecting_is_possible_only_after_the_previous_session_is_saved() {
        let mut state = ready();
        for (phase, possible) in [
            (Phase::Connected, false),
            (Phase::Closing(DisconnectReason::Requested), false),
            (Phase::Closed(DisconnectReason::ConnectionLost), true),
        ] {
            state.phase = phase;
            let screen = describe_session(&state);
            assert_eq!(screen.can_connect, possible, "{phase:?}");
            assert_eq!(screen.can_start, phase == Phase::Connected, "{phase:?}");
        }
        assert!(describe(Connection::None, false).can_connect);
        // The previous results stay visible during another attempt.
        state.measurements = vec![measurement(1, MeasurementStatus::Stopped)];
        let screen = describe(
            Connection::Connecting {
                previous: Some(&state),
                broken: false,
            },
            false,
        );
        assert!(!screen.can_connect && !screen.can_disconnect);
        assert_eq!(screen.measurements.len(), 1);
    }
}
