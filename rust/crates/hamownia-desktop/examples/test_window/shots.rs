//! Pictures of the window at chosen moments, for looking at its layout. The
//! operator is simulated inside the window, so the mouse and the keyboard of
//! the computer stay free. Only the window itself is in the pictures.

use crate::faults::Fault;
use crate::port::{TrialPort, TrialPorts};
use eframe::egui::{
    ColorImage, Context, Event, IconData, Id, Key, Modifiers, MouseWheelSource, MouseWheelUnit,
    RawInput, TouchPhase, Ui, ViewportBuilder, ViewportCommand, vec2,
};
use eframe::icon_data::IconDataExt;
use hamownia_desktop::{App, SMALLEST_WINDOW, Setup, create_first_free, windows_font};
use hamownia_infrastructure::serial::{DevicePort, PortDescription, PortError, Ports};
use hamownia_infrastructure::session_file::PortInfo;
use hamownia_infrastructure::settings::SettingsFile;
use std::collections::VecDeque;
use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::thread;
use std::time::{Duration, Instant};

pub const USAGE: &str = "zrzuty KATALOG SCENA [1280x720] [skala=1.25] [czcionka-zastepcza]";

/// The left top corner of the window, for example `1920,0`. Whoever starts the
/// scene chooses a screen that nobody uses.
const POSITION: &str = "HAMOWNIA_ZRZUTY_POZYCJA";

/// Every scene saves one or more moments.
pub const SCENES: &str = "przebieg cisza odczyt awaria awaria-programu laczenie nieudane tara tara-bez-potwierdzenia \
    tara-niewyslana bez-pliku stary-program brak-danych utrata rozlaczenie skala wiele ramie \
    lista pytania zapisuje fokus porownanie lista-porownania otwarte-listy rozne-ramie \
    zblizenie poza-widokiem ukryty-moment duzy-wykres duzy-wykres-awaria \
    zapamietane brak-portu zle-ramie zle-ustawienia ustawienia-niezapisane \
    bez-biegu lista-biegow rozny-bieg wszystkie-uwagi zapamietane-bez-portu";

enum Step {
    /// Puts the focus on a button drawn by the window.
    Focus(&'static str),
    /// The same and Enter.
    Choose(&'static str),
    /// The same for a check box.
    Toggle(&'static str),
    TypeArm(&'static str),
    /// The next step opens the list of the gears.
    FocusGears,
    Press(Key),
    /// The simulated pointer, in shares of the window.
    Point(f32, f32),
    /// Lines of the wheel, up for a closer look.
    Wheel(f32),
    CloseWindow,
    Save(&'static str),
    End,
}

/// Steps with their seconds since the opening of the window.
type Plan = Vec<(f32, Step)>;

#[derive(Clone, Copy, PartialEq)]
enum Opening {
    AtOnce,
    Slow,
    Refused,
}

struct Scene {
    device: Fault,
    disk: Fault,
    opening: Opening,
    lists_all_ports: bool,
    arm: &'static str,
    /// 0 when nobody chooses it.
    gear: usize,
    /// Multiplies RPM of the simulated engine.
    speed: f64,
    connects: bool,
    /// What the program has remembered from its previous run.
    settings: &'static str,
    saves_settings: bool,
    plan: Plan,
}

struct Options {
    /// In points, so a scaled window has more pixels.
    size: [f32; 2],
    scale: f32,
    own_letters: bool,
}

/// `None` when the arguments are wrong.
pub fn run(arguments: &[String]) -> Option<eframe::Result> {
    let [directory, scene, options @ ..] = arguments else {
        return None;
    };
    let scene = choose_scene(scene)?;
    let options = read_options(options)?;
    let sessions = env::temp_dir().join(format!("hamownia-zrzuty-{}", process::id()));
    for new in [Path::new(directory), &sessions] {
        if let Err(error) = fs::create_dir_all(new) {
            eprintln!("{}: {error}", new.display());
            return None;
        }
    }
    let settings = sessions.join("settings.toml");
    if let Err(error) = fs::write(&settings, scene.settings) {
        eprintln!("{}: {error}", settings.display());
        return None;
    }
    let settings = if scene.saves_settings {
        settings
    } else {
        // No directory can be made in a file.
        settings.join("settings.toml")
    };
    let (files, disk) = (sessions.clone(), scene.disk);
    let app = App::new(Setup {
        ports: ScenePorts {
            device: scene.device,
            opening: scene.opening,
            lists_all: scene.lists_all_ports,
            speed: scene.speed,
        },
        create_file: Box::new(move |info| {
            let names = (1..).map(|number: u32| format!("PROBNE {number:04}.krt"));
            disk.apply_to(create_first_free(&files, names, info))
        }),
        banner: Some("DANE PRÓBNE, nie ze stanowiska".to_owned()),
        session_ended: Box::new(|_| {}),
        font: windows_font().filter(|_| !options.own_letters),
        settings: SettingsFile::open(settings),
    });
    let shots = Shots {
        app,
        steps: complete_plan(scene.arm, scene.gear, scene.connects, scene.plan).into(),
        opened: Instant::now(),
        directory: PathBuf::from(directory),
        name: options.name(),
        sessions,
    };
    let scale = options.scale;
    // The window must not take the keyboard from the one in use.
    let mut viewport = ViewportBuilder::default()
        .with_inner_size(options.size.map(|side| side * scale))
        .with_min_inner_size(SMALLEST_WINDOW.map(|side| side * scale))
        .with_active(false);
    if let Ok(position) = env::var(POSITION) {
        let (x, y) = position.split_once(',')?;
        viewport = viewport.with_position([x.parse().ok()?, y.parse().ok()?]);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..eframe::NativeOptions::default()
    };
    Some(eframe::run_native(
        "Hamownia KRT, zrzuty",
        options,
        Box::new(move |creation| {
            // The same number of pixels in a point as with the scaling of Windows.
            creation.egui_ctx.set_zoom_factor(scale);
            Ok(Box::new(shots))
        }),
    ))
}

fn read_options(arguments: &[String]) -> Option<Options> {
    let mut options = Options {
        size: [1600.0, 900.0],
        scale: 1.0,
        own_letters: false,
    };
    for argument in arguments {
        if argument == "czcionka-zastepcza" {
            options.own_letters = true;
        } else if let Some(scale) = argument.strip_prefix("skala=") {
            options.scale = scale.parse().ok()?;
        } else {
            let (width, height) = argument.split_once('x')?;
            options.size = [width.parse().ok()?, height.parse().ok()?];
        }
    }
    Some(options)
}

impl Options {
    fn name(&self) -> String {
        let [width, height] = self.size;
        let mut name = format!("{width}x{height}");
        if self.scale != 1.0 {
            name += &format!("-skala{}", 100.0 * self.scale);
        }
        if self.own_letters {
            name += "-zastepcza";
        }
        name
    }
}

fn complete_plan(arm: &'static str, gear: usize, connects: bool, rest: Plan) -> Plan {
    let mut plan = Vec::new();
    if connects {
        plan.push((0.8, Step::Choose("Połącz")));
        if !arm.is_empty() {
            plan.push((1.2, Step::TypeArm(arm)));
        }
        if gear > 0 {
            plan.push((1.4, Step::FocusGears));
            plan.push((1.6, Step::Press(Key::Enter)));
            plan.extend((0..gear).map(|_| (1.8, Step::Press(Key::Tab))));
            plan.push((2.6, Step::Press(Key::Enter)));
        }
    }
    let last = rest.last().map_or(0.0, |(at, _)| *at);
    plan.extend(rest);
    plan.sort_by(|(first, _), (second, _)| first.total_cmp(second));
    plan.push((last + 1.0, Step::End));
    plan
}

/// What the device and the disk do and what the operator does.
fn choose_scene(name: &str) -> Option<Scene> {
    use Step::{Choose, CloseWindow, Focus, Press, Save};
    let (start, stop) = (|| Press(Key::F5), || Press(Key::F8));
    let usual = |plan| Scene {
        device: Fault::None,
        disk: Fault::None,
        opening: Opening::AtOnce,
        lists_all_ports: false,
        arm: "0,5",
        gear: 6,
        speed: 1.0,
        connects: true,
        settings: "",
        saves_settings: true,
        plan,
    };
    let failing = |fault, plan| Scene {
        device: fault,
        disk: fault,
        ..usual(plan)
    };
    // The failure of the device comes in the second run.
    let second_run = |rest: Plan| {
        let mut plan = vec![(5.3, start()), (19.0, stop()), (24.0, start())];
        plan.extend(rest);
        plan
    };
    let scene = match name {
        "przebieg" => usual(vec![
            (0.5, Save("przed-polaczeniem")),
            (5.0, Save("gotowy")),
            (5.3, start()),
            (15.5, Save("pomiar-trwa")),
            (19.0, stop()),
            (21.0, Save("po-pomiarze")),
        ]),
        "cisza" => failing(
            Fault::Silence,
            second_run(vec![
                (35.0, Save("cisza-w-pomiarze")),
                (39.0, Save("po-ciszy")),
            ]),
        ),
        "odczyt" => failing(
            Fault::StaleLoad,
            second_run(vec![
                (33.5, Save("brak-odczytu-w-pomiarze")),
                (34.0, stop()),
                (35.0, Save("niegotowy-brak-odczytu")),
            ]),
        ),
        "awaria-programu" => failing(
            Fault::ProgramError,
            second_run(vec![
                (33.0, Save("awaria-programu")),
                (33.5, Choose("Połącz")),
                (34.5, Save("pytanie-po-awarii-programu")),
            ]),
        ),
        // The longest state of the device together with the failure of the disk.
        "awaria" => Scene {
            disk: Fault::FailedStorage,
            ..failing(
                Fault::Restart,
                second_run(vec![(34.0, Save("restart-i-blad-zapisu"))]),
            )
        },
        "laczenie" => Scene {
            opening: Opening::Slow,
            ..usual(vec![(1.8, Save("laczenie"))])
        },
        "nieudane" => Scene {
            opening: Opening::Refused,
            ..usual(vec![(2.0, Save("nieudane-polaczenie"))])
        },
        "tara" => usual(vec![
            (3.0, Save("tara-po-polaczeniu")),
            (5.5, Choose("Tara")),
            (6.5, Save("tara-w-toku")),
        ]),
        "tara-bez-potwierdzenia" => failing(
            Fault::UnconfirmedTare,
            vec![
                (5.5, Choose("Tara")),
                (11.5, Save("tara-bez-potwierdzenia")),
            ],
        ),
        "tara-niewyslana" => failing(
            Fault::FailedTare,
            vec![(5.5, Choose("Tara")), (6.8, Save("tara-niewyslana"))],
        ),
        "bez-pliku" => failing(
            Fault::NoFile,
            vec![(5.3, start()), (14.0, Save("bez-zapisu"))],
        ),
        "stary-program" => failing(Fault::OldFirmware, vec![(4.0, Save("stary-program"))]),
        "brak-danych" => failing(
            Fault::NoData,
            vec![(3.0, Save("czekam-na-dane")), (14.0, Save("brak-danych"))],
        ),
        "utrata" => failing(
            Fault::LostPort,
            second_run(vec![(34.0, Save("utrata-portu"))]),
        ),
        "rozlaczenie" => usual(vec![
            (5.3, start()),
            (12.0, stop()),
            (13.0, Choose("Rozłącz")),
            (14.5, Save("po-rozlaczeniu")),
        ]),
        "skala" => Scene {
            arm: "1,2",
            speed: 1.6,
            ..usual(vec![(5.3, start()), (16.5, Save("przekroczona-skala"))])
        },
        "wiele" => {
            let mut plan = Vec::new();
            for number in 0..5_u8 {
                let at = 7.0 + 2.0 * f32::from(number);
                plan.extend([(at, start()), (at + 1.5, stop())]);
            }
            plan.push((17.5, Save("wiele-pomiarow")));
            usual(plan)
        }
        "ramie" => Scene {
            arm: "0,5 cm",
            ..usual(vec![(5.5, Save("bledne-ramie"))])
        },
        "lista" => Scene {
            lists_all_ports: true,
            connects: false,
            ..usual(vec![
                (0.8, Press(Key::Tab)),
                (1.2, Press(Key::Enter)),
                (2.0, Save("lista-portow")),
            ])
        },
        "pytania" => failing(
            Fault::FailedStorage,
            vec![
                (5.3, start()),
                (15.0, stop()),
                (15.5, Choose("Rozłącz")),
                (17.0, Choose("Połącz")),
                (18.0, Save("pytanie-przy-polaczeniu")),
                (18.5, Choose("Anuluj")),
                (19.5, CloseWindow),
                (20.5, Save("pytanie-przy-zamykaniu")),
            ],
        ),
        "zapisuje" => failing(
            Fault::SlowStorage,
            vec![
                (5.3, start()),
                (10.0, CloseWindow),
                (11.5, Save("zapisuje")),
                (16.0, Save("zapisuje-dlugo")),
            ],
        ),
        "fokus" => usual(vec![
            (5.0, Focus("Tara")),
            (5.5, Save("fokus-tara")),
            (5.6, Focus("Start (F5)")),
            (6.1, Save("fokus-start")),
            (6.3, start()),
            (6.8, Focus("Stop (F8)")),
            (7.3, Save("fokus-stop")),
        ]),
        "porownanie" => usual(second_run(vec![
            (31.0, Save("porownanie-w-pomiarze")),
            (38.0, stop()),
            (39.0, Save("porownanie-po-pomiarze")),
        ])),
        // The list follows Start, because Stop is not possible then.
        "lista-porownania" => usual(vec![
            (5.3, start()),
            (9.0, stop()),
            (10.0, start()),
            (13.0, stop()),
            (13.5, Focus("Start (F5)")),
            (14.0, Press(Key::Tab)),
            (14.5, Press(Key::Enter)),
            (15.5, Save("lista-porownania")),
        ]),
        // Both pictures of a list have to show it in the same size.
        "otwarte-listy" => usual(vec![
            (5.0, Step::FocusGears),
            (5.5, Press(Key::Enter)),
            (6.5, Save("biegi-na-poczatku")),
            (22.5, Save("biegi-po-16-s")),
            (23.0, Press(Key::Escape)),
            (23.5, Focus("Start (F5)")),
            (24.0, Press(Key::Tab)),
            (24.5, Press(Key::Enter)),
            (25.5, Save("porownanie-na-poczatku")),
            (41.5, Save("porownanie-po-16-s")),
        ]),
        // The new digits come after the old ones or before them.
        "rozne-ramie" => usual(vec![
            (5.3, start()),
            (12.0, stop()),
            (12.5, Step::TypeArm("5")),
            (13.5, start()),
            (18.0, Save("rozne-ramie")),
        ]),
        "zblizenie" => usual(second_run(vec![
            (30.0, Step::Point(0.62, 0.5)),
            (31.0, Save("kursor")),
            (31.2, Step::Wheel(4.0)),
            (32.2, Save("zblizenie-i-kursor")),
        ])),
        // The next run begins below the range chosen after the first one.
        "poza-widokiem" => usual(second_run(vec![
            (20.0, Step::Point(0.65, 0.5)),
            (20.5, Step::Wheel(8.0)),
            (22.0, Step::Point(0.5, 0.95)),
            (27.0, Save("pomiar-poza-widokiem")),
        ])),
        "ukryty-moment" => usual(second_run(vec![
            (29.0, Step::Toggle("Moment")),
            (31.0, Save("ukryty-moment")),
        ])),
        "duzy-wykres" => usual(second_run(vec![
            (29.0, Choose("Duży wykres")),
            (31.0, Save("duzy-wykres")),
            (32.0, Step::Point(0.45, 0.5)),
            (33.0, Save("duzy-wykres-kursor")),
        ])),
        "duzy-wykres-awaria" => Scene {
            disk: Fault::FailedStorage,
            ..failing(
                Fault::StaleLoad,
                second_run(vec![
                    (29.0, Choose("Duży wykres")),
                    (33.5, Save("duzy-wykres-awaria")),
                ]),
            )
        },
        "zapamietane" => Scene {
            arm: "",
            gear: 0,
            settings: "arm_m = 0.525\nport = \"PRÓBNY\"\n\
                drivetrain = { gear = 6, engine_teeth = 14, pump_teeth = 52 }",
            ..usual(vec![
                (0.5, Save("zapamietane-po-uruchomieniu")),
                (5.0, Save("zapamietane-gotowy")),
                (5.3, start()),
                (12.0, Save("zapamietane-w-pomiarze")),
                (13.0, stop()),
            ])
        },
        "brak-portu" => Scene {
            lists_all_ports: true,
            connects: false,
            settings: "arm_m = 0.6\nport = \"COM4\"",
            ..usual(vec![(1.0, Save("brak-portu"))])
        },
        // The settings of a version that knew no gear.
        "bez-biegu" => Scene {
            arm: "",
            gear: 0,
            settings: "arm_m = 0.6\nport = \"PRÓBNY\"",
            ..usual(vec![(5.0, Save("bez-biegu"))])
        },
        "lista-biegow" => usual(vec![
            (5.0, Step::FocusGears),
            (5.5, Press(Key::Enter)),
            (6.5, Save("lista-biegow")),
        ]),
        "rozny-bieg" => usual(vec![
            (5.3, start()),
            (14.0, stop()),
            (14.5, Step::FocusGears),
            (15.0, Press(Key::Enter)),
            (15.2, Press(Key::Tab)),
            (15.4, Press(Key::Tab)),
            (15.6, Press(Key::Tab)),
            (15.8, Press(Key::Tab)),
            (16.0, Press(Key::Tab)),
            (16.4, Press(Key::Enter)),
            (17.5, start()),
            (26.0, Save("rozny-bieg")),
        ]),
        // Every note of the bottom row at once.
        "wszystkie-uwagi" => Scene {
            lists_all_ports: true,
            connects: false,
            settings: "arm_m = 0\nport = \"COM4\"\n\
                drivetrain = { gear = 7, engine_teeth = 14, pump_teeth = 52 }",
            ..usual(vec![(1.0, Save("wszystkie-uwagi"))])
        },
        "zapamietane-bez-portu" => Scene {
            lists_all_ports: true,
            connects: false,
            settings: "arm_m = 0.525\nport = \"COM4\"\n\
                drivetrain = { gear = 6, engine_teeth = 14, pump_teeth = 52 }",
            ..usual(vec![(1.0, Save("zapamietane-bez-portu"))])
        },
        "zle-ramie" => Scene {
            connects: false,
            settings: "arm_m = 0\nport = \"PRÓBNY\"",
            ..usual(vec![(1.0, Save("zle-ramie"))])
        },
        "zle-ustawienia" => Scene {
            connects: false,
            settings: "arm_m = 0,6",
            ..usual(vec![(1.0, Save("zle-ustawienia"))])
        },
        "ustawienia-niezapisane" => Scene {
            saves_settings: false,
            ..usual(vec![
                (5.3, start()),
                (12.0, Save("ustawienia-niezapisane")),
                (13.0, stop()),
            ])
        },
        _ => return None,
    };
    Some(scene)
}

struct ScenePorts {
    device: Fault,
    opening: Opening,
    lists_all: bool,
    speed: f64,
}

impl Ports for ScenePorts {
    type Port = ScenePort;

    /// The window chooses the only port on its own.
    fn list(&self) -> Result<Vec<PortDescription>, PortError> {
        if self.lists_all {
            return TrialPorts.list();
        }
        Ok(vec![PortDescription {
            name: self.device.port_name(),
            usb_id: None,
        }])
    }

    fn open(&self, name: &str) -> Result<(ScenePort, PortInfo), PortError> {
        match self.opening {
            Opening::AtOnce => {}
            Opening::Slow => thread::sleep(Duration::from_secs(3)),
            Opening::Refused => {
                let reason = "urządzenie jest zajęte albo zostało odłączone, odmowa dostępu";
                return Err(PortError(reason.to_owned()));
            }
        }
        let (port, info) = TrialPorts.open(name)?;
        let speed = self.speed;
        Ok((ScenePort { port, speed }, info))
    }
}

struct ScenePort {
    port: TrialPort,
    speed: f64,
}

impl Read for ScenePort {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.port.read(buffer)?;
        // The simulated port gives one whole line at a time.
        let faster = std::str::from_utf8(&buffer[..count]).ok().and_then(|line| {
            let (rpm, rest) = line.strip_prefix("RPM:")?.split_once(';')?;
            let rpm = self.speed * rpm.parse::<f64>().ok()?;
            Some(format!("RPM:{rpm:.1};{rest}"))
        });
        match faster {
            Some(line) if line.len() <= buffer.len() => {
                buffer[..line.len()].copy_from_slice(line.as_bytes());
                Ok(line.len())
            }
            _ => Ok(count),
        }
    }
}

impl Write for ScenePort {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.port.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.port.flush()
    }
}

impl DevicePort for ScenePort {
    fn is_present(&mut self) -> bool {
        self.port.is_present()
    }
}

struct Shots {
    app: App<ScenePorts>,
    steps: VecDeque<(f32, Step)>,
    opened: Instant,
    directory: PathBuf,
    name: String,
    sessions: PathBuf,
}

impl eframe::App for Shots {
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut RawInput) {
        // The real pointer may be anywhere.
        input.events.clear();
        // The focus is drawn only in an active window.
        input.focused = true;
        let now = self.opened.elapsed().as_secs_f32();
        // A minimized window has no picture, so the scene waits for its return.
        let minimized = input.viewport().minimized == Some(true);
        let due = !minimized && self.steps.front().is_some_and(|(at, _)| *at <= now);
        let Some((_, step)) = self.steps.pop_front_if(|_| due) else {
            return;
        };
        match step {
            Step::Focus(label) => focus(ctx, label),
            Step::Choose(label) => {
                focus(ctx, label);
                input.events.extend(press(Key::Enter));
            }
            Step::Toggle(label) => {
                let mark = Id::unique(("check box", label));
                ctx.memory_mut(|memory| memory.request_focus(mark));
                input.events.extend(press(Key::Enter));
            }
            Step::TypeArm(arm) => {
                ctx.memory_mut(|memory| memory.request_focus(Id::unique("arm")));
                input.events.push(Event::Text(arm.to_owned()));
                input.events.extend(press(Key::Enter));
            }
            Step::FocusGears => {
                ctx.memory_mut(|memory| memory.request_focus(Id::unique("arm")));
                input.events.extend(press(Key::Tab));
            }
            Step::CloseWindow => ctx.send_viewport_cmd(ViewportCommand::Close),
            Step::Press(key) => input.events.extend(press(key)),
            Step::Point(x, y) => {
                let window = ctx.content_rect();
                let at = window.min + vec2(x, y) * window.size();
                input.events.push(Event::PointerMoved(at));
            }
            Step::Wheel(lines) => input.events.push(Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, lines),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Wheel,
                modifiers: Modifiers::NONE,
            }),
            Step::Save(moment) => {
                let file = format!("{moment}-{}.png", self.name);
                let file = self.directory.join(file);
                ctx.request_screenshot(move |image| save(&file, &image));
            }
            Step::End => {
                self.app.close();
                let _ = fs::remove_dir_all(&self.sessions);
                process::exit(0);
            }
        }
    }

    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.app.update(ctx);
        ctx.request_repaint_after(Duration::from_millis(50));
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.app.draw(ui);
    }
}

fn focus(ctx: &Context, label: &str) {
    ctx.memory_mut(|memory| memory.request_focus(Id::unique(("button", label))));
}

fn press(key: Key) -> [Event; 2] {
    [true, false].map(|pressed| Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    })
}

fn save(file: &Path, image: &ColorImage) {
    let [width, height] = image.resolution().map(|side| side as u32);
    let picture = IconData {
        rgba: image.as_raw().to_vec(),
        width,
        height,
    };
    let saved = (picture.to_png_bytes())
        .and_then(|bytes| fs::write(file, bytes).map_err(|error| error.to_string()));
    match saved {
        Ok(()) => println!("{}", file.display()),
        Err(error) => eprintln!("{}: {error}", file.display()),
    }
}
