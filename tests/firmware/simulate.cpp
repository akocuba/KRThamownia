#include <cmath>
#include <iostream>
#include <sstream>
#include <string>
#ifdef _WIN32
#include <fcntl.h>
#include <io.h>
#endif
#include "HX711.h"
unsigned long ticks = 0;
bool ready = false;
long raw = 100000;
unsigned long millis() { return ticks; }
unsigned long micros() { return ticks * 1000; }
void delay(unsigned long ms) { ticks += ms; }
void noInterrupts() {}
void interrupts() {}
void pinMode(int, int) {}
int digitalPinToInterrupt(int n) { return n; }
void attachInterrupt(int, void (*)(), int) {}
const int INPUT_PULLUP = 1, FALLING = 2;
long random(long, long) { return 0; }
struct SerialStub {
    std::string input;
    void begin(long) {}
    int available() { return input.size(); }
    char read() { char c = input.front(); input.erase(0, 1); return c; }
    template<class T> void print(T v) { std::cout << v; }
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
#else
#include "../../hamownia_arduino_gotowy/hamownia_arduino_gotowy.ino"
#endif
void collect_readings(int count) {
    for (int i = 0; i < count; ++i) { ticks += 20; ready = true; loop(); }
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
int main(int argc, char**) {
#ifdef _WIN32
    // Keep the bytes as sent by the sketch, without newline translation.
    _setmode(_fileno(stdout), _O_BINARY);
#endif
    if (argc > 1) { repeat_tare(); return 0; }
    setup();
    ticks += 200; loop();
    Serial.input = "t"; loop();
    std::cout << "AFTER_REQUEST\n";
    for (int i = 0; i < 30; ++i) { ticks += 20; ready = true; loop(); }
    raw += 214400;
    for (int i = 0; i < 20; ++i) { ticks += 20; ready = true; loop(); }
    std::cout << "NO_SENSOR\n";
    for (int i = 0; i < 15; ++i) { ticks += 200; ready = false; loop(); }
}
