use crate::arm;
use crate::chart::{Chart, Scale};
use crate::comparison::{Choice, Comparison};
use crate::gear::{GearChoice, mark_wrong};
use crate::link::{Attempt, CreateFile, Link, Progress};
use crate::paint::{self, Button, announce, fit, keep_list_width, put};
use crate::screen::{
    Connection, Maxima, Screen, Tone, decimal, describe, describe_sample, describe_unsaved,
};
use crate::theme::{
    GROUND, Look, ORANGE, PANEL, PLATE_OFF, Places, RED_TEXT, TEXT, TEXT_DIM, YELLOW, bold, narrow,
    narrow_bold, regular,
};
use crate::view::{
    draw_chart_buttons, draw_maxima, draw_numbers, draw_rows, draw_status, draw_storage,
    place_choice,
};
use crate::viewport::{Series, Viewport};
use eframe::egui::accesskit::Role;
use eframe::egui::{
    self, Align, Align2, Color32, ComboBox, Context, Frame, Id, Key, Layout, Modal, Popup, Rect,
    RichText, Stroke, TextEdit, Ui, UiBuilder, ViewportCommand, WidgetInfo, pos2, vec2,
};
use hamownia_core::{Drivetrain, Meters};
use hamownia_infrastructure::live::{MeasurementSummary, OperatorRequest, SessionState};
use hamownia_infrastructure::serial::{PortDescription, Ports};
use hamownia_infrastructure::settings::{
    Settings, SettingsFile, SettingsSaver, Unread, WindowSettings,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// About 30 times a second while something may change on its own.
const REFRESH: Duration = Duration::from_millis(33);
/// How long the operator waits for the disk before the window may close anyway,
/// in seconds.
const CLOSING_WAIT: f64 = 5.0;
/// The longest time between the clicks of a double one, in seconds. The same as
/// the default of Windows.
const DOUBLE_CLICK: f64 = 0.5;
/// How long the closing window waits for its settings, after the session.
const SETTINGS_WAIT: Duration = Duration::from_secs(1);
const START_KEY: Key = Key::F5;
const STOP_KEY: Key = Key::F8;

/// What differs between the program of the operator, the trial window and tests.
pub struct Setup<P> {
    pub ports: P,
    /// Creates the file of a session that has just begun.
    pub create_file: Box<CreateFile>,
    /// A note that never leaves the screen.
    pub banner: Option<String>,
    /// Called with the path of every file whose session has ended. Not called
    /// when there is no file or the operator did not wait for it.
    pub session_ended: Box<dyn FnMut(&Path)>,
    /// The letters of the window. Without this file it uses those of egui.
    pub font: Option<PathBuf>,
    /// What is remembered from the previous run and where it will be saved.
    pub settings: SettingsFile,
}

pub struct App<P> {
    look: Look,
    ports: Arc<P>,
    create_file: Arc<CreateFile>,
    banner: Option<String>,
    session_ended: Box<dyn FnMut(&Path)>,
    /// The answer of the system to the last request for the list.
    listed: Result<Vec<PortDescription>, String>,
    port: Option<String>,
    /// The last chosen port, also when it is no longer in the list.
    wanted_port: Option<String>,
    arm_text: String,
    /// The arm is from the previous run. Nobody has changed or used it yet.
    is_arm_remembered: bool,
    gear: GearChoice,
    attempt: Option<Attempt>,
    link: Option<Link>,
    /// The measurement to compare with.
    choice: Choice,
    /// What is visible on the chart. It stays also in the next session.
    view: Viewport,
    /// The axes of the measurement that lasts, with what they were chosen for.
    scale: Option<(ScaleBasis, Scale)>,
    broken: bool,
    /// Whether the end of the current session has been reported.
    end_reported: bool,
    /// A failed operation, until the next one.
    problem: Option<String>,
    /// The operator asked for a new session, which would remove unsaved results.
    confirms_reconnection: bool,
    /// When Connect or Disconnect was last used, in the time of the window.
    connection_clicked_at: f64,
    closing: Closing,
    /// As they will be saved. The port, the arm and the gear are not what the
    /// fields show, but what has worked.
    settings: Settings,
    /// `None` after the end of the program.
    saver: Option<SettingsSaver>,
    /// Measurements of the current session whose arm and gear are already
    /// remembered.
    remembered_starts: usize,
}

/// The axes only grow in a measurement as long as all this stays the same.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ScaleBasis {
    compared: Option<MeasurementSummary>,
    shows_torque: bool,
    shows_power: bool,
}

/// The way from a request to close the window to its end.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Closing {
    NotRequested,
    /// The session is being ended and saved since this time of the window.
    Saving {
        since: f64,
    },
    /// The session has ended, but some results are not in the file.
    Asking,
    /// Nothing stops the window any more.
    Allowed {
        waits: bool,
    },
}

impl<P: Ports + Send + Sync + 'static> App<P> {
    pub fn new(setup: Setup<P>) -> Self {
        let settings = setup.settings.settings.clone();
        let mut app = Self {
            look: Look::new(setup.font),
            ports: Arc::new(setup.ports),
            create_file: Arc::from(setup.create_file),
            banner: setup.banner,
            session_ended: setup.session_ended,
            listed: Ok(Vec::new()),
            port: None,
            wanted_port: settings.port.clone(),
            arm_text: (settings.arm).map_or_else(String::new, |arm| decimal(arm.value())),
            is_arm_remembered: settings.arm.is_some(),
            gear: GearChoice::new(settings.gear),
            attempt: None,
            link: None,
            choice: Choice::default(),
            view: Viewport::restore(settings.chart),
            scale: None,
            broken: false,
            end_reported: false,
            problem: setup.settings.unread.map(describe_unread),
            confirms_reconnection: false,
            connection_clicked_at: f64::NEG_INFINITY,
            closing: Closing::NotRequested,
            settings,
            saver: Some(setup.settings.start_saver()),
            remembered_starts: 0,
        };
        app.list_ports();
        app
    }

    /// Follows the session and the closing of the window. Works also when the
    /// window is minimized and nothing is drawn.
    pub fn update(&mut self, ctx: &Context) {
        self.follow_session();
        self.follow_window(ctx);
        self.follow_closing(ctx);
        if self.attempt.is_some() || self.has_open_session() {
            ctx.request_repaint_after(REFRESH);
        }
    }

    /// Draws the whole window and carries out what the operator chose. Expects
    /// [`Self::update`] before every call.
    pub fn draw(&mut self, ui: &mut Ui) {
        let window = ui.max_rect();
        ui.painter().rect_filled(window, 0.0, GROUND);
        let places = Places::arrange(window, self.view.is_large);
        if !self.look.prepare(ui.ctx(), places.unit) {
            return;
        }
        // Asked before drawing, in which Escape closes an open list.
        let has_open_list = Popup::is_any_open(ui.ctx());
        // The fields for the arm and the gear come before every Start, which uses
        // their contents.
        let screen = self.describe();
        self.draw_footer(ui, &places, &screen);
        let screen = self.describe();
        if !self.confirms_reconnection && self.closing == Closing::NotRequested {
            self.handle_keys(ui.ctx(), &screen, has_open_list);
        }
        self.draw_header(ui, &places, &screen);
        if !self.view.is_large {
            draw_numbers(ui, &places, &screen);
        }
        self.draw_measurements(ui, &places, &screen);
        self.draw_questions(ui.ctx(), places.unit);
    }

    /// Stops the measurement and waits until the session is saved, unless the
    /// operator chose not to wait.
    pub fn close(&mut self) {
        self.save_settings();
        if self.closing != (Closing::Allowed { waits: false }) {
            self.finish_session();
        }
        if let Some(saver) = self.saver.take() {
            saver.finish(SETTINGS_WAIT);
        }
    }

    fn finish_session(&mut self) {
        if let Some(attempt) = self.attempt.take() {
            attempt.finish();
        }
        if let Some(link) = self.link.take() {
            let file = link.file().map(Path::to_owned);
            link.finish();
            if let Some(file) = file.filter(|_| !self.end_reported) {
                (self.session_ended)(&file);
            }
        }
    }

    fn follow_session(&mut self) {
        match self.attempt.take().map(Attempt::check) {
            Some(Progress::Waiting(attempt)) => self.attempt = Some(attempt),
            Some(Progress::Connected(link)) => {
                if let Some(previous) = self.link.replace(link) {
                    self.choice
                        .leave_session(previous.state(), previous.started());
                }
                self.end_reported = false;
                self.settings.port.clone_from(&self.port);
                self.save_settings();
                if self.closing == Closing::NotRequested {
                    self.apply_settings();
                } else {
                    self.send(OperatorRequest::Disconnect);
                }
            }
            Some(Progress::Failed(reason)) => {
                self.problem = Some(format!("Nie połączono: {reason}"));
            }
            None => {}
        }
        if let Some(link) = &mut self.link {
            let ended = link.has_ended();
            link.update();
            self.broken = ended && !link.is_closed();
            if (link.is_closed() || self.broken) && !self.end_reported {
                self.end_reported = true;
                if let Some(file) = link.file() {
                    (self.session_ended)(file);
                }
            }
        }
        self.remember_start();
    }

    /// Only an accepted Start confirms the arm and the gear. The list of measurements tells
    /// about it also when Stop came before this pass of the window.
    fn remember_start(&mut self) {
        let measurements = (self.link.as_ref()).map_or(&[][..], |link| &link.state().measurements);
        if measurements.len() == self.remembered_starts {
            return;
        }
        self.remembered_starts = measurements.len();
        if let Some(last) = measurements.last() {
            self.settings.arm = Some(last.arm);
            self.settings.gear = last.drivetrain.and_then(Drivetrain::selection);
            self.is_arm_remembered = false;
            self.gear.confirm();
            self.save_settings();
        }
    }

    /// The size of a maximized or minimized window is not the chosen one.
    fn follow_window(&mut self, ctx: &Context) {
        let zoom = ctx.zoom_factor();
        let (size, is_maximized) = ctx.input(|input| {
            let window = input.viewport();
            let size = window.inner_rect.map(|place| (zoom * place.size()).into());
            (size, window.maximized == Some(true))
        });
        let previous = self.settings.window.map(|window| window.size);
        let size = if is_maximized {
            previous.or(size)
        } else {
            size
        };
        // A minimized window has no size.
        if let Some(size) = size {
            self.settings.window = Some(WindowSettings { size, is_maximized });
        }
    }

    fn save_settings(&mut self) {
        self.settings.chart = self.view.preferences();
        if let Some(saver) = &self.saver {
            saver.save(self.settings.clone());
        }
    }

    /// The window closes only after the session is saved, or when the operator
    /// accepts the loss.
    fn follow_closing(&mut self, ctx: &Context) {
        let (requested, now) = ctx.input(|input| (input.viewport().close_requested(), input.time));
        if requested && self.closing == Closing::NotRequested {
            self.confirms_reconnection = false;
            self.closing = Closing::Saving { since: now };
            if self.has_open_session() {
                self.send(OperatorRequest::Disconnect);
            }
        }
        let saving = matches!(self.closing, Closing::Saving { .. });
        if saving && self.attempt.is_none() && !self.has_open_session() {
            if self.describe_unsaved().is_some() {
                self.closing = Closing::Asking;
                // The question must be seen, also when the window is minimized.
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            } else {
                self.allow_closing(ctx, true);
            }
        }
        if requested && !matches!(self.closing, Closing::Allowed { .. }) {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
    }

    fn allow_closing(&mut self, ctx: &Context, waits: bool) {
        self.closing = Closing::Allowed { waits };
        ctx.send_viewport_cmd(ViewportCommand::Close);
        ctx.request_repaint();
    }

    fn has_open_session(&self) -> bool {
        !self.broken && self.link.as_ref().is_some_and(|link| !link.is_closed())
    }

    fn describe_unsaved(&self) -> Option<String> {
        describe_unsaved(self.link.as_ref()?.state(), self.broken)
    }

    fn describe(&self) -> Screen {
        let state = self.link.as_ref().map(Link::state);
        let connection = match state {
            previous if self.attempt.is_some() => Connection::Connecting {
                previous,
                broken: self.broken,
            },
            None => Connection::None,
            Some(state) if self.broken => Connection::Broken(state),
            Some(state) => Connection::Session(state),
        };
        let has_settings = self.typed_arm().is_some() && self.gear.drivetrain().is_some();
        describe(connection, has_settings)
    }

    fn typed_arm(&self) -> Option<Meters> {
        arm::parse(&self.arm_text)
    }

    /// The keys follow the same rules as the buttons.
    fn handle_keys(&mut self, ctx: &Context, screen: &Screen, has_open_list: bool) {
        let (start, stop) =
            ctx.input(|input| (input.key_pressed(START_KEY), input.key_pressed(STOP_KEY)));
        if start && screen.can_start {
            self.start();
        }
        if stop && screen.can_stop {
            self.send(OperatorRequest::Stop);
        }
        // An open list takes the key for itself.
        if self.view.is_large && ctx.input(|input| input.key_pressed(Key::Escape)) && !has_open_list
        {
            self.view.is_large = false;
            ctx.request_repaint();
        }
    }

    fn draw_header(&mut self, ui: &mut Ui, places: &Places, screen: &Screen) {
        if let Some(logo) = self.look.logo() {
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            (ui.painter()).image(logo.id(), places.logo, whole, ORANGE);
        }
        let problems = [&screen.displaced, &self.problem, &screen.failed_request];
        let problems: Vec<_> = problems.into_iter().flatten().map(String::as_str).collect();
        draw_status(ui, places, screen, &problems);

        let u = places.unit;
        let tare = Button {
            label: "Tara",
            font: bold(2.3 * u),
            hint: Some("Taruj bez obciążenia"),
            look: paint::Look::Outlined,
            enabled: screen.can_tare,
        };
        if tare.put(ui, places.tare) {
            self.send(OperatorRequest::Tare);
        }
        let start = Button {
            label: &format!("Start ({})", START_KEY.name()),
            font: bold(2.5 * u),
            hint: None,
            look: paint::Look::Filled(ORANGE),
            enabled: screen.can_start,
        };
        if start.put(ui, places.start) {
            self.start();
        }
        let stop = Button {
            label: &format!("Stop ({})", STOP_KEY.name()),
            font: bold(2.5 * u),
            hint: None,
            look: paint::Look::Filled(Color32::WHITE),
            enabled: screen.can_stop,
        };
        if stop.put(ui, places.stop) {
            self.send(OperatorRequest::Stop);
        }
    }

    fn draw_questions(&mut self, ctx: &Context, u: f32) {
        if self.confirms_reconnection {
            match (self.describe_unsaved()).map(|text| ask(ctx, u, &text, "Usuń i połącz")) {
                Some(None) => {}
                Some(Some(Answer::Cancel)) => self.confirms_reconnection = false,
                // The results stay until the new session begins.
                Some(Some(Answer::Accept)) | None => {
                    self.confirms_reconnection = false;
                    self.connect();
                }
            }
        }
        match self.closing {
            Closing::NotRequested | Closing::Allowed { .. } => {}
            Closing::Saving { since } => {
                let late = ctx.input(|input| input.time) - since >= CLOSING_WAIT;
                let lost = self.describe_unsaved().filter(|_| late);
                if draw_saving(ctx, u, late, lost.as_deref()) {
                    self.allow_closing(ctx, false);
                }
            }
            Closing::Asking => {
                let text = self.describe_unsaved().unwrap_or_default();
                match ask(ctx, u, &text, "Zamknij mimo to") {
                    None => {}
                    Some(Answer::Cancel) => self.closing = Closing::NotRequested,
                    Some(Answer::Accept) => self.allow_closing(ctx, true),
                }
            }
        }
    }

    fn draw_measurements(&mut self, ui: &mut Ui, places: &Places, screen: &Screen) {
        let u = places.unit;
        ui.painter().rect_filled(places.panel, 0.0, PANEL);
        let state = self.link.as_ref().map(Link::state);
        draw_choice(ui, place_choice(places), u, &mut self.choice, state);
        // What was chosen above is already drawn.
        let comparison = self.choice.find(state);
        let measuring = state.filter(|_| screen.can_stop);
        let curve = state.map_or(&[][..], |state| &state.curve);
        let note = "Krzywa pojawi się po naciśnięciu Start.";
        let unmeasured_until =
            (measuring.filter(|state| state.torque.now.is_none())).and_then(|state| state.rpm.now);
        let chart = Chart {
            curve,
            reference: comparison.curve(),
            unmeasured_until,
            // Not when the device allows no measurement.
            empty_note: (curve.is_empty() && measuring.is_none())
                .then_some(note)
                .filter(|_| screen.status.tone != Tone::Error),
        };
        let basis = measuring.map(|_| ScaleBasis {
            compared: comparison.measurement(),
            shows_torque: self.view.shows(Series::Torque),
            shows_power: self.view.shows(Series::Power),
        });
        let shown = (self.scale).filter(|(shown_for, _)| Some(*shown_for) == basis);
        let scale = chart.choose_scale(&self.view, shown.map(|(_, scale)| scale));
        self.scale = basis.map(|basis| (basis, scale));
        // Before the first sample the engine may already be beyond the range.
        let current = unmeasured_until
            .or_else(|| curve.last().map(|point| point.rpm))
            .or_else(|| measuring.and_then(|state| state.rpm.now));
        let current = current.filter(|_| measuring.is_some());
        let is_beyond = current.is_some_and(|rpm| !scale.shows(rpm, &self.view));
        let reading = chart.draw(ui, places.chart, u, scale, &mut self.view);
        let warnings = comparison.warnings(state);
        let mut maxima = screen.maxima.clone();
        let mut reference = comparison.maxima();
        if let Some(reading) = &reading {
            maxima = maxima.map(|maxima| Maxima {
                title: maxima.title,
                ..describe_sample(reading.shown.as_ref())
            });
            if matches!(comparison, Comparison::With { .. }) {
                reference = Some(describe_sample(reading.reference.as_ref()));
            }
        }
        draw_maxima(
            ui,
            places,
            maxima.as_ref(),
            reference.as_ref(),
            &warnings,
            reading.map(|reading| reading.rpm),
            &mut self.view,
        );
        draw_chart_buttons(ui, places, &mut self.view, is_beyond);
        if let Some(banner) = &self.banner {
            // Between the name of the axis and the buttons.
            draw_banner(ui, places.chart.left_top() + vec2(18.6 * u, 0.0), u, banner);
        }
        if !self.view.is_large {
            draw_rows(ui, places, &screen.measurements);
        }
    }

    /// The controls of the connection, the arm, the gear and the state of the saving.
    fn draw_footer(&mut self, ui: &mut Ui, places: &Places, screen: &Screen) {
        let (place, u) = (places.footer, places.unit);
        let row = Rect::from_min_size(place.min, vec2(place.width(), 2.6 * u));
        let row = UiBuilder::new()
            .max_rect(row)
            .layout(Layout::left_to_right(Align::Center));
        let controls = ui.scope_builder(row, |ui| {
            ui.spacing_mut().item_spacing.x = 0.8 * u;
            self.draw_ports(ui, u, screen);
            ui.add_space(1.4 * u);
            let arm = self.draw_arm(ui, u, screen);
            // Room for what stands below the arm.
            ui.add_space(2.2 * u);
            let locked = screen.locked_gear.as_deref();
            let (gear, is_changed) = self.gear.draw(ui, u, locked);
            if is_changed {
                self.apply_gear();
            }
            (arm, gear)
        });
        let (arm, gear) = controls.inner;
        // What is wrong with a field stands below it.
        let mut explain = |text: &str, color: Color32, from: f32, to: f32| {
            let galley = fit(ui.painter(), text, &narrow(1.3 * u), color, to - from);
            put(
                ui,
                pos2(from, place.bottom()),
                Align2::LEFT_BOTTOM,
                text,
                galley,
            );
        };
        if let Some(text) = self.describe_port_problem() {
            explain(&text, RED_TEXT, place.left(), arm.left() - u);
        }
        let storage_left = gear.right() + 3.0 * u;
        let is_locked = screen.locked_arm.is_some();
        let wrong_arm = (self.typed_arm().is_none()).then_some("Podaj ramię w metrach, np. 0,5");
        for (place, wrong, is_remembered, end) in [
            (arm, wrong_arm, self.is_arm_remembered, gear.left()),
            (
                gear,
                self.gear.problem(),
                self.gear.is_remembered(),
                storage_left,
            ),
        ] {
            if let Some(text) = wrong.filter(|_| !is_locked) {
                explain(text, RED_TEXT, place.left(), end - 0.8 * u);
            } else if is_remembered {
                let text = "Wartość z poprzedniego razu";
                explain(text, YELLOW, place.left(), end - 0.8 * u);
            }
        }
        let place = Rect::from_min_max(pos2(storage_left, place.top()), place.max);
        let file = self.link.as_ref().and_then(Link::file);
        draw_storage(ui, place, u, screen.storage.as_ref(), file);
    }

    /// The place below the list of ports has room for one of them.
    fn describe_port_problem(&self) -> Option<String> {
        if let Err(reason) = &self.listed {
            return Some(reason.clone());
        }
        if let (None, Some(missing)) = (&self.port, &self.wanted_port) {
            return Some(format!("Portu {missing} nie ma na liście. Wybierz port"));
        }
        let failed = self.saver.as_ref().is_some_and(SettingsSaver::has_failed);
        failed.then(|| "Nie zapisano ustawień. Następnym razem sprawdź ramię i bieg".to_owned())
    }

    fn draw_ports(&mut self, ui: &mut Ui, u: f32, screen: &Screen) {
        ui.add_enabled_ui(screen.can_connect, |ui| {
            let selected = self.port.as_deref().unwrap_or("Wybierz port");
            let label = ui.label("Port").id;
            let ports = ComboBox::from_id_salt("port")
                // Enough for COM12. Only the longer names of trial ports widen it.
                .width(11.0 * u)
                .truncate()
                // No port may hide below the edge of the list.
                .height(43.0 * u)
                .selected_text(selected.to_owned())
                .show_ui(ui, |ui| {
                    keep_list_width(ui);
                    for port in self.listed.iter().flatten() {
                        let name = Some(port.name.clone());
                        ui.selectable_value(&mut self.port, name, &port.name);
                    }
                });
            ports.response.labelled_by(label);
        });
        let mut button = |label, enabled| {
            let (_, place) = ui.allocate_space(vec2(7.4, 2.6) * u);
            let button = Button {
                label,
                font: regular(1.35 * u),
                hint: None,
                look: paint::Look::Outlined,
                enabled,
            };
            button.put(ui, place)
        };
        if button("Odśwież", screen.can_connect) {
            self.list_ports();
        }
        // Only one of the two is ever possible, so they share one place.
        let clicked = if screen.can_disconnect {
            button("Rozłącz", true)
        } else {
            button("Połącz", screen.can_connect && self.port.is_some())
        };
        // The second click of a double one must not reverse the first.
        let now = ui.input(|input| input.time);
        if clicked && now - self.connection_clicked_at >= DOUBLE_CLICK {
            self.connection_clicked_at = now;
            if screen.can_disconnect {
                self.send(OperatorRequest::Disconnect);
            } else if self.describe_unsaved().is_some() {
                self.confirms_reconnection = true;
            } else {
                self.connect();
            }
        }
    }

    /// Returns the place of the field with its label.
    fn draw_arm(&mut self, ui: &mut Ui, u: f32, screen: &Screen) -> Rect {
        let correct = self.typed_arm().is_some();
        let label = ui.label("Ramię [m]");
        let mut locked = screen.locked_arm.clone();
        let enabled = locked.is_none();
        if enabled && !correct {
            mark_wrong(ui, u);
        }
        let field = TextEdit::singleline(locked.as_mut().unwrap_or(&mut self.arm_text))
            .id(Id::unique("arm"))
            .background_color(PLATE_OFF)
            .align(Align2::LEFT_CENTER)
            .min_size(vec2(0.0, 2.4 * u))
            .desired_width(5.0 * u);
        let field = ui.add_enabled(enabled, field).labelled_by(label.id);
        if enabled && field.changed() {
            self.is_arm_remembered = false;
        }
        // Enter also takes the focus away.
        if enabled && field.lost_focus() {
            self.apply_arm();
        }
        label.rect.union(field.rect)
    }

    fn list_ports(&mut self) {
        self.listed = (self.ports.list())
            .map_err(|error| format!("Nie udało się odczytać listy portów: {}", error.0));
        let ports = self.listed.as_deref().unwrap_or_default();
        self.wanted_port = self.port.take().or(self.wanted_port.take());
        self.port = match (&self.wanted_port, ports) {
            // Another device is never chosen instead of the missing one.
            (Some(wanted), _) => {
                (ports.iter().any(|port| port.name == *wanted)).then(|| wanted.clone())
            }
            // A single port needs no choice.
            (None, [only]) => Some(only.name.clone()),
            (None, _) => None,
        };
    }

    fn connect(&mut self) {
        let Some(port) = self.port.clone() else {
            return;
        };
        self.problem = None;
        let (ports, create_file) = (Arc::clone(&self.ports), Arc::clone(&self.create_file));
        self.attempt = Some(Attempt::start(ports, port, create_file));
    }

    fn apply_settings(&mut self) {
        self.apply_arm();
        self.apply_gear();
    }

    /// Without a correct length in the field the previous one stays in force,
    /// but no measurement can start.
    fn apply_arm(&mut self) {
        let Some(arm) = self.typed_arm() else {
            return;
        };
        let applied = self.link.as_ref().and_then(|link| link.state().arm);
        if self.link.as_ref().is_some_and(|link| !link.is_closed()) && applied != Some(arm) {
            self.send(OperatorRequest::SetArm(arm));
        }
    }

    /// Like the arm.
    fn apply_gear(&mut self) {
        let Some(drivetrain) = self.gear.drivetrain() else {
            return;
        };
        let applied = self.link.as_ref().and_then(|link| link.state().drivetrain);
        let is_open = self.link.as_ref().is_some_and(|link| !link.is_closed());
        if is_open && applied != Some(drivetrain) {
            self.send(OperatorRequest::SetDrivetrain(drivetrain));
        }
    }

    fn start(&mut self) {
        self.apply_settings();
        self.send(OperatorRequest::Start);
    }

    fn send(&mut self, request: OperatorRequest) {
        let sent = (self.link.as_ref()).is_some_and(|link| link.send(request));
        self.problem = (!sent).then(|| "Polecenie nie dotarło do pomiaru, powtórz je".to_owned());
    }
}

impl<P: Ports + Send + Sync + 'static> eframe::App for App<P> {
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.update(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.draw(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.close();
    }
}

fn describe_unread(unread: Unread) -> String {
    let text = match unread {
        Unread::Everything => "Nie odczytano ustawień z poprzedniego razu. Podaj je",
        Unread::Arm => "Nie odczytano ramienia z poprzedniego razu. Podaj je",
        Unread::Gear => "Nie odczytano biegu z poprzedniego razu. Wybierz go",
        Unread::ArmAndGear => "Nie odczytano ramienia i biegu z poprzedniego razu",
        Unread::Other => "Nie odczytano części ustawień. Sprawdź port i wykres",
    };
    text.to_owned()
}

enum Answer {
    Accept,
    Cancel,
}

/// Marks results that do not come from the test stand.
fn draw_banner(ui: &mut Ui, top: egui::Pos2, u: f32, text: &str) {
    let galley = fit(ui.painter(), text, &narrow_bold(1.45 * u), PANEL, 15.8 * u);
    let place = Align2::CENTER_TOP.anchor_size(top, galley.size() + vec2(1.6, 0.2) * u);
    ui.painter().rect_filled(place, 0.0, YELLOW);
    put(ui, place.center(), Align2::CENTER_CENTER, text, galley);
}

/// The list of measurements to compare with. It works also in a measurement.
fn draw_choice(
    ui: &mut Ui,
    place: Rect,
    u: f32,
    choice: &mut Choice,
    state: Option<&SessionState>,
) {
    let row = UiBuilder::new()
        .max_rect(place)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(row, |ui| {
        let comparison = choice.find(state);
        let color = if comparison == Comparison::Missing || *choice == Choice::Off {
            TEXT_DIM
        } else {
            TEXT
        };
        let selected = choice.describe(state, &comparison);
        let list = ComboBox::from_id_salt("comparison")
            .width(place.width())
            .truncate()
            // The longer list of a long session can be scrolled.
            .height(24.0 * u)
            .selected_text(RichText::new(&selected).color(color));
        let list = list.show_ui(ui, |ui| {
            keep_list_width(ui);
            for one in choice.list(state) {
                let name = one.name(state);
                ui.selectable_value(choice, one, name);
            }
        });
        list.response.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::ComboBox, true, "Porównanie");
            info.current_text_value = Some(selected.clone());
            info
        });
    });
}

/// Blocks the rest of the window until the operator chooses.
fn ask(ctx: &Context, u: f32, text: &str, accept: &str) -> Option<Answer> {
    let shown = Modal::new(Id::unique("question"))
        .frame(frame_question(u))
        .show(ctx, |ui| {
            ui.set_width(40.0 * u);
            // Only the picture of the text keeps a single letter with the next word.
            let drawn = text.replace(" W ", " W\u{a0}");
            let galley = (ui.painter()).layout(drawn, regular(1.8 * u), TEXT, ui.available_width());
            let (_, place) = ui.allocate_space(galley.size());
            ui.painter().galley(place.min, galley, TEXT);
            announce(ui, place, text);
            ui.add_space(1.6 * u);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 1.6 * u;
                // The answer that loses nothing is first and stands out.
                let cancel = put_answer(ui, u, "Anuluj", paint::Look::Filled(TEXT));
                let accept = put_answer(ui, u, accept, paint::Look::Outlined);
                match (cancel, accept) {
                    (true, _) => Some(Answer::Cancel),
                    (_, true) => Some(Answer::Accept),
                    _ => None,
                }
            })
            .inner
        });
    shown.inner
}

/// `lost` names the results that are not in the file yet. Returns whether the
/// operator does not want to wait any longer.
fn draw_saving(ctx: &Context, u: f32, late: bool, lost: Option<&str>) -> bool {
    let shown = Modal::new(Id::unique("saving"))
        .frame(frame_question(u))
        .show(ctx, |ui| {
            ui.set_width(40.0 * u);
            ui.label(RichText::new("Zapisuję…").font(bold(1.8 * u)));
            if !late {
                return false;
            }
            ui.add_space(0.6 * u);
            let waiting = "Dane, które jeszcze czekają na zapis, przepadną po zamknięciu.";
            for text in lost.into_iter().chain([waiting]) {
                ui.label(RichText::new(text).font(regular(1.6 * u)));
            }
            ui.add_space(1.6 * u);
            put_answer(ui, u, "Zamknij mimo to", paint::Look::Outlined)
        });
    shown.inner
}

fn frame_question(u: f32) -> Frame {
    Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(0.2 * u, TEXT))
        .inner_margin(2.0 * u)
}

fn put_answer(ui: &mut Ui, u: f32, label: &str, look: paint::Look) -> bool {
    let (_, place) = ui.allocate_space(vec2(17.0, 4.0) * u);
    let button = Button {
        label,
        font: bold(1.6 * u),
        hint: None,
        look,
        enabled: true,
    };
    button.put(ui, place)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::tests::{colors_of, draw_shapes};
    use crate::theme::{SMALLEST_WINDOW, windows_font};
    use eframe::egui::{Order, Pos2, Shape, Vec2};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use hamownia_core::{Chain, Gear, MeasurementStatus};
    use hamownia_infrastructure::live::MeasurementSummary;
    use hamownia_infrastructure::serial::{DevicePort, PortError};
    use hamownia_infrastructure::session_file::PortInfo;
    use std::io;
    use std::sync::mpsc::channel;
    use std::thread::sleep;
    use std::time::Instant;

    #[test]
    fn answer_that_loses_nothing_stands_out() {
        let shapes = draw_shapes([1280.0, 720.0], None, |ui, u| {
            ask(ui.ctx(), u, "Pomiar 1 nie jest zapisany.", "Usuń i połącz");
        });
        // Dark letters are only on the filled button.
        assert_eq!(colors_of(&shapes, "Anuluj"), [PANEL]);
        assert_eq!(colors_of(&shapes, "Usuń i połącz"), [TEXT]);
    }

    #[test]
    fn longest_names_fit_in_the_list_to_compare_with() {
        let interrupted = |number| MeasurementSummary {
            number,
            arm: Meters::new(0.5).unwrap(),
            drivetrain: None,
            status: MeasurementStatus::DeviceRestarted,
            samples: 1,
            max_torque: None,
            max_power: None,
        };
        let mut state = SessionState {
            measurements: (1..=12).map(interrupted).collect(),
            ..SessionState::default()
        };
        state.storage.saved_measurements = 12;
        let mut kept = Choice::InSession(12);
        kept.leave_session(&state, "14:41");
        for font in [windows_font(), None] {
            for (choice, name) in [
                (&kept, "Pomiar 12, przerwany, sesja z 14:41"),
                (&Choice::Previous, "Poprzedni pomiar: jeszcze go nie ma"),
            ] {
                let mut choice = choice.clone();
                let shapes = draw_shapes(SMALLEST_WINDOW, font.clone(), |ui, u| {
                    let place = place_choice(&Places::new(ui.max_rect()));
                    draw_choice(ui, place, u, &mut choice, None);
                });
                let whole = shapes.iter().any(|shape| {
                    matches!(shape, Shape::Text(text)
                        if text.galley.text() == name && !text.galley.elided)
                });
                assert!(whole, "{name} {font:?}");
            }
        }
    }

    struct Listed;

    struct NoPort;

    impl Ports for Listed {
        type Port = NoPort;

        fn list(&self) -> Result<Vec<PortDescription>, PortError> {
            let ports = ["COM11", "COM12"].map(|name| PortDescription {
                name: name.to_owned(),
                usb_id: None,
            });
            Ok(ports.into())
        }

        fn open(&self, _: &str) -> Result<(NoPort, PortInfo), PortError> {
            Err(PortError(String::new()))
        }
    }

    impl io::Read for NoPort {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Ok(0)
        }
    }

    impl io::Write for NoPort {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Ok(0)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl DevicePort for NoPort {
        fn is_present(&mut self) -> bool {
            false
        }
    }

    #[test]
    fn closing_waits_for_the_settings_but_not_for_a_blocked_disk() {
        let mut app = open_app();
        let (report, written) = channel();
        app.saver = Some(SettingsSaver::start(move |settings| {
            sleep(Duration::from_millis(200));
            let _ = report.send(settings.clone());
            Ok(())
        }));
        app.view.is_large = true;
        app.close();
        let saved = written.try_recv().expect("closed before the writing");
        assert!(saved.chart.is_large);

        let mut app = open_app();
        let (release, blocked) = channel::<()>();
        app.saver = Some(SettingsSaver::start(move |_| {
            // Only so long that an endless waiting fails and does not hang.
            let _ = blocked.recv_timeout(Duration::from_secs(30));
            Ok(())
        }));
        let started = Instant::now();
        app.close();
        assert!(started.elapsed() < Duration::from_secs(15));
        drop(release);
    }

    /// egui makes an open list at least as wide as in the previous pass.
    #[test]
    fn open_list_keeps_its_place_and_size() {
        for size in [
            SMALLEST_WINDOW,
            [1280.0, 720.0],
            [1391.0, 771.0],
            [1428.0, 788.0],
            [950.55, 537.05],
            [1613.0, 873.0],
            [1587.27, 899.37],
            [2094.0, 1094.0],
        ] {
            for scale in [1.0, 1.25, 1.3333, 1.5] {
                let mut harness = Harness::builder()
                    .with_size(Vec2::from(size))
                    .with_pixels_per_point(scale)
                    .build_ui_state(|ui, app: &mut App<Listed>| app.draw(ui), open_app());
                for name in ["Port", "Bieg", "Porównanie"] {
                    let places = follow_open_list(&mut harness, name);
                    let moved = places.iter().find(|place| **place != places[0]);
                    assert_eq!(moved, None, "{name} {size:?} {scale}: {}", places[0]);
                }
            }
        }
    }

    fn open_app() -> App<Listed> {
        App::new(Setup {
            ports: Listed,
            create_file: Box::new(|_| unreachable!()),
            banner: None,
            session_ended: Box::new(|_| {}),
            font: windows_font(),
            settings: SettingsFile::default(),
        })
    }

    /// The place of the list in every pass while the mouse moves.
    fn follow_open_list(harness: &mut Harness<App<Listed>>, name: &str) -> Vec<Rect> {
        harness.run_steps(3);
        harness.get_by_role_and_label(Role::ComboBox, name).click();
        harness.run_steps(4);
        let places = (0..60_u8).map(|pass| {
            harness.hover_at(pos2(300.0 + f32::from(pass), 200.0));
            harness.step();
            harness.ctx.memory(|memory| {
                let layers = memory.areas().visible_layer_ids();
                let list = layers.iter().find(|layer| layer.order == Order::Foreground);
                memory.area_rect(list.unwrap().id).unwrap()
            })
        });
        let places = places.collect();
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        places
    }

    /// All notes about the settings at once, next to a failure of the port.
    #[test]
    fn notes_of_the_settings_are_whole_and_cover_nothing() {
        let everything = [
            "Portu COM10 nie ma na liście. Wybierz port",
            "Nie zapisano ustawień. Następnym razem sprawdź ramię i bieg",
        ];
        for font in [windows_font(), None] {
            for size in [SMALLEST_WINDOW, [1280.0, 720.0], [1024.0, 768.0]] {
                for (note, unread) in everything.into_iter().flat_map(|note| {
                    [
                        Unread::Everything,
                        Unread::Arm,
                        Unread::Gear,
                        Unread::ArmAndGear,
                        Unread::Other,
                    ]
                    .map(|unread| (note, unread))
                }) {
                    // Nothing can be written below a file.
                    let file = std::env::current_exe().unwrap().join("settings.toml");
                    let mut settings = SettingsFile::open(file);
                    settings.settings.arm = Meters::new(0.525).ok();
                    settings.settings.gear = Gear::new(6).ok().zip(Some(Chain::default()));
                    settings.unread = Some(unread);
                    if note == everything[0] {
                        settings.settings.port = Some("COM10".to_owned());
                    }
                    let mut app = App::new(Setup {
                        ports: Listed,
                        create_file: Box::new(|_| unreachable!()),
                        banner: None,
                        session_ended: Box::new(|_| {}),
                        font: font.clone(),
                        settings,
                    });
                    app.save_settings();
                    let started = Instant::now();
                    while !app.saver.as_ref().unwrap().has_failed() {
                        assert!(started.elapsed() < Duration::from_secs(10));
                        std::thread::yield_now();
                    }
                    let failure = "Nie połączono: zajęty";
                    app.problem = Some(format!("{failure}. {}", describe_unread(unread)));
                    let mut harness = Harness::builder()
                        .with_size(vec2(size[0], size[1]))
                        .build_ui_state(|ui, app: &mut App<Listed>| app.draw(ui), app);
                    harness.run_steps(3);
                    let mut places: Vec<Rect> = Vec::new();
                    let mut shown = String::new();
                    for clipped in &harness.output().shapes {
                        let Shape::Text(text) = &clipped.shape else {
                            continue;
                        };
                        let place = text.visual_bounding_rect();
                        assert!(
                            !text.galley.elided,
                            "{font:?} {size:?} {}",
                            text.galley.text()
                        );
                        let covers = places
                            .iter()
                            .any(|other| other.shrink(1.0).intersects(place));
                        assert!(!covers, "{font:?} {size:?} {}", text.galley.text());
                        places.push(place);
                        shown += text.galley.text();
                    }
                    let remembered = "Wartość z poprzedniego razu";
                    assert_eq!(shown.matches(remembered).count(), 2, "{shown}");
                    for text in [note, "6. bieg, 14/52", failure] {
                        assert!(shown.contains(text), "{font:?} {size:?} {text}: {shown}");
                    }
                }
            }
        }
    }

    #[test]
    fn longest_questions_fit_in_the_smallest_window() {
        let lost = "Pomiary 10, 11 i 12 nie są zapisane i znikną z ekranu. W pliku są \
                    surowe dane co najmniej do 1234,5 s, ale bez wyniku pomiaru 12.";
        let doubted = "Pomiary 10, 11 i 12 znikną z ekranu. Nie wiadomo, czy pomiary 10 i 11 \
                       są zapisane. W pliku są surowe dane co najmniej do 1234,5 s, ale bez \
                       wyniku pomiaru 12.";
        let window = Rect::from_min_size(Pos2::ZERO, SMALLEST_WINDOW.into());
        for font in [windows_font(), None] {
            for (saving, lost) in [
                (false, lost),
                (true, lost),
                (false, doubted),
                (true, doubted),
            ] {
                let shapes = draw_shapes(SMALLEST_WINDOW, font.clone(), |ui, u| {
                    if saving {
                        draw_saving(ui.ctx(), u, true, Some(lost));
                    } else {
                        ask(ui.ctx(), u, lost, "Usuń i połącz");
                    }
                });
                let mut texts = 0;
                for shape in shapes {
                    if let Shape::Text(text) = shape {
                        texts += 1;
                        let place = text.visual_bounding_rect();
                        assert!(
                            !text.galley.elided && window.contains_rect(place),
                            "{place:?}"
                        );
                    }
                }
                assert!(texts >= 3, "{texts}");
            }
        }
    }
}
