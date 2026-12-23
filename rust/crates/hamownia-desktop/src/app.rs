use crate::arm;
use crate::link::{Attempt, CreateFile, Link, Progress};
use crate::screen::{
    Connection, Maxima, Message, Number, Row, Screen, Tone, describe, describe_unsaved,
};
use eframe::egui::{
    self, Align, Button, Color32, ComboBox, Context, Id, Key, Layout, Modal, Panel, RichText,
    Stroke, TextEdit, Ui, ViewportCommand,
};
use egui_plot::{Corner, Legend, Line, Plot, PlotPoints};
use hamownia_core::Meters;
use hamownia_infrastructure::live::{CurvePoint, OperatorRequest};
use hamownia_infrastructure::serial::{PortDescription, Ports};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// About 30 times a second while something may change on its own.
const REFRESH: Duration = Duration::from_millis(33);
/// How long the operator waits for the disk before the window may close anyway,
/// in seconds.
const CLOSING_WAIT: f64 = 5.0;
const START_KEY: Key = Key::F5;
const STOP_KEY: Key = Key::F8;

const TORQUE_COLOR: Color32 = Color32::from_rgb(230, 120, 40);
const POWER_COLOR: Color32 = Color32::from_rgb(70, 140, 230);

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
}

pub struct App<P> {
    ports: Arc<P>,
    create_file: Arc<CreateFile>,
    banner: Option<String>,
    session_ended: Box<dyn FnMut(&Path)>,
    /// The answer of the system to the last request for the list.
    listed: Result<Vec<PortDescription>, String>,
    port: Option<String>,
    arm_text: String,
    attempt: Option<Attempt>,
    link: Option<Link>,
    broken: bool,
    /// Whether the end of the current session has been reported.
    end_reported: bool,
    /// A failed operation, until the next one.
    problem: Option<String>,
    /// The operator asked for a new session, which would remove unsaved results.
    confirms_reconnection: bool,
    closing: Closing,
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
        let mut app = Self {
            ports: Arc::new(setup.ports),
            create_file: Arc::from(setup.create_file),
            banner: setup.banner,
            session_ended: setup.session_ended,
            listed: Ok(Vec::new()),
            port: None,
            arm_text: String::new(),
            attempt: None,
            link: None,
            broken: false,
            end_reported: false,
            problem: None,
            confirms_reconnection: false,
            closing: Closing::NotRequested,
        };
        app.list_ports();
        app
    }

    /// Follows the session and the closing of the window. Works also when the
    /// window is minimized and nothing is drawn.
    pub fn update(&mut self, ctx: &Context) {
        self.follow_session();
        self.follow_closing(ctx);
        if self.attempt.is_some() || self.has_open_session() {
            ctx.request_repaint_after(REFRESH);
        }
    }

    /// Draws the whole window and carries out what the operator chose. Expects
    /// [`Self::update`] before every call.
    pub fn draw(&mut self, ui: &mut Ui) {
        let screen = self.describe();
        if !self.confirms_reconnection && self.closing == Closing::NotRequested {
            self.handle_keys(ui.ctx(), &screen);
        }
        Panel::top("connection").show(ui, |ui| self.draw_connection(ui, &screen));
        Panel::bottom("measurements").show(ui, |ui| self.draw_measurements(ui, &screen));
        Panel::left("control")
            .resizable(false)
            .exact_size(330.0)
            .show(ui, |ui| self.draw_control(ui, &screen));
        let state = self.link.as_ref().map(Link::state);
        draw_curve(ui, state.map_or(&[], |state| &state.curve));
        self.draw_questions(ui.ctx());
    }

    /// Stops the measurement and waits until the session is saved, unless the
    /// operator chose not to wait.
    pub fn close(&mut self) {
        if self.closing == (Closing::Allowed { waits: false }) {
            return;
        }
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
                self.link = Some(link);
                self.end_reported = false;
                if self.closing == Closing::NotRequested {
                    self.apply_arm();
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
        describe_unsaved(self.link.as_ref()?.state())
    }

    fn describe(&self) -> Screen {
        let state = self.link.as_ref().map(Link::state);
        let connection = match state {
            _ if self.attempt.is_some() => Connection::Connecting(state),
            None => Connection::None,
            Some(state) if self.broken => Connection::Broken(state),
            Some(state) => Connection::Session(state),
        };
        describe(connection, self.typed_arm())
    }

    fn typed_arm(&self) -> Option<Meters> {
        arm::parse(&self.arm_text)
    }

    /// The keys follow the same rules as the buttons.
    fn handle_keys(&mut self, ctx: &Context, screen: &Screen) {
        let (start, stop) =
            ctx.input(|input| (input.key_pressed(START_KEY), input.key_pressed(STOP_KEY)));
        if start && screen.can_start {
            self.start();
        }
        if stop && screen.can_stop {
            self.send(OperatorRequest::Stop);
        }
    }

    fn draw_connection(&mut self, ui: &mut Ui, screen: &Screen) {
        ui.add_space(4.0);
        if let Some(banner) = &self.banner {
            let text = RichText::new(banner).size(18.0).strong();
            ui.label(text.color(Color32::BLACK).background_color(Color32::GOLD));
        }
        ui.horizontal(|ui| {
            self.draw_ports(ui, screen.can_connect);
            let can_connect = screen.can_connect && self.port.is_some();
            if ui.add_enabled(can_connect, Button::new("Połącz")).clicked() {
                if self.describe_unsaved().is_some() {
                    self.confirms_reconnection = true;
                } else {
                    self.connect();
                }
            }
            let disconnect = Button::new("Rozłącz");
            if ui.add_enabled(screen.can_disconnect, disconnect).clicked() {
                self.send(OperatorRequest::Disconnect);
            }
        });
        draw_message(ui, &screen.status, 22.0);
        for problem in [&self.problem, &screen.failed_request]
            .into_iter()
            .flatten()
        {
            ui.colored_label(ui.visuals().error_fg_color, problem);
        }
        ui.add_space(4.0);
    }

    fn draw_questions(&mut self, ctx: &Context) {
        if self.confirms_reconnection {
            match (self.describe_unsaved()).map(|text| ask(ctx, &text, "Usuń i połącz")) {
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
                if draw_saving(ctx, late) {
                    self.allow_closing(ctx, false);
                }
            }
            Closing::Asking => {
                let text = self.describe_unsaved().unwrap_or_default();
                match ask(ctx, &text, "Zamknij mimo to") {
                    None => {}
                    Some(Answer::Cancel) => self.closing = Closing::NotRequested,
                    Some(Answer::Accept) => self.allow_closing(ctx, true),
                }
            }
        }
    }

    fn draw_ports(&mut self, ui: &mut Ui, enabled: bool) {
        ui.add_enabled_ui(enabled, |ui| {
            let selected = self.port.as_deref().unwrap_or("Wybierz port");
            let label = ui.label("Port").id;
            let ports = ComboBox::from_id_salt("port")
                // No port may hide below the edge of the list.
                .height(400.0)
                .selected_text(selected.to_owned())
                .show_ui(ui, |ui| {
                    for port in self.listed.iter().flatten() {
                        let name = Some(port.name.clone());
                        ui.selectable_value(&mut self.port, name, &port.name);
                    }
                });
            ports.response.labelled_by(label);
            if ui.button("Odśwież").clicked() {
                self.list_ports();
            }
        });
        if let Err(reason) = &self.listed {
            ui.colored_label(ui.visuals().error_fg_color, reason);
        }
    }

    fn draw_control(&mut self, ui: &mut Ui, screen: &Screen) {
        ui.add_space(8.0);
        self.draw_arm(ui, screen);
        ui.add_space(8.0);
        let button =
            |text: &str| Button::new(RichText::new(text).size(20.0)).min_size([150.0, 44.0].into());
        ui.horizontal(|ui| {
            let start = button(&format!("Start ({})", START_KEY.name()));
            if ui.add_enabled(screen.can_start, start).clicked() {
                self.start();
            }
            let stop = button(&format!("Stop ({})", STOP_KEY.name()));
            if ui.add_enabled(screen.can_stop, stop).clicked() {
                self.send(OperatorRequest::Stop);
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if (ui.add_enabled(screen.can_tare, button("Tara"))).clicked() {
                self.send(OperatorRequest::Tare);
            }
            ui.label("Taruj bez obciążenia");
        });
        ui.separator();
        draw_number(ui, "Obroty", "RPM", &screen.rpm);
        draw_number(ui, "Moment", "N·m", &screen.torque);
        draw_number(ui, "Moc", "KM", &screen.power);
        if let Some(arm) = &screen.arm {
            ui.weak(format!("Moment i moc: {arm}"));
        }
        ui.separator();
        draw_maxima(ui, screen.maxima.as_ref());
    }

    fn draw_arm(&mut self, ui: &mut Ui, screen: &Screen) {
        let correct = self.typed_arm().is_some();
        ui.horizontal(|ui| {
            let label = ui.label("Ramię [m]").id;
            if let Some(locked) = &screen.locked_arm {
                let mut locked = locked.clone();
                let field = TextEdit::singleline(&mut locked).desired_width(90.0);
                ui.add_enabled(false, field).labelled_by(label);
                return;
            }
            if !correct {
                let border = Stroke::new(1.5, ui.visuals().error_fg_color);
                let widgets = &mut ui.visuals_mut().widgets;
                widgets.inactive.bg_stroke = border;
                widgets.hovered.bg_stroke = border;
                ui.visuals_mut().selection.stroke = border;
            }
            let field = TextEdit::singleline(&mut self.arm_text).desired_width(90.0);
            // Enter also takes the focus away.
            if ui.add(field).labelled_by(label).lost_focus() {
                self.apply_arm();
            }
        });
        if !correct && screen.locked_arm.is_none() {
            let color = ui.visuals().error_fg_color;
            ui.colored_label(color, "Podaj ramię w metrach, np. 0,5");
        }
    }

    fn draw_measurements(&self, ui: &mut Ui, screen: &Screen) {
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .max_height(150.0)
            .stick_to_bottom(true)
            .show(ui, |ui| draw_rows(ui, &screen.measurements));
        ui.horizontal_wrapped(|ui| {
            if let Some(storage) = &screen.storage {
                draw_message(ui, storage, 16.0);
            }
            if let Some(file) = self.link.as_ref().and_then(Link::file) {
                ui.label(format!("Plik: {}", file.display()));
            }
        });
        ui.add_space(4.0);
    }

    fn list_ports(&mut self) {
        self.listed = (self.ports.list())
            .map_err(|error| format!("Nie udało się odczytać listy portów: {}", error.0));
        let ports = self.listed.as_deref().unwrap_or_default();
        self.port = (self.port.take())
            .filter(|chosen| ports.iter().any(|port| port.name == *chosen))
            // A single port needs no choice.
            .or_else(|| match ports {
                [only] => Some(only.name.clone()),
                _ => None,
            });
    }

    fn connect(&mut self) {
        let Some(port) = self.port.clone() else {
            return;
        };
        self.problem = None;
        let (ports, create_file) = (Arc::clone(&self.ports), Arc::clone(&self.create_file));
        self.attempt = Some(Attempt::start(ports, port, create_file));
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

    fn start(&mut self) {
        self.apply_arm();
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

enum Answer {
    Accept,
    Cancel,
}

/// Blocks the rest of the window until the operator chooses.
fn ask(ctx: &Context, text: &str, accept: &str) -> Option<Answer> {
    let shown = Modal::new(Id::unique("question")).show(ctx, |ui| {
        ui.set_max_width(460.0);
        ui.label(RichText::new(text).size(18.0));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let cancel = ui.button(RichText::new("Anuluj").size(18.0)).clicked();
            let accept = ui.button(RichText::new(accept).size(18.0)).clicked();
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

/// Returns whether the operator does not want to wait any longer.
fn draw_saving(ctx: &Context, late: bool) -> bool {
    let shown = Modal::new(Id::unique("saving")).show(ctx, |ui| {
        ui.set_max_width(460.0);
        ui.label(RichText::new("Zapisuję…").size(18.0));
        if !late {
            return false;
        }
        ui.add_space(12.0);
        ui.label("Dane, które jeszcze czekają na zapis, przepadną po zamknięciu.");
        ui.button(RichText::new("Zamknij mimo to").size(18.0))
            .clicked()
    });
    shown.inner
}

fn draw_message(ui: &mut Ui, message: &Message, size: f32) {
    let color = match message.tone {
        Tone::Plain => ui.visuals().text_color(),
        Tone::Good => Color32::from_rgb(60, 170, 80),
        Tone::Warning => ui.visuals().warn_fg_color,
        Tone::Error => ui.visuals().error_fg_color,
    };
    ui.label(RichText::new(&message.text).size(size).color(color));
}

fn draw_number(ui: &mut Ui, title: &str, unit: &str, number: &Number) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(16.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(unit).size(16.0));
            ui.label(RichText::new(&number.now).size(42.0).strong());
            if let Some(last) = &number.last {
                ui.weak(last);
            }
        });
    });
}

fn draw_maxima(ui: &mut Ui, maxima: Option<&Maxima>) {
    let Some(maxima) = maxima else {
        ui.weak("Nie ma jeszcze pomiaru");
        return;
    };
    ui.strong(&maxima.title);
    ui.label(RichText::new(format!("Maks. moment: {}", maxima.torque)).size(16.0));
    ui.label(RichText::new(format!("Maks. moc: {}", maxima.power)).size(16.0));
}

fn draw_rows(ui: &mut Ui, rows: &[Row]) {
    egui::Grid::new("rows").striped(true).show(ui, |ui| {
        for row in rows {
            for text in [&row.title, &row.arm, &row.samples, &row.torque, &row.power] {
                ui.label(text);
            }
            draw_message(ui, &row.saved, 14.0);
            ui.end_row();
        }
    });
}

/// Two curves in the order of the samples, without any smoothing. They are
/// broken where nothing was measured.
fn draw_curve(ui: &mut Ui, curve: &[CurvePoint]) {
    // Lines with the same name share one entry of the legend.
    let line = |name, color, value: fn(&CurvePoint) -> f64, part: &[CurvePoint]| {
        let points = part.iter().map(|point| [point.rpm, value(point)]);
        Line::new(name, PlotPoints::from_iter(points)).color(color)
    };
    let parts = unbroken_parts(curve).flat_map(|part| {
        [
            line("Moment [N·m]", TORQUE_COLOR, |point| point.torque, part),
            line("Moc [KM]", POWER_COLOR, |point| point.power, part),
        ]
    });
    let lines: Vec<_> = parts.collect();
    Plot::new("curve")
        // Both curves are high at the end of a run, so their names are on the left.
        .legend(Legend::default().position(Corner::LeftTop))
        .x_axis_label("RPM")
        .include_x(0.0)
        .include_y(0.0)
        .allow_zoom(false)
        .allow_drag(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .show(ui, |plot| {
            for line in lines {
                plot.line(line.width(2.0));
            }
        });
}

fn unbroken_parts(curve: &[CurvePoint]) -> impl Iterator<Item = &[CurvePoint]> {
    curve.chunk_by(|_, next| !next.starts_line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curve_is_drawn_in_unbroken_parts() {
        let point = |rpm, starts_line| CurvePoint {
            rpm,
            torque: 1.0,
            power: 1.0,
            starts_line,
        };
        let curve = [
            point(1.0, true),
            point(2.0, false),
            point(3.0, true),
            point(4.0, true),
            point(5.0, false),
        ];
        let parts: Vec<_> = unbroken_parts(&curve).map(<[_]>::len).collect();
        assert_eq!(parts, [2, 1, 2]);
        assert_eq!(unbroken_parts(&[]).count(), 0);
    }
}
