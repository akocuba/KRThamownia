import os
import random
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

from measurement import parse

FIXTURES = Path(__file__).parent / "firmware"
MARKERS = {"AFTER_REQUEST", "NO_SENSOR", "FIRST_REQUEST", "SECOND_REQUEST"}
# Estimates for a real Uno. Its processor load needs a check on the board.
COSTS = ["loop 200", "pin 4", "interrupt 25", "prepare 1500"]
SECOND = 1_000_000


@unittest.skipUnless(shutil.which("g++"), "requires g++")
class Sketches(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        directory = tempfile.TemporaryDirectory()
        cls.addClassCleanup(directory.cleanup)
        cls.programs = {}
        for mock in (False, True):
            program = Path(directory.name) / f"sketch{mock:d}.exe"
            subprocess.run(["g++", "-std=c++17", "-I", str(FIXTURES), *["-DMOCK_SKETCH"][:mock],
                            str(FIXTURES / "simulate.cpp"), "-o", str(program)], check=True)
            cls.programs[mock] = str(program)

    def simulate(self, *arguments, mock=False, settings=()):
        process = subprocess.run([self.programs[mock], *arguments], input="\n".join(settings).encode(),
                                 stdout=subprocess.PIPE, check=True)
        return process.stdout.decode("ascii")


class Frames(Sketches):
    def test_sensor_lifecycle(self):
        startup, rest = self.simulate().split("AFTER_REQUEST")
        self.assertIn("STATE:TARING", startup)
        self.assertNotIn("TARE_OK", startup)
        acquired, stale = rest.split("NO_SENSOR")
        self.assertIn("TARE_OK", acquired)
        self.assertRegex(acquired, r"G:1000(?:\.0)?;.*STATE:OK")
        self.assertIn("STATE:STALE", stale.splitlines()[-1])

    def test_repeated_tare_is_confirmed_once(self):
        output = self.simulate("repeated-tare")
        startup, rest = output.split("FIRST_REQUEST")
        first, second = rest.split("SECOND_REQUEST")
        self.assertIn("STATE:OK", startup)
        # The next frame after each request already shows the tare.
        for part in (first, second):
            frames = [line for line in part.splitlines() if ":" in line]
            self.assertIn("STATE:TARING", frames[0])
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
                lines = [line for line in self.simulate(mock=mock).splitlines(keepends=True)
                         if line.strip() not in MARKERS]
                self.assertTrue(all(line.endswith("\r\n") for line in lines))
                saved = (FIXTURES / name).read_text(encoding="ascii").splitlines()
                self.assertEqual([line.strip() for line in lines if line[0] not in "PWZ"], saved)


class RawData(Sketches):
    """Every noticed edge and every HX711 conversion is sent or counted as lost."""

    def test_saved_streams_match_the_sketch(self):
        """The Rust tests record and replay these files and compare the counts."""
        load = ["scale 100000", "load 0 -201133", "load 2600000 -308333"]
        spinning = [(at + 2_500_000, sign) for at, sign in revolutions(3871, 503, 500)]
        noise = [(3_500_000 + 125 * number, "-+"[number % 2]) for number in range(3000)]
        calm = [(at + 2_500_000, sign) for at, sign in revolutions(9232, 1200, 108)]
        after = [(at + 1_500_000, sign) for at, sign in calm]
        for name, edges, overflows in [("raw_full_speed.txt", spinning, False),
                                       ("raw_overflow.txt", calm + noise + after, True)]:
            with self.subTest(name):
                result = self.run_timed(edges, 5 * SECOND, *load)
                self.assert_consistent(result)
                self.assertEqual(result.lost_edges() > 0, overflows)
                self.assertEqual(result.lost_edges() + len(result.edges), len(result.noticed))
                counts = [len(result.edges), result.lost_edges(), len(result.readings), len(result.zeros)]
                expected = ["edges {} lost {} loads {} zeros {}".format(*counts), *result.sent]
                path = FIXTURES / name
                if os.environ.get("SAVE_STREAMS"):
                    path.write_text("\n".join(expected) + "\n", encoding="ascii", newline="\n")
                self.assertEqual(path.read_text(encoding="ascii").splitlines(), expected)

    def test_checksum_of_the_reference_text(self):
        self.assertEqual(checksum(b"123456789"), 0xF4)

    def test_example_in_the_protocol_is_valid(self):
        text = (FIXTURES.parents[1] / "docs" / "protocol.md").read_text(encoding="utf-8")
        lines = re.findall(r"^[PWZ][0-9A-F]{4}.*\*..$", text, re.M)
        result = Result("".join(f"TX 0 0 {line}\r\n" for line in lines))
        self.assertEqual([sign for _, sign in result.edges.values()], ["-", "+", "-", "+", "-"])
        self.assertEqual((result.readings[0x01C2][1], result.zeros[0][1:]), (-182344, (-201133, 214.4)))

    def test_rpm_comes_from_the_whole_revolution(self):
        for period, false_after, rpm in [(9231, 1200, 6500), (24_000, 3300, 2500), (3871, 503, 15_500)]:
            # Starting from the false edge takes one revolution more.
            for first, silent_revolutions in [(0, 3), (2, 4)]:
                with self.subTest(period=period, first=first):
                    edges = revolutions(period, false_after, 12)[first:]
                    shown = self.trace(edges)
                    before = [value for at, value in shown if at < silent_revolutions * period]
                    self.assertEqual(set(before), {0})
                    after = [value for at, value in shown if at > 6 * period]
                    self.assertTrue(after)
                    for value in after:
                        self.assertAlmostEqual(value, rpm, delta=rpm * 0.003)

    def test_missed_pulses_do_not_change_rpm(self):
        for period, false_edge, rpm in [(9231, 1200, 6500), (24_000, 3300, 2500)]:
            for missed in ({6}, {6, 7}):
                for false_after in (None, false_edge):
                    with self.subTest(period=period, missed=missed, false_after=false_after):
                        edges = [edge for number in range(14) if number not in missed
                                 for edge in revolution(number * period, period, false_after)]
                        after = [value for at, value in self.trace(edges) if at > 6 * period]
                        self.assertTrue(after)
                        for value in after:
                            self.assertAlmostEqual(value, rpm, delta=rpm * 0.003)

    def test_rpm_follows_fast_acceleration(self):
        edges, at = [], 0
        while at < SECOND // 2:
            rpm = 3000 + 12_000 * at / (SECOND // 2)
            period = round(60 * SECOND / rpm)
            edges += revolution(at, period, period * 13 // 100)
            at += period
        for shown_at, value in self.trace(edges):
            if 120_000 < shown_at < SECOND // 2:
                expected = 3000 + 12_000 * shown_at / (SECOND // 2)
                self.assertAlmostEqual(value, expected, delta=expected * 0.1)

    def test_rpm_disappears_a_second_after_the_last_pulse(self):
        for start in (0, 2**32 - SECOND):  # The second one passes the end of the clock.
            with self.subTest(start=start):
                result = self.run_timed(revolutions(9232, 1200, 100), 4 * SECOND, f"start {start}")
                last = result.noticed[-1][0]
                for at, fields in result.frames:
                    if start + 200_000 < at < last + 990_000:
                        self.assertAlmostEqual(fields[0], 6500, delta=20)
                    elif at > last + 1_010_000:
                        self.assertEqual(fields[0], 0)

    def test_reset_restarts_rpm_and_keeps_edge_numbers(self):
        result = self.run_timed(revolutions(24_000, 3300, 100), 2_600_000, "command 1000000 r")
        self.assertIn("RPM_RESET_OK", [text for _, text in result.other])
        self.assert_complete(result)
        self.assertAlmostEqual(result.frames[-1][1][0], 2500, delta=5)

    def test_full_speed_with_false_edges_is_complete_and_on_time(self):
        for scale in (100_000, 12_500):
            for start in (0, 2**32 - SECOND):
                with self.subTest(scale=scale, start=start):
                    result = self.run_timed(revolutions(3871, 503, 1290), 5 * SECOND + 200_000,
                                            f"scale {scale}", f"start {start}")
                    self.assertEqual(len(result.noticed), 4 * 1290)
                    self.assert_complete(result)
                    self.assert_frames_on_time(result)
                    late = [at for at, fields in result.frames if at > start + SECOND]
                    self.assertGreater(len(late), 15)
                    for at, fields in result.frames:
                        if start + SECOND // 2 < at < start + 4_900_000:
                            self.assertAlmostEqual(fields[0], 15_500, delta=100)

    def test_slowly_prepared_line_does_not_delay_a_frame(self):
        result = self.run_timed(revolutions(3871, 503, 1290), 5 * SECOND, "scale 100000", "prepare 4000")
        self.assert_consistent(result)
        self.assert_frames_on_time(result, delay=5000)

    def test_overflow_leaves_a_counted_gap_and_frames_on_time(self):
        calm = revolutions(9232, 1200, 50)
        noise = [(500_000 + 125 * number, "-+"[number % 2]) for number in range(8000)]
        after = [(at + 1_600_000, sign) for at, sign in revolutions(9232, 1200, 50)]
        result = self.run_timed(calm + noise + after, 2_400_000, "scale 12500")
        self.assert_consistent(result)
        self.assert_frames_on_time(result)
        lost = result.lost_edges()
        self.assertGreater(lost, 1000)
        self.assertEqual(lost + len(result.edges), len(result.noticed))
        # Data after the noise is complete again.
        tail = [number for number, (at, _) in enumerate(result.noticed) if at > 1_800_000]
        self.assertTrue(set(tail) <= set(result.edges))

    def test_too_frequent_conversions_leave_a_counted_gap(self):
        result = self.run_timed([], 2 * SECOND, "scale 1000")
        self.assert_consistent(result)
        self.assert_frames_on_time(result)
        numbers = sorted(result.readings)
        self.assertGreater(numbers[-1] + 1 - len(numbers), 100)
        # Only the last few may still wait on the board.
        self.assertGreater(numbers[-1], len(result.conversions) - 10)

    def test_slow_rotation_keeps_long_intervals(self):
        for period in (80_000, 900_000):
            with self.subTest(period=period):
                self.assert_complete(self.run_timed(revolutions(period, period // 8, 10), 12 * period))

    def test_random_streams_never_lose_data_silently(self):
        random.seed(20251225)
        overflows = 0
        for case in range(25):
            with self.subTest(case=case):
                edges, at, sign = [], 0, 0
                while at < 2 * SECOND:
                    # Quiet periods and bursts, up to edges closer than one interrupt.
                    longest = random.choice([20, 200, 1000, 10_000])
                    for _ in range(random.randrange(1, 400)):
                        at += random.randrange(1, longest)
                        edges.append((at, "-+"[sign]))
                        sign = 1 - sign
                loads = [f"load {i * 50_000} {random.randrange(-2**23, 2**23)}" for i in range(40)]
                result = self.run_timed(
                    edges, at + SECOND, f"start {random.choice([0, 2**32 - SECOND])}", f"scale {random.choice([12_500, 100_000])}",
                    f"loop {random.choice([50, 200, 1500, 8000])}", *loads,
                    *[f"command {t} {random.choice('tr')}" for t in sorted(random.sample(range(2 * SECOND), 3))])
                self.assert_consistent(result)
                self.assertEqual(result.lost_edges() + len(result.edges), len(result.noticed))
                overflows += result.lost_edges() > 0
        self.assertTrue(0 < overflows < 25, overflows)

    def test_grams_can_be_recalculated_from_raw_data(self):
        result = self.run_timed([], 6 * SECOND, "scale 100000", "load 0 -201133", "load 3000000 -40333",
                                "load 4000000 -8388608", "load 5000000 8388607")
        self.assert_complete(result)
        [(zero_at, zero, factor)] = result.zeros
        self.assertEqual((zero, factor), (-201133, 214.4))
        self.assertAlmostEqual(zero_at, 2 * SECOND, delta=200)
        readings = {at // 1000: raw for at, raw in result.readings.values()}
        checked = set()
        for _, (_, grams, ms, _, state) in result.frames:
            if state == "OK":
                raw = readings.get(ms, readings.get(ms - 1))
                self.assertAlmostEqual(grams, (raw - zero) / factor, delta=0.06)
                checked.add(raw)
        self.assertEqual(checked, {-201133, -40333, -8388608, 8388607})

    def test_reading_the_scale_does_not_hide_edges(self):
        # The whole conversion takes over 300 us. HX711::read would merge such edges.
        edges = [(at, "-+"[number % 2]) for number, at in enumerate(range(100, SECOND, 604))]
        result = self.run_timed(edges, SECOND + 200_000, "scale 12500")
        self.assert_complete(result)
        self.assertEqual(len(result.noticed), len(edges))
        for number, (at, _) in result.edges.items():
            self.assertAlmostEqual(at, edges[number][0], delta=40)

    # --- Helpers ---

    def trace(self, edges):
        """RPM after each edge."""
        output = self.simulate("timed", settings=[
            "trace 1", f"duration {edges[-1][0] + 1000}", "loop 50",
            *[f"edge {at} {sign}" for at, sign in edges]])
        return [(int(at), float(rpm)) for at, rpm in re.findall(r"^RPM (\d+) (\S+)$", output, re.M)]

    def run_timed(self, edges, duration, *settings):
        # Later settings replace the costs. The sensor starts away from the magnet.
        return Result(self.simulate("timed", settings=[
            *COSTS, f"duration {duration}", *settings, *[f"edge {at} {sign}" for at, sign in edges]]))

    def assert_consistent(self, result):
        """Whatever was sent agrees with what the board noticed at that number."""
        for sent, source in [(result.edges, result.noticed), (result.readings, result.conversions)]:
            for number, (at, value) in sent.items():
                self.assertLess(number, len(source))
                self.assertEqual(value, source[number][1])
                difference = (at - source[number][0]) % 2**32
                # Loop passes take up to 8 ms, so HX711 waits for the sketch.
                self.assertLess((difference + 4) % 2**32, 16_000)

    def assert_complete(self, result):
        self.assert_consistent(result)
        self.assertEqual(len(result.edges), len(result.noticed))
        # The last conversion may still wait for its line.
        self.assertGreaterEqual(len(result.readings), len(result.conversions) - 1)

    def assert_frames_on_time(self, result, delay=2500):
        """One pass of loop may delay a frame, a transmitted raw line may not."""
        times = [at for at, _ in result.frames]
        self.assertGreater(len(times), 5)
        for before, after in zip(times, times[1:]):
            self.assertAlmostEqual(after - before, 200_000, delta=delay)
        self.assertLess(max(result.waits), 100)


class Result:
    """Output of a timed scenario, decoded independently from the sketch."""

    def __init__(self, output):
        self.noticed, self.conversions, self.frames, self.other = [], [], [], []
        self.edges, self.readings, self.zeros = {}, {}, []
        self.waits = []  # How long the port still sent something else before a frame.
        self.sent = []
        self.bytes = 0
        for line in output.split("\n")[:-1]:
            kind, at, text = line.split(" ", 2)
            at = int(at)
            if kind == "NOTICED":
                self.noticed.append((at, text))
            elif kind == "READ":
                self.conversions.append((at, int(text)))
            elif kind == "TX":
                written, text = text.split(" ", 1)
                self.bytes += len(text) + 1
                self.sent.append(f"{at} {text.rstrip()}")
                if text.startswith("RPM:"):
                    self.waits.append(at - int(written))
                self.receive(at, text)

    def receive(self, at, text):
        assert text.endswith("\r"), text
        text = text[:-1]
        if text.startswith("RPM:"):
            self.frames.append((at, parse(text)))
        elif text[0] in "PWZ":
            assert len(text) <= 60 and ":" not in text, text
            body, sum_ = text.split("*")
            assert checksum(body.encode()) == int(sum_, 16), text
            getattr(self, f"receive_{body[0]}")(body)
        else:
            self.other.append((at, text))

    def receive_P(self, body):
        number, sign, at, rest = re.fullmatch(r"P([0-9A-F]{4})([-+])([0-9A-F]{8})((?:[-+]\d+)*)", body).groups()
        at = int(at, 16)
        self.store(self.edges, number, (at, sign))
        for sign, delta in re.findall(r"([-+])(\d+)", rest):
            at = (at + int(delta)) % 2**32
            self.store(self.edges, None, (at, sign))

    def receive_W(self, body):
        number, at, raw = re.fullmatch(r"W([0-9A-F]{4})([0-9A-F]{8}) (-?\d+)", body).groups()
        self.store(self.readings, number, (int(at, 16), int(raw)))

    def receive_Z(self, body):
        at, zero, factor = re.fullmatch(r"Z([0-9A-F]{8}) (-?\d+) (\d+\.\d)", body).groups()
        self.zeros.append((int(at, 16), int(zero), float(factor)))

    @staticmethod
    def store(target, number, value):
        """Continue the 16-bit number over its end, without going back."""
        previous = max(target, default=-1)
        step = 1 if number is None else (int(number, 16) - previous) % 2**16
        assert step > 0, number
        target[previous + step] = value

    def lost_edges(self):
        """Numbers missing before the last sent edge."""
        return max(self.edges, default=-1) + 1 - len(self.edges)


def revolution(at, period, false_after=None):
    """Edges of one pass of the magnet, with an optional false falling edge."""
    end = at + period * 12 // 100
    if false_after is None:
        return [(at, "-"), (end, "+")]
    return [(at, "-"), (at + false_after - 52, "+"), (at + false_after, "-"), (at + false_after + 32, "+")]


def revolutions(period, false_after, count):
    return [edge for number in range(count) for edge in revolution(number * period, period, false_after)]


def checksum(data):
    """CRC-8 with polynomial 0x07."""
    value = 0
    for byte in data:
        value ^= byte
        for _ in range(8):
            value = (value << 1 ^ 0x07) & 0xFF if value & 0x80 else value << 1
    return value
