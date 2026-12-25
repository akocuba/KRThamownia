"""Build the folder for the visit at the stand. It needs no installation there.

    python tools/build_visit_folder.py --board-copy FLASH.hex [--output DIRECTORY]

Uses only tools installed on this Windows computer: Cargo, PyInstaller, the
Arduino IDE with arduino:avr and the HX711 library. Downloads nothing and opens
no port. Refuses uncommitted changes and an existing output directory.
"""

import argparse
import contextlib
import hashlib
import importlib.metadata
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
SOURCES = ROOT / "tools" / "visit"
SAMPLE = ROOT / "rust/crates/hamownia-infrastructure/tests/files/schema-1.krt"
# Read from the board during the first visit. Not in the repository, its author is unknown.
BOARD_COPY_SHA256 = "4510263bbd8587eb8724249e6b6b519588f9e5bb58547d264f7de3dd9bf7ac6b"
ARDUINO_CLI = Path(r"C:\Program Files\Arduino IDE\resources\app\lib\backend\resources\arduino-cli.exe")
AVR_VERSION = "1.8.8"
AVRDUDE_VERSION = "8.0.0-arduino1"
HX711_VERSION = "0.7.5"
LGPL = Path(r"C:\Program Files\Git\usr\share\licenses\gcc-libs\COPYING.LIB")
# The largest boot section of ATmega328P begins here.
BOOT_SECTION = 0x7000
# Libraries of the compiler, absent from a clean Windows.
MISSING_ON_WINDOWS = re.compile(r"(vcruntime|msvcp|msvcr\d|concrt|libgcc|libstdc|libwinpthread)", re.I)


class Refused(Exception):
    pass


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--board-copy", type=Path, required=True)
    parser.add_argument("--output", type=Path, default=ROOT / "dist" / "wizyta-2")
    arguments = parser.parse_args()
    try:
        build(arguments.board_copy, arguments.output)
    except (Refused, OSError, subprocess.CalledProcessError) as error:
        print(f"Folder nie powstał: {error}", file=sys.stderr)
        return 1
    print(f"Gotowe: {arguments.output}")
    return 0


def build(board_copy, output):
    if output.exists():
        raise Refused(f"{output} już istnieje")
    if run("git", "status", "--porcelain", cwd=ROOT):
        raise Refused("repozytorium ma niezatwierdzone zmiany")
    if hashlib.sha256(board_copy.read_bytes()).hexdigest() != BOARD_COPY_SHA256:
        raise Refused(f"{board_copy} nie jest kopią pamięci płytki z 24.12.2026")
    # A failed build leaves no folder that looks ready.
    with tempfile.TemporaryDirectory(prefix="hamownia-wizyta-", ignore_cleanup_errors=True) as temporary:
        work = Path(temporary)
        folder = work / "folder"
        shutil.copytree(SOURCES, folder)
        (folder / "nagrania").mkdir()
        shutil.copy2(SAMPLE, folder / "wzorzec.krt")
        licenses = folder / "LICENCJE"
        licenses.mkdir()
        versions = [f"commit {run('git', 'rev-parse', 'HEAD', cwd=ROOT)}"]
        versions += add_cli(folder, licenses)
        versions += add_python_application(folder, licenses, work)
        versions += add_avrdude(folder, licenses)
        versions += add_firmware(folder, licenses, work)
        versions += add_board_copy(folder, board_copy)
        for program in folder.glob("*.exe"):
            check_libraries(program)
        write_text(folder / "WERSJE.txt", versions)
        write_sums(folder)
        # The window of hamownia.exe is checked by hand.
        subprocess.run(["cmd", "/c", str(folder / "sprawdz-folder.cmd"), "-BezOkna"],
                       check=True, stdin=subprocess.DEVNULL)
        output.parent.mkdir(parents=True, exist_ok=True)
        # An interrupted copy must not look ready either.
        partial = output.with_name(output.name + ".partial")
        shutil.rmtree(partial, ignore_errors=True)
        shutil.copytree(folder, partial)
        partial.rename(output)


def add_cli(folder, licenses):
    rust = ROOT / "rust"
    subprocess.run(["cargo", "build", "--release", "--locked", "-p", "hamownia-cli"], cwd=rust, check=True)
    metadata = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", cwd=rust))
    shutil.copy2(Path(metadata["target_directory"]) / "release" / "hamownia-cli.exe", folder)
    version = run(str(folder / "hamownia-cli.exe"), "--version")
    if "zmianami" in version or not version.endswith("profil release"):
        raise Refused(f"nieoczekiwana kompilacja: {version}")
    tree = run("cargo", "tree", "--locked", "-p", "hamownia-cli", "-e", "normal", "--prefix", "none",
               "--format", "{p}", "--target", "x86_64-pc-windows-msvc", cwd=rust)
    used = {tuple(line.split()[:2]) for line in tree.splitlines()}
    listed = []
    for package in metadata["packages"]:
        if (package["name"], "v" + package["version"]) not in used or not package["source"]:
            continue
        name = f"{package['name']}-{package['version']}"
        directory = Path(package["manifest_path"]).parent
        copy_licenses(directory, licenses / "hamownia-cli" / name)
        listed.append(f"{name}: {package['license']}, źródła: https://crates.io/crates/{package['name']}/{package['version']}")
    listed.append("SQLite: domena publiczna, https://sqlite.org/copyright.html")
    write_text(licenses / "hamownia-cli" / "WYKAZ.txt", sorted(listed))
    return [version]


def add_python_application(folder, licenses, work):
    subprocess.run(
        [sys.executable, "-m", "PyInstaller", "--noconfirm", "--log-level", "WARN",
         "--distpath", str(folder), "--workpath", str(work / "pyinstaller"), str(ROOT / "hamownia.spec")],
        cwd=ROOT, check=True,
    )
    target = licenses / "hamownia"
    target.mkdir()
    shutil.copy2(Path(sys.base_prefix) / "LICENSE.txt", target / "Python-LICENSE.txt")
    versions = [f"hamownia.exe: Python {sys.version.split()[0]}"]
    for name in sorted(find_requirements({"pyserial", "matplotlib", "pyinstaller"})):
        distribution = importlib.metadata.distribution(name)
        versions.append(f"  {name} {distribution.version}")
        (target / name).mkdir()
        files = [file for file in distribution.files or []
                 if re.match(r"(licen[cs]e|copying|notice)", file.name, re.I) and file.suffix != ".py"]
        for file in files:
            shutil.copy2(file.locate(), target / name)
        if not files:
            metadata = distribution.metadata
            write_text(target / name / "BRAK-TEKSTU.txt", [
                "Pakiet nie zawiera tekstu licencji.",
                f"Deklarowana licencja: {metadata['License']}, strona: {metadata['Home-page']}",
            ])
    return versions


def find_requirements(names):
    found = set()
    while names:
        name = names.pop()
        try:
            requirements = importlib.metadata.requires(name) or []
        except importlib.metadata.PackageNotFoundError:
            continue  # Needed only on another system.
        found.add(name)
        required = {re.match(r"[\w.-]+", item)[0].lower() for item in requirements if "extra ==" not in item}
        names |= required - found
    return found


def add_avrdude(folder, licenses):
    tool = arduino_packages() / "tools" / "avrdude" / AVRDUDE_VERSION
    shutil.copy2(tool / "bin" / "avrdude.exe", folder)
    shutil.copy2(tool / "etc" / "avrdude.conf", folder)
    target = licenses / "avrdude"
    target.mkdir()
    shutil.copy2(tool / "LICENSE.txt", target)
    write_text(target / "ZRODLA.txt", [
        f"avrdude {AVRDUDE_VERSION}, GPL-2.0, kompilacja z pakietu Arduino.",
        "Kod źródłowy: https://github.com/avrdudes/avrdude/tree/v8.0",
        "Skrypty budowania: https://github.com/arduino/avrdude-packing",
    ])
    return [f"avrdude {AVRDUDE_VERSION}"]


def add_board_copy(folder, board_copy):
    """Add the program that the board had, without its bootloader."""
    # The whole memory only serves for a comparison. Kept apart from the files to write.
    directory = folder / "kopia-24-12"
    directory.mkdir()
    shutil.copy2(board_copy, directory / "stary-1.hex")
    program = folder / "stary-program.hex"
    subprocess.run(["cmd", "/c", str(folder / "przygotuj-przywracanie.cmd"),
                    "-Odczyt", str(directory / "stary-1.hex"), "-Wynik", str(program)],
                   check=True, stdin=subprocess.DEVNULL)
    check_boot_section(program)
    return [f"program płytki sprzed zmiany: kopia pamięci SHA-256 {BOARD_COPY_SHA256}"]


def add_firmware(folder, licenses, work):
    library = Path.home() / "Documents" / "Arduino" / "libraries" / "HX711_Arduino_Library"
    if f"version={HX711_VERSION}" not in (library / "library.properties").read_text(encoding="utf-8").split():
        raise Refused(f"biblioteka HX711 ma inną wersję niż {HX711_VERSION}")
    # No installed library, exactly like on a laptop with a new Arduino IDE.
    no_libraries = work / "arduino"
    no_libraries.mkdir()
    name = "nowy-szkic"
    # Arduino requires a directory named like the sketch. With the library
    # inside, the IDE needs nothing else than the support for the board.
    sketch = folder / "szkice-arduino" / name
    sketch.mkdir(parents=True)
    shutil.copy2(ROOT / "hamownia_arduino_gotowy" / "hamownia_arduino_gotowy.ino", sketch / f"{name}.ino")
    for file in ("HX711.cpp", "HX711.h"):
        shutil.copy2(library / "src" / file, sketch)
    shutil.copy2(library / "LICENSE", sketch / "HX711-LICENSE.txt")
    built = work / "firmware"
    # Exact versions, so that the memory of the board can be compared later.
    report = run(str(ARDUINO_CLI), "compile", "--fqbn", "arduino:avr:uno", "--json",
                 "--output-dir", str(built), str(sketch),
                 env=os.environ | {"ARDUINO_DIRECTORIES_USER": str(no_libraries)})
    check_firmware_versions(json.loads(report))
    firmware = built / f"{name}.ino.hex"
    check_boot_section(firmware)
    shutil.copy2(firmware, folder / f"{name}.hex")
    core = arduino_packages() / "hardware" / "avr" / AVR_VERSION
    target = licenses / "firmware"
    target.mkdir()
    shutil.copy2(LGPL, target / "Arduino-LGPL-2.1.txt")
    # LGPL: whoever gets the program can rebuild it with a changed core.
    shutil.copytree(core / "cores" / "arduino", target / "rdzen-arduino")
    write_text(target / "ZRODLA.txt", [
        "Źródła szkicu i HX711 leżą w szkice-arduino. Kompilacja: arduino-cli compile --fqbn arduino:avr:uno.",
        f"Rdzeń Arduino AVR {AVR_VERSION}, LGPL-2.1: https://github.com/arduino/ArduinoCore-avr/tree/{AVR_VERSION}",
        f"HX711 Arduino Library {HX711_VERSION}, MIT: https://github.com/bogde/HX711/tree/{HX711_VERSION}",
    ])
    return [f"szkic: arduino:avr {AVR_VERSION}, HX711 {HX711_VERSION}"]


def check_firmware_versions(report):
    result = report["builder_result"]
    platform = result["build_platform"]["version"]
    libraries = result.get("used_libraries")
    if platform != AVR_VERSION or libraries:
        raise Refused(f"nieoczekiwane wersje: arduino:avr {platform}, biblioteki {libraries}")


def check_boot_section(firmware):
    """Refuse a file that could overwrite the bootloader of the board."""
    for line in firmware.read_text(encoding="ascii").split():
        record = bytes.fromhex(line[1:])
        end = int.from_bytes(record[1:3]) + record[0]
        if record[3] not in (0, 1) or (record[3] == 0 and end > BOOT_SECTION):
            raise Refused(f"{firmware.name} wykracza poza obszar programu")


def check_libraries(program):
    """Refuse a program that needs a library missing on a clean Windows."""
    # Installed with PyInstaller.
    import pefile

    with contextlib.closing(pefile.PE(str(program), fast_load=True)) as image:
        image.parse_data_directories([
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_IMPORT"],
            pefile.DIRECTORY_ENTRY["IMAGE_DIRECTORY_ENTRY_DELAY_IMPORT"],
        ])
        imports = getattr(image, "DIRECTORY_ENTRY_IMPORT", []) + getattr(image, "DIRECTORY_ENTRY_DELAY_IMPORT", [])
        names = {entry.dll.decode() for entry in imports}
    missing = sorted(filter(MISSING_ON_WINDOWS.match, names))
    if missing:
        raise Refused(f"{program.name} wymaga bibliotek spoza Windows: {', '.join(missing)}")


def copy_licenses(source, target):
    files = [file for file in source.iterdir() if re.match(r"(licen[cs]e|copying|notice)", file.name, re.I) and file.is_file()]
    if not files:
        print(f"Bez pliku licencji: {source.name}", file=sys.stderr)
        return
    target.mkdir(parents=True)
    for file in files:
        shutil.copy2(file, target)


def write_sums(folder):
    files = sorted(path for path in folder.rglob("*") if path.is_file())
    write_text(folder / "SUMY.txt", [
        f"{hashlib.sha256(path.read_bytes()).hexdigest()}  {path.relative_to(folder)}" for path in files
    ])


def write_text(path, lines):
    # Notepad and PowerShell 5.1 recognize UTF-8 by the BOM.
    path.write_text("\n".join(lines) + "\n", encoding="utf-8-sig", newline="\r\n")


def arduino_packages():
    return Path(os.environ["LOCALAPPDATA"]) / "Arduino15" / "packages" / "arduino"


def run(*command, cwd=None, env=None):
    return subprocess.run(command, cwd=cwd, env=env, check=True, stdout=subprocess.PIPE, encoding="utf-8").stdout.strip()


if __name__ == "__main__":
    sys.stdout.reconfigure(encoding="utf-8")
    sys.stderr.reconfigure(encoding="utf-8")
    sys.exit(main())
