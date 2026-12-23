//! Pictures of the window at chosen moments, for looking at its layout. The
//! operator is simulated inside the window, so the mouse and the keyboard of
//! the computer stay free. Only the window itself is in the pictures.

use crate::faults::Fault;
use crate::port::{TrialPort, TrialPorts};
use eframe::egui::{
    ColorImage, Context, Event, IconData, Id, Key, Modifiers, RawInput, Ui, ViewportBuilder,
};
use eframe::icon_data::IconDataExt;
use hamownia_desktop::{App, Setup, create_first_free, windows_font};
use hamownia_infrastructure::serial::{PortDescription, PortError, Ports};
use hamownia_infrastructure::session_file::PortInfo;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::{Duration, Instant};

pub const USAGE: &str = "zrzuty KATALOG przebieg|cisza|awaria [maly] [czcionka-zastepcza]";

enum Step {
    Connect,
    TypeArm,
    Press(Key),
    Save(&'static str),
    End,
}

/// Steps with their seconds since the opening of the window.
type Plan = Vec<(f32, Step)>;

/// `None` when the arguments are wrong.
pub fn run(arguments: &[String]) -> Option<eframe::Result> {
    let [directory, plan, options @ ..] = arguments else {
        return None;
    };
    let (port, disk, plan) = choose_plan(plan)?;
    let has = |name: &str| options.iter().any(|option| option == name);
    let size = if has("maly") {
        [1280.0, 720.0]
    } else {
        [1600.0, 900.0]
    };
    let own_letters = has("czcionka-zastepcza");
    let name = format!(
        "{}x{}{}",
        size[0],
        size[1],
        if own_letters { "-zastepcza" } else { "" }
    );
    let sessions = std::env::temp_dir().join(format!("hamownia-zrzuty-{}", process::id()));
    for new in [Path::new(directory), &sessions] {
        if let Err(error) = fs::create_dir_all(new) {
            eprintln!("{}: {error}", new.display());
            return None;
        }
    }
    let files = sessions.clone();
    let app = App::new(Setup {
        ports: OnePort(port),
        create_file: Box::new(move |info| {
            let names = (1..).map(|number: u32| format!("PROBNE {number:04}.krt"));
            disk.apply_to(create_first_free(&files, names, info))
        }),
        banner: Some("DANE PRÓBNE, nie ze stanowiska".to_owned()),
        session_ended: Box::new(|_| {}),
        font: windows_font().filter(|_| !own_letters),
    });
    let shots = Shots {
        app,
        steps: plan.into(),
        opened: Instant::now(),
        directory: PathBuf::from(directory),
        name,
        sessions,
    };
    let options = eframe::NativeOptions {
        // The window must not take the keyboard from the one in use.
        viewport: ViewportBuilder::default()
            .with_inner_size(size)
            .with_active(false),
        ..eframe::NativeOptions::default()
    };
    Some(eframe::run_native(
        "Hamownia KRT, zrzuty",
        options,
        Box::new(|_| Ok(Box::new(shots))),
    ))
}

/// The failure of the device, of the disk and what the operator does.
fn choose_plan(name: &str) -> Option<(Fault, Fault, Plan)> {
    use Step::{Connect, End, Press, Save, TypeArm};
    let mut plan = vec![
        (0.5, Save("przed-polaczeniem")),
        (0.8, Connect),
        (1.2, TypeArm),
    ];
    let (port, disk, rest) = match name {
        "przebieg" => (
            Fault::None,
            Fault::None,
            vec![
                (5.0, Save("gotowy")),
                (5.3, Press(Key::F5)),
                (15.5, Save("pomiar-trwa")),
                (19.0, Press(Key::F8)),
                (21.0, Save("po-pomiarze")),
            ],
        ),
        "cisza" => (
            Fault::Silence,
            Fault::None,
            vec![
                (5.3, Press(Key::F5)),
                (19.0, Press(Key::F8)),
                (24.0, Press(Key::F5)),
                (35.0, Save("cisza-w-pomiarze")),
                (39.0, Save("po-ciszy")),
            ],
        ),
        // The longest state of the device together with the failure of the disk.
        "awaria" => (
            Fault::Restart,
            Fault::FailedStorage,
            vec![
                (5.3, Press(Key::F5)),
                (19.0, Press(Key::F8)),
                (24.0, Press(Key::F5)),
                (34.0, Save("restart-i-blad-zapisu")),
            ],
        ),
        _ => return None,
    };
    let last = rest.last().map_or(0.0, |(at, _)| *at);
    plan.extend(rest);
    plan.push((last + 1.0, End));
    Some((port, disk, plan))
}

/// The window chooses the only port on its own.
struct OnePort(Fault);

impl Ports for OnePort {
    type Port = TrialPort;

    fn list(&self) -> Result<Vec<PortDescription>, PortError> {
        Ok(vec![PortDescription {
            name: self.0.port_name(),
            usb_id: None,
        }])
    }

    fn open(&self, name: &str) -> Result<(TrialPort, PortInfo), PortError> {
        TrialPorts.open(name)
    }
}

struct Shots {
    app: App<OnePort>,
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
        let now = self.opened.elapsed().as_secs_f32();
        let due = self.steps.front().is_some_and(|(at, _)| *at <= now);
        let Some((_, step)) = self.steps.pop_front_if(|_| due) else {
            return;
        };
        match step {
            Step::Connect => {
                let button = Id::unique(("button", "Połącz"));
                ctx.memory_mut(|memory| memory.request_focus(button));
                input.events.extend(press(Key::Enter));
            }
            Step::TypeArm => {
                ctx.memory_mut(|memory| memory.request_focus(Id::unique("arm")));
                input.events.push(Event::Text("0,5".to_owned()));
                input.events.extend(press(Key::Enter));
            }
            Step::Press(key) => input.events.extend(press(key)),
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
