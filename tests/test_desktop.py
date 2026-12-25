import csv
import importlib
import os
import runpy
import tempfile
import unittest
from contextlib import ExitStack
from pathlib import Path
from unittest.mock import Mock, patch

import matplotlib
import serial

matplotlib.use("Agg")
PROJECT = Path(__file__).resolve().parents[1]


class Port:
    is_open = True

    def __init__(self):
        self.data = bytearray()

    @property
    def in_waiting(self):
        return len(self.data)

    def read(self, size):
        result = bytes(self.data[:size])
        del self.data[:size]
        return result

    def readline(self):
        pos = self.data.find(b"\n")
        return self.read(len(self.data) if pos < 0 else pos + 1)

    def close(self):
        self.is_open = False


class Variable:
    def __init__(self, value=None, **kwargs):
        self.value = value

    def get(self):
        return self.value

    def set(self, value):
        self.value = value


class Desktop(unittest.TestCase):
    def setUp(self):
        stack = self.enterContext(ExitStack())
        for target in ("tkinter.Tk", "tkinter.ttk.Frame", "tkinter.ttk.Label",
                       "tkinter.ttk.Button", "tkinter.ttk.Combobox", "tkinter.ttk.Entry",
                       "tkinter.ttk.Separator", "tkinter.ttk.LabelFrame",
                       "matplotlib.backends.backend_tkagg.FigureCanvasTkAgg"):
            stack.enter_context(patch(target))
        stack.enter_context(patch("tkinter.StringVar", Variable))
        stack.enter_context(patch("serial.tools.list_ports.comports", return_value=[]))
        for name in ("showerror", "showwarning", "showinfo", "askyesno"):
            stack.enter_context(patch("tkinter.messagebox." + name, return_value=False))
        self.port = Port()
        stack.enter_context(patch("serial.Serial", return_value=self.port))
        self.g = runpy.run_path(str(PROJECT / "hamownia.py"), run_name="__main__")["update_reading"].__globals__
        self.g["port_combo"].get.return_value = "COMTEST"
        self.port.reset_input_buffer = self.port.data.clear
        self.call("connect")
        self.addCleanup(self.g["plt"].close, "all")

    def call(self, name):
        return self.g[name]()

    def feed(self, data=b"RPM:3000;G:-1000\n"):
        self.port.data.extend(data)
        self.call("update_reading")

    def rows(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "run.csv"
            with patch("tkinter.filedialog.asksaveasfilename", return_value=str(path)):
                self.call("save_measurement_csv")
            if not path.exists():
                return []
            with path.open(encoding="utf-8-sig", newline="") as src:
                return list(csv.DictReader(src, delimiter=";"))

    def test_legacy_units_threshold_csv(self):
        self.call("start_measurement")
        self.feed(b"RPM:299;G:1000\nRPM:300;G:-1000\nRPM:3000;G:-1000\n")
        rows = self.rows()
        self.assertEqual([float(r["rpm"]) for r in rows], [300, 3000])
        r = rows[-1]
        for key, value in dict(grams=-1000, force_n=9.807, torque_nm=4.903,
                               power_km=2.094, arm_length_m=0.5).items():
            self.assertAlmostEqual(float(r[key]), value, places=3)

    def test_fragment(self):
        self.call("start_measurement")
        self.feed(b"RPM:3000;G:1")
        self.feed(b"000\n")
        self.assertEqual([float(r["grams"]) for r in self.rows()], [1000])

    def test_invalid_frame_then_good(self):
        self.call("start_measurement")
        self.feed(b"RPM:3000;G:nan\nRPM:3000;G:bad\nRPM:3000;G:2\n")
        self.assertEqual([float(r["grams"]) for r in self.rows()], [2])

    def test_raw_sensor_lines_change_nothing(self):
        self.call("start_measurement")
        self.feed()
        status, count = self.g["status_var"].get(), len(self.g["run"].samples)
        self.feed(b"P0A3F-07BFA480+1148-52+32-8000*42\r\nW01C207BFB120 -182344*BE\r\n"
                  b"Z07BFB120 -201133 214.4*D0\r\n")
        self.assertEqual((self.g["status_var"].get(), len(self.g["run"].samples)), (status, count))
        self.assertEqual(count, 1)

    def test_arm_validation(self):
        for value in ("", "abc", "0", "-1", "nan", "inf"):
            with self.subTest(value=value):
                self.g["arm_length_var"].set(value)
                self.call("start_measurement")
                self.assertFalse(self.g["measurement_active"])

    def test_arm_fixed(self):
        self.g["arm_length_var"].set("0,25")
        self.call("start_measurement")
        self.g["arm_length_var"].set("0.5")
        self.feed()
        self.assertEqual(float(self.rows()[0]["arm_length_m"]), 0.25)

    def test_repeat_start(self):
        self.call("start_measurement")
        self.feed()
        self.call("start_measurement")
        self.assertEqual(len(self.rows()), 1)

    def test_preserve_unsaved_on_new_start(self):
        self.call("start_measurement")
        self.feed()
        self.call("stop_measurement")
        self.call("start_measurement")
        self.assertEqual(len(self.rows()), 1)

    def test_offline_start(self):
        self.call("disconnect")
        self.call("start_measurement")
        self.assertFalse(self.g["measurement_active"])

    def test_disconnect_while_recording(self):
        self.call("start_measurement")
        self.feed()
        with patch.object(Port, "in_waiting", property(lambda _: self.raise_disconnect())):
            self.call("update_reading")
        self.assertFalse(self.g["measurement_active"])
        self.assertEqual(len(self.rows()), 1)
        self.assertNotIn("3000", self.g["rpm_var"].get())

    @staticmethod
    def raise_disconnect():
        raise serial.SerialException("disconnected")

    def test_firmware_validity_and_timing(self):
        self.call("start_measurement")
        self.feed(b"RPM:3000;G:999;MS:800;SEQ:4;STATE:STALE\n"
                  b"RPM:3000;G:1;MS:1000;SEQ:5;STATE:OK\n"
                  b"RPM:3000;G:2;MS:1600;SEQ:8;STATE:OK\n")
        rows = self.rows()
        self.assertEqual(len(rows), 2)
        self.assertAlmostEqual(float(rows[1]["time_s"]) - float(rows[0]["time_s"]), 0.6)
        self.assertEqual(int(rows[1]["device_seq"]), 8)

    def test_batch_draw(self):
        self.call("start_measurement")
        with patch.dict(self.g, update_plots=Mock()):
            self.feed(b"RPM:3000;G:1000\n" * 4)
            self.g["update_plots"].assert_called_once()

    def test_tare_ack(self):
        self.port.write = Mock()
        self.call("send_tare")
        self.port.write.assert_called_once_with(b"t")
        self.feed(b"TARE_OK\n")
        self.assertIn("tara", self.g["status_var"].get().lower())

    def test_import_without_window(self):
        with patch("tkinter.Tk", side_effect=AssertionError("import opens GUI")):
            runpy.run_path(str(PROJECT / "hamownia.py"), run_name="hamownia")
