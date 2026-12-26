//! Failures of the device and of the disk in the window, up to its closing.
#![cfg(test)]

use eframe::egui::accesskit::{Role, Toggled};
use eframe::egui::{
    Color32, Event, Id, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Order, Popup, Rect,
    Shape, TouchPhase, Ui, ViewportCommand, ViewportEvent, ViewportId, pos2, vec2,
};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use hamownia_desktop::{App, NewFile, Setup, create_first_free, windows_font};
use hamownia_infrastructure::live::BatchWriter;
use hamownia_infrastructure::replay::replay_session;
use hamownia_infrastructure::serial::{DevicePort, PortDescription, PortError, Ports};
use hamownia_infrastructure::session_file::{
    Entry, MeasurementResult, PortInfo, Record, RecordedSession, SessionFileError, read_session,
};
use hamownia_infrastructure::settings::{SettingsFile, WindowSettings};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

/// Only ends a test that hangs. No rule depends on it.
const HANG_GUARD: Duration = Duration::from_secs(30);
const CLEANING: Duration = Duration::from_secs(2);
/// Time of the window in one pass, in seconds.
const PASS: f32 = 0.01;
/// A little more than the longest double click, in seconds of the window.
const SEPARATE_CLICKS: f64 = 0.55;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Device {
    Sending,
    Taring,
    /// Without a fresh reading of the load cell.
    Stale,
    Silent,
    Lost,
    /// Reading from it is an error of the program.
    Crashing,
}

/// What the test changes while the window runs.
struct Bench {
    /// Names of the ports in the list.
    listed: Vec<&'static str>,
    device: Device,
    sequence: u32,
    rpm: f64,
    /// In grams.
    load: f64,
    /// Sent before the next frame.
    confirms_tare: bool,
    tares: u32,
    takes_requests: bool,
    port_opens: bool,
    opened: u32,
    has_disk: bool,
    disk_fails: bool,
    disk_blocked: bool,
}

#[derive(Clone)]
struct Shared(Arc<Mutex<Bench>>);

impl Shared {
    fn get(&self) -> MutexGuard<'_, Bench> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Ports for Shared {
    type Port = Self;

    fn list(&self) -> Result<Vec<PortDescription>, PortError> {
        let listed = self.get().listed.clone();
        let ports = listed.into_iter().map(|name| PortDescription {
            name: name.to_owned(),
            usb_id: None,
        });
        Ok(ports.collect())
    }

    fn open(&self, name: &str) -> Result<(Self, PortInfo), PortError> {
        let mut bench = self.get();
        bench.opened += 1;
        if !bench.port_opens {
            return Err(PortError("zajęty".to_owned()));
        }
        let info = PortInfo {
            name: name.to_owned(),
            baud_rate: 115_200,
            dtr: true,
            usb_id: None,
        };
        Ok((self.clone(), info))
    }
}

impl Read for Shared {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        thread::sleep(Duration::from_millis(10));
        let mut bench = self.get();
        if std::mem::take(&mut bench.confirms_tare) {
            let line = b"TARE_OK\r\n";
            buffer[..line.len()].copy_from_slice(line);
            return Ok(line.len());
        }
        let state = match bench.device {
            Device::Sending => "OK",
            Device::Taring => "TARING",
            Device::Stale => "STALE",
            Device::Silent => return Err(io::ErrorKind::TimedOut.into()),
            Device::Lost => return Err(io::ErrorKind::BrokenPipe.into()),
            Device::Crashing => {
                // The window still needs the bench.
                drop(bench);
                panic!("simulated error of the program");
            }
        };
        bench.sequence += 1;
        let (sequence, ms) = (bench.sequence, 10 * bench.sequence);
        let (rpm, load) = (bench.rpm, bench.load);
        let line = format!("RPM:{rpm:.1};G:{load:.1};MS:{ms};SEQ:{sequence};STATE:{state}\r\n");
        buffer[..line.len()].copy_from_slice(line.as_bytes());
        Ok(line.len())
    }
}

impl Write for Shared {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let mut bench = self.get();
        if !bench.takes_requests {
            return Err(io::ErrorKind::TimedOut.into());
        }
        assert_eq!(bytes, b"t");
        bench.tares += 1;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl DevicePort for Shared {
    fn is_present(&mut self) -> bool {
        self.get().device != Device::Lost
    }
}

struct Disk {
    bench: Shared,
    inner: Box<dyn BatchWriter>,
}

impl BatchWriter for Disk {
    fn append(
        &mut self,
        entries: &[Entry],
        results: &[MeasurementResult],
    ) -> Result<(), SessionFileError> {
        let started = Instant::now();
        while self.bench.get().disk_blocked && started.elapsed() < HANG_GUARD {
            thread::sleep(Duration::from_millis(5));
        }
        if self.bench.get().disk_fails {
            return Err(disk_is_full());
        }
        self.inner.append(entries, results)
    }
}

fn disk_is_full() -> SessionFileError {
    SessionFileError::File(io::Error::other("dysk pełny"))
}

/// The application in a window that closes like a real one.
struct Window {
    harness: Harness<'static, App<Shared>>,
    bench: Shared,
    directory: PathBuf,
    close_requested: bool,
    closed: bool,
    /// In seconds of the window.
    clicked_at: f64,
}

impl Window {
    fn new(name: &str) -> Self {
        let unique = format!("hamownia-failures-{name}-{}", std::process::id());
        let directory = std::env::temp_dir().join(unique);
        // An interrupted test of an earlier process may have had the same number.
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir(&directory).unwrap();
        Self::open(directory)
    }

    /// The directory has also the settings, maybe from an earlier window.
    fn open(directory: PathBuf) -> Self {
        let bench = Shared(Arc::new(Mutex::new(Bench {
            listed: vec!["TEST"],
            device: Device::Sending,
            sequence: 0,
            rpm: 3000.0,
            load: -1000.0,
            confirms_tare: false,
            tares: 0,
            takes_requests: true,
            port_opens: true,
            opened: 0,
            has_disk: true,
            disk_fails: false,
            disk_blocked: false,
        })));
        Self {
            harness: Self::run(&directory, &bench),
            bench,
            directory,
            close_requested: false,
            closed: false,
            clicked_at: f64::NEG_INFINITY,
        }
    }

    fn run(directory: &Path, bench: &Shared) -> Harness<'static, App<Shared>> {
        let (files, disk) = (directory.to_owned(), bench.clone());
        let app = App::new(Setup {
            ports: bench.clone(),
            create_file: Box::new(move |info| {
                if !disk.get().has_disk {
                    return NewFile {
                        path: files.clone(),
                        writer: Err(disk_is_full()),
                    };
                }
                let names = (1..).map(|number: u32| format!("{number}.krt"));
                let file = create_first_free(&files, names, info);
                let bench = disk.clone();
                let writer = (file.writer)
                    .map(|inner| Box::new(Disk { bench, inner }) as Box<dyn BatchWriter>);
                NewFile { writer, ..file }
            }),
            banner: None,
            session_ended: Box::new(|_| {}),
            font: windows_font(),
            settings: SettingsFile::open(directory.join("settings.toml")),
        });
        let draw = |ui: &mut Ui, app: &mut App<Shared>| {
            app.update(ui.ctx());
            app.draw(ui);
        };
        let builder = Harness::builder().with_size(vec2(1280.0, 720.0));
        builder.with_step_dt(PASS).build_ui_state(draw, app)
    }

    /// The first window of a computer where the program has already left `text`.
    fn with_settings(name: &str, text: &str) -> Self {
        let mut window = Self::new(name);
        window.harness.state_mut().close();
        fs::write(window.directory.join("settings.toml"), text).unwrap();
        window.run_again();
        window
    }

    /// The operator closes the program and opens it again.
    fn reopen(&mut self) {
        self.harness.state_mut().close();
        self.run_again();
    }

    fn run_again(&mut self) {
        self.harness = Self::run(&self.directory, &self.bench);
        self.clicked_at = f64::NEG_INFINITY;
        self.pass();
        self.pass();
    }

    /// What the field of the arm shows.
    fn arm(&self) -> String {
        let field = self.harness.get_by_role(Role::TextInput);
        field.value().unwrap_or_default()
    }

    /// What the closed list of the gears shows.
    fn gear(&self) -> String {
        let list = (self.harness).get_by_role_and_label(Role::ComboBox, "Bieg");
        list.value().unwrap_or_default()
    }

    fn open_gears(&mut self) {
        (self.harness)
            .get_by_role_and_label(Role::ComboBox, "Bieg")
            .click();
        self.pass();
        self.pass();
        assert!(self.shows("Zęby: silnik"));
    }

    /// The place of the only open list.
    fn open_list(&self) -> Rect {
        self.harness.ctx.memory(|memory| {
            let layers = memory.areas().visible_layer_ids();
            let list = layers.iter().find(|layer| layer.order == Order::Foreground);
            memory.area_rect(list.unwrap().id).unwrap()
        })
    }

    fn choose_gear(&mut self, number: u8) {
        self.open_gears();
        let name = format!("{number}. bieg, przełożenie");
        self.harness.get_by_label_contains(&name).click();
        self.pass();
        self.pass();
        assert!(!self.shows("Zęby: silnik"));
    }

    /// Replaces the text of a field in the open list.
    fn type_teeth(&mut self, label: &str, text: &str) {
        (self.harness)
            .get_by_role_and_label(Role::TextInput, label)
            .click();
        self.pass();
        self.pass();
        (self.harness).key_press_modifiers(Modifiers::COMMAND, Key::A);
        self.pass();
        self.harness.key_press(Key::Delete);
        self.pass();
        if !text.is_empty() {
            self.harness.event(Event::Text(text.to_owned()));
            self.pass();
        }
        self.pass();
    }

    fn close_gears(&mut self) {
        let outside = self.harness.get_by_label("RPM teraz").rect().center();
        self.harness.hover_at(outside);
        self.harness.drag_at(outside);
        self.pass();
        self.harness.drop_at(outside);
        self.pass();
        self.pass();
        assert!(!self.shows("Zęby: silnik"));
    }

    /// How many settings are marked as remembered.
    fn notes(&self) -> usize {
        self.harness.query_all_by_label(REMEMBERED).count()
    }

    fn port(&self) -> String {
        let list = (self.harness).get_by_role_and_label(Role::ComboBox, "Port");
        list.value().unwrap_or_default()
    }

    fn type_arm(&mut self, text: &str) {
        self.harness.get_by_role(Role::TextInput).click();
        self.pass();
        self.harness.get_by_role(Role::TextInput).type_text(text);
        self.pass();
    }

    fn choose_port(&mut self, name: &str) {
        (self.harness)
            .get_by_role_and_label(Role::ComboBox, "Port")
            .click();
        self.pass();
        self.pass();
        (self.harness)
            .get_by_role_and_label(Role::Button, name)
            .click();
        self.pass();
        self.pass();
    }

    /// Until the thread of the settings has written this text.
    fn wait_for_settings(&mut self, part: &str) {
        self.wait_until(part, |window| {
            let text = fs::read_to_string(window.directory.join("settings.toml"));
            text.is_ok_and(|text| text.contains(part))
        });
    }

    fn connected(name: &str) -> Self {
        let mut window = Self::new(name);
        window.click("Połącz");
        window.wait_for("Gotowy");
        window.choose_gear(6);
        // The field keeps the focus.
        window.type_arm("0,5");
        window
    }

    /// One pass of the window. It closes unless the program objects at once.
    fn pass(&mut self) {
        let requested = std::mem::take(&mut self.close_requested);
        if requested {
            let viewports = &mut self.harness.input_mut().viewports;
            let root = viewports.entry(ViewportId::ROOT).or_default();
            root.events.push(ViewportEvent::Close);
        }
        self.harness.step();
        let output = &self.harness.output().viewport_output[&ViewportId::ROOT];
        self.close_requested = output.commands.contains(&ViewportCommand::Close);
        self.closed |= requested && !output.commands.contains(&ViewportCommand::CancelClose);
    }

    fn request_close(&mut self) {
        self.close_requested = true;
        self.pass();
    }

    fn shows(&self, part: &str) -> bool {
        let mut found = self.harness.query_all_by_label_contains(part);
        found.next().is_some()
    }

    fn wait_until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let started = Instant::now();
        while !done(self) {
            assert!(started.elapsed() < HANG_GUARD, "{what}");
            thread::sleep(Duration::from_millis(5));
            self.pass();
        }
    }

    fn wait_for(&mut self, part: &str) {
        self.wait_until(part, |window| window.shows(part));
    }

    /// A click of its own, never the second one of a double click.
    fn click(&mut self, label: &str) {
        while self.time() < self.clicked_at + SEPARATE_CLICKS {
            self.pass();
        }
        self.click_at_once(label);
    }

    /// Enough for a request to show its effect, or that it had none.
    fn wait_a_moment(&mut self) {
        for _ in 0..20 {
            self.pass();
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn click_at_once(&mut self, label: &str) {
        // A question moves to its place in the pass after it appears.
        self.pass();
        self.harness.get_by_label(label).click();
        self.pass();
        self.pass();
        self.clicked_at = self.time();
    }

    fn time(&self) -> f64 {
        self.harness.ctx.input(|input| input.time)
    }

    /// Both come in one pass, as in a window that draws slowly.
    fn type_and_start(&mut self, text: &str) {
        let key = Event::Key {
            key: Key::F5,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        let events = [Event::Text(text.to_owned()), key];
        self.harness.input_mut().events.extend(events);
        self.pass();
    }

    fn measure(&mut self, number: u32) {
        self.start(number);
        self.stop(number);
    }

    /// The torque is not 0,36 N·m when the arm is not 0,5 m.
    fn measure_with_any_arm(&mut self, number: u32) {
        self.harness.key_press(Key::F5);
        self.wait_for(&format!("Pomiar {number} trwa"));
        self.wait_for("N·m przy 3000 RPM");
        self.stop(number);
    }

    fn start(&mut self, number: u32) {
        self.harness.key_press(Key::F5);
        self.wait_for(&format!("Pomiar {number} trwa"));
        self.wait_for("0,36 N·m przy 3000 RPM");
    }

    fn stop(&mut self, number: u32) {
        self.harness.key_press(Key::F8);
        self.wait_for(&format!("Pomiar {number}, zakończony"));
    }

    /// Two measurements with samples that are not in the file.
    fn with_unsaved_results(name: &str) -> Self {
        let mut window = Self::connected(name);
        window.start(1);
        window.bench.get().disk_fails = true;
        window.wait_for("BŁĄD ZAPISU. W pliku dane do");
        window.stop(1);
        window.measure(2);
        assert!(window.shows("BŁĄD ZAPISU") && window.shows("niezapisany"));
        window
    }

    /// The measurement to compare with, as shown in its closed list.
    fn comparison(&self) -> String {
        let list = (self.harness).get_by_role_and_label(Role::ComboBox, "Porównanie");
        list.value().unwrap_or_default()
    }

    /// Straight segments and single points in the orange of the power.
    fn count_segments(&self) -> usize {
        let power = Color32::from_rgb(0xf2, 0x65, 0x22);
        let shapes = self.harness.output().shapes.iter();
        let drawn = shapes.filter(|clipped| match &clipped.shape {
            Shape::LineSegment { stroke, .. } => stroke.color == power,
            Shape::Circle(circle) => circle.fill == power,
            _ => false,
        });
        drawn.count()
    }

    /// The numbers under the chart, without zero, and their places.
    fn rpm_axis(&self) -> Vec<(u32, f32)> {
        let chart = self.harness.get_by_label("Wykres momentu i mocy").rect();
        let shapes = self.harness.output().shapes.iter();
        let texts = shapes.filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) if text.pos.x > chart.left() && text.pos.y > chart.center().y => {
                Some((text.galley.text().parse().ok()?, text.pos.x))
            }
            _ => None,
        });
        texts.filter(|(number, _)| *number >= 1000).collect()
    }

    /// The highest number of the power, on the right of the chart.
    fn highest_value(&self) -> f64 {
        let chart = self.harness.get_by_label("Wykres momentu i mocy").rect();
        let axis = Rect::from_min_size(chart.right_top(), vec2(40.0, chart.height())).expand(12.0);
        let shapes = self.harness.output().shapes.iter();
        let numbers = shapes.filter_map(|clipped| match &clipped.shape {
            Shape::Text(text) if axis.contains(text.pos) => {
                text.galley.text().replace(',', ".").parse().ok()
            }
            _ => None,
        });
        numbers.fold(0.0, f64::max)
    }

    /// Over the chart, on this share of its width.
    fn point_at_chart(&mut self, share: f32) {
        let chart = self.harness.get_by_label("Wykres momentu i mocy").rect();
        let at = chart.left_center() + vec2(share * chart.width(), 0.0);
        self.harness.hover_at(at);
        self.pass();
        self.pass();
    }

    fn turn_wheel(&mut self, lines: f32) {
        self.harness.event(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, lines),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        // It turns smoothly.
        for _ in 0..60 {
            self.pass();
        }
    }

    fn can_click(&self, label: &str) -> bool {
        let button = (self.harness).get_by_role_and_label(Role::Button, label);
        !button.accesskit_node().is_disabled()
    }

    fn open_comparisons(&mut self) {
        let list = (self.harness).get_by_role_and_label(Role::ComboBox, "Porównanie");
        list.click();
        self.pass();
        self.pass();
        assert!(self.shows("Bez porównania"));
    }

    fn compare_with(&mut self, choice: &str) {
        self.open_comparisons();
        // The names of the measurements are also in other places of the window.
        (self.harness)
            .get_by_role_and_label(Role::Button, choice)
            .click();
        self.pass();
        self.pass();
    }

    fn read_file(&self, number: u32) -> RecordedSession {
        read_session(&self.directory.join(format!("{number}.krt"))).unwrap()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.bench.get().disk_blocked = false;
        self.harness.state_mut().close();
        // Without waiting for the disk, the file may still be open for a moment.
        let started = Instant::now();
        while fs::remove_dir_all(&self.directory).is_err() && started.elapsed() < CLEANING {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn agrees_with_replay(recorded: &RecordedSession) -> bool {
    replay_session(recorded).mismatches().is_empty()
}

#[test]
fn reconnection_removes_unsaved_results_only_with_consent() {
    let question = "Pomiary 1 i 2 nie są zapisane i znikną z ekranu. W pliku są dane do";
    let mut window = Window::with_unsaved_results("reconnection");
    window.click("Rozłącz");
    window.wait_for("Rozłączono");
    assert!(!window.shows(question) && window.shows("Pomiar 1"));

    window.click("Połącz");
    assert!(window.shows(question));
    window.click("Anuluj");
    assert!(!window.shows(question) && window.shows("Pomiar 1"));
    assert_eq!(window.bench.get().opened, 1);

    // The results stay until a new session really begins.
    window.bench.get().port_opens = false;
    window.click("Połącz");
    window.click("Usuń i połącz");
    window.wait_for("Nie połączono: zajęty");
    assert!(window.shows("Pomiar 1") && window.shows("Pomiar 2"));
    assert_eq!(window.bench.get().opened, 2);

    window.bench.get().port_opens = true;
    window.bench.get().disk_fails = false;
    window.click("Połącz");
    window.click("Usuń i połącz");
    window.wait_for("Gotowy");
    assert!(!window.shows("Pomiar 1") && !window.shows("BŁĄD ZAPISU"));
}

#[test]
fn closing_with_unsaved_results_asks_and_does_not_resume_the_measurement() {
    let mut window = Window::with_unsaved_results("closing");
    window.start(3);
    window.request_close();
    window.wait_for("Pomiary 1, 2 i 3 nie są zapisane");
    window.click("Anuluj");
    for _ in 0..20 {
        window.pass();
    }
    assert!(!window.closed && !window.shows("nie są zapisane"));
    assert!(window.shows("Pomiar 3, zakończony"));

    window.request_close();
    window.wait_for("nie są zapisane");
    assert!(!window.closed);
    window.click("Zamknij mimo to");
    window.wait_until("closed", |window| window.closed);
}

#[test]
fn closing_in_a_measurement_waits_until_it_is_saved() {
    let mut window = Window::connected("saving");
    window.start(1);
    window.bench.get().disk_blocked = true;
    window.request_close();
    window.wait_for("Zapisuję…");
    // Below five seconds of the window there is nothing to choose.
    for _ in 0..100 {
        window.pass();
    }
    assert!(!window.closed && !window.shows("Zamknij mimo to"));
    window.bench.get().disk_blocked = false;
    window.wait_until("closed", |window| window.closed);
    window.harness.state_mut().close();
    let recorded = window.read_file(1);
    assert_eq!(recorded.results.len(), 1);
    assert!(agrees_with_replay(&recorded));
}

#[test]
fn operator_does_not_have_to_wait_for_a_blocked_disk() {
    let mut window = Window::connected("blocked");
    window.start(1);
    window.bench.get().disk_blocked = true;
    window.request_close();
    window.wait_for("Zamknij mimo to");
    window.click("Zamknij mimo to");
    window.wait_until("closed", |window| window.closed);
    let started = Instant::now();
    window.harness.state_mut().close();
    assert!(started.elapsed() < HANG_GUARD / 2, "waited for the disk");
}

#[test]
fn nothing_is_asked_when_there_is_nothing_to_lose() {
    let mut window = Window::new("nothing");
    window.request_close();
    window.wait_until("closed", |window| window.closed);

    let mut window = Window::connected("saved");
    window.measure(1);
    window.request_close();
    window.wait_until("closed", |window| {
        assert!(!window.shows("Zamknij mimo to"));
        window.closed
    });
}

#[test]
fn silence_does_not_end_the_measurement() {
    let mut window = Window::connected("silence");
    window.start(1);
    window.bench.get().device = Device::Silent;
    window.wait_for("Brak danych od 1,");
    assert!(window.shows(". Pomiar trwa"));
    window.bench.get().device = Device::Sending;
    window.wait_for("Pomiar 1 trwa");
    window.stop(1);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    let recorded = window.read_file(1);
    assert_eq!(recorded.results.len(), 1);
    assert!(agrees_with_replay(&recorded));
}

#[test]
fn restart_ends_the_measurement_and_the_next_one_needs_a_tare() {
    let mut window = Window::connected("restart");
    window.start(1);
    {
        let mut bench = window.bench.get();
        bench.sequence = 0;
        bench.device = Device::Taring;
    }
    window.wait_for("Odciąż i poczekaj na tarę");
    assert!(window.shows("Pomiar 1, przerwany: restart płytki albo uszkodzona linia"));
    assert!(window.shows("0,36 N·m przy 3000 RPM"));
    window.harness.key_press(Key::F5);
    window.pass();
    assert!(!window.shows("Pomiar 2"));
    window.bench.get().device = Device::Sending;
    window.wait_for("Gotowy");
    window.measure(2);
}

#[test]
fn lost_port_keeps_the_results_and_the_next_session_has_its_own_file() {
    let mut window = Window::connected("lost");
    window.start(1);
    window.bench.get().device = Device::Lost;
    window.wait_for("Pomiar 1, przerwany: utrata połączenia");
    window.wait_for("Sesja zapisana");
    assert!(window.shows("0,36 N·m przy 3000 RPM"));
    // The program does not connect on its own.
    assert_eq!(window.bench.get().opened, 1);

    window.bench.get().device = Device::Sending;
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(!window.shows("Pomiar 1"));
    window.measure(1);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    for number in [1, 2] {
        let recorded = window.read_file(number);
        assert_eq!(recorded.results.len(), 1);
        assert!(agrees_with_replay(&recorded));
    }
}

#[test]
fn measurements_without_a_file_are_marked_from_the_beginning() {
    let mut window = Window::new("no-file");
    window.bench.get().has_disk = false;
    window.click("Połącz");
    window.wait_for("BEZ ZAPISU (");
    assert!(window.shows("dysk pełny") && !window.shows("Plik:"));
    drop(window);

    let mut window = Window::connected("no-file-measured");
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    window.bench.get().has_disk = false;
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.measure(1);
    assert!(window.shows("BEZ ZAPISU") && window.shows("niezapisany"));
    window.click("Rozłącz");
    window.wait_for("Rozłączono");
    window.click("Połącz");
    assert!(window.shows("Pomiar 1 nie jest zapisany i zniknie z ekranu. Pliku sesji nie ma."));
}

#[test]
fn tare_button_waits_for_the_device_and_is_off_in_a_measurement() {
    let mut window = Window::connected("tare");
    window.click("Tara");
    window.wait_for("Nie obciążaj, trwa tara");
    // Readings go on, but the device has not confirmed the tare.
    for _ in 0..20 {
        window.pass();
        thread::sleep(Duration::from_millis(5));
    }
    window.click("Tara");
    window.harness.key_press(Key::F5);
    window.pass();
    assert!(window.shows("Nie obciążaj, trwa tara") && !window.shows("Pomiar 1"));
    assert_eq!(window.bench.get().tares, 1);

    window.bench.get().confirms_tare = true;
    window.wait_for("Gotowy");
    window.start(1);
    window.click("Tara");
    window.stop(1);
    assert_eq!(window.bench.get().tares, 1);
    assert!(!window.shows("Tara odrzucona"));
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    let recorded = window.read_file(1);
    assert_eq!(recorded.results.len(), 1);
    assert!(agrees_with_replay(&recorded));
}

#[test]
fn tare_that_was_not_sent_is_explained_until_the_next_one() {
    let mut window = Window::connected("tare-not-sent");
    window.bench.get().takes_requests = false;
    window.click("Tara");
    window.wait_for("Nie wysłano tary, ponów");
    window.wait_for("Gotowy");
    assert!(window.shows("Nie wysłano tary, ponów"));
    window.bench.get().takes_requests = true;
    window.click("Tara");
    window.wait_for("Nie obciążaj, trwa tara");
    assert!(!window.shows("Nie wysłano tary, ponów"));
    window.bench.get().confirms_tare = true;
    window.wait_for("Gotowy");
}

#[test]
fn buttons_work_with_tab_and_enter() {
    let mut window = Window::connected("keyboard");
    let button = |label: &str| Id::unique(("button", label));
    let focused = |window: &Window| window.harness.ctx.memory(|memory| memory.focused());
    let mut visited = Vec::new();
    for _ in 0..20 {
        window.harness.key_press(Key::Tab);
        window.pass();
        window.pass();
        visited.extend(focused(&window));
    }
    for label in ["Rozłącz", "Tara", "Start (F5)"] {
        assert!(visited.contains(&button(label)), "{label}");
    }
    // They can do nothing now.
    for label in ["Stop (F8)", "Odśwież", "Połącz"] {
        assert!(!visited.contains(&button(label)), "{label}");
    }

    window.wait_until("Start with the focus", |window| {
        if focused(window) == Some(button("Start (F5)")) {
            return true;
        }
        window.harness.key_press(Key::Tab);
        false
    });
    window.harness.key_press(Key::Enter);
    window.wait_for("Pomiar 1 trwa");
}

#[test]
fn error_of_the_program_does_not_remove_the_measurement_without_consent() {
    let question = "Pomiar 1 nie jest zapisany i zniknie z ekranu. W pliku są surowe dane";
    let mut window = Window::connected("crash");
    window.start(1);
    window.bench.get().device = Device::Crashing;
    window.wait_for("Błąd wewnętrzny programu, sesja przerwana");
    assert!(window.shows("Pomiar 1, przerwany: błąd programu"));
    assert!(window.shows("niezapisany") && window.shows("0,36 N·m przy 3000 RPM"));
    // The question sends the operator to the file.
    assert!(window.shows("Plik: ") && !window.shows("Zapis działa"));

    window.click("Połącz");
    assert!(window.shows(question) && window.shows("bez wyniku pomiaru 1"));
    window.click("Anuluj");
    assert_eq!(window.bench.get().opened, 1);

    // The file has what the question says.
    let recorded = window.read_file(1);
    assert!(recorded.results.is_empty());
    let replayed = replay_session(&recorded);
    assert!(!replayed.session().measurements()[0].samples().is_empty());

    window.click("Połącz");
    window.bench.get().port_opens = false;
    let bench = window.bench.clone();
    let opening = bench.get();
    window.click("Usuń i połącz");
    assert!(window.shows("Łączę…") && window.shows("Pomiar 1, przerwany: błąd programu"));
    drop(opening);
    window.wait_for("Nie połączono: zajęty");

    window.request_close();
    window.wait_for(question);
    assert!(!window.closed);
    window.click("Zamknij mimo to");
    window.wait_until("closed", |window| window.closed);
}

#[test]
fn error_of_the_program_leaves_the_last_result_unconfirmed() {
    let mut window = Window::connected("crash-after-stop");
    window.bench.get().disk_blocked = true;
    window.measure(1);
    assert!(window.shows("czeka na zapis"));
    window.bench.get().device = Device::Crashing;
    window.wait_for("Błąd wewnętrzny programu, sesja przerwana");
    assert!(window.shows("zapis niepotwierdzony") && !window.shows("czeka na zapis"));
    window.click("Połącz");
    assert!(window.shows("Nie wiadomo, czy pomiar 1 jest zapisany. Zniknie z ekranu."));
    assert!(!window.shows("nie jest zapisany"));
}

#[test]
fn error_of_the_program_does_not_hide_an_earlier_failure_of_the_disk() {
    let mut window = Window::with_unsaved_results("crash-and-disk");
    window.start(3);
    window.bench.get().device = Device::Crashing;
    window.wait_for("Błąd wewnętrzny programu, sesja przerwana");
    assert!(window.shows("BŁĄD ZAPISU. W pliku dane do"));
    window.click("Połącz");
    assert!(window.shows("Pomiary 1, 2 i 3 nie są zapisane i znikną z ekranu."));
}

#[test]
fn third_measurement_is_compared_with_the_second_or_the_chosen_one() {
    let mut window = Window::new("comparison");
    let missing = "Poprzedni pomiar: jeszcze go nie ma";
    assert_eq!(window.comparison(), missing);
    drop(window);
    window = Window::connected("comparison");
    assert_eq!(window.comparison(), missing);
    window.start(1);
    assert_eq!(window.comparison(), missing);
    window.stop(1);
    assert_eq!(window.comparison(), missing);
    window.start(2);
    assert_eq!(window.comparison(), "Poprzedni: Pomiar 1");
    window.stop(2);
    assert_eq!(window.comparison(), "Poprzedni: Pomiar 1");
    window.start(3);
    assert_eq!(window.comparison(), "Poprzedni: Pomiar 2");

    // The choice works also in a measurement and does not stop it.
    window.compare_with("Pomiar 1");
    assert_eq!(window.comparison(), "Pomiar 1");
    assert!(window.shows("Pomiar 3 trwa"));
    window.stop(3);
    window.start(4);
    assert_eq!(window.comparison(), "Pomiar 1");
    window.stop(4);
    window.compare_with("Pomiar 4");
    assert!(window.shows("To ten sam pomiar"));
    window.start(5);
    assert_eq!(window.comparison(), "Pomiar 4");
    assert!(!window.shows("To ten sam pomiar"));
    window.compare_with("Bez porównania");
    window.stop(5);
    window.start(6);
    assert_eq!(window.comparison(), "Bez porównania");
    window.compare_with("Poprzedni pomiar");
    assert_eq!(window.comparison(), "Poprzedni: Pomiar 5");
}

#[test]
fn rejected_start_does_not_change_the_comparison() {
    let mut window = Window::connected("comparison-rejected");
    window.measure(1);
    window.bench.get().rpm = 6000.0;
    window.harness.key_press(Key::F5);
    window.wait_for("0,36 N·m przy 6000 RPM");
    window.stop(2);
    window.bench.get().device = Device::Stale;
    window.wait_for("Niegotowy: nie ma świeżego odczytu wagi");
    window.harness.key_press(Key::F5);
    window.wait_a_moment();
    assert!(!window.shows("Pomiar 3") && window.shows("Pomiar 2, zakończony"));
    assert_eq!(window.comparison(), "Poprzedni: Pomiar 1");
    assert!(window.shows("0,36 N·m przy 3000 RPM"));
    assert!(window.shows("0,36 N·m przy 6000 RPM"));
    // An accepted Start does.
    window.bench.get().device = Device::Sending;
    window.wait_for("Gotowy");
    window.harness.key_press(Key::F5);
    window.wait_for("Pomiar 3 trwa");
    assert_eq!(window.comparison(), "Poprzedni: Pomiar 2");
}

#[test]
fn compared_curve_and_another_arm_are_visible() {
    let mut window = Window::connected("comparison-drawn");
    let warning = "Różne ramię: 0,55 m i 0,5 m";
    window.start(1);
    window.bench.get().rpm = 6000.0;
    window.wait_for("KM przy 6000 RPM");
    window.stop(1);
    let alone = window.count_segments();
    window.harness.get_by_role(Role::TextInput).click();
    window.pass();
    (window.harness).key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.pass();
    window.type_and_start("0,55");
    window.wait_for("Pomiar 2 trwa");
    window.wait_for("0,40 N·m przy 6000 RPM");
    window.stop(2);
    assert!(window.shows(warning));
    // Every dash is a segment of its own.
    assert!(window.count_segments() > alone + 10);
    window.compare_with("Bez porównania");
    assert!(!window.shows(warning));
    assert_eq!(window.count_segments(), alone);
}

#[test]
fn another_gear_and_chain_are_visible() {
    let mut window = Window::connected("comparison-gear");
    window.measure(1);
    window.choose_gear(5);
    window.open_gears();
    window.type_teeth("Zęby: silnik", "15");
    window.close_gears();
    // Only the next measurement has them.
    assert!(!window.shows("Różny "));
    window.harness.key_press(Key::F5);
    window.wait_for("Pomiar 2 trwa");
    assert!(window.shows("Różny bieg: 5 i 6"));
    assert!(window.shows("Różny łańcuch: 15/52 i 14/52"));
    window.stop(2);
    window.compare_with("Bez porównania");
    assert!(!window.shows("Różny "));
}

#[test]
fn open_list_does_not_block_start_and_stop() {
    let mut window = Window::connected("comparison-keys");
    window.open_comparisons();
    window.start(1);
    window.stop(1);
    assert!(window.shows("Bez porównania"));
}

#[test]
fn new_window_shows_the_whole_chart_with_both_curves() {
    let window = Window::new("zoom-first");
    let numbers = window.rpm_axis().into_iter().map(|(number, _)| number);
    let numbers: Vec<_> = numbers.collect();
    assert_eq!(numbers, [2000, 4000, 6000, 8000, 10_000, 12_000, 14_000]);
    assert!(!window.can_click("Całość") && window.shows("Duży wykres"));
    assert!(window.shows("Wartości maksymalne") && !window.shows("Pomiar poza widokiem"));
    for series in ["Moment", "Moc"] {
        let mark = (window.harness).get_by_role_and_label(Role::CheckBox, series);
        assert_eq!(mark.accesskit_node().toggled(), Some(Toggled::True));
    }
}

#[test]
fn zoom_stays_with_the_next_start_and_tells_what_is_beyond() {
    let beyond = "Pomiar poza widokiem";
    let mut window = Window::connected("zoom");
    assert!(!window.can_click("Całość"));
    // About 10 000 RPM, and the engine has 3000.
    window.point_at_chart(0.7);
    window.turn_wheel(5.0);
    window.measure(1);
    assert!(window.can_click("Całość"));
    // Nothing is measured now.
    assert!(!window.shows(beyond));
    window.start(2);
    assert!(window.shows(beyond) && window.can_click("Całość"));
    window.bench.get().rpm = 10_000.0;
    window.wait_for("przy 10000 RPM");
    assert!(!window.shows(beyond));
    window.bench.get().rpm = 3000.0;
    window.wait_until("beyond again", |window| window.shows(beyond));
    // The comparison changes only the curves.
    window.compare_with("Bez porównania");
    assert!(window.shows(beyond) && window.can_click("Całość"));
    window.click("Całość");
    assert!(!window.shows(beyond) && !window.can_click("Całość"));
    window.stop(2);
}

#[test]
fn chosen_range_stays_when_the_axis_grows_and_the_whole_one_follows_it() {
    let beyond = "Pomiar poza widokiem";
    let numbers = |window: &Window| {
        let numbers = window.rpm_axis().into_iter().map(|(number, _)| number);
        numbers.collect::<Vec<_>>()
    };
    let mut window = Window::connected("axis-grows");
    window.start(1);
    window.wait_for("przy 3000 RPM");
    assert_eq!(numbers(&window), [1000, 1500, 2000, 2500, 3000]);
    window.bench.get().rpm = 2100.0;
    window.wait_a_moment();
    window.point_at_chart(0.7);
    window.turn_wheel(5.0);
    let chosen = window.rpm_axis();
    assert!(!window.shows(beyond));
    window.bench.get().rpm = 6500.0;
    window.wait_for("przy 6500 RPM");
    assert_eq!(window.rpm_axis(), chosen);
    assert!(window.shows(beyond));
    window.click("Całość");
    assert_eq!(numbers(&window), [1000, 2000, 3000, 4000, 5000, 6000, 7000]);
    // The same samples, so the axis stays also when the engine slows down.
    window.bench.get().rpm = 2000.0;
    window.wait_a_moment();
    assert_eq!(numbers(&window), [1000, 2000, 3000, 4000, 5000, 6000, 7000]);
    window.stop(1);
}

#[test]
fn axes_shrink_in_a_measurement_only_when_something_disappears() {
    let last_rpm = |window: &Window| window.rpm_axis().last().unwrap().0;
    let mut window = Window::connected("axis-shrinks");
    window.bench.get().rpm = 14_000.0;
    window.harness.get_by_role(Role::TextInput).click();
    window.pass();
    (window.harness).key_press_modifiers(Modifiers::COMMAND, Key::A);
    window.pass();
    window.type_and_start("2");
    window.wait_for("KM przy 14000 RPM");
    window.stop(1);
    assert_eq!((last_rpm(&window), window.highest_value()), (14_000, 3.0));

    window.bench.get().rpm = 3000.0;
    window.wait_a_moment();
    window.harness.key_press(Key::F5);
    window.wait_for("Pomiar 2 trwa");
    window.wait_for("KM przy 3000 RPM");
    assert_eq!((last_rpm(&window), window.highest_value()), (14_000, 3.0));
    let toggle = |window: &mut Window, series| {
        (window.harness)
            .get_by_role_and_label(Role::CheckBox, series)
            .click();
        window.pass();
        window.pass();
    };
    toggle(&mut window, "Moc");
    assert_eq!((last_rpm(&window), window.highest_value()), (14_000, 1.6));
    toggle(&mut window, "Moc");
    assert_eq!(window.highest_value(), 3.0);
    window.compare_with("Bez porównania");
    assert_eq!((last_rpm(&window), window.highest_value()), (3000, 1.6));
    toggle(&mut window, "Moment");
    assert_eq!(window.highest_value(), 1.0);

    // The hatched place without samples stays, too.
    window.bench.get().device = Device::Stale;
    window.wait_a_moment();
    window.bench.get().rpm = 6000.0;
    window.wait_until("a longer axis", |window| last_rpm(window) == 6000);
    window.bench.get().rpm = 3000.0;
    window.wait_a_moment();
    assert_eq!(last_rpm(&window), 6000);
    window.stop(2);
    window.pass();
    assert_eq!(last_rpm(&window), 3000);
}

/// An open session draws the window on its own, also when nobody touches it.
#[test]
fn open_list_does_not_grow_in_a_session() {
    let mut window = Window::connected("list-still");
    // The second one is a maximized window.
    for size in [vec2(1391.0, 771.0), vec2(1920.0, 1137.0)] {
        window.harness.set_size(size);
        window.pass();
        for name in ["Bieg", "Porównanie"] {
            let list = (window.harness).get_by_role_and_label(Role::ComboBox, name);
            list.click();
            window.wait_a_moment();
            let place = window.open_list();
            for _ in 0..200 {
                window.pass();
                assert_eq!(window.open_list(), place, "{name} {size}");
            }
            window.harness.key_press(Key::Escape);
            window.pass();
            window.pass();
        }
    }
}

#[test]
fn engine_without_samples_may_also_be_beyond_the_chart() {
    let beyond = "Pomiar poza widokiem";
    let mut window = Window::connected("zoom-no-samples");
    // About 10 000 RPM.
    window.point_at_chart(0.7);
    window.turn_wheel(5.0);
    // Too slow for a sample.
    window.bench.get().rpm = 200.0;
    window.wait_a_moment();
    window.harness.key_press(Key::F5);
    window.wait_for("Pomiar 1 trwa");
    assert!(!window.shows("próbki: ") && window.shows(beyond));
    window.bench.get().rpm = 10_000.0;
    window.wait_for("przy 10000 RPM");
    assert!(!window.shows(beyond));
    // The last sample stays on the chart, but the engine does not.
    window.bench.get().device = Device::Stale;
    window.wait_a_moment();
    assert!(!window.shows(beyond));
    window.bench.get().rpm = 3000.0;
    window.wait_until("beyond", |window| window.shows(beyond));
}

#[test]
fn zoom_and_large_chart_stay_in_the_next_session() {
    let mut window = Window::connected("zoom-session");
    window.measure(1);
    window.click("Duży wykres");
    window.point_at_chart(0.7);
    window.turn_wheel(5.0);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(window.can_click("Całość") && window.shows("Zmniejsz"));
    assert!(!window.shows("Pomiar poza widokiem"));
    window.start(1);
    assert!(window.shows("Pomiar poza widokiem"));
}

#[test]
fn wheel_over_an_open_list_does_not_zoom() {
    let mut window = Window::connected("wheel-list");
    // So many that the list has to be scrolled.
    for number in 1..=12 {
        window.measure(number);
    }
    window.open_comparisons();
    let last = |window: &Window| {
        let one = (window.harness).get_by_role_and_label(Role::Button, "Pomiar 1");
        one.rect().center()
    };
    let place = (window.harness)
        .get_by_role_and_label(Role::Button, "Pomiar 9")
        .rect();
    let chart = (window.harness)
        .get_by_label("Wykres momentu i mocy")
        .rect();
    assert!(chart.contains(place.center()));
    window.harness.hover_at(place.center());
    window.pass();
    let before = last(&window);
    window.turn_wheel(-3.0);
    assert!(last(&window).y < before.y - 10.0);
    // Also when the list is already at its end.
    window.turn_wheel(-30.0);
    window.turn_wheel(30.0);
    window.turn_wheel(30.0);
    assert!(!window.can_click("Całość"));
    assert!(!window.shows("Przy kursorze"));
}

#[test]
fn pointer_reads_both_measurements() {
    let mut window = Window::connected("pointer");
    window.measure(1);
    window.point_at_chart(0.5);
    // The axis ends with 3000 RPM.
    assert!(window.shows("Przy kursorze, 1") && window.shows("0,36 N·m przy 3000 RPM"));
    assert!(window.shows("0,15 KM po "));
    // There is nothing to compare with yet.
    assert_eq!(
        window
            .harness
            .query_all_by_label_contains(" KM po ")
            .count(),
        1
    );
    window.bench.get().rpm = 6000.0;
    window.harness.key_press(Key::F5);
    window.wait_for("0,31 KM po ");
    assert_eq!(
        window
            .harness
            .query_all_by_label_contains(" KM po ")
            .count(),
        2
    );
    window.stop(2);
    window.compare_with("Pomiar 2");
    window.point_at_chart(0.5);
    assert!(window.shows("To ten sam pomiar") && window.shows("0,31 KM po "));
    // Above the chart there are the maxima again.
    let title = window.harness.get_by_label("Moment [N·m]").rect().center();
    window.harness.hover_at(title);
    window.pass();
    window.pass();
    assert!(window.shows("Wartości maksymalne") && !window.shows(" KM po "));
}

#[test]
fn keys_work_in_a_drag_and_on_a_large_zoomed_chart() {
    let mut window = Window::connected("drag");
    window.click("Duży wykres");
    window.point_at_chart(0.3);
    window.turn_wheel(3.0);
    let chart = window.harness.get_by_label("Wykres momentu i mocy").rect();
    window.harness.drag_at(chart.center());
    window.pass();
    for (number, moved) in [(1, 40.0), (2, 80.0)] {
        window.harness.hover_at(chart.center() + vec2(moved, 0.0));
        window.pass();
        window.start(number);
        window.stop(number);
    }
    window.harness.drop_at(chart.center());
    window.pass();
    assert!(window.shows("Zmniejsz"));
}

#[test]
fn large_chart_hides_only_the_numbers_and_the_list() {
    let mut window = Window::connected("large");
    window.start(1);
    assert!(window.shows("RPM teraz") && window.shows("próbki: "));
    window.click("Duży wykres");
    assert!(!window.shows("RPM teraz") && !window.shows("próbki: "));
    assert!(window.shows("Pomiar 1 trwa") && window.shows("Zapis działa"));
    assert!(window.can_click("Stop (F8)"));
    window.bench.get().disk_fails = true;
    window.wait_for("BŁĄD ZAPISU. W pliku dane do");
    window.bench.get().device = Device::Stale;
    window.wait_for("odczytu wagi");
    window.bench.get().device = Device::Sending;
    window.stop(1);

    // Escape closes first what is open over the chart.
    window.open_comparisons();
    window.harness.key_press(Key::Escape);
    window.pass();
    window.pass();
    assert!(window.shows("Zmniejsz") && !window.shows("Bez porównania"));
    window.click("Rozłącz");
    window.wait_for("Rozłączono");
    window.click("Połącz");
    assert!(window.shows("Pomiar 1 nie jest zapisany"));
    window.harness.key_press(Key::Escape);
    window.pass();
    window.pass();
    // The question waits for an answer.
    assert!(window.shows("Zmniejsz") && window.shows("Pomiar 1 nie jest zapisany"));
    window.click("Anuluj");
    window.harness.key_press(Key::Escape);
    window.pass();
    window.pass();
    assert!(window.shows("Duży wykres") && window.shows("RPM teraz"));

    let mut window = Window::new("large-without-file");
    window.click("Duży wykres");
    window.bench.get().has_disk = false;
    window.click("Połącz");
    window.wait_for("BEZ ZAPISU");
}

#[test]
fn escape_closes_an_open_list_before_the_large_chart() {
    for list in ["Port", "Porównanie"] {
        // The ports can be chosen only without a session.
        let mut window = Window::new("escape-list");
        window.click("Duży wykres");
        (window.harness)
            .get_by_role_and_label(Role::ComboBox, list)
            .click();
        window.pass();
        window.pass();
        assert!(Popup::is_any_open(&window.harness.ctx), "{list}");
        window.harness.key_press(Key::Escape);
        window.pass();
        window.pass();
        assert!(!Popup::is_any_open(&window.harness.ctx), "{list}");
        assert!(window.shows("Zmniejsz"), "{list}");
        window.harness.key_press(Key::Escape);
        window.pass();
        window.pass();
        assert!(window.shows("Duży wykres"), "{list}");
    }
}

#[test]
fn drag_outside_the_chart_moves_it_but_reads_and_zooms_nothing() {
    let mut window = Window::connected("drag-outside");
    window.measure(1);
    window.point_at_chart(0.5);
    window.turn_wheel(3.0);
    let chart = window.harness.get_by_label("Wykres momentu i mocy").rect();
    window.harness.drag_at(chart.center());
    window.pass();
    // A drag within the chart still reads.
    window.harness.hover_at(chart.center() + vec2(20.0, 0.0));
    window.pass();
    window.pass();
    assert!(window.shows("Przy kursorze"));
    let before = window.rpm_axis();

    let numbers = window.harness.get_by_label("RPM teraz").rect().center();
    window.harness.hover_at(numbers);
    window.pass();
    window.pass();
    assert!(window.shows("Wartości maksymalne") && !window.shows("Przy kursorze"));
    let moved = window.rpm_axis();
    assert_ne!(moved, before);
    window.turn_wheel(-30.0);
    assert_eq!(window.rpm_axis(), moved);

    window.harness.hover_at(chart.center());
    window.pass();
    window.pass();
    assert!(window.shows("Przy kursorze") && !window.shows("Wartości maksymalne"));
    window.harness.drop_at(chart.center());
}

#[test]
fn one_of_torque_and_power_is_always_visible() {
    let mut window = Window::connected("hidden");
    window.measure(1);
    let is_disabled = |window: &Window, label| {
        let mark = (window.harness).get_by_role_and_label(Role::CheckBox, label);
        mark.accesskit_node().is_disabled()
    };
    assert!(!is_disabled(&window, "Moment") && !is_disabled(&window, "Moc"));
    (window.harness)
        .get_by_role_and_label(Role::CheckBox, "Moment")
        .click();
    window.pass();
    window.pass();
    assert!(is_disabled(&window, "Moc") && !is_disabled(&window, "Moment"));
    // The exact results stay.
    assert!(window.shows("0,36 N·m przy 3000 RPM"));
}

#[test]
fn interrupted_measurement_is_compared_only_when_chosen() {
    let mut window = Window::connected("comparison-restart");
    window.measure(1);
    window.start(2);
    window.bench.get().device = Device::Taring;
    window.bench.get().sequence = 0;
    window.wait_for("Pomiar 2, przerwany");
    window.bench.get().device = Device::Sending;
    window.wait_for("Gotowy");
    window.start(3);
    assert_eq!(window.comparison(), "Poprzedni: Pomiar 1");
    window.compare_with("Pomiar 2, przerwany");
    assert_eq!(window.comparison(), "Pomiar 2, przerwany");
}

#[test]
fn saved_choice_stays_after_the_next_connection() {
    let mut window = Window::connected("comparison-saved");
    window.measure(1);
    window.measure(2);
    window.compare_with("Pomiar 1");
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(!window.shows("Pomiar 2"));
    let kept = window.comparison();
    let time = kept.strip_prefix("Pomiar 1, sesja z ").unwrap();
    assert!(time.len() == 5 && time.as_bytes()[2] == b':', "{kept}");
    window.measure(1);
    assert_eq!(window.comparison(), kept);

    // The automatic choice begins again in every session.
    window.compare_with("Poprzedni pomiar");
    window.measure(2);
    assert_eq!(window.comparison(), "Poprzedni: Pomiar 1");
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert_eq!(window.comparison(), "Poprzedni pomiar: jeszcze go nie ma");
}

#[test]
fn unsaved_choice_disappears_only_with_consent() {
    let missing = "Poprzedni pomiar: jeszcze go nie ma";
    let mut window = Window::with_unsaved_results("comparison-unsaved");
    window.compare_with("Pomiar 1");
    window.click("Rozłącz");
    window.wait_for("Rozłączono");
    window.click("Połącz");
    window.click("Anuluj");
    assert_eq!(window.comparison(), "Pomiar 1");
    // A failed connection removes nothing either.
    window.bench.get().port_opens = false;
    window.click("Połącz");
    window.click("Usuń i połącz");
    window.wait_for("Nie połączono");
    assert_eq!(window.comparison(), "Pomiar 1");
    window.bench.get().port_opens = true;
    window.click("Połącz");
    window.click("Usuń i połącz");
    window.wait_for("Gotowy");
    assert_eq!(window.comparison(), missing);

    // Nobody knows whether this one is saved, so it is not kept.
    let mut window = Window::connected("comparison-unconfirmed");
    window.bench.get().disk_blocked = true;
    window.measure(1);
    window.compare_with("Pomiar 1");
    window.bench.get().device = Device::Crashing;
    window.wait_for("zapis niepotwierdzony");
    window.click("Połącz");
    window.bench.get().disk_blocked = false;
    window.bench.get().device = Device::Sending;
    window.click("Usuń i połącz");
    window.wait_for("Gotowy");
    assert_eq!(window.comparison(), missing);
}

#[test]
fn start_uses_the_arm_typed_at_the_same_moment() {
    let mut window = Window::connected("arm-and-start");
    window.type_and_start("5");
    window.wait_for("Pomiar 1 trwa");
    window.wait_for("0,40 N·m przy 3000 RPM");
    window.stop(1);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    let recorded = window.read_file(1);
    assert!(agrees_with_replay(&recorded));
    let replayed = replay_session(&recorded);
    let arm = replayed.session().measurements()[0].arm();
    assert_eq!(arm.value(), 0.55);
}

#[test]
fn arm_spoiled_at_the_moment_of_the_start_prevents_it() {
    let mut window = Window::connected("spoiled-arm");
    // Now the session itself has a correct length and would accept a Start.
    window.measure(1);
    window.harness.get_by_role(Role::TextInput).click();
    window.wait_a_moment();
    window.type_and_start("x");
    window.wait_a_moment();
    assert!(window.shows("Podaj ramię w metrach") && window.shows("Gotowy"));
    assert!(!window.shows("Pomiar 2"));
}

#[test]
fn restart_is_not_blamed_for_what_happens_after_the_device_is_ready_again() {
    let mut window = Window::connected("after-restart");
    window.start(1);
    {
        let mut bench = window.bench.get();
        bench.sequence = 0;
        bench.device = Device::Taring;
    }
    window.wait_for("Pomiar przerwany: restart płytki");
    window.bench.get().device = Device::Sending;
    window.wait_for("Gotowy");
    window.bench.get().device = Device::Stale;
    window.wait_until("not ready", |window| !window.shows("Gotowy"));
    assert!(window.shows("Niegotowy: nie ma świeżego odczytu wagi"));
    assert!(!window.shows("Pomiar przerwany"));
    // The measurement itself keeps its reason.
    assert!(window.shows("Pomiar 1, przerwany: restart płytki"));
}

#[test]
fn missing_load_is_shown_in_the_measurement_and_does_not_end_it() {
    let missing = "Pomiar 1 trwa, brak odczytu wagi";
    let mut window = Window::connected("stale");
    window.start(1);
    window.bench.get().device = Device::Stale;
    window.wait_for(missing);
    window.bench.get().device = Device::Sending;
    window.wait_until("load", |window| !window.shows(missing));
    assert!(window.shows("Pomiar 1 trwa"));
    window.bench.get().device = Device::Stale;
    window.wait_for(missing);
    window.stop(1);
    assert!(!window.shows(missing));
}

const NEAR_LIMIT: &str = "Nacisk blisko granicy: 7,4 z 9 kg";

#[test]
fn load_near_the_limit_warns_in_every_state_of_a_session() {
    let mut window = Window::new("load");
    {
        let mut bench = window.bench.get();
        bench.rpm = 0.0;
        bench.load = 7400.0;
    }
    // Without the arm, the gear and the engine.
    window.click("Połącz");
    window.wait_for(NEAR_LIMIT);
    assert!(window.shows("Nacisk teraz, kg") && window.shows("granica 9 kg"));
    assert!(window.harness.query_by_label("7,4").is_some());
    window.type_arm("0,5");
    window.choose_gear(6);
    window.wait_until("start", |window| window.can_click("Start (F5)"));
    assert!(window.shows(NEAR_LIMIT) && !window.shows("Gotowy"));

    window.bench.get().rpm = 3000.0;
    window.harness.key_press(Key::F5);
    window.wait_for("Pomiar 1 trwa");
    assert!(window.shows(NEAR_LIMIT) && window.can_click("Stop (F8)"));
    window.bench.get().load = 9300.0;
    window.wait_for("Nacisk osiągnął granicę: 9,3 z 9 kg");
    window.click("Duży wykres");
    assert!(window.shows("9,3 z 9 kg") && window.shows("Pomiar 1 trwa"));
    assert!(!window.shows("Nacisk teraz"));
    window.click("Zmniejsz");
    window.bench.get().load = 7400.0;
    window.wait_for(NEAR_LIMIT);

    window.bench.get().device = Device::Stale;
    window.wait_for("ostatnio 7,4");
    window.wait_for("Pomiar 1 trwa, brak odczytu wagi");
    assert!(!window.shows(NEAR_LIMIT));
    window.bench.get().device = Device::Sending;
    window.wait_for(NEAR_LIMIT);
    window.stop(1);
    assert!(window.shows(NEAR_LIMIT));
    window.bench.get().load = 6400.0;
    window.wait_for("Gotowy");
    window.bench.get().load = 7400.0;
    window.wait_for(NEAR_LIMIT);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    assert!(!window.shows(NEAR_LIMIT) && window.shows("ostatnio 7,4"));
    let recorded = window.read_file(1);
    assert_eq!(recorded.results.len(), 1);
    assert!(agrees_with_replay(&recorded));
}

#[test]
fn second_click_of_a_double_one_does_not_reverse_the_first() {
    let mut window = Window::connected("double-click");
    for _ in 0..40 {
        window.pass();
    }
    // A quick click elsewhere just before must not matter.
    window.harness.get_by_role(Role::TextInput).click();
    window.click_at_once("Rozłącz");
    let started = Instant::now();
    // Few passes, so that little time of the window goes by.
    while !window.shows("Rozłączono") {
        assert!(started.elapsed() < HANG_GUARD);
        thread::sleep(Duration::from_millis(100));
        window.pass();
    }
    assert!(window.time() < window.clicked_at + 0.2);
    window.click_at_once("Połącz");
    window.wait_a_moment();
    assert_eq!(window.bench.get().opened, 1);
    assert!(window.shows("Rozłączono"));

    // Windows allows half a second between the clicks of a double one.
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.click("Rozłącz");
    let first = window.clicked_at;
    let started = Instant::now();
    // Few passes also here, because a slow disk may delay the end of the session.
    while !window.shows("Rozłączono") {
        assert!(started.elapsed() < HANG_GUARD);
        thread::sleep(Duration::from_millis(100));
        window.pass();
    }
    while window.time() < first + 0.35 {
        window.pass();
    }
    window.click_at_once("Połącz");
    assert!(window.time() < first + 0.5);
    window.wait_a_moment();
    assert_eq!(window.bench.get().opened, 2);

    // The same while the session begins.
    window.click("Połącz");
    let started = Instant::now();
    while window.harness.query_by_label("Rozłącz").is_none() {
        assert!(started.elapsed() < HANG_GUARD);
        thread::sleep(Duration::from_millis(100));
        window.pass();
    }
    assert!(window.time() < window.clicked_at + 0.2);
    window.click_at_once("Rozłącz");
    window.wait_a_moment();
    assert!(!window.shows("Rozłączono"));
    window.wait_for("Gotowy");
    assert_eq!(window.bench.get().opened, 3);
}

#[test]
fn closing_without_the_disk_names_the_results_that_will_be_lost() {
    let mut window = Window::connected("named-loss");
    window.bench.get().disk_blocked = true;
    window.measure(1);
    window.request_close();
    window.wait_for("Zamknij mimo to");
    assert!(window.shows("Pomiar 1 nie jest zapisany i zniknie z ekranu."));
    assert!(window.shows("Dane, które jeszcze czekają na zapis"));
}

const REMEMBERED: &str = "Wartość z poprzedniego razu";
const SIXTH_GEAR: &str = "drivetrain = { gear = 6, engine_teeth = 14, pump_teeth = 52 }";

#[test]
fn arm_of_the_last_accepted_start_comes_back() {
    let mut window = Window::new("arm-back");
    assert_eq!(window.arm(), "");
    assert!(window.shows("Podaj ramię w metrach") && !window.shows(REMEMBERED));
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(!window.can_click("Start (F5)"));
    window.type_arm("0,6");
    window.choose_gear(6);
    window.measure_with_any_arm(1);

    window.reopen();
    assert_eq!(window.arm(), "0,6");
    assert!(window.notes() == 2 && !window.shows("Podaj ramię"));
    // Typed, but no Start confirms it.
    window.type_arm("5");
    assert_ne!(window.arm(), "0,6");
    // The note of the gear stays.
    assert_eq!(window.notes(), 1);
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.reopen();
    assert_eq!(window.arm(), "0,6");

    // The first Start after the opening needs no typing.
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(window.shows(REMEMBERED));
    window.measure_with_any_arm(1);
    assert!(!window.shows(REMEMBERED));
    // 1000 g on 0,6 m.
    assert!(window.shows("0,43 N·m przy 3000 RPM"));
    window.harness.state_mut().close();
    let recorded = window.read_file(3);
    assert_eq!(recorded.results.len(), 1);
    assert!(agrees_with_replay(&recorded));
}

#[test]
fn only_an_accepted_start_or_a_change_removes_the_notes() {
    let mut window = Window::with_settings("arm-note", &format!("arm_m = 0.6\n{SIXTH_GEAR}"));
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(window.arm() == "0,6" && window.notes() == 2);
    window.click("Tara");
    window.wait_for("Nie obciążaj, trwa tara");
    window.bench.get().confirms_tare = true;
    window.wait_for("Gotowy");
    assert!(window.shows(REMEMBERED));
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(window.shows(REMEMBERED));

    // This Start is not accepted.
    window.bench.get().device = Device::Stale;
    window.wait_for("Niegotowy");
    window.harness.key_press(Key::F5);
    window.wait_a_moment();
    assert!(!window.shows("Pomiar 1") && window.notes() == 2);
    window.bench.get().device = Device::Sending;
    window.wait_for("Gotowy");
    window.measure_with_any_arm(1);
    assert!(!window.shows(REMEMBERED));
    // Neither does it come back in the next session.
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(!window.shows(REMEMBERED) && window.arm() == "0,6");
}

#[test]
fn arm_that_cannot_be_read_must_be_typed_again() {
    for (number, (text, warning)) in [
        ("arm_m = 0", "Nie odczytano ramienia z poprzedniego razu"),
        ("arm_m = -0.6", "Nie odczytano ramienia z poprzedniego razu"),
        (
            "arm_m = \"0,6\"",
            "Nie odczytano ramienia z poprzedniego razu",
        ),
        ("arm_m = 0,6", "Nie odczytano ustawień z poprzedniego razu"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut window = Window::with_settings(&format!("arm-wrong-{number}"), text);
        // Only the arm prevents the Start.
        window.choose_gear(6);
        assert_eq!(window.arm(), "");
        assert!(window.shows(warning) && window.shows("Podaj ramię w metrach"));
        assert!(!window.shows(REMEMBERED));
        window.click("Połącz");
        window.wait_for("Gotowy");
        assert!(!window.can_click("Start (F5)") && !window.shows(warning));
        window.harness.key_press(Key::F5);
        window.wait_a_moment();
        assert!(!window.shows("Pomiar 1"));
        // The connection has replaced the broken file.
        window.reopen();
        assert!(!window.shows("Nie odczytano") && window.arm().is_empty());
    }
}

#[test]
fn remembered_port_is_never_replaced_by_another_one() {
    let missing = "Portu COM4 nie ma na liście. Wybierz port";
    let mut window = Window::new("port");
    // Without a remembered port only a single one is chosen.
    for (listed, chosen) in [
        (vec!["COM4", "COM7"], "Wybierz port"),
        (vec!["COM4"], "COM4"),
    ] {
        window.bench.get().listed = listed;
        window.reopen();
        assert_eq!(window.port(), chosen);
        assert!(!window.shows("nie ma na liście"));
    }
    // To be chosen is not enough, but the connection is.
    window.bench.get().listed = vec!["COM4", "COM7"];
    window.reopen();
    assert_eq!(window.port(), "Wybierz port");
    window.choose_port("COM4");
    window.bench.get().port_opens = false;
    window.click("Połącz");
    window.wait_for("Nie połączono");
    window.reopen();
    assert_eq!(window.port(), "Wybierz port");
    window.bench.get().port_opens = true;
    window.choose_port("COM4");
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.wait_for_settings("COM4");
    window.reopen();
    assert_eq!(window.port(), "COM4");

    window.bench.get().listed = vec!["COM7"];
    window.reopen();
    assert_eq!(window.port(), "Wybierz port");
    assert!(window.shows(missing) && !window.can_click("Połącz"));
    window.click("Odśwież");
    assert!(window.shows(missing));
    window.bench.get().listed = vec!["COM4", "COM7"];
    window.click("Odśwież");
    assert_eq!(window.port(), "COM4");
    assert!(!window.shows(missing));

    // The same when the port disappears later.
    window.bench.get().listed = vec!["COM7"];
    window.click("Odśwież");
    assert!(window.shows(missing));
    window.choose_port("COM7");
    assert!(!window.shows(missing) && window.can_click("Połącz"));
    // Not connected, so the next run still wants the previous one.
    window.reopen();
    assert!(window.shows(missing));
    let opened = window.bench.get().opened;
    assert_eq!(opened, 2);
}

#[test]
fn settings_that_cannot_be_saved_disturb_neither_the_measurement_nor_its_file() {
    let mut window = Window::new("settings-fail");
    // No file can replace a directory with something inside.
    fs::create_dir_all(window.directory.join("settings.toml").join("x")).unwrap();
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.type_arm("0,5");
    window.choose_gear(6);
    window.measure(1);
    window.wait_for("Nie zapisano ustawień. Następnym razem sprawdź ramię i bieg");
    window.measure(2);
    window.request_close();
    window.wait_until("closed", |window| window.closed);
    window.harness.state_mut().close();
    let recorded = window.read_file(1);
    assert_eq!(recorded.results.len(), 2);
    assert!(agrees_with_replay(&recorded));
}

#[test]
fn size_and_look_of_the_chart_come_back_without_the_zoom() {
    let mut window = Window::connected("look");
    window.measure(1);
    let show = |window: &mut Window, size: Option<[f32; 2]>, maximized| {
        let input = window.harness.input_mut();
        let root = input.viewports.entry(ViewportId::ROOT).or_default();
        root.inner_rect = size.map(|size| Rect::from_min_size(pos2(-5.0, 7.0), size.into()));
        root.maximized = Some(maximized);
        window.pass();
    };
    show(&mut window, Some([1000.0, 600.0]), false);
    show(&mut window, Some([1920.0, 1050.0]), true);
    // Minimized.
    show(&mut window, None, true);
    window.point_at_chart(0.5);
    window.turn_wheel(4.0);
    assert!(window.can_click("Całość"));
    window.harness.get_by_label("Moment").click();
    window.pass();
    window.click("Duży wykres");
    window.reopen();
    let file = SettingsFile::open(window.directory.join("settings.toml"));
    let expected = WindowSettings {
        size: [1000.0, 600.0],
        is_maximized: true,
    };
    assert_eq!(file.settings.window, Some(expected));
    assert!(window.shows("Zmniejsz") && !window.shows("RPM teraz"));
    assert!(!window.can_click("Całość"));
    let torque = window.harness.get_by_label("Moment");
    assert_eq!(torque.accesskit_node().toggled(), Some(Toggled::False));
    // Every run compares with the previous measurement at first.
    assert!(window.comparison().starts_with("Poprzedni pomiar"));
}

/// The gear, the arm and the power in the window and in the file are the same.
fn check_gear(window: &Window, file: u32, shown: &str, ratio: f64) {
    let recorded = window.read_file(file);
    assert!(agrees_with_replay(&recorded));
    let last = recorded.results.last().unwrap();
    let gear = recorded.drivetrain_of(last).unwrap();
    assert!((gear.ratio().value() - ratio).abs() < 5e-4, "{gear:?}");
    let arm = if window.shows("ramię 0,6 m") {
        0.6
    } else {
        0.5
    };
    let torque = arm * 9.80665 / ratio;
    let sample = last.samples[0];
    assert!((sample.torque - torque).abs() < 1e-4, "{sample:?}");
    let torque = format!("{torque:.2} N·m przy 3000 RPM").replace('.', ",");
    assert!(window.shows(&torque), "{torque}");
    // In the row of the measurement.
    let row = format!("{shown}, ramię {arm} m").replace("0.", "0,");
    assert!(window.shows(&row), "{row}");
}

#[test]
fn first_run_needs_a_gear_before_the_start() {
    // Also the settings of a version that knew no gear.
    for settings in ["", "arm_m = 0.6\n"] {
        let mut window = Window::with_settings(&format!("gear-{}", settings.len()), settings);
        assert_eq!(window.gear(), "Wybierz bieg");
        assert_eq!(window.notes(), usize::from(!settings.is_empty()));
        assert!(window.shows("Start wymaga biegu") && !window.shows("Nie odczytano"));
        window.click("Połącz");
        window.wait_for("Gotowy");
        if settings.is_empty() {
            window.type_arm("0,6");
        } else {
            assert_eq!(window.arm(), "0,6");
        }
        window.wait_for("3000");
        window.harness.key_press(Key::F5);
        window.wait_a_moment();
        assert!(!window.can_click("Start (F5)") && !window.shows("Pomiar 1"));
        assert!(!window.shows("Start odrzucony"));
        // RPM as usual, but no torque and no power.
        assert_eq!(window.harness.query_all_by_label("–").count(), 2);

        window.choose_gear(6);
        assert_eq!(window.gear(), "6. bieg, 14/52");
        assert!(!window.shows("Start wymaga biegu"));
        window.wait_for("0,43");
        window.measure_with_any_arm(1);
        window.click("Rozłącz");
        window.wait_for("Sesja zapisana");
        check_gear(&window, 1, "6. bieg, 14/52", 13.5756);
    }
}

#[test]
fn gear_of_the_last_accepted_start_comes_back() {
    let mut window = Window::connected("gear-back");
    window.choose_gear(5);
    window.measure_with_any_arm(1);
    window.reopen();
    assert_eq!(
        (window.gear().as_str(), window.notes()),
        ("5. bieg, 14/52", 2)
    );
    // Chosen, but no Start confirms it. The note of the arm stays.
    window.choose_gear(6);
    assert_eq!(
        (window.gear().as_str(), window.notes()),
        ("6. bieg, 14/52", 1)
    );
    window.reopen();
    assert_eq!(
        (window.gear().as_str(), window.notes()),
        ("5. bieg, 14/52", 2)
    );
    // The first Start needs no choice and uses what the window shows.
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.measure_with_any_arm(1);
    assert_eq!(window.notes(), 0);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    check_gear(&window, 2, "5. bieg, 14/52", 15.3281);
}

#[test]
fn wrong_gear_in_the_settings_must_be_chosen_again() {
    let gear = |gear: u8, engine: u8| {
        format!("drivetrain = {{ gear = {gear}, engine_teeth = {engine}, pump_teeth = 52 }}")
    };
    let only_gear = "Nie odczytano biegu z poprzedniego razu. Wybierz go";
    let both = "Nie odczytano ramienia i biegu z poprzedniego razu";
    for (number, (arm, wrong, warning)) in [
        ("0.6", gear(0, 14), only_gear),
        ("0.6", gear(7, 14), only_gear),
        ("0.6", gear(6, 4), only_gear),
        ("0", gear(7, 14), both),
    ]
    .into_iter()
    .enumerate()
    {
        let text = format!("arm_m = {arm}\n{wrong}");
        let window = Window::with_settings(&format!("gear-wrong-{number}"), &text);
        assert!(window.shows(warning), "{text}");
        assert_eq!(window.gear(), "Wybierz bieg");
        assert!(!window.can_click("Start (F5)"));
    }
}

#[test]
fn wrong_teeth_prevent_the_start_and_correct_ones_are_recorded() {
    let mut window = Window::connected("teeth");
    let explanation = "Zęby łańcucha: od 5 do 99";
    window.open_gears();
    let pump = (window.harness).get_by_role_and_label(Role::TextInput, "pompa");
    let engine = (window.harness).get_by_role_and_label(Role::TextInput, "Zęby: silnik");
    let (pump, engine) = (pump.rect(), engine.rect());
    assert!(
        (pump.width() - engine.width()).abs() < 0.5,
        "{pump:?} {engine:?}"
    );
    for wrong in ["4", "100", "14,5", ""] {
        window.type_teeth("Zęby: silnik", wrong);
        assert!(window.shows(explanation), "{wrong}");
        assert!(window.shows("Podaj liczby całkowite od 5 do 99"));
        assert!(!window.can_click("Start (F5)"), "{wrong}");
        window.harness.key_press(Key::F5);
        window.wait_a_moment();
        assert!(!window.shows("Pomiar 1"), "{wrong}");
    }
    for limit in ["5", "99"] {
        window.type_teeth("Zęby: silnik", limit);
        assert!(!window.shows(explanation) && window.can_click("Start (F5)"));
    }
    window.type_teeth("Zęby: silnik", "15");
    window.type_teeth("pompa", "50");
    assert!(window.shows("6. bieg, przełożenie 12,183"));
    // The list closes with a click outside, which finishes the change.
    window.close_gears();
    assert_eq!(window.gear(), "6. bieg, 15/50");
    // 0.5 kg·m on the pump, without any Start.
    window.wait_for("0,40");
    window.measure_with_any_arm(1);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    check_gear(&window, 1, "6. bieg, 15/50", 12.18324);
    // Escape finishes the change too.
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.wait_for("0,40");
    window.open_gears();
    window.type_teeth("Zęby: silnik", "30");
    window.harness.key_press(Key::Escape);
    window.pass();
    window.pass();
    assert_eq!(window.gear(), "6. bieg, 30/50");
    window.wait_for("0,80");
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    window.reopen();
    assert_eq!(window.gear(), "6. bieg, 15/50");
}

#[test]
fn start_uses_the_gear_chosen_just_before() {
    let mut window = Window::connected("gear-and-start");
    window.measure(1);
    window.open_gears();
    let place = window
        .harness
        .get_by_label_contains("5. bieg, przełożenie")
        .rect();
    window.harness.hover_at(place.center());
    window.harness.drag_at(place.center());
    window.pass();
    // The choice and the key come in one pass.
    window.harness.drop_at(place.center());
    window.harness.key_press(Key::F5);
    window.pass();
    window.wait_for("Pomiar 2 trwa");
    window.wait_for("0,32 N·m przy 3000 RPM");
    assert_eq!(window.gear(), "5. bieg, 14/52");
    window.stop(2);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    let recorded = window.read_file(1);
    let rejected = recorded.entries.iter().any(|entry| {
        matches!(
            entry.record,
            Record::Requested {
                rejection: Some(_),
                ..
            }
        )
    });
    assert!(!rejected);
    check_gear(&window, 1, "5. bieg, 14/52", 15.3281);
    // The finished measurement keeps its gear.
    assert!(window.shows("6. bieg, 14/52, ramię 0,5 m"));
}

#[test]
fn teeth_typed_at_the_moment_of_the_start_are_used() {
    let mut window = Window::connected("teeth-and-start");
    window.open_gears();
    window.type_teeth("Zęby: silnik", "1");
    window.type_and_start("5");
    window.wait_for("Pomiar 1 trwa");
    window.wait_for("0,39 N·m przy 3000 RPM");
    // The open list closes, because nothing can be changed now.
    window.pass();
    assert!(!window.shows("Zęby: silnik"));
    let list = (window.harness).get_by_role_and_label(Role::ComboBox, "Bieg");
    assert!(list.accesskit_node().is_disabled());
    assert_eq!(window.gear(), "6. bieg, 15/52");
    window.stop(1);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    check_gear(&window, 1, "6. bieg, 15/52", 12.67057);
}

#[test]
fn gear_chosen_without_a_connection_goes_to_the_next_session() {
    let mut window = Window::connected("gear-next");
    window.measure(1);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    window.choose_gear(5);
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.bench.get().device = Device::Stale;
    window.wait_for("Niegotowy");
    window.harness.key_press(Key::F5);
    window.wait_a_moment();
    // A Start without an effect changes nothing.
    assert_eq!(window.gear(), "5. bieg, 14/52");
    window.bench.get().device = Device::Sending;
    window.wait_for("Gotowy");
    window.measure_with_any_arm(1);
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    check_gear(&window, 2, "5. bieg, 14/52", 15.3281);
}
