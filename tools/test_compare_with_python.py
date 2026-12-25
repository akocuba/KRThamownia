"""Run by hand together with the temporary script, outside tools/check.py.

    python -m unittest tools.test_compare_with_python
"""

import contextlib
import copy
import io
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from tools import compare_with_python as script

FILES = script.ROOT / "rust/crates/hamownia-infrastructure/tests/files"
# Written by a program that knew no gears.
OLD = FILES / "schema-2.krt"


class Comparison(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with tempfile.TemporaryDirectory() as tmp:
            # The example creates its directory in the system temporary directory.
            environment = {**os.environ, "TMP": tmp, "TEMP": tmp, "TMPDIR": tmp}
            subprocess.run(
                ["cargo", "run", "--quiet", "--locked", "-p", "hamownia-infrastructure",
                 "--example", "generate_sessions"],
                cwd=script.ROOT / "rust", env=environment, check=True, stdout=subprocess.DEVNULL,
            )
            [new] = Path(tmp).glob("*/geared.krt")
            cls.new = script.replay_in_python(new), script.replay_in_rust(new)
        cls.old = script.replay_in_python(OLD), script.replay_in_rust(OLD)

    def test_changed_result_is_the_first_difference(self):
        python, rust = self.old
        self.assertIsNone(rust["measurements"][0]["gear_ratio"])
        self.assertIsNone(script.find_first_difference(python, rust))

        changed = copy.deepcopy(rust)
        changed["measurements"][0]["samples"][1]["power_km"] += 1e-6
        # A later difference must not hide the first one.
        changed["measurements"][0]["max_power"]["power_km"] += 1
        self.assertRegex(
            script.find_first_difference(python, changed),
            r"^zdarzenie 7, bajty 124-169, próbka, moc \[KM\]: "
            r"Python 37\.69908877\d+, Rust 37\.69908977\d+$",
        )

        changed = copy.deepcopy(rust)
        del changed["measurements"][0]["samples"][0]
        self.assertEqual(
            script.find_first_difference(python, changed),
            "zdarzenie 6, bajty 78-123: brak próbki po stronie Rusta",
        )

        changed = copy.deepcopy(rust)
        changed["measurements"][0]["max_torque"] = changed["measurements"][0]["max_power"]
        self.assertEqual(
            script.find_first_difference(python, changed),
            "zdarzenie 6, bajty 78-123, pomiar 1, maksimum, "
            "zakres bajtów: Python (78, 124), Rust (124, 170)",
        )

    def test_every_result_of_a_file_with_gears_is_compared(self):
        python, rust = self.new
        self.assertIsNone(script.find_first_difference(python, rust))
        ratios = [measurement["gear_ratio"] for measurement in rust["measurements"]]
        self.assertEqual([round(ratio, 3) for ratio in ratios], [13.576, 14.306])

        for number, measurement in enumerate(rust["measurements"]):
            for index in range(len(measurement["samples"])):
                for field, name in (
                    ("pump_torque_nm", "moment na pompie [N·m]"),
                    ("torque_nm", "moment na silniku [N·m]"),
                    ("power_km", "moc na silniku [KM]"),
                ):
                    changed = copy.deepcopy(rust)
                    changed["measurements"][number]["samples"][index][field] += 1e-6
                    difference = script.find_first_difference(python, changed)
                    self.assertIn(f", próbka, {name}: Python ", difference)
            for field, name in (
                ("torque_nm", "moment na silniku [N·m]"),
                ("power_km", "moc na silniku [KM]"),
            ):
                changed = copy.deepcopy(rust)
                maximum = "max_torque" if field == "torque_nm" else "max_power"
                changed["measurements"][number][maximum][field] += 1e-6
                difference = script.find_first_difference(python, changed)
                self.assertIn(f"pomiar {number + 1}, maksimum, {name}: Python ", difference)

    def test_failure_is_not_reported_as_a_difference(self):
        for error in (FileNotFoundError("git"), ValueError("unexpected")):
            stderr = io.StringIO()
            with (
                patch.object(script.subprocess, "check_output", side_effect=error),
                contextlib.redirect_stderr(stderr),
            ):
                self.assertEqual(script.main(["any.krt"]), 2)
            self.assertIn(type(error).__name__, stderr.getvalue())
            self.assertIn("Nie można porównać", stderr.getvalue())

    def test_every_file_is_checked_and_named(self):
        def replay(path):
            if path.name == "unreadable.krt":
                raise script.NotComparable("powód")
            return {"lines": [], "measurements": [], "replay": {"algorithm_version": 1}}

        differences = {"different.krt": "różnica"}
        with (
            patch.object(script, "python_version", return_value="abc"),
            patch.object(script, "replay_in_rust", replay),
            patch.object(script, "replay_in_python", lambda path: path.name),
            patch.object(
                script, "find_first_difference", lambda name, rust: differences.get(name)
            ),
        ):
            for names, code in [
                (["unreadable.krt", "different.krt", "same.krt"], 2),
                (["same.krt", "different.krt"], 1),
                (["same.krt"], 0),
            ]:
                stdout, stderr = io.StringIO(), io.StringIO()
                with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                    self.assertEqual(script.main(names), code)
                for name in names:
                    output = stderr if name == "unreadable.krt" else stdout
                    self.assertIn(name, output.getvalue())


if __name__ == "__main__":
    unittest.main()
