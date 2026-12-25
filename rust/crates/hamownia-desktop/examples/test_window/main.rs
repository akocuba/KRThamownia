//! The window of the operator with a simulated device. It never opens a real
//! port. Every port in the list shows one failure or none. The files go to
//! `rust/target/probne`, which is not in Git. With arguments it saves pictures
//! of itself, see [`shots::USAGE`].

mod faults;
mod port;
mod shots;

use faults::Fault;
use hamownia_desktop::{NewFile, Setup, create_first_free, windows_font};
use hamownia_infrastructure::session_file::SessionInfo;
use hamownia_infrastructure::settings::SettingsFile;
use port::TrialPorts;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() -> eframe::Result {
    let arguments: Vec<_> = env::args().skip(1).collect();
    if let Some((first, rest)) = arguments.split_first() {
        let done = (first == "zrzuty").then(|| shots::run(rest)).flatten();
        return done.unwrap_or_else(|| {
            eprintln!("{}\nSceny: {}", shots::USAGE, shots::SCENES);
            Ok(())
        });
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let workspace = fs::canonicalize(&manifest).unwrap_or(manifest);
    let workspace = plain_path(workspace.parent().unwrap_or(Path::new(".")));
    let files = workspace.join("target").join("probne");
    // Never those of the operator.
    let settings = SettingsFile::open(files.join("settings.toml"));
    hamownia_desktop::run(Setup {
        ports: TrialPorts,
        create_file: Box::new(move |info| create_trial_file(&files, info)),
        banner: Some("DANE PRÓBNE, nie ze stanowiska".to_owned()),
        session_ended: Box::new(move |file| {
            println!("\nKONIEC SESJI, PLIK {}", file.display());
            println!("Aby ją sprawdzić, zamknij okno, a potem skopiuj całą następną linię,");
            println!("wklej ją w tym terminalu i naciśnij Enter:\n");
            println!(
                "cargo run --locked --manifest-path \"{}\" -p hamownia-cli -- replay \"{}\"\n",
                workspace.join("Cargo.toml").display(),
                file.display()
            );
        }),
        font: windows_font(),
        settings,
    })
}

fn create_trial_file(directory: &Path, info: &SessionInfo) -> NewFile {
    let names = (1..).map(|number: u32| format!("PROBNE {number:04}.krt"));
    let file = create_first_free(directory, names, info);
    let port = info.port.as_ref().map_or("", |port| &port.name);
    Fault::of_port(port).apply_to(file)
}

/// Without the Windows prefix `\\?\`, which some programs do not accept.
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}
