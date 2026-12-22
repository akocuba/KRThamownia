"""Run the project checks without changing source files."""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[1]
RUST = ROOT / "rust"
CORE = "hamownia-core"
INFRA = "hamownia-infrastructure"
ALLOWED = {
    CORE: {"thiserror"},
    INFRA: {CORE, "thiserror", "serialport", "rusqlite", "uuid", "serde", "toml"},
    "hamownia-desktop": {CORE, INFRA, "eframe", "egui", "egui_plot"},
    "hamownia-cli": {CORE, INFRA, "clap", "serde", "serde_json"},
}
TEST_ONLY = {CORE: {"proptest"}, "hamownia-desktop": {"egui_kittest"}}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--deny", action="store_true", help="also run cargo-deny")
    args = parser.parse_args()
    checks = [
        ("Rust formatting", ["fmt", "--all", "--", "--check"]),
        ("Rust Clippy", ["clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings"]),
        ("Architecture boundaries", ["metadata", "--format-version", "1", "--locked"]),
        ("Core standalone tests", ["test", "-p", CORE, "--locked"]),
        ("Workspace tests", ["test", "--workspace", "--locked"]),
    ]
    if args.deny:
        checks.append(("Dependency audit", ["deny", "--locked", "check"]))

    results = [run_cargo(label, command) for label, command in checks]
    results.extend(run_python_tests())
    if all(results):
        print("All checks passed.")
        return 0
    return 1


def run_cargo(label, command):
    action = command[0]
    if action in {"fmt", "clippy", "deny"} and not shutil.which("cargo-" + action):
        return report(label, "BLOCKED", f"cargo-{action} not found on PATH")
    try:
        process = subprocess.run(
            ["cargo", *command], cwd=RUST, stdout=subprocess.PIPE if action == "metadata" else None
        )
    except OSError as error:
        return report(label, "BLOCKED", str(error))
    if process.returncode:
        return report(label, "FAIL", f"cargo {action} exited with {process.returncode}")
    if action == "metadata":
        try:
            errors = find_violations(json.loads(process.stdout))
        except (ValueError, KeyError, TypeError) as error:
            return report(label, "BLOCKED", f"Invalid Cargo metadata: {error}")
        if errors:
            return report(label, "FAIL", ", ".join(sorted(errors)))
    return report(label, "OK")


def find_violations(metadata):
    packages = {p["id"]: p for p in metadata["packages"]}
    nodes = {n["id"]: n for n in metadata["resolve"]["nodes"]}
    members = set(metadata["workspace_members"])
    member_dirs = {
        packages[member]["name"]: Path(packages[member]["manifest_path"]).resolve().parent
        for member in members
    }
    errors = set()
    for member in members:
        package = packages[member]
        name = package["name"]
        if name not in ALLOWED:
            errors.add(f"Missing dependency rules for {name}")
            continue
        # Include inactive optional and target-specific declarations.
        for dep in package["dependencies"]:
            if not is_allowed(name, dep["name"], dep["kind"]):
                errors.add(f'{name} -> {dep["name"]} ({dep["kind"] or "normal"})')
            target = dep["name"]
            if target in ALLOWED:
                path = dep.get("path")
                if not path or Path(path).resolve() != member_dirs.get(target):
                    errors.add(f"{name} -> non-workspace {target}")
        for dep in nodes[member]["deps"]:
            target = packages[dep["pkg"]]["name"]
            if target in ALLOWED and dep["pkg"] not in members:
                errors.add(f"{name} -> non-workspace {target}")
            for kind in dep["dep_kinds"]:
                if not is_allowed(name, target, kind["kind"]):
                    errors.add(f'{name} -> {target} ({kind["kind"] or "normal"})')
    return errors


def is_allowed(name, target, kind):
    if kind == "dev" and target in TEST_ONLY.get(name, set()):
        return True
    return target in ALLOWED[name]


def run_python_tests():
    # Keep the same import paths as unittest discovery from the repository root.
    sys.path.insert(0, str(ROOT))
    directory = ROOT / "tests"
    firmware = directory / "test_firmware.py"
    files = sorted(path for path in directory.glob("test*.py") if path != firmware)
    yield run_suite("Python regression tests", files)
    if not shutil.which("g++"):
        yield report("Firmware simulation", "BLOCKED", "g++ not found on PATH")
    else:
        yield run_suite("Firmware simulation", [firmware])


def run_suite(label, files):
    suite = unittest.TestSuite()
    for path in files:
        suite.addTests(unittest.defaultTestLoader.discover(str(path.parent), pattern=path.name))
    if not suite.countTestCases():
        return report(label, "BLOCKED", "No tests found")
    result = unittest.TextTestRunner().run(suite)
    if not result.wasSuccessful():
        return report(label, "FAIL", "See unittest output")
    if result.skipped:
        return report(label, "BLOCKED", ", ".join(reason for _, reason in result.skipped))
    return report(label, "OK")


def report(label, status, reason=""):
    print(f"[{status}] {label}" + (f": {reason}" if reason else ""), flush=True)
    return status == "OK"


if __name__ == "__main__":
    sys.exit(main())
