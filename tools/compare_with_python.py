"""Compare hamownia.py with the Rust replay of the same session files.

Temporary. Run by hand and remove after the decision to replace the Python
application. Only typical valid data is in scope, see docs/adr/0011.

Python knows only the torque on the pump and takes its power with the RPM of
the engine. Rust divides both by the gear ratio, see docs/adr/0012. A file with
a ratio is therefore compared after the same division, one without it directly.

    python tools/compare_with_python.py SESSION.krt [SESSION.krt ...]

Exit codes: 0 no differences, 1 a difference, 2 the comparison of at least one
file was not possible. The other files are compared anyway.
"""

from contextlib import ExitStack
import json
from pathlib import Path
import runpy
import sqlite3
import subprocess
import sys
import traceback
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

PYTHON_FILES = ["hamownia.py", "measurement.py"]
# docs/architecture.md, "Tolerancje numeryczne": field -> (absolute, relative).
MEASURED = (1e-9, 0.0)
CALCULATED = (1e-9, 1e-12)
TOLERANCES = {
    "RPM": MEASURED,
    "G [g]": MEASURED,
    "ramię [m]": MEASURED,
    "czas pomiaru [s]": (1e-6, 0.0),
    "siła [N]": CALCULATED,
    "moment [N·m]": CALCULATED,
    "moc [KM]": CALCULATED,
    "moment na pompie [N·m]": CALCULATED,
    "moment na silniku [N·m]": CALCULATED,
    "moc na silniku [KM]": CALCULATED,
}


class NotComparable(Exception):
    pass


def main(paths):
    if not paths:
        print(__doc__, file=sys.stderr)
        return 2
    if attempt("wersja kodu Pythona", print_python_version) == 2:
        return 2
    return max([attempt(path, lambda: compare(Path(path))) for path in paths])


def attempt(name, operation):
    try:
        return operation()
    except NotComparable as error:
        problem = str(error)
    except Exception:
        # Without this Python would exit with 1, which means a difference.
        traceback.print_exc()
        problem = "nieoczekiwany błąd opisany wyżej"
    print(f"Nie można porównać: {name}: {problem}", file=sys.stderr)
    return 2


def print_python_version():
    print(f"Kod Pythona: {python_version()}")
    return 0


def compare(path):
    rust = replay_in_rust(path)
    python = replay_in_python(path)
    difference = find_first_difference(python, rust)
    lines = len(rust["lines"])
    samples = sum(len(m["samples"]) for m in rust["measurements"])
    print(f"{path} (algorytm Rusta {rust['replay']['algorithm_version']})")
    print(f"  {difference or f'zgodne, linie: {lines}, próbki: {samples}'}")
    return int(difference is not None)


def python_version():
    def git(*args):
        command = ["git", *args, "--", *PYTHON_FILES]
        return subprocess.check_output(command, cwd=ROOT, text=True).strip()

    changed = " ze zmianami lokalnymi" if git("status", "--porcelain") else ""
    return git("log", "-1", "--format=%h") + changed


def replay_in_rust(path):
    command = ["cargo", "run", "--quiet", "--locked", "-p", "hamownia-cli", "--"]
    process = subprocess.run(
        [*command, "replay", str(path.resolve()), "--json", "--details"],
        cwd=ROOT / "rust",
        capture_output=True,
        encoding="utf-8",
    )
    if process.returncode:
        raise NotComparable((process.stdout + process.stderr).strip())
    result = json.loads(process.stdout)
    if result["replay"]["mismatches"]:
        raise NotComparable("obecne reguły Rusta dają inne decyzje niż zapisane")
    return result


def replay_in_python(path):
    """Run the unchanged application on recorded bytes, requests and times."""
    # Imported here, so that a missing library also ends with code 2.
    from tests.test_desktop import Port, Variable

    clock = SimpleNamespace(now=0.0)
    port = Port()
    port.reset_input_buffer = port.data.clear
    port.write = lambda command: None
    with ExitStack() as stack:
        for target in ("Tk", "ttk.Frame", "ttk.Label", "ttk.Button", "ttk.Combobox",
                       "ttk.Entry", "ttk.Separator", "ttk.LabelFrame"):
            stack.enter_context(patch("tkinter." + target))
        stack.enter_context(patch("matplotlib.backends.backend_tkagg.FigureCanvasTkAgg"))
        stack.enter_context(patch("tkinter.StringVar", Variable))
        stack.enter_context(patch("serial.tools.list_ports.comports", return_value=[]))
        for name in ("showerror", "showwarning", "showinfo", "askyesno"):
            stack.enter_context(patch("tkinter.messagebox." + name, return_value=True))
        stack.enter_context(patch("serial.Serial", return_value=port))
        script = runpy.run_path(str(ROOT / "hamownia.py"), run_name="__main__")
        app = script["update_reading"].__globals__
        stack.callback(app["plt"].close, "all")
        app["time"] = SimpleNamespace(monotonic=lambda: clock.now)
        return feed_application(app, port, clock, read_events(path))


def read_events(path):
    # The Rust replay has already validated the file.
    database = sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True)
    try:
        database.row_factory = sqlite3.Row
        return database.execute("SELECT * FROM events ORDER BY number").fetchall()
    finally:
        database.close()


def feed_application(app, port, clock, events):
    received = []
    observe_lines(app, received)
    lines, runs = [], []
    position = line_start = 0
    for event in events:
        clock.now = event["at_us"] / 1e6
        kind = event["kind"]
        if event["rejection"] is not None:
            continue  # The session rules gave it no effect.
        if kind == "connected":
            app["port_combo"].get.return_value = "COMTEST"
            app["connect"]()
        elif kind == "set_arm":
            app["arm_length_var"].set(repr(event["arm_m"]))
        elif kind == "start":
            app["start_measurement"]()
            started = app["measurement_active"]
            runs.append({"event": event["number"], "run": app["run"] if started else None})
        elif kind == "stop":
            app["stop_measurement"]()
        elif kind == "tare":
            app["send_tare"]()
        elif kind == "reset_rpm":
            app["send_rpm_reset"]()
        elif kind == "disconnected":
            app["disconnect"]()
        elif kind == "bytes_received":
            received.clear()
            port.data.extend(event["bytes"])
            while port.data:
                app["update_reading"]()
            ranges = []
            for offset, byte in enumerate(event["bytes"], start=position + 1):
                if byte == ord("\n"):
                    ranges.append((line_start, offset))
                    line_start = offset
            position += len(event["bytes"])
            if len(ranges) != len(received):
                raise NotComparable(f"Python pominął linię w zdarzeniu {event['number']}")
            for source, line in zip(ranges, received):
                lines.append({"event": event["number"], "bytes": source, **line})
    return {"lines": lines, "runs": runs}


def observe_lines(app, received):
    """Note what the application reads from each line and whether it adds a sample."""
    handle_line, parse = app["handle_line"], app["parse"]

    def observed_parse(text):
        reading = parse(text)
        received[-1]["reading"] = reading
        return reading

    def observed_handle_line(text):
        received.append({"reading": None, "sample": None})
        count = len(app["run"].samples)
        try:
            handle_line(text)
        finally:
            if len(app["run"].samples) > count:
                received[-1]["sample"] = app["run"].samples[-1]

    app["parse"], app["handle_line"] = observed_parse, observed_handle_line


def find_first_difference(python, rust):
    """Return a description of the first difference in stream order, or None."""
    rust_samples = {
        source_of(sample): (measurement, sample)
        for measurement in rust["measurements"]
        for sample in measurement["samples"]
    }
    for index in range(max(len(python["lines"]), len(rust["lines"]))):
        ours = python["lines"][index] if index < len(python["lines"]) else None
        theirs = rust["lines"][index] if index < len(rust["lines"]) else None
        place = describe_place(ours or theirs)
        if ours is None or theirs is None:
            return f"{place}: brak linii po stronie {'Pythona' if ours is None else 'Rusta'}"
        if ours["bytes"] != source_of(theirs):
            return f"{place}, zakres bajtów: Python {ours['bytes']}, Rust {source_of(theirs)}"
        difference = compare_fields(python_reading(ours), rust_reading(theirs))
        if difference:
            return f"{place}, {difference}"
        sample, found = ours["sample"], rust_samples.get(ours["bytes"])
        if (sample is None) != (found is None):
            return f"{place}: brak próbki po stronie {'Pythona' if sample is None else 'Rusta'}"
        if sample:
            measurement, found = found
            ratio = measurement["gear_ratio"]
            difference = compare_fields(
                python_sample(sample, ratio), rust_sample(measurement, found)
            )
            if difference:
                return f"{place}, próbka, {difference}"
    return compare_measurements(python, rust)


def compare_measurements(python, rust):
    runs, measurements = python["runs"], rust["measurements"]
    if len(runs) != len(measurements):
        return f"liczba pomiarów: Python {len(runs)}, Rust {len(measurements)}"
    sources = {id(line["sample"]): line for line in python["lines"] if line["sample"]}
    for run, measurement in zip(runs, measurements):
        if run["run"] is None:
            return f"zdarzenie {run['event']}: Python nie rozpoczął pomiaru"
        ratio = measurement["gear_ratio"]
        for name, field in (
            ("max_torque", "moment [N·m]" if ratio is None else "moment na silniku [N·m]"),
            ("max_power", "moc [KM]" if ratio is None else "moc na silniku [KM]"),
        ):
            ours, theirs = getattr(run["run"], name), measurement[name]
            if ours is None and theirs is None:
                continue
            title = f"pomiar {measurement['number']}, maksimum"
            if ours is None or theirs is None:
                side = "Pythona" if ours is None else "Rusta"
                return f"{title} {field}: brak po stronie {side}"
            line = sources[id(ours)]
            difference = compare_fields(
                {"zakres bajtów": line["bytes"], field: python_results(ours, ratio)[field]},
                {"zakres bajtów": source_of(theirs), field: rust_results(theirs, ratio)[field]},
            )
            if difference:
                return f"{describe_place(line)}, {title}, {difference}"
    return None


def compare_fields(python, rust):
    for field in python:
        a, b = python[field], rust[field]
        if field in TOLERANCES and a is not None and b is not None:
            absolute, relative = TOLERANCES[field]
            equal = abs(a - b) <= max(absolute, relative * max(abs(a), abs(b)))
        else:
            equal = a == b
        if not equal:
            return f"{field}: Python {a!r}, Rust {b!r}"
    return None


def python_reading(line):
    rpm, grams, ms, seq, state = line["reading"] or (None,) * 5
    # Python keeps the placeholder load of STALE and TARING, Rust drops it.
    grams = grams if state in ("OK", "LEGACY") else None
    return {"STATE": state, "SEQ": seq, "MS": ms, "RPM": rpm, "G [g]": grams}


def rust_reading(line):
    state = "LEGACY" if line["kind"] == "legacy_reading" else line.get("state")
    return {
        "STATE": state and state.upper(),
        "SEQ": line.get("sequence"),
        "MS": line.get("device_ms"),
        "RPM": line.get("rpm"),
        "G [g]": line.get("load_g"),
    }


def python_sample(sample, ratio):
    return {
        "czas pomiaru [s]": sample.time_s,
        "RPM": sample.rpm,
        "G [g]": sample.grams,
        "ramię [m]": sample.arm_length_m,
        "siła [N]": sample.force_n,
        **python_results(sample, ratio),
    }


def python_results(sample, ratio):
    if ratio is None:
        return {"moment [N·m]": sample.torque_nm, "moc [KM]": sample.power_km}
    return {
        "moment na pompie [N·m]": sample.torque_nm,
        "moment na silniku [N·m]": sample.torque_nm / ratio,
        "moc na silniku [KM]": sample.power_km / ratio,
    }


def rust_sample(measurement, sample):
    return {
        "czas pomiaru [s]": sample["elapsed_us"] / 1e6,
        "RPM": sample["rpm"],
        "G [g]": sample["load_g"],
        "ramię [m]": measurement["arm_m"],
        "siła [N]": sample["force_n"],
        **rust_results(sample, measurement["gear_ratio"]),
    }


def rust_results(sample, ratio):
    if ratio is None:
        return {"moment [N·m]": sample["torque_nm"], "moc [KM]": sample["power_km"]}
    return {
        "moment na pompie [N·m]": sample["pump_torque_nm"],
        "moment na silniku [N·m]": sample["torque_nm"],
        "moc na silniku [KM]": sample["power_km"],
    }


def describe_place(line):
    start, end = line["bytes"] if isinstance(line["bytes"], tuple) else source_of(line)
    return f"zdarzenie {line['event']}, bajty {start}-{end - 1}"


def source_of(item):
    return item["bytes"]["start"], item["bytes"]["end"]


if __name__ == "__main__":
    for stream in (sys.stdout, sys.stderr):
        stream.reconfigure(encoding="utf-8")
    sys.exit(main(sys.argv[1:]))
