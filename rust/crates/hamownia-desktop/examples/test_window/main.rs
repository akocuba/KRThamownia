//! The window of the operator with a simulated device. It never opens a real
//! port. The files go to `rust/target/probne`, which is not in Git.

mod port;

use hamownia_desktop::Setup;
use port::TrialPorts;
use std::fs;
use std::path::{Path, PathBuf};

fn main() -> eframe::Result {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let workspace = fs::canonicalize(&manifest).unwrap_or(manifest);
    let workspace = plain_path(workspace.parent().unwrap_or(Path::new(".")));
    let files = workspace.join("target").join("probne");
    if let Err(error) = fs::create_dir_all(&files) {
        eprintln!("Nie można utworzyć katalogu {}: {error}", files.display());
    }
    hamownia_desktop::run(Setup {
        ports: TrialPorts,
        next_file: Box::new(move || next_file(&files)),
        banner: Some(" DANE PRÓBNE, nie ze stanowiska ".to_owned()),
        session_ended: Box::new(move |file| {
            println!("\nSESJA ZAPISANA W PLIKU {}", file.display());
            println!("Aby ją sprawdzić, zamknij okno, a potem skopiuj całą następną linię,");
            println!("wklej ją w tym terminalu i naciśnij Enter:\n");
            println!(
                "cargo run --locked --manifest-path \"{}\" -p hamownia-cli -- replay \"{}\"\n",
                workspace.join("Cargo.toml").display(),
                file.display()
            );
        }),
    })
}

/// The first free name. Existing files are never replaced.
fn next_file(directory: &Path) -> PathBuf {
    let names = (1..).map(|number| directory.join(format!("PROBNE {number:04}.krt")));
    let mut free = names.skip_while(|path| path.exists());
    free.next().unwrap_or_else(|| directory.join("PROBNE.krt"))
}

/// Without the Windows prefix `\\?\`, which some programs do not accept.
fn plain_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}
