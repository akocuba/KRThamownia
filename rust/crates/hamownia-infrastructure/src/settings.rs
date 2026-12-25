//! What the program remembers between its runs, in one TOML file. Nothing here
//! changes a session or its file.

use hamownia_core::{Chain, Gear, Meters};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;
use std::time::Duration;
use toml::{Table, Value};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// Of the last successful connection.
    pub port: Option<String>,
    /// Of the last accepted Start.
    pub arm: Option<Meters>,
    /// Of the last accepted Start.
    pub gear: Option<(Gear, Chain)>,
    pub window: Option<WindowSettings>,
    pub chart: ChartSettings,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindowSettings {
    /// Width and height in points, without the frame. For a maximized window
    /// they are those from before.
    pub size: [f32; 2],
    pub is_maximized: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartSettings {
    /// At least one of the two is always visible.
    pub shows_torque: bool,
    pub shows_power: bool,
    pub is_large: bool,
}

impl Default for ChartSettings {
    fn default() -> Self {
        Self {
            shows_torque: true,
            shows_power: true,
            is_large: false,
        }
    }
}

/// What was in the file, but could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// The file cannot be read or is not TOML.
    Everything,
    /// The arm length, and maybe also something else.
    Arm,
    /// The gear with its chain, and maybe also something else.
    Gear,
    ArmAndGear,
    /// Something that does not influence the results.
    Other,
}

/// The remembered settings and the file from which they come.
#[derive(Debug, Default)]
pub struct SettingsFile {
    /// Without a path nothing is remembered.
    path: Option<PathBuf>,
    pub settings: Settings,
    pub unread: Option<Unread>,
}

impl SettingsFile {
    /// Never fails. What cannot be read is replaced by the defaults, except the
    /// arm length and the gear, which have none. A missing file is only the first run.
    pub fn open(path: PathBuf) -> Self {
        let (settings, unread) = match fs::read_to_string(&path) {
            Ok(text) => read(&text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (Settings::default(), None),
            Err(_) => (Settings::default(), Some(Unread::Everything)),
        };
        Self {
            path: Some(path),
            settings,
            unread,
        }
    }

    /// Later changes are written by a thread of their own.
    pub fn start_saver(self) -> SettingsSaver {
        SettingsSaver::start(move |settings| match &self.path {
            Some(path) => save(path, settings),
            None => Ok(()),
        })
    }
}

/// Writes the settings on its own thread, so that a slow disk delays nothing else.
pub struct SettingsSaver {
    waiting: Sender<Settings>,
    failed: Arc<AtomicBool>,
    ended: Receiver<()>,
}

impl SettingsSaver {
    /// With another way of writing than the one of [`SettingsFile`].
    pub fn start(write: impl Fn(&Settings) -> io::Result<()> + Send + 'static) -> Self {
        let (waiting, received) = channel::<Settings>();
        let (end, ended) = channel();
        let failed = Arc::new(AtomicBool::new(false));
        let last_failed = Arc::clone(&failed);
        thread::spawn(move || {
            // Dropped with the thread, which ends the waiting in `finish`.
            let _end = end;
            while let Ok(next) = received.recv() {
                // Only the newest ones matter.
                let newest = received.try_iter().last().unwrap_or(next);
                last_failed.store(write(&newest).is_err(), Ordering::Relaxed);
            }
        });
        Self {
            waiting,
            failed,
            ended,
        }
    }

    /// Returns at once.
    pub fn save(&self, settings: Settings) {
        // The thread ends only after this sender.
        let _ = self.waiting.send(settings);
    }

    /// Whether the last finished writing failed.
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Waits for the last writing, but not longer than `limit`.
    pub fn finish(self, limit: Duration) {
        drop(self.waiting);
        // Both the end of the thread and the end of the time are fine.
        let _ = self.ended.recv_timeout(limit);
    }
}

fn read(text: &str) -> (Settings, Option<Unread>) {
    let Ok(table) = text.parse::<Table>() else {
        return (Settings::default(), Some(Unread::Everything));
    };
    // `Err` means a value that is there, but is wrong.
    let arm = optional(&table, "arm_m", |value| Meters::new(number(value)?).ok());
    let gear = optional(&table, "drivetrain", |value| read_gear(value.as_table()?));
    let port = optional(&table, "port", |value| {
        let port = value.as_str().filter(|port| !port.is_empty());
        port.map(str::to_owned)
    });
    let window = optional(&table, "window", |value| read_window(value.as_table()?));
    let chart = optional(&table, "chart", |value| read_chart(value.as_table()?));
    let unread = if arm.is_err() && gear.is_err() {
        Some(Unread::ArmAndGear)
    } else if arm.is_err() {
        Some(Unread::Arm)
    } else if gear.is_err() {
        Some(Unread::Gear)
    } else if port.is_err() || window.is_err() || chart.is_err() {
        Some(Unread::Other)
    } else {
        None
    };
    let settings = Settings {
        port: port.unwrap_or_default(),
        arm: arm.unwrap_or_default(),
        gear: gear.unwrap_or_default(),
        window: window.unwrap_or_default(),
        chart: chart.unwrap_or_default().unwrap_or_default(),
    };
    (settings, unread)
}

fn optional<T>(
    table: &Table,
    key: &str,
    read: impl FnOnce(&Value) -> Option<T>,
) -> Result<Option<T>, ()> {
    let Some(value) = table.get(key) else {
        return Ok(None);
    };
    read(value).map(Some).ok_or(())
}

/// A person may write 1 instead of 1.0.
fn number(value: &Value) -> Option<f64> {
    let integer = value.as_integer().map(|integer| integer as f64);
    value.as_float().or(integer)
}

fn read_gear(table: &Table) -> Option<(Gear, Chain)> {
    let number = |key| u8::try_from(table.get(key)?.as_integer()?).ok();
    let chain = Chain::new(number("engine_teeth")?, number("pump_teeth")?).ok()?;
    Some((Gear::new(number("gear")?).ok()?, chain))
}

fn read_window(table: &Table) -> Option<WindowSettings> {
    let side = |key| {
        let side = number(table.get(key)?)? as f32;
        (side.is_finite() && side > 0.0).then_some(side)
    };
    Some(WindowSettings {
        size: [side("width")?, side("height")?],
        is_maximized: table.get("maximized")?.as_bool()?,
    })
}

fn read_chart(table: &Table) -> Option<ChartSettings> {
    let switch = |key| table.get(key)?.as_bool();
    let chart = ChartSettings {
        shows_torque: switch("torque")?,
        shows_power: switch("power")?,
        is_large: switch("large")?,
    };
    (chart.shows_torque || chart.shows_power).then_some(chart)
}

fn describe(settings: &Settings) -> String {
    let mut table = Table::new();
    if let Some(port) = &settings.port {
        table.insert("port".to_owned(), port.clone().into());
    }
    if let Some(arm) = settings.arm {
        table.insert("arm_m".to_owned(), arm.value().into());
    }
    if let Some((gear, chain)) = settings.gear {
        let mut part = Table::new();
        part.insert("gear".to_owned(), i64::from(gear.number()).into());
        part.insert("engine_teeth".to_owned(), i64::from(chain.engine()).into());
        part.insert("pump_teeth".to_owned(), i64::from(chain.pump()).into());
        table.insert("drivetrain".to_owned(), part.into());
    }
    if let Some(window) = settings.window {
        let [width, height] = window.size;
        let mut part = Table::new();
        part.insert("width".to_owned(), width.into());
        part.insert("height".to_owned(), height.into());
        part.insert("maximized".to_owned(), window.is_maximized.into());
        table.insert("window".to_owned(), part.into());
    }
    let mut part = Table::new();
    part.insert("torque".to_owned(), settings.chart.shows_torque.into());
    part.insert("power".to_owned(), settings.chart.shows_power.into());
    part.insert("large".to_owned(), settings.chart.is_large.into());
    table.insert("chart".to_owned(), part.into());
    table.to_string()
}

/// The old file stays whole until the new one is ready to replace it.
fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let new = path.with_extension("toml.new");
    let mut file = File::create(&new)?;
    file.write_all(describe(settings).as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&new, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_file::SessionId;
    use std::time::Instant;

    fn remembered() -> Settings {
        Settings {
            port: Some("PRÓBNY, \"A\" \\ 'B'".to_owned()),
            arm: Some(Meters::new(0.1 + 0.2).unwrap()),
            gear: Some((Gear::new(5).unwrap(), Chain::new(15, 50).unwrap())),
            window: Some(WindowSettings {
                size: [1280.5, 720.0],
                is_maximized: true,
            }),
            chart: ChartSettings {
                shows_torque: false,
                shows_power: true,
                is_large: true,
            },
        }
    }

    /// In a new directory, which does not exist yet.
    fn new_path() -> PathBuf {
        let root = std::env::temp_dir().join(format!("hamownia-{}", SessionId::new_random()));
        root.join("Hamownia").join("settings.toml")
    }

    fn remove(path: &Path) {
        let root = path.parent().and_then(Path::parent).unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn saved_settings_come_back_exactly_and_replace_older_ones() {
        let path = new_path();
        let first = SettingsFile::open(path.clone());
        assert_eq!((first.settings, first.unread), (Settings::default(), None));
        for settings in [remembered(), Settings::default()] {
            let saver = SettingsFile::open(path.clone()).start_saver();
            saver.save(settings.clone());
            saver.finish(Duration::from_secs(10));
            let read = SettingsFile::open(path.clone());
            assert_eq!((read.settings, read.unread), (settings, None));
        }
        let files = fs::read_dir(path.parent().unwrap()).unwrap().count();
        assert_eq!(files, 1);
        remove(&path);
    }

    #[test]
    fn wrong_arm_is_never_replaced_by_another_length() {
        for arm in ["0", "0.0", "-0.6", "nan", "inf", "\"0,6\"", "true", "[0.6]"] {
            let text = format!("arm_m = {arm}\nport = \"COM4\"");
            let (settings, unread) = read(&text);
            assert_eq!((settings.arm, unread), (None, Some(Unread::Arm)), "{arm}");
            assert_eq!(settings.port.as_deref(), Some("COM4"));
        }
        let (settings, unread) = read("arm_m = 1");
        assert_eq!((settings.arm, unread), (Meters::new(1.0).ok(), None));
    }

    #[test]
    fn wrong_gear_or_chain_is_never_replaced() {
        for wrong in [
            "{ gear = 0, engine_teeth = 14, pump_teeth = 52 }",
            "{ gear = 7, engine_teeth = 14, pump_teeth = 52 }",
            "{ gear = 6.0, engine_teeth = 14, pump_teeth = 52 }",
            "{ gear = 262, engine_teeth = 14, pump_teeth = 52 }",
            "{ gear = 6, engine_teeth = 4, pump_teeth = 52 }",
            "{ gear = 6, engine_teeth = 14, pump_teeth = 100 }",
            "{ gear = 6, engine_teeth = 14 }",
            "{ gear = 6 }",
            "6",
        ] {
            let (settings, unread) = read(&format!("arm_m = 0.6\ndrivetrain = {wrong}"));
            assert_eq!((settings.gear, unread), (None, Some(Unread::Gear)));
            assert_eq!(settings.arm, Meters::new(0.6).ok(), "{wrong}");
            let (settings, unread) = read(&format!("arm_m = 0\ndrivetrain = {wrong}"));
            assert_eq!((settings.gear, unread), (None, Some(Unread::ArmAndGear)));
        }
        // Saved by a version that knew no gear.
        let (settings, unread) = read("arm_m = 0.6\nport = \"COM4\"");
        assert_eq!((settings.gear, unread), (None, None));
    }

    #[test]
    fn broken_file_gives_no_settings_at_all() {
        // Also a file cut in the middle, after a correct arm length.
        for text in ["arm_m = 0.6\nport = \"CO", "arm_m = 0,6", "\0\0\0"] {
            let expected = (Settings::default(), Some(Unread::Everything));
            assert_eq!(read(text), expected, "{text}");
        }
        let path = new_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, [0xff, 0xfe]).unwrap();
        let file = SettingsFile::open(path.clone());
        assert_eq!(file.unread, Some(Unread::Everything));
        remove(&path);
    }

    #[test]
    fn wrong_look_is_reported_and_keeps_the_rest() {
        for wrong in [
            "port = 4",
            "port = \"\"",
            "window = 1",
            "window = { width = 0, height = 720, maximized = false }",
            "window = { width = nan, height = 720, maximized = false }",
            "window = { width = 1280, height = 720 }",
            "chart = { torque = false, power = false, large = false }",
            "chart = { torque = 1, power = true, large = false }",
        ] {
            let (settings, unread) = read(&format!("arm_m = 0.6\n{wrong}"));
            let expected = Settings {
                arm: Meters::new(0.6).ok(),
                ..Settings::default()
            };
            assert_eq!((settings, unread), (expected, Some(Unread::Other)));
        }
        let (_, unread) = read("arm_m = 0\nport = 4");
        assert_eq!(unread, Some(Unread::Arm));
    }

    #[test]
    fn failed_writing_is_known_and_the_next_one_may_succeed() {
        let path = new_path();
        let root = path.parent().and_then(Path::parent).unwrap();
        fs::create_dir(root).unwrap();
        // A file where the directory should be.
        fs::write(path.parent().unwrap(), "").unwrap();
        let saver = SettingsFile::open(path.clone()).start_saver();
        assert!(!saver.has_failed());
        for fails in [true, false] {
            saver.save(remembered());
            let started = Instant::now();
            while saver.has_failed() != fails {
                assert!(started.elapsed() < Duration::from_secs(10));
                thread::sleep(Duration::from_millis(5));
            }
            if fails {
                fs::remove_file(path.parent().unwrap()).unwrap();
            }
        }
        remove(&path);
    }

    #[test]
    fn newest_of_the_waiting_settings_is_written() {
        let (release, blocked) = channel::<()>();
        let (report, written) = channel();
        let saver = SettingsSaver::start(move |settings| {
            let _ = blocked.recv();
            let _ = report.send(settings.arm.map(Meters::value));
            Ok(())
        });
        for arm in [0.5, 0.6, 0.7] {
            saver.save(Settings {
                arm: Meters::new(arm).ok(),
                ..Settings::default()
            });
        }
        drop(release);
        saver.finish(Duration::from_secs(10));
        assert_eq!(written.try_iter().last(), Some(Some(0.7)));
    }

    #[test]
    fn blocked_disk_stops_neither_the_caller_nor_the_end() {
        let (release, blocked) = channel::<()>();
        let saver = SettingsSaver::start(move |_| {
            let _ = blocked.recv();
            Ok(())
        });
        let started = Instant::now();
        for _ in 0..100 {
            saver.save(remembered());
        }
        saver.finish(Duration::from_millis(50));
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(release);
    }
}
