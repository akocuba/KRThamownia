// Runs the real code of a sketch with a simulated clock, pins and serial port.
//
// Without arguments: fixed scenarios with exact output of the sketch.
// "timed": reads a scenario from standard input, see run_timed.
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <deque>
#include <iostream>
#include <sstream>
#include <string>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif
#include "HX711.h"

const int INPUT_PULLUP = 1, CHANGE = 3, HIGH = 1, LOW = 0;
const int HALL = 2, SCALE_CLOCK = 5, SCALE_DATA = 6;

[[noreturn]] void fail(const std::string& reason) {
    std::cout.flush();
    std::cerr << reason << "\n";
    std::exit(1);
}

// --- Clock, sensor of revolutions and its interrupt ---
struct Edge { uint64_t at; bool high; };
std::deque<Edge> coming_edges;  // Still to come.
uint64_t now_us = 0;
uint64_t interrupt_cost_us = 0;
bool hall_high = true, hall_read_high = true, interrupts_on = true, interrupt_waits = false;
void (*interrupt_handler)() = nullptr;
bool timed = false, traced = false;
void trace_rpm();

// Like the processor, remembers only one interrupt while they are disabled.
void serve_interrupt() {
    while (interrupt_waits && interrupts_on && interrupt_handler) {
        interrupt_waits = interrupts_on = false;
        uint64_t at = now_us;
        interrupt_handler();
        if (timed) { std::cout << "NOTICED " << at << " " << (hall_read_high ? '+' : '-') << "\n"; }
        now_us += interrupt_cost_us;
        interrupts_on = true;
        for (; !coming_edges.empty() && coming_edges.front().at <= now_us; coming_edges.pop_front()) {
            hall_high = coming_edges.front().high;
            interrupt_waits = true;
        }
        if (traced) { trace_rpm(); }
    }
}
void advance(uint64_t us) {
    uint64_t end = now_us + us;
    while (!coming_edges.empty() && coming_edges.front().at <= end) {
        now_us = std::max(now_us, coming_edges.front().at);
        hall_high = coming_edges.front().high;
        coming_edges.pop_front();
        interrupt_waits = true;
        serve_interrupt();
    }
    now_us = std::max(now_us, end);
}
// 32 bits as on Uno. A 64-bit long on Linux would break differences after the wrap.
uint32_t millis() { return static_cast<uint32_t>(now_us / 1000); }
// A real Uno counts in steps of 4 us.
uint32_t micros() { return static_cast<uint32_t>(now_us) & ~3u; }
void delay(unsigned long ms) { advance(ms * 1000); }
void noInterrupts() { interrupts_on = false; }
void interrupts() { interrupts_on = true; serve_interrupt(); }
void pinMode(int, int) {}
int digitalPinToInterrupt(int n) { return n; }
void attachInterrupt(int, void (*handler)(), int) { interrupt_handler = handler; }
long random(long, long) { return 0; }

// --- HX711 behind its two pins ---
bool ready = false;
long raw = 100000;
int pin_cost_us = 0, prepare_cost_us = 0, clock_pulses = 0;
bool clock_high = false, data_high = false;
uint64_t clock_rose_at = 0;
void digitalWrite(int pin, int level) {
    advance(pin_cost_us);
    if (pin != SCALE_CLOCK || clock_high == (level == HIGH)) { return; }
    clock_high = level == HIGH;
    if (clock_high) {
        clock_rose_at = now_us;
        // The most significant of 24 bits first. The 25th pulse ends the conversion.
        data_high = clock_pulses < 24 ? raw >> (23 - clock_pulses) & 1 : true;
        ++clock_pulses;
        return;
    }
    if (now_us - clock_rose_at > 50) { fail("HX711 clock high for more than 50 us"); }
    if (clock_pulses == 25) { clock_pulses = 0; ready = false; }
}
int digitalRead(int pin) {
    advance(pin_cost_us);
    if (pin == HALL) { return hall_read_high = hall_high; }
    if (pin == SCALE_DATA) { return clock_pulses ? data_high : !ready; }
    fail("unexpected pin");
}

// --- Serial port with the transmit buffer of an Uno ---
struct SerialStub {
    static const int CAPACITY = 63;
    std::string input;
    double byte_us = 0, free_at = 0;
    std::deque<double> waiting;  // When each byte in the buffer starts to leave it.
    std::string line;
    double line_start = 0;
    uint64_t line_written = 0;

    void begin(long baud) { byte_us = 10e6 / baud; }
    int available() { return input.size(); }
    char read() { char c = input.front(); input.erase(0, 1); return c; }
    // Called by the sketch right after it prepares a raw line.
    int availableForWrite() { advance(prepare_cost_us); return count_free(); }
    int count_free() {
        while (!waiting.empty() && waiting.front() <= now_us) { waiting.pop_front(); }
        return CAPACITY - waiting.size();
    }
    void put(char c) {
        if (!timed) { std::cout << c; return; }
        uint64_t written = now_us;
        while (count_free() == 0) { advance(1); }
        if (line.empty()) { line_written = written; }
        double start = std::max<double>(now_us, free_at);
        free_at = start + byte_us;
        waiting.push_back(start);
        if (line.empty()) { line_start = start; }
        line += c;
        if (c == '\n') {
            std::cout << "TX " << static_cast<uint64_t>(line_start) << " " << line_written << " " << line;
            line.clear();
        }
    }
    void write(const char* text, int length) { while (length-- > 0) { put(*text++); } }
    template<class T> void print(T v) {
        std::ostringstream text;
        text << v;
        write(text.str().c_str(), text.str().size());
    }
    // Same digits as Print::printFloat in the Arduino core: round half up, then truncate.
    void print(double v, int digits) {
        if (v < 0) { print('-'); v = -v; }
        v += 0.5 / std::pow(10.0, digits);
        unsigned long whole = static_cast<unsigned long>(v);
        print(whole);
        print('.');
        for (double rest = v - whole; digits-- > 0;) {
            rest *= 10;
            int digit = static_cast<int>(rest);
            print(digit);
            rest -= digit;
        }
    }
    template<class T> void println(T v) { print(v); print("\r\n"); }
} Serial;

#ifdef MOCK_SKETCH
#include "../../hamownia_arduino_mock/hamownia_arduino_mock.ino"
void trace_rpm() {}
#else
// The Arduino tools add these declarations on their own.
struct Reading;
void storeEdge(uint32_t now, bool rising);
void filterPulse(uint32_t now);
uint32_t middle(uint32_t a, uint32_t b, uint32_t c);
void readScale();
long readConversion();
void storeReading(uint32_t now, long raw);
void sendFrame(unsigned long now);
void sendRawLine();
bool isFrameNear();
void prepareRawLine();
void prepareZeroLine();
void prepareReadingLine(const Reading& reading);
bool areEdgesDue();
void resumeEdges();
void prepareEdgeLine();
void finishRawLine();
uint8_t checksum(const char* text, uint8_t length);
void appendSigned(long value);
void appendNumber(uint32_t value);
uint8_t countDigits(uint32_t value);
void appendHex(uint32_t value, uint8_t digits);
void appendChar(char c);
#include "../../hamownia_arduino_gotowy/hamownia_arduino_gotowy.ino"
void trace_rpm() { std::cout << "RPM " << now_us << " " << currentRpm() << "\n"; }
#endif

void wait_ms(unsigned long ms) { advance(ms * 1000); }
void collect_readings(int count) {
    for (int i = 0; i < count; ++i) {
        wait_ms(20);
        ready = true;
        // Each pass sends at most one raw line.
        for (int pass = 0; pass < 3; ++pass) { loop(); }
    }
}
// A tare requested again before its end, as after a lost confirmation.
void repeat_tare() {
    setup();
    collect_readings(40);
    std::cout << "FIRST_REQUEST\n";
    Serial.input = "t"; collect_readings(15);
    std::cout << "SECOND_REQUEST\n";
    Serial.input = "t"; collect_readings(40);
}
void run_lifecycle() {
    setup();
    wait_ms(200); loop();
    Serial.input = "t"; loop();
    std::cout << "AFTER_REQUEST\n";
    collect_readings(30);
    raw += 214400;
    collect_readings(20);
    std::cout << "NO_SENSOR\n";
    for (int i = 0; i < 15; ++i) { wait_ms(200); ready = false; loop(); }
}

// Settings of a scenario, one per line, times in us since the start:
//   start US            value of the clock at the start, default 0
//   duration US
//   loop US             cost of one pass of loop
//   pin US              cost of one digitalRead or digitalWrite
//   interrupt US        cost of one interrupt
//   prepare US          cost of preparing a raw line
//   scale US            a new conversion of HX711 after each such time
//   load US RAW         value of conversions from that time
//   command US TEXT
//   edge US - | +       falling or rising edge of the sensor
//   trace               also print RPM after each interrupt
// Output: "TX <us> <written us> <line>" when the first byte of the line leaves
// the board and when the sketch wrote it,
// "NOTICED <us> <- or +>" for each interrupt, as the sketch read the pin,
// "READ <us> <raw>" for each new conversion, "RPM <us> <value>" with trace.
void run_timed() {
    struct Change { uint64_t at; std::string value; };
    std::deque<Change> loads, commands;
    uint64_t start = 0, duration = 0, loop_us = 100, scale_us = 0;
    for (std::string line; std::getline(std::cin, line);) {
        std::istringstream words(line);
        std::string name, value;
        uint64_t at = 0;
        words >> name >> at >> value;
        if (name == "start") { start = at; }
        else if (name == "duration") { duration = at; }
        else if (name == "loop") { loop_us = at; }
        else if (name == "pin") { pin_cost_us = at; }
        else if (name == "interrupt") { interrupt_cost_us = at; }
        else if (name == "prepare") { prepare_cost_us = at; }
        else if (name == "scale") { scale_us = at; }
        else if (name == "load") { loads.push_back({start + at, value}); }
        else if (name == "command") { commands.push_back({start + at, value}); }
        else if (name == "edge") { coming_edges.push_back({start + at, value == "+"}); }
        else if (name == "trace") { traced = true; }
        else if (!name.empty()) { fail("unknown setting: " + line); }
    }
    now_us = start;
    timed = true;
    setup();
    uint64_t next_reading = start + scale_us;
    while (now_us < start + duration) {
        for (; !commands.empty() && commands.front().at <= now_us; commands.pop_front()) {
            Serial.input += commands.front().value;
        }
        if (scale_us && now_us >= next_reading) {
            for (; !loads.empty() && loads.front().at <= now_us; loads.pop_front()) {
                raw = std::stol(loads.front().value);
            }
            ready = true;
            std::cout << "READ " << now_us << " " << raw << "\n";
            next_reading += scale_us;
        }
        loop();
        advance(loop_us);
    }
}
int main(int argc, char** argv) {
#ifdef _WIN32
    // Keep the bytes as sent by the sketch, without newline translation.
    _setmode(_fileno(stdout), _O_BINARY);
#endif
    std::string scenario = argc > 1 ? argv[1] : "";
    if (scenario == "timed") { run_timed(); }
    else if (scenario == "repeated-tare") { repeat_tare(); }
    else if (scenario.empty()) { run_lifecycle(); }
    else { fail("unknown scenario"); }
}
