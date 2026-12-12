#pragma once
#include <cstdint>
extern bool ready;
extern long raw;
struct HX711 {
    void begin(int, int) {}
    bool is_ready() { return ready; }
    long read() { ready = false; return raw; }
    long read_average(int) { return read(); }
};
