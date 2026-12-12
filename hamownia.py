import csv
import os
import sys
import time
from datetime import datetime
# PyInstaller ustawia ścieżki Tcl/Tk przed startem programu. Ustal ich
# lokalną postać przed załadowaniem DLL Tcl w ograniczonym środowisku Windows.
if os.name == "nt" and getattr(sys, "frozen", False):
    for key in ("TCL_LIBRARY", "TK_LIBRARY"):
        path = os.environ.get(key)
        if path and os.path.splitdrive(path)[0].lower() == os.path.splitdrive(os.getcwd())[0].lower():
            os.environ[key] = os.path.relpath(path).replace(os.sep, "/")

import tkinter as tk
from tkinter import ttk, messagebox, filedialog

import serial
import serial.tools.list_ports
import matplotlib.pyplot as plt
from matplotlib.figure import Figure
from matplotlib.backends.backend_tkagg import FigureCanvasTkAgg

from measurement import Lines, Run, arm_length, calculate, number, parse

BAUD_RATE = 115200
MIN_RPM_TO_RECORD = 300
USE_ABS_FORCE = True
RPM_X_MIN, RPM_X_MAX = 0, 16000
TORQUE_Y_MIN, TORQUE_Y_MAX = 0, 60
POWER_Y_MIN, POWER_Y_MAX = 0, 60

ser = None
after_id = None
measurement_active = False
run = Run()
frames = Lines()
loaded_series = ([], [], [])
device_previous_ms = None
device_previous_seq = None
device_elapsed = None
session_arm = 0.5
connection_start_time = measurement_start_time = 0.0
missing_frames = 0


def list_ports():
    return [port.device for port in serial.tools.list_ports.comports()]


def controls():
    online = ser is not None
    for button, enabled in ((connect_button, not online), (disconnect_button, online),
                            (start_measure_button, online and not measurement_active),
                            (stop_measure_button, measurement_active), (tare_button, online),
                            (rpm_reset_button, online), (clear_measure_button, not measurement_active)):
        button.config(state=tk.NORMAL if enabled else tk.DISABLED)
    port_combo.config(state=tk.DISABLED if online else tk.NORMAL)
    arm_entry.config(state=tk.DISABLED if measurement_active else tk.NORMAL)


def connect():
    global ser, connection_start_time, frames
    port = port_combo.get()
    if not port:
        messagebox.showerror("Błąd", "Wybierz port COM.")
        return
    try:
        ser = serial.Serial(port, BAUD_RATE, timeout=0, write_timeout=0.2)
        ser.reset_input_buffer()
    except (OSError, ValueError) as exc:
        disconnect()
        messagebox.showerror("Błąd połączenia", str(exc))
        return
    frames = Lines()
    connection_start_time = time.monotonic()
    status_var.set(f"Połączono z {port}")
    controls()


def clear_live():
    for var in (time_var, rpm_var, grams_var, force_var, torque_var, power_km_var, arm_used_var):
        var.set("—")


def disconnect(reason="Rozłączono"):
    global ser, measurement_active
    measurement_active = False
    if ser is not None:
        try:
            ser.close()
        except OSError:
            pass
    ser = None
    clear_live()
    raw_line_var.set("—")
    status_var.set(reason)
    measurement_status_var.set("Pomiar zatrzymany")
    controls()


def send(command, text):
    if ser is not None:
        try:
            ser.write(command)
            status_var.set(text)
        except OSError as exc:
            disconnect(f"Błąd portu: {exc}")


def send_tare():
    send(b"t", "Wysłano żądanie tary. Oczekiwanie na potwierdzenie.")


def send_rpm_reset():
    send(b"r", "Wysłano żądanie resetu RPM.")


def can_discard():
    return len(run.samples) == run.saved_count or messagebox.askyesno(
        "Niezapisany pomiar", "Odrzucić niezapisane próbki? Wybierz Nie, aby wrócić i zapisać CSV.")


def start_measurement():
    global measurement_active, measurement_start_time, session_arm, run
    global device_previous_ms, device_previous_seq, device_elapsed, missing_frames
    if ser is None or measurement_active:
        return
    try:
        arm = arm_length(arm_length_var.get())
    except ValueError:
        messagebox.showerror("Ramię [m]", "Podaj dodatnią, skończoną długość ramienia w metrach.")
        return
    if not can_discard():
        return
    run = Run()
    session_arm = arm
    measurement_start_time = time.monotonic()
    device_previous_ms = device_previous_seq = device_elapsed = None
    missing_frames = 0
    measurement_active = True
    measurement_status_var.set("Pomiar aktywny")
    controls()
    update_plots()


def stop_measurement():
    global measurement_active
    measurement_active = False
    measurement_status_var.set("Pomiar zatrzymany")
    controls()


def clear_measurement():
    global run
    if not measurement_active and can_discard():
        run = Run()
        measurement_status_var.set("Pomiar wyczyszczony")
        update_plots()


def clear_loaded_csv():
    global loaded_series
    loaded_series = ([], [], [])
    loaded_file_var.set("Brak")
    update_plots()


def save_measurement_csv():
    if not run.samples:
        messagebox.showwarning("Brak danych", "Nie ma próbek do zapisania.")
        return
    path = filedialog.asksaveasfilename(defaultextension=".csv",
        initialfile=datetime.now().strftime("pomiar_hamownia_%Y-%m-%d_%H-%M-%S.csv"),
        filetypes=[("Pliki CSV", "*.csv"), ("Wszystkie pliki", "*.*")])
    if not path:
        return
    try:
        with open(path, "w", newline="", encoding="utf-8-sig") as file:
            writer = csv.writer(file, delimiter=";")
            writer.writerow(("sample", "time_s", "rpm", "grams", "force_n", "torque_nm",
                             "power_km", "arm_length_m", "device_ms", "device_seq"))
            for i, s in enumerate(run.samples, 1):
                writer.writerow((i, f"{s.time_s:.3f}", f"{s.rpm:.1f}", f"{s.grams:.1f}",
                                 f"{s.force_n:.3f}", f"{s.torque_nm:.3f}", f"{s.power_km:.3f}",
                                 s.arm_length_m, s.device_ms, s.device_seq))
        run.saved_count = len(run.samples)
        status_var.set(f"Zapisano CSV: {path}")
    except OSError as exc:
        messagebox.showerror("Błąd zapisu CSV", str(exc))


def load_measurement_csv():
    global loaded_series
    path = filedialog.askopenfilename(filetypes=[("Pliki CSV", "*.csv"), ("Wszystkie pliki", "*.*")])
    if not path:
        return
    keys = ("rpm", "torque_nm", "power_km")
    series = ([], [], [])
    try:
        with open(path, newline="", encoding="utf-8-sig") as file:
            reader = csv.DictReader(file, delimiter=";")
            if not set(keys).issubset(reader.fieldnames or []):
                raise ValueError("Brak wymaganych kolumn rpm, torque_nm, power_km.")
            for row in reader:
                for values, key in zip(series, keys):
                    values.append(number(row[key]))
    except (OSError, ValueError, csv.Error) as exc:
        messagebox.showerror("Błąd odczytu CSV", str(exc))
        return
    loaded_series = series
    loaded_file_var.set(os.path.basename(path))
    status_var.set(f"Wczytano CSV: {path}")
    update_plots()


def update_plots():
    rpm = [s.rpm for s in run.samples]
    torque_line_current.set_data(rpm, [s.torque_nm for s in run.samples])
    power_line_current.set_data(rpm, [s.power_km for s in run.samples])
    old_rpm, torque, power = loaded_series
    torque_line_loaded.set_data(old_rpm, torque)
    power_line_loaded.set_data(old_rpm, power)
    sample_count_var.set(str(len(rpm)))
    t, p = run.max_torque, run.max_power
    max_torque_var.set(f"{t.torque_nm:.2f} Nm przy {t.rpm:.0f} RPM" if t else "-")
    max_power_var.set(f"{p.power_km:.2f} KM przy {p.rpm:.0f} RPM" if p else "-")
    canvas.draw_idle()


def sample_time(ms, seq, now):
    global device_previous_ms, device_previous_seq, device_elapsed, missing_frames
    elapsed = now - measurement_start_time
    if ms is None or not measurement_active:
        return elapsed
    if device_previous_ms is not None:
        dt = (ms - device_previous_ms) % 2**32
        step = (seq - device_previous_seq) % 2**32
        if step == 0:
            raise ValueError("Powtórzony numer ramki.")
        if dt >= 2**31 or step >= 2**31:
            stop_measurement()
            raise ValueError("Restart licznika Arduino. Pomiar zatrzymany.")
        missing_frames += step - 1
        elapsed = device_elapsed + dt / 1000
        if missing_frames:
            measurement_status_var.set(f"Pomiar aktywny · brakujące ramki: {missing_frames}")
    device_previous_ms, device_previous_seq, device_elapsed = ms, seq, elapsed
    return elapsed


def handle_line(line):
    raw_line_var.set(line)
    if line == "TARE_OK":
        status_var.set("Tara zakończona.")
        return
    if line == "RPM_RESET_OK":
        status_var.set("Potwierdzono reset RPM.")
        return
    if ":" not in line:
        return
    rpm, grams, ms, seq, state = parse(line)
    now = time.monotonic()
    elapsed = sample_time(ms, seq, now)
    time_var.set(f"{now - connection_start_time:.2f} s")
    rpm_var.set(f"{rpm:.1f} RPM")
    if state not in ("OK", "LEGACY"):
        for var in (grams_var, force_var, torque_var, power_km_var):
            var.set("—")
        status_var.set({"STALE": "Brak świeżego odczytu HX711.",
                        "TARING": "Oczekiwanie na tarę HX711."}.get(state, "Nieznany stan HX711."))
        return
    if status_var.get() in ("Brak świeżego odczytu HX711.", "Oczekiwanie na tarę HX711.",
                            "Nieznany stan HX711."):
        status_var.set("Odczyt HX711 prawidłowy.")
    arm = session_arm if measurement_active else arm_length(arm_length_var.get())
    s = calculate(elapsed, rpm, grams, arm, ms, seq, USE_ABS_FORCE)
    grams_var.set(f"{grams:.1f} g")
    force_var.set(f"{s.force_n:.2f} N")
    torque_var.set(f"{s.torque_nm:.2f} Nm")
    power_km_var.set(f"{s.power_km:.2f} KM")
    arm_used_var.set(f"{arm:g} m")
    if measurement_active and rpm >= MIN_RPM_TO_RECORD:
        run.append(s)


def update_reading():
    global after_id
    if ser is not None:
        before = len(run.samples)
        try:
            waiting = ser.in_waiting
            if waiting:
                for line in frames.feed(ser.read(min(waiting, 16384))):
                    try:
                        handle_line(line)
                    except (ValueError, KeyError) as exc:
                        status_var.set(f"Pominięta ramka: {exc}")
        except OSError as exc:
            disconnect(f"Utracono połączenie: {exc}")
        if len(run.samples) != before:
            update_plots()
    after_id = root.after(100, update_reading)


def refresh_ports():
    port_combo.config(values=list_ports())


def close_app():
    if not can_discard():
        return
    if after_id is not None:
        root.after_cancel(after_id)
    disconnect()
    root.destroy()


def main():
    global root, port_combo, connect_button, disconnect_button, start_measure_button, stop_measure_button
    global tare_button, rpm_reset_button, clear_measure_button, arm_entry, arm_length_var, arm_used_var, status_var
    global raw_line_var, time_var, rpm_var, grams_var, force_var, torque_var, power_km_var, measurement_status_var
    global sample_count_var, max_torque_var, max_power_var, loaded_file_var, torque_line_current, power_line_current
    global torque_line_loaded, power_line_loaded, canvas

    root = tk.Tk()
    root.title("Hamownia")

    # Start pełnoekranowy / maksymalizowany
    screen_width = root.winfo_screenwidth()
    screen_height = root.winfo_screenheight()
    root.geometry(f"{screen_width}x{screen_height}+0+0")

    try:
        root.state("zoomed")
    except tk.TclError:
        pass

    root.protocol("WM_DELETE_WINDOW", close_app)


    # --- GŁÓWNY UKŁAD ---
    main_frame = ttk.Frame(root, padding=8)
    main_frame.pack(fill=tk.BOTH, expand=True)


    # --- PASEK GÓRNY ---
    top_bar = ttk.Frame(main_frame)
    top_bar.pack(fill=tk.X, pady=(0, 6))


    # Porty
    ttk.Label(top_bar, text="Port:").pack(side=tk.LEFT, padx=(0, 4))

    port_combo = ttk.Combobox(top_bar, values=list_ports(), width=10)
    port_combo.pack(side=tk.LEFT, padx=3)

    refresh_button = ttk.Button(top_bar, text="Odśwież", command=refresh_ports)
    refresh_button.pack(side=tk.LEFT, padx=3)

    connect_button = ttk.Button(top_bar, text="Połącz", command=connect)
    connect_button.pack(side=tk.LEFT, padx=3)

    disconnect_button = ttk.Button(top_bar, text="Rozłącz", command=disconnect, state=tk.DISABLED)
    disconnect_button.pack(side=tk.LEFT, padx=3)


    ttk.Separator(top_bar, orient=tk.VERTICAL).pack(side=tk.LEFT, fill=tk.Y, padx=10)


    # Długość ramienia
    ttk.Label(top_bar, text="Ramię [m]:").pack(side=tk.LEFT, padx=(0, 4))

    arm_length_var = tk.StringVar(value="0.50")
    arm_entry = ttk.Entry(top_bar, textvariable=arm_length_var, width=7)
    arm_entry.pack(side=tk.LEFT, padx=3)

    ttk.Label(top_bar, text="Użyte:").pack(side=tk.LEFT, padx=(8, 3))

    arm_used_var = tk.StringVar(value="0.50 m")
    ttk.Label(top_bar, textvariable=arm_used_var, font=("Arial", 9, "bold")).pack(side=tk.LEFT, padx=3)


    ttk.Separator(top_bar, orient=tk.VERTICAL).pack(side=tk.LEFT, fill=tk.Y, padx=10)


    # Komendy Arduino
    tare_button = ttk.Button(top_bar, text="Zeruj wagę", command=send_tare)
    tare_button.pack(side=tk.LEFT, padx=3)

    rpm_reset_button = ttk.Button(top_bar, text="Reset RPM", command=send_rpm_reset)
    rpm_reset_button.pack(side=tk.LEFT, padx=3)


    ttk.Separator(top_bar, orient=tk.VERTICAL).pack(side=tk.LEFT, fill=tk.Y, padx=10)


    # Pomiar
    start_measure_button = ttk.Button(top_bar, text="Start pomiaru", command=start_measurement)
    start_measure_button.pack(side=tk.LEFT, padx=3)

    stop_measure_button = ttk.Button(top_bar, text="Stop", command=stop_measurement)
    stop_measure_button.pack(side=tk.LEFT, padx=3)

    clear_measure_button = ttk.Button(top_bar, text="Wyczyść", command=clear_measurement)
    clear_measure_button.pack(side=tk.LEFT, padx=3)

    save_csv_button = ttk.Button(top_bar, text="Zapisz CSV", command=save_measurement_csv)
    save_csv_button.pack(side=tk.LEFT, padx=3)

    load_csv_button = ttk.Button(top_bar, text="Wczytaj CSV", command=load_measurement_csv)
    load_csv_button.pack(side=tk.LEFT, padx=3)

    clear_loaded_button = ttk.Button(top_bar, text="Wyczyść CSV", command=clear_loaded_csv)
    clear_loaded_button.pack(side=tk.LEFT, padx=3)


    # --- ZMIENNE TEKSTOWE ---
    status_var = tk.StringVar(value="Niepołączono")
    raw_line_var = tk.StringVar(value="-")

    time_var = tk.StringVar(value="0.00 s")
    rpm_var = tk.StringVar(value="0.0 RPM")
    grams_var = tk.StringVar(value="0.0 g")
    force_var = tk.StringVar(value="0.00 N")
    torque_var = tk.StringVar(value="0.00 Nm")
    power_km_var = tk.StringVar(value="0.00 KM")

    measurement_status_var = tk.StringVar(value="Pomiar nieaktywny")
    sample_count_var = tk.StringVar(value="0")
    max_torque_var = tk.StringVar(value="-")
    max_power_var = tk.StringVar(value="-")
    loaded_file_var = tk.StringVar(value="Brak")


    # --- MAŁY PANEL LIVE ---
    live_frame = ttk.LabelFrame(main_frame, text="Odczyt live", padding=6)
    live_frame.pack(fill=tk.X, pady=(0, 6))


    def add_live(row, col, label, var):
        base_col = col * 2
        ttk.Label(live_frame, text=label).grid(row=row, column=base_col, sticky="w", padx=(4, 4), pady=2)
        ttk.Label(live_frame, textvariable=var, font=("Arial", 10, "bold")).grid(
            row=row,
            column=base_col + 1,
            sticky="w",
            padx=(0, 18),
            pady=2
        )


    add_live(0, 0, "Czas:", time_var)
    add_live(0, 1, "RPM:", rpm_var)
    add_live(0, 2, "Nacisk:", grams_var)
    add_live(0, 3, "Siła:", force_var)

    add_live(1, 0, "Moment:", torque_var)
    add_live(1, 1, "Moc:", power_km_var)
    add_live(1, 2, "Status:", measurement_status_var)
    add_live(1, 3, "Próbki:", sample_count_var)

    add_live(2, 0, "Max Nm:", max_torque_var)
    add_live(2, 1, "Max KM:", max_power_var)
    add_live(2, 2, "CSV:", loaded_file_var)
    add_live(2, 3, "Raw:", raw_line_var)


    # --- WYKRES ---
    plot_frame = ttk.LabelFrame(main_frame, text="Wykres hamowni", padding=6)
    plot_frame.pack(fill=tk.BOTH, expand=True)

    fig = Figure(figsize=(12, 7))
    ax_torque = fig.subplots()
    ax_power = ax_torque.twinx()

    fig.tight_layout(pad=3.0)

    # Aktualny pomiar
    torque_line_current, = ax_torque.plot(
        [],
        [],
        color="tab:blue",
        linestyle="-",
        linewidth=2,
        label="Moment aktualny [Nm]"
    )

    power_line_current, = ax_power.plot(
        [],
        [],
        color="tab:red",
        linestyle="-",
        linewidth=2,
        label="Moc aktualna [KM]"
    )

    # Wczytany CSV
    torque_line_loaded, = ax_torque.plot(
        [],
        [],
        color="tab:cyan",
        linestyle="--",
        linewidth=1.5,
        label="Moment z CSV [Nm]"
    )

    power_line_loaded, = ax_power.plot(
        [],
        [],
        color="tab:orange",
        linestyle="--",
        linewidth=1.5,
        label="Moc z CSV [KM]"
    )

    ax_torque.set_title("Moment i moc vs RPM")
    ax_torque.set_xlabel("RPM")
    ax_torque.set_ylabel("Moment [Nm]", color="tab:blue")
    ax_power.set_ylabel("Moc [KM]", color="tab:red")

    ax_torque.set_xlim(RPM_X_MIN, RPM_X_MAX)
    ax_torque.set_ylim(TORQUE_Y_MIN, TORQUE_Y_MAX)
    ax_power.set_ylim(POWER_Y_MIN, POWER_Y_MAX)

    ax_torque.grid(True)

    # Legenda łączona z obu osi
    lines = [
        torque_line_current,
        power_line_current,
        torque_line_loaded,
        power_line_loaded
    ]
    labels = [line.get_label() for line in lines]
    ax_torque.legend(lines, labels, loc="upper left")

    canvas = FigureCanvasTkAgg(fig, master=plot_frame)
    canvas.get_tk_widget().pack(fill=tk.BOTH, expand=True)


    # --- STATUS NA DOLE ---
    bottom_bar = ttk.Frame(main_frame)
    bottom_bar.pack(fill=tk.X, pady=(6, 0))

    status_label = ttk.Label(bottom_bar, textvariable=status_var)
    status_label.pack(side=tk.LEFT)


    controls()
    update_reading()
    root.mainloop()

if __name__ == "__main__":
    main()
