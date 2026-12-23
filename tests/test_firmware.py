import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

FIXTURES = Path(__file__).parent / "firmware"


@unittest.skipUnless(shutil.which("g++"), "requires g++")
class Firmware(unittest.TestCase):
    def simulate(self, mock=False, repeated_tare=False):
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / "sketch.exe"
            args = ["g++", "-std=c++17", "-I", str(FIXTURES)]
            if mock:
                args.append("-DMOCK_SKETCH")
            subprocess.run([*args, str(FIXTURES / "simulate.cpp"), "-o", str(exe)], check=True)
            return subprocess.check_output(
                [str(exe), *(["repeated-tare"] if repeated_tare else [])]
            ).decode("ascii")

    def test_sensor_lifecycle(self):
        startup, rest = self.simulate().split("AFTER_REQUEST")
        self.assertIn("STATE:TARING", startup)
        self.assertNotIn("TARE_OK", startup)
        acquired, stale = rest.split("NO_SENSOR")
        self.assertIn("TARE_OK", acquired)
        self.assertRegex(acquired, r"G:1000(?:\.0)?;.*STATE:OK")
        self.assertIn("STATE:STALE", stale.splitlines()[-1])

    def test_repeated_tare_is_confirmed_once(self):
        output = self.simulate(repeated_tare=True)
        startup, rest = output.split("FIRST_REQUEST")
        first, second = rest.split("SECOND_REQUEST")
        self.assertIn("STATE:OK", startup)
        # The next frame after each request already shows the tare.
        for part in (first, second):
            self.assertIn("STATE:TARING", part.splitlines()[1])
        self.assertNotIn("TARE_OK", first)
        self.assertEqual(second.count("TARE_OK"), 1)
        self.assertIn("STATE:OK", second.split("TARE_OK")[1])

    def test_mock_protocol(self):
        output = self.simulate(mock=True)
        self.assertIn("TARE_OK", output)
        self.assertRegex(output, r"MS:\d+;SEQ:\d+;STATE:OK")

    def test_saved_output_matches_sketches(self):
        # The Rust tests compare the layout of handwritten frames with these files.
        for mock, name in [(False, "stand_output.txt"), (True, "mock_output.txt")]:
            with self.subTest(name):
                lines = [
                    line
                    for line in self.simulate(mock).splitlines(keepends=True)
                    if line not in ("AFTER_REQUEST\n", "NO_SENSOR\n")
                ]
                self.assertTrue(all(line.endswith("\r\n") for line in lines))
                saved = (FIXTURES / name).read_text(encoding="ascii").splitlines()
                self.assertEqual([line.strip() for line in lines], saved)
