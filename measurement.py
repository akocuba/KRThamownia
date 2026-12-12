"""Próbki, obliczenia i protokół hamowni (bez zależności GUI)."""
from dataclasses import dataclass
from math import isfinite


def number(text):
    value = float(str(text).strip().replace(",", "."))
    if not isfinite(value):
        raise ValueError("Wartość musi być skończona.")
    return value


def arm_length(text):
    value = number(text)
    if value <= 0:
        raise ValueError("Długość ramienia musi być dodatnia.")
    return value


@dataclass(frozen=True)
class Sample:
    time_s: float
    rpm: float
    grams: float
    force_n: float
    torque_nm: float
    power_km: float
    arm_length_m: float
    device_ms: int | None
    device_seq: int | None


def calculate(elapsed, rpm, grams, arm, ms=None, seq=None, absolute=True):
    force = (abs(grams) if absolute else grams) * 9.80665 / 1000
    torque = force * arm
    power = rpm * torque / 7023.5
    if not all(map(isfinite, (force, torque, power))):
        raise ValueError("Przekroczony zakres obliczeń.")
    return Sample(elapsed, rpm, grams, force, torque, power, arm, ms, seq)


class Run:
    def __init__(self):
        self.samples = []
        self.max_torque = None
        self.max_power = None
        self.saved_count = 0

    def append(self, sample):
        self.samples.append(sample)
        if self.max_torque is None or sample.torque_nm > self.max_torque.torque_nm:
            self.max_torque = sample
        if self.max_power is None or sample.power_km > self.max_power.power_km:
            self.max_power = sample


class Lines:
    """Zachowuje fragment ramki pomiędzy odczytami portu."""
    def __init__(self):
        self.tail = bytearray()
        self.discard = False

    def feed(self, chunk):
        parts = chunk.split(b"\n")
        for index, part in enumerate(parts):
            if len(self.tail) + len(part) > 256:
                self.discard = True
            if not self.discard:
                self.tail.extend(part)
            if index < len(parts) - 1:
                if not self.discard:
                    yield self.tail.decode("ascii", errors="replace").strip()
                self.tail.clear()
                self.discard = False


def counter(text):
    value = int(text)
    if not 0 <= value < 2**32:
        raise ValueError("Licznik poza zakresem.")
    return value


def parse(line):
    fields = dict(part.split(":", 1) for part in line.split(";"))
    fields = {k.strip().upper(): v.strip() for k, v in fields.items()}
    rpm, grams = number(fields["RPM"]), number(fields["G"])
    if rpm < 0:
        raise ValueError("Ujemne RPM.")
    if fields.keys().isdisjoint({"MS", "SEQ", "STATE"}):
        return rpm, grams, None, None, "LEGACY"
    return rpm, grams, counter(fields["MS"]), counter(fields["SEQ"]), fields["STATE"]
