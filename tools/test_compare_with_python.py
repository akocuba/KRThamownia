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


class Comparison(unittest.TestCase):
    def test_changed_result_is_the_first_difference(self):
        with tempfile.TemporaryDirectory() as tmp:
            # The example creates its directory in the system temporary directory.
            environment = {**os.environ, "TMP": tmp, "TEMP": tmp, "TMPDIR": tmp}
            subprocess.run(
                ["cargo", "run", "--quiet", "--locked", "-p", "hamownia-infrastructure",
                 "--example", "generate_sessions"],
                cwd=script.ROOT / "rust", env=environment, check=True, stdout=subprocess.DEVNULL,
            )
            [session] = Path(tmp).glob("*/typical.krt")
            rust = script.replay_in_rust(session)
            python = script.replay_in_python(session)
        self.assertIsNone(script.find_first_difference(python, rust))

        changed = copy.deepcopy(rust)
        changed["measurements"][0]["samples"][1]["power_km"] += 1e-6
        # A later difference must not hide the first one.
        changed["measurements"][0]["max_power"]["power_km"] += 1
        self.assertRegex(
            script.find_first_difference(python, changed),
            r"^zdarzenie 8, bajty 126-170, próbka, moc \[KM\]: Python 2\.09439382\d+, Rust 2\.09439482\d+$",
        )

        changed = copy.deepcopy(rust)
        del changed["measurements"][0]["samples"][0]
        self.assertEqual(
            script.find_first_difference(python, changed),
            "zdarzenie 7, bajty 82-125: brak próbki po stronie Rusta",
        )

        changed = copy.deepcopy(rust)
        changed["measurements"][0]["max_torque"] = changed["measurements"][0]["max_power"]
        self.assertEqual(
            script.find_first_difference(python, changed),
            "zdarzenie 7, bajty 82-125, pomiar 1, maksimum, "
            "zakres bajtów: Python (82, 126), Rust (126, 171)",
        )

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


if __name__ == "__main__":
    unittest.main()
