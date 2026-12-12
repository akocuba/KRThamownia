#include "HX711.h"

// --- HX711 / tensometr ---
#define HX_DOUT 6
#define HX_CLK 5

HX711 scale;

long zeroFactor = 0;
const uint8_t TARE_SAMPLES = 20;
uint8_t tareCount = 0;
long tareSum = 0;  // 20 odczytów 24-bitowych mieści się w signed long.
bool taring = true;
bool fresh = false;
unsigned long acquiredMs = 0, sequenceNumber = 0;
float acquiredRpm = 0;

// Kalibracja:
// 160800 diff = 750 g
// 1 g = 214.4 jednostki
const float calibrationFactor = 214.4;


// --- HALL KY-003 ---
#define HALL_PIN 2

volatile unsigned long hallPulses = 0;
volatile unsigned long lastPulseMicros = 0;
volatile unsigned long pulseIntervalMicros = 0;

const int MAGNETS_PER_REV = 1;

// Ignorujemy fałszywe impulsy krótsze niż 1 ms.
// Przy 15500 RPM jeden obrót trwa ok. 3870 us, więc 1000 us jest bezpieczne.
const unsigned long MIN_PULSE_INTERVAL_US = 1000;

// Jeśli przez 1 sekundę nie było impulsu, RPM = 0
const unsigned long RPM_TIMEOUT_US = 1000000;

// Wysyłanie danych do PC
const unsigned long SEND_INTERVAL_MS = 200;
unsigned long lastSendTime = 0;

float lastGrams = 0.0;


void hallInterrupt() {
  unsigned long now = micros();

  if (lastPulseMicros == 0) {
    lastPulseMicros = now;
    hallPulses++;
    return;
  }

  unsigned long interval = now - lastPulseMicros;

  if (interval >= MIN_PULSE_INTERVAL_US) {
    pulseIntervalMicros = interval;
    lastPulseMicros = now;
    hallPulses++;
  }
}


void setup() {
  Serial.begin(115200);

  // Hall
  pinMode(HALL_PIN, INPUT_PULLUP);
  attachInterrupt(digitalPinToInterrupt(HALL_PIN), hallInterrupt, FALLING);

  // HX711
  scale.begin(HX_DOUT, HX_CLK);

}


float currentRpm() {
  noInterrupts();
  unsigned long interval = pulseIntervalMicros;
  unsigned long last = lastPulseMicros;
  interrupts();
  if (interval == 0 || micros() - last > RPM_TIMEOUT_US) return 0;
  return 60000000.0 / interval / MAGNETS_PER_REV;
}


void readCommands() {
  while (Serial.available()) {
    char c = Serial.read();
    if (c == 't' || c == 'T') {
      taring = true;
      tareCount = 0;
      tareSum = 0;
      fresh = false;
    }
    if (c == 'r' || c == 'R') {
      noInterrupts();
      hallPulses = lastPulseMicros = pulseIntervalMicros = 0;
      interrupts();
      fresh = false;
      Serial.println("RPM_RESET_OK");
    }
  }
}


void loop() {
  readCommands();
  if (scale.is_ready()) {
    long raw = scale.read();
    if (taring) {
      tareSum += raw;
      if (++tareCount == TARE_SAMPLES) {
        zeroFactor = tareSum / TARE_SAMPLES;
        taring = false;
        Serial.println("TARE_OK");
      }
    } else {
      lastGrams = (raw - zeroFactor) / calibrationFactor;
      acquiredMs = millis();
      acquiredRpm = currentRpm();
      fresh = true;
    }
  }

  unsigned long now = millis();
  if (now - lastSendTime < SEND_INTERVAL_MS) return;
  lastSendTime = now;
  bool valid = !taring && fresh && now - acquiredMs <= SEND_INTERVAL_MS;
  Serial.print("RPM:");
  Serial.print(valid ? acquiredRpm : currentRpm(), 1);
  Serial.print(";G:");
  Serial.print(valid ? lastGrams : 0.0, 1);
  Serial.print(";MS:");
  Serial.print(valid ? acquiredMs : now);
  Serial.print(";SEQ:");
  Serial.print(sequenceNumber++);
  Serial.print(";STATE:");
  Serial.println(taring ? "TARING" : (valid ? "OK" : "STALE"));
  fresh = false;
}
