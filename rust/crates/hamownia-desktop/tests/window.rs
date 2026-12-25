//! The drawn window with simulated keys and clicks, but without a real window.
#![cfg(test)]

use eframe::egui::{
    Context, Event, FontId, FullOutput, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape,
    pos2, vec2,
};
use hamownia_desktop::{App, SMALLEST_WINDOW, Setup, create_first_free, windows_font};
use hamownia_infrastructure::replay::replay_session;
use hamownia_infrastructure::serial::{DevicePort, PortDescription, PortError, Ports};
use hamownia_infrastructure::session_file::{PortInfo, Record, read_session};
use hamownia_infrastructure::settings::SettingsFile;
use std::cell::RefCell;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

/// Only ends a test that hangs. No rule depends on it.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// Sends a loaded frame every 10 ms, without a restart after the connection.
struct FastPorts {
    fails: bool,
}

struct FastPort {
    sequence: u32,
}

impl Ports for FastPorts {
    type Port = FastPort;

    fn list(&self) -> Result<Vec<PortDescription>, PortError> {
        Ok(vec![PortDescription {
            name: "TEST".to_owned(),
            usb_id: None,
        }])
    }

    fn open(&self, name: &str) -> Result<(FastPort, PortInfo), PortError> {
        if self.fails {
            return Err(PortError("zajęty".to_owned()));
        }
        let info = PortInfo {
            name: name.to_owned(),
            baud_rate: 115_200,
            dtr: true,
            usb_id: None,
        };
        Ok((FastPort { sequence: 0 }, info))
    }
}

impl Read for FastPort {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        thread::sleep(Duration::from_millis(10));
        self.sequence += 1;
        let (sequence, ms) = (self.sequence, 10 * self.sequence);
        let line = format!("RPM:3000.0;G:-1000.0;MS:{ms};SEQ:{sequence};STATE:OK\r\n");
        buffer[..line.len()].copy_from_slice(line.as_bytes());
        Ok(line.len())
    }
}

impl Write for FastPort {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl DevicePort for FastPort {
    fn is_present(&mut self) -> bool {
        true
    }
}

/// The application drawn into memory, with its files in a new directory.
struct Window {
    app: App<FastPorts>,
    context: Context,
    size: [f32; 2],
    directory: PathBuf,
    ended: Rc<RefCell<Vec<PathBuf>>>,
    texts: Vec<(String, Rect)>,
}

impl Window {
    fn new(name: &str, size: [f32; 2], fails: bool) -> Self {
        let unique = format!("hamownia-window-{name}-{}", std::process::id());
        let directory = std::env::temp_dir().join(unique);
        fs::create_dir(&directory).unwrap();
        let ended = Rc::new(RefCell::new(Vec::new()));
        let (files, reported) = (directory.clone(), Rc::clone(&ended));
        let app = App::new(Setup {
            ports: FastPorts { fails },
            create_file: Box::new(move |info| {
                let names = (1..).map(|number: u32| format!("{number}.krt"));
                create_first_free(&files, names, info)
            }),
            banner: Some("DANE PRÓBNE".to_owned()),
            session_ended: Box::new(move |file: &Path| {
                reported.borrow_mut().push(file.to_owned());
            }),
            font: windows_font(),
            settings: SettingsFile::default(),
        });
        let mut window = Self {
            app,
            context: Context::default(),
            size,
            directory,
            ended,
            texts: Vec::new(),
        };
        // The first pass only measures some of the widgets.
        window.draw(Vec::new());
        window.draw(Vec::new());
        window
    }

    fn draw(&mut self, events: Vec<Event>) {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size.into())),
            events,
            ..RawInput::default()
        };
        let mut output = self.context.run_ui(input, |ui| {
            self.app.update(ui.ctx());
            self.app.draw(ui);
        });
        // Nothing is painted, so the pictures of the letters are not needed.
        output.textures_delta.clear();
        self.texts = texts(&output);
    }

    fn shows(&self, part: &str) -> bool {
        self.texts.iter().any(|(text, _)| text.contains(part))
    }

    fn wait_for(&mut self, part: &str) {
        let started = Instant::now();
        while !self.shows(part) {
            assert!(started.elapsed() < HANG_GUARD, "{part}: {:?}", self.texts);
            thread::sleep(Duration::from_millis(5));
            self.draw(Vec::new());
        }
    }

    fn click(&mut self, label: &str) {
        let found = self.texts.iter().find(|(text, _)| text == label);
        let position = found.unwrap_or_else(|| panic!("no {label}")).1.center();
        self.click_at(position);
    }

    fn click_at(&mut self, position: Pos2) {
        self.draw(vec![Event::PointerMoved(position)]);
        for pressed in [true, false] {
            self.draw(vec![Event::PointerButton {
                pos: position,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }]);
        }
        self.draw(Vec::new());
    }

    /// The field has no text of its own at first, but it follows its label.
    fn type_arm(&mut self, arm: &str) {
        let label = self.texts.iter().find(|(text, _)| text == "Ramię [m]");
        let position = label.unwrap().1.right_center() + vec2(30.0, 0.0);
        self.click_at(position);
        self.draw(vec![Event::Text(arm.to_owned())]);
        self.draw(Vec::new());
    }

    fn choose_sixth_gear(&mut self) {
        self.click("Wybierz bieg");
        self.click("6. bieg, przełożenie 13,576");
        assert!(self.shows("6. bieg, 14/52"));
    }

    fn press(&mut self, key: Key) {
        for pressed in [true, false] {
            self.draw(vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            }]);
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.app.close();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// Visible texts with their places.
fn texts(output: &FullOutput) -> Vec<(String, Rect)> {
    fn collect(shape: &Shape, clip: Rect, found: &mut Vec<(String, Rect)>) {
        match shape {
            Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, clip, found);
                }
            }
            Shape::Text(text) => {
                let place = text.galley.rect.translate(text.pos.to_vec2());
                if clip.intersects(place) {
                    found.push((text.galley.text().to_owned(), place));
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &output.shapes {
        collect(&clipped.shape, clipped.clip_rect, &mut found);
    }
    found
}

#[test]
fn two_measurements_are_made_with_buttons_and_keys() {
    let mut window = Window::new("two", [1280.0, 720.0], false);
    assert!(window.shows("Wybierz port i kliknij Połącz"));
    assert!(window.shows("Podaj ramię w metrach, np. 0,5"));
    window.click("Połącz");
    window.wait_for("Gotowy");
    // Without the arm length neither the key nor the button starts anything.
    window.press(Key::F5);
    window.click("Start (F5)");
    thread::sleep(Duration::from_millis(100));
    window.draw(Vec::new());
    assert!(window.shows("Gotowy") && !window.shows("Pomiar 1"));
    assert!(window.shows("3000"));

    window.type_arm("0,5");
    assert!(!window.shows("Podaj ramię"));
    // Neither does the arm alone.
    window.press(Key::F5);
    window.click("Start (F5)");
    thread::sleep(Duration::from_millis(100));
    window.draw(Vec::new());
    assert!(window.shows("Gotowy") && !window.shows("Pomiar 1"));
    window.choose_sixth_gear();
    window.click("Start (F5)");
    window.wait_for("Pomiar 1 trwa");
    window.wait_for("0,36 N·m przy 3000 RPM");
    window.press(Key::F8);
    window.wait_for("Pomiar 1, zakończony");
    window.press(Key::F5);
    window.wait_for("Pomiar 2 trwa");
    window.wait_for("Pomiar 2, trwa");
    window.click("Stop (F8)");
    window.wait_for("Pomiar 2, zakończony");
    window.click("Rozłącz");
    window.wait_for("Sesja zapisana");
    assert!(window.shows("DANE PRÓBNE") && window.shows("1.krt"));

    let file = window.directory.join("1.krt");
    assert_eq!(*window.ended.borrow(), std::slice::from_ref(&file));
    let recorded = read_session(&file).unwrap();
    let replay = replay_session(&recorded);
    assert_eq!(replay.mismatches(), []);
    let replayed: Vec<_> = replay.results().map(|(_, result)| result).collect();
    assert_eq!(replayed, recorded.results);
    assert_eq!(recorded.results.len(), 2);
    for result in &recorded.results {
        assert!(window.shows(&format!("próbki: {}", result.samples.len())));
    }

    // Otherwise this could be the second click of a double one.
    for _ in 0..35 {
        window.draw(Vec::new());
    }
    // The arm length stays for the next session, which has its own file.
    window.click("Połącz");
    window.wait_for("Gotowy");
    assert!(!window.shows("Pomiar 1"));
    window.press(Key::F5);
    window.wait_for("Pomiar 1 trwa");
    // Closing the window works like Stop and Disconnect.
    window.app.close();
    let recorded = read_session(&window.directory.join("2.krt")).unwrap();
    assert_eq!(recorded.results.len(), 1);
    assert_eq!(window.ended.borrow().len(), 2);
}

/// The field gives up the focus only in the pass after the click on Start, when
/// the measurement thread may not have shown the new measurement yet.
#[test]
fn start_right_after_typing_the_arm_records_no_rejected_request() {
    for by_key in [false, true] {
        let name = if by_key { "key" } else { "mouse" };
        let mut window = Window::new(name, [1280.0, 720.0], false);
        window.click("Połącz");
        window.wait_for("Gotowy");
        window.choose_sixth_gear();
        for (number, arm) in [(1, "0,5"), (2, "5")] {
            // The second length is 0,55 or 5,05, depending on the cursor.
            window.type_arm(arm);
            if by_key {
                window.press(Key::F5);
            } else {
                window.click("Start (F5)");
            }
            window.wait_for(&format!("Pomiar {number} trwa"));
            window.press(Key::F8);
            window.wait_for(&format!("Pomiar {number}, zakończony"));
        }
        window.app.close();
        let recorded = read_session(&window.directory.join("1.krt")).unwrap();
        let requests = recorded
            .entries
            .iter()
            .filter_map(|entry| match entry.record {
                Record::Requested { request, rejection } => Some((request, rejection)),
                _ => None,
            });
        let requests: Vec<_> = requests.collect();
        assert!(
            requests.iter().all(|(_, rejection)| rejection.is_none()),
            "{name}: {requests:?}"
        );
        assert_eq!(requests.len(), 7, "{name}: {requests:?}");
    }
}

#[test]
fn failed_connection_is_explained_and_can_be_repeated() {
    let mut window = Window::new("failed", [1280.0, 720.0], true);
    for _ in 0..2 {
        window.click("Połącz");
        window.wait_for("Nie połączono: zajęty");
        assert!(window.shows("Wybierz port i kliknij Połącz"));
    }
    assert_eq!(fs::read_dir(&window.directory).unwrap().count(), 0);
}

#[test]
fn every_text_fits_in_a_small_window_and_has_its_letters() {
    check_layout("layout", [1280.0, 720.0]);
    check_layout("smallest", SMALLEST_WINDOW);
}

fn check_layout(name: &str, size: [f32; 2]) {
    let mut window = Window::new(name, size, false);
    window.click("Połącz");
    window.wait_for("Gotowy");
    window.type_arm("0,5");
    window.choose_sixth_gear();
    window.press(Key::F5);
    window.wait_for("0,36 N·m przy 3000 RPM");
    // A panel takes the size of its new contents in the next pass.
    window.draw(Vec::new());
    window.draw(Vec::new());
    let area = Rect::from_min_max(Pos2::ZERO, pos2(size[0], size[1])).expand(1.0);
    for (text, place) in &window.texts {
        assert!(area.contains_rect(*place), "{text}: {place:?}");
    }
    let shown: String = window.texts.iter().map(|(text, _)| text.as_str()).collect();
    let all = shown + "ĄĆĘŁŃÓŚŹŻąćęłńóśźż–·…";
    let has_all = window.context.fonts_mut(|fonts| {
        let font = FontId::proportional(14.0);
        all.chars()
            .filter(|letter| !letter.is_control())
            .all(|letter| fonts.has_glyph(&font, letter))
    });
    assert!(has_all, "{all}");
}
