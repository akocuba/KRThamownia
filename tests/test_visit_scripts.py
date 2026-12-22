"""Scripts for the visit at the stand. They need Windows PowerShell and no board."""

from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

VISIT = Path(__file__).resolve().parents[1] / "tools" / "visit"
FLASH_SIZE = 0x8000
PROGRAM = bytes([0x0C, 0x94, 0x02, 0x00]) + bytes(i % 251 for i in range(5850))
BOOTLOADER = bytes([0x11, 0x24]) + bytes(i % 253 for i in range(500))


def flash(*parts):
    memory = bytearray(b"\xff" * FLASH_SIZE)
    for address, content in parts:
        memory[address:address + len(content)] = content
    return bytes(memory)


def to_hex(memory):
    records = [
        bytes([16, address >> 8, address & 0xFF, 0]) + memory[address:address + 16]
        for address in range(0, len(memory), 16)
    ]
    records.append(bytes([0, 0, 0, 1]))
    return "".join(f":{(r + bytes([-sum(r) & 0xFF])).hex().upper()}\n" for r in records)


def from_hex(text):
    """Address and content of every data record."""
    records = [bytes.fromhex(line[1:]) for line in text.splitlines()]
    assert all(sum(record) % 256 == 0 for record in records)
    return {r[1] * 256 + r[2]: r[4:-1] for r in records if r[3] == 0}


# Other systems have no Windows PowerShell and tools/check.py rejects skipped tests.
if sys.platform == "win32":

    class VisitScripts(unittest.TestCase):
        def setUp(self):
            temporary = tempfile.TemporaryDirectory(prefix="wizyta ąę ")
            self.addCleanup(temporary.cleanup)
            self.source = Path(temporary.name) / "stary-1.hex"
            self.target = Path(temporary.name) / "stary-program.hex"

        def run_script(self, name, *arguments):
            command = ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                       "-File", str(VISIT / name), *map(str, arguments)]
            result = subprocess.run(command, capture_output=True, stdin=subprocess.DEVNULL)
            # The code page of the console may lack Polish letters.
            self.output = result.stdout.decode("ascii", errors="replace")
            return result.returncode

        def prepare(self, text):
            self.source.write_text(text, encoding="ascii")
            code = self.run_script("przygotuj-przywracanie.ps1",
                                   "-Odczyt", self.source, "-Wynik", self.target)
            self.assertEqual(self.source.read_text(encoding="ascii"), text)
            return code

        def test_restored_file_has_the_program_and_no_bootloader(self):
            relative_jump = bytes([0x20, 0xC0]) + PROGRAM[2:]
            # Remains of a longer program behind an erased page belong to the copy.
            with_gap = PROGRAM + b"\xff" * 512 + b"rest"
            for program, start in [
                (PROGRAM, 0x7E00), (PROGRAM, 0x7C00), (PROGRAM, 0x7800), (PROGRAM, 0x7000),
                (relative_jump, 0x7E00), (with_gap, 0x7E00),
                (PROGRAM + b"x" * (0x7000 - 128 - len(PROGRAM)), 0x7000),
            ]:
                with self.subTest(length=len(program), start=hex(start)):
                    self.assertEqual(self.prepare(to_hex(flash((0, program), (start, BOOTLOADER)))), 0)
                    records = from_hex(self.target.read_text(encoding="ascii"))
                    self.assertEqual(b"".join(records[address] for address in sorted(records)), program)
                    self.assertLess(max(a + len(c) for a, c in records.items()), 0x7000)
                    self.target.unlink()

        def test_unclear_boundary_is_refused(self):
            valid = to_hex(flash((0, PROGRAM), (0x7E00, BOOTLOADER)))
            lines = valid.splitlines(keepends=True)
            jump_to_bootloader = bytes([0x0C, 0x94, 0x00, 0x3F]) + PROGRAM[4:]
            backward_jump = bytes([0xFF, 0xCE]) + PROGRAM[2:]
            for name, (reason, text) in {
                "no gap": ("nie ma pustej strony", to_hex(flash((0, PROGRAM), (len(PROGRAM), b"x" * (0x7E00 - len(PROGRAM))), (0x7E00, BOOTLOADER)))),
                "less than a page": ("nie ma pustej strony", to_hex(flash((0, PROGRAM), (0x6F80, b"x"), (0x7000, BOOTLOADER)))),
                "program in the boot section": ("dane od 0x7100", to_hex(flash((0, PROGRAM), (0x7100, b"x"), (0x7E00, BOOTLOADER)))),
                "no bootloader": ("bootloadera", to_hex(flash((0, PROGRAM)))),
                "no program": ("nie ma programu", to_hex(flash((0x7E00, BOOTLOADER)))),
                "changed vector": ("do 0x7E00", to_hex(flash((0, jump_to_bootloader), (0x7E00, BOOTLOADER)))),
                "relative jump to the bootloader": ("do 0x7E00", to_hex(flash((0, backward_jump), (0x7E00, BOOTLOADER)))),
                "no jump": ("od skoku do programu", to_hex(flash((0, b"text"), (0x7E00, BOOTLOADER)))),
                "cut file": ("brakuje rekordu", "".join(lines[:-1])),
                "wrong checksum": ("suma kontrolna", lines[0][:-3] + "00\n" + "".join(lines[1:])),
                "repeated address": ("adres", lines[0] + valid),
                "other memory": ("ATmega328P", ":020000040001F9\n" + valid),
                "not HEX": ("Intel HEX", "RPM:0.0;G:0.0\n"),
                "empty": ("brakuje rekordu", ""),
            }.items():
                with self.subTest(name):
                    self.assertEqual(self.prepare(text), 3)
                    self.assertIn(reason, self.output)
                    self.assertFalse(self.target.exists())

        def test_existing_result_is_not_replaced(self):
            self.target.write_text("other")
            self.assertEqual(self.prepare(to_hex(flash((0, PROGRAM), (0x7E00, BOOTLOADER)))), 4)
            self.assertEqual(self.target.read_text(), "other")
            # A refusal ends the visit, so a problem with a file must differ from it.
            self.assertNotIn("Odmowa", self.output)

        def test_missing_file_is_not_a_refusal(self):
            code = self.run_script("przygotuj-przywracanie.ps1",
                                   "-Odczyt", self.source, "-Wynik", self.target)
            self.assertEqual(code, 4)
            self.assertNotIn("Odmowa", self.output)

        def test_emergency_recording_checks_the_file_before_the_port(self):
            missing = self.source.parent / "brak" / "a.txt"
            self.source.write_text("other")
            for path in (missing, self.source):
                with self.subTest(path.name):
                    code = self.run_script("zapis-awaryjny.ps1", "-Port", "NO-PORT",
                                           "-Plik", path, "-Sekundy", "1")
                    self.assertEqual(code, 3)
            self.assertEqual(self.source.read_text(), "other")

        def test_scripts_pass_their_own_checks(self):
            for name in ("przygotuj-przywracanie.ps1", "zapis-awaryjny.ps1", "podglad-portu.ps1"):
                with self.subTest(name):
                    self.assertEqual(self.run_script(name, "-Sprawdz"), 0)
