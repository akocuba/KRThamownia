#pragma once
// The conversion itself is read by the sketch through the pins, see simulate.cpp.
extern bool ready;
struct HX711 {
    void begin(int, int) {}
    bool is_ready() { return ready; }
};
