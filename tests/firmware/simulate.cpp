#include <iostream>
#include <sstream>
#include <string>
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
    void print(float v, int) { print(v); }
    template<class T> void println(T v) { print(v); print('\n'); }
    void println(float v, int) { println(v); }
} Serial;
#ifdef MOCK_SKETCH
#include "../../hamownia_arduino_mock/hamownia_arduino_mock.ino"
#else
#include "../../hamownia_arduino_gotowy/hamownia_arduino_gotowy.ino"
#endif
int main() {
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
