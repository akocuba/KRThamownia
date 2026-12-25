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

const int MAGNETS_PER_REV = 1;

// Najkrótszy możliwy obrót to ok. 3870 us (15500 RPM).
const uint32_t MIN_PULSE_INTERVAL_US = 1000;

// Fałszywe zbocze przychodzi po 13-15% obrotu, niezależnie od prędkości.
// Granica 1/4 działa też po dwóch zgubionych impulsach z rzędu, gdy
// poprzedni odstęp obejmuje trzy obroty.
const uint8_t MIN_INTERVAL_PART = 4;

// Jeśli przez 1 sekundę nie było impulsu, RPM = 0
const uint32_t RPM_TIMEOUT_US = 1000000;

// Pierwsze odstępy po starcie mogą zaczynać się od fałszywego zbocza.
const uint8_t PULSES_BEFORE_RPM = 5;
volatile uint8_t acceptedPulses = 0;  // Nie rośnie powyżej PULSES_BEFORE_RPM.
volatile uint32_t lastPulseMicros = 0;
volatile uint32_t intervals[3];  // Od najnowszego.


// --- Dane surowe: każde zbocze i każdy odczyt HX711 ---
// micros() na Uno zwraca wielokrotność 4, więc bit 0 przechowuje kierunek.
const uint32_t RISING_EDGE = 1;
const uint8_t EDGE_CAPACITY = 128;  // Potęga dwójki, bo indeksy się zawijają.
volatile uint32_t edges[EDGE_CAPACITY];
volatile uint8_t edgeHead = 0, edgeTail = 0;
volatile uint16_t edgeCount = 0;   // Wszystkie zbocza, także utracone.
volatile bool edgesLost = false;   // Zapis wraca dopiero po opróżnieniu bufora.
volatile uint32_t lastLostEdge = 0;
uint16_t nextEdgeNumber = 0;       // Numer zbocza na pozycji edgeTail.

struct Reading {
  uint16_t number;
  uint32_t micros;
  long raw;
};
const uint8_t READING_CAPACITY = 4;
Reading readings[READING_CAPACITY];
uint8_t readingHead = 0, readingTail = 0;
uint16_t readingCount = 0;  // Wszystkie odczyty, także utracone.

bool zeroChanged = false;
uint32_t zeroMicros = 0;

// Cała linia z CR LF mieści się w buforze nadawczym Uno (63 bajty),
// więc jej wysłanie nigdy nie czeka.
const uint8_t RAW_LINE_SIZE = 62;
const uint8_t RAW_LINE_END = 5;  // "*5C\r\n"
char rawLine[RAW_LINE_SIZE];
uint8_t rawLength = 0;

// Zbocza czekają na pełniejszą linię, ale najwyżej tyle.
const uint8_t EDGES_PER_LINE = 12;
const uint32_t EDGE_WAIT_US = 100000;


// Wysyłanie danych do PC
const unsigned long SEND_INTERVAL_MS = 200;
// Pełny bufor nadawczy opróżnia się w 5,5 ms. Dane surowe zostawiają go
// pustym na początek ramki.
const unsigned long QUIET_BEFORE_FRAME_MS = 6;
unsigned long lastSendTime = 0;

float lastGrams = 0.0;


void hallInterrupt() {
  uint32_t now = micros();
  bool rising = digitalRead(HALL_PIN);
  storeEdge(now, rising);
  if (!rising) filterPulse(now);
}


void storeEdge(uint32_t now, bool rising) {
  uint32_t edge = (now & ~RISING_EDGE) | (rising ? RISING_EDGE : 0);
  edgeCount++;
  if (edgesLost || (uint8_t)(edgeHead - edgeTail) == EDGE_CAPACITY) {
    edgesLost = true;
    lastLostEdge = edge;
    return;
  }
  edges[edgeHead % EDGE_CAPACITY] = edge;
  edgeHead++;
}


// Wpływa tylko na RPM. Pominięte zbocze jest już w danych surowych.
void filterPulse(uint32_t now) {
  uint32_t interval = now - lastPulseMicros;
  if (acceptedPulses > 0 && interval > RPM_TIMEOUT_US) acceptedPulses = 0;
  if (acceptedPulses > 0) {
    if (interval < MIN_PULSE_INTERVAL_US) return;
    if (acceptedPulses > 1 && interval < intervals[0] / MIN_INTERVAL_PART) return;
    intervals[2] = intervals[1];
    intervals[1] = intervals[0];
    intervals[0] = interval;
  }
  lastPulseMicros = now;
  if (acceptedPulses < PULSES_BEFORE_RPM) acceptedPulses++;
}


void setup() {
  Serial.begin(115200);

  // Hall
  pinMode(HALL_PIN, INPUT_PULLUP);
  attachInterrupt(digitalPinToInterrupt(HALL_PIN), hallInterrupt, CHANGE);

  // HX711
  scale.begin(HX_DOUT, HX_CLK);

}


float currentRpm() {
  noInterrupts();
  // Bez tego po 71 minutach postoju licznik micros() udałby świeży impuls.
  if (micros() - lastPulseMicros > RPM_TIMEOUT_US) acceptedPulses = 0;
  bool known = acceptedPulses == PULSES_BEFORE_RPM;
  uint32_t a = intervals[0], b = intervals[1], c = intervals[2];
  interrupts();
  if (!known) return 0;
  return 60000000.0 / middle(a, b, c) / MAGNETS_PER_REV;
}


uint32_t middle(uint32_t a, uint32_t b, uint32_t c) {
  if (a > b) { uint32_t swap = a; a = b; b = swap; }
  if (c <= a) return a;
  return c < b ? c : b;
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
      acceptedPulses = 0;
      interrupts();
      fresh = false;
      Serial.println("RPM_RESET_OK");
    }
  }
}


void readScale() {
  uint32_t now = micros();
  long raw = readConversion();
  storeReading(now, raw);
  if (taring) {
    tareSum += raw;
    if (++tareCount == TARE_SAMPLES) {
      zeroFactor = tareSum / TARE_SAMPLES;
      taring = false;
      zeroChanged = true;
      zeroMicros = now;
      Serial.println("TARE_OK");
    }
  } else {
    lastGrams = (raw - zeroFactor) / calibrationFactor;
    acquiredMs = millis();
    acquiredRpm = currentRpm();
    fresh = true;
  }
}


// Zastępuje HX711::read, które wyłącza przerwania na cały odczyt, więc
// opóźnia i zlewa zbocza. HX711 wymaga tylko, żeby stan wysoki zegara był
// krótszy niż 50 us. 25. impuls wybiera kanał A i wzmocnienie 128.
long readConversion() {
  uint32_t value = 0;
  for (uint8_t i = 0; i < 25; i++) {
    noInterrupts();
    digitalWrite(HX_CLK, HIGH);
    bool bit = digitalRead(HX_DOUT);
    digitalWrite(HX_CLK, LOW);
    interrupts();
    if (i < 24) value = value << 1 | bit;
  }
  if (value & 0x800000) value |= 0xFF000000;
  return (int32_t)value;
}


void storeReading(uint32_t now, long raw) {
  uint16_t number = readingCount++;
  if ((uint8_t)(readingHead - readingTail) == READING_CAPACITY) return;
  Reading &reading = readings[readingHead++ % READING_CAPACITY];
  reading.number = number;
  reading.micros = now;
  reading.raw = raw;
}


void loop() {
  readCommands();
  if (scale.is_ready()) readScale();

  unsigned long now = millis();
  if (now - lastSendTime < SEND_INTERVAL_MS) {
    sendRawLine();
    return;
  }
  lastSendTime = now;
  sendFrame(now);
}


void sendFrame(unsigned long now) {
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


// Linie P, W i Z nie mają dwukropka, więc aplikacja w Pythonie je pomija.
void sendRawLine() {
  // Następna linia powstaje w czasie wysyłania poprzedniej.
  if (rawLength == 0) prepareRawLine();
  if (rawLength == 0 || Serial.availableForWrite() < rawLength || isFrameNear()) return;
  Serial.write(rawLine, rawLength);
  rawLength = 0;
}


bool isFrameNear() {
  return millis() - lastSendTime >= SEND_INTERVAL_MS - QUIET_BEFORE_FRAME_MS;
}


void prepareRawLine() {
  if (zeroChanged) {
    zeroChanged = false;
    prepareZeroLine();
  } else if (readingHead != readingTail) {
    prepareReadingLine(readings[readingTail++ % READING_CAPACITY]);
  } else if (areEdgesDue()) {
    prepareEdgeLine();
  }
}


void prepareZeroLine() {
  appendChar('Z');
  appendHex(zeroMicros, 8);
  appendChar(' ');
  appendSigned(zeroFactor);
  appendChar(' ');
  uint32_t tenths = calibrationFactor * 10 + 0.5;
  appendNumber(tenths / 10);
  appendChar('.');
  appendNumber(tenths % 10);
  finishRawLine();
}


void prepareReadingLine(const Reading &reading) {
  appendChar('W');
  appendHex(reading.number, 4);
  appendHex(reading.micros, 8);
  appendChar(' ');
  appendSigned(reading.raw);
  finishRawLine();
}


bool areEdgesDue() {
  uint8_t waiting = edgeHead - edgeTail;
  if (waiting == 0) {
    resumeEdges();
    return false;
  }
  // Po utracie czekające zbocza wychodzą od razu, bo blokują dalszy zapis.
  return waiting >= EDGES_PER_LINE || edgesLost ||
         (uint32_t)(micros() - edges[edgeTail % EDGE_CAPACITY]) >= EDGE_WAIT_US;
}


// Bufor jest pusty. Ostatnie utracone zbocze wraca do niego ze swoim numerem,
// więc lukę widać także wtedy, gdy po niej czujnik milczy.
void resumeEdges() {
  noInterrupts();
  if (edgesLost && edgeHead == edgeTail) {
    nextEdgeNumber = edgeCount - 1;
    edges[edgeHead % EDGE_CAPACITY] = lastLostEdge;
    edgeHead++;
    edgesLost = false;
  }
  interrupts();
}


void prepareEdgeLine() {
  appendChar('P');
  appendHex(nextEdgeNumber, 4);
  uint32_t previous = 0;
  for (bool first = true; edgeHead != edgeTail; first = false) {
    uint32_t edge = edges[edgeTail % EDGE_CAPACITY];
    uint32_t time = edge & ~RISING_EDGE;
    if (!first && rawLength + 1 + countDigits(time - previous) > RAW_LINE_SIZE - RAW_LINE_END) break;
    appendChar(edge & RISING_EDGE ? '+' : '-');
    if (first) {
      appendHex(time, 8);
    } else {
      appendNumber(time - previous);
    }
    previous = time;
    edgeTail++;
    nextEdgeNumber++;
  }
  finishRawLine();
}


void finishRawLine() {
  uint8_t sum = checksum(rawLine, rawLength);
  appendChar('*');
  appendHex(sum, 2);
  appendChar('\r');
  appendChar('\n');
}


// CRC-8 z wielomianem 0x07 i wartością początkową 0.
uint8_t checksum(const char *text, uint8_t length) {
  uint8_t sum = 0;
  for (uint8_t i = 0; i < length; i++) {
    sum ^= (uint8_t)text[i];
    for (uint8_t bit = 0; bit < 8; bit++) sum = sum & 0x80 ? sum << 1 ^ 0x07 : sum << 1;
  }
  return sum;
}


void appendSigned(long value) {
  if (value < 0) appendChar('-');
  appendNumber(value < 0 ? -(uint32_t)value : value);
}


void appendNumber(uint32_t value) {
  uint8_t digits = countDigits(value);
  char *next = rawLine + rawLength + digits;
  for (; value > 0xFFFF; value /= 10) *--next = '0' + value % 10;
  // Dzielenie 16-bitowe jest na Uno kilka razy szybsze.
  uint16_t rest = value;
  for (; next > rawLine + rawLength; rest /= 10) *--next = '0' + rest % 10;
  rawLength += digits;
}


uint8_t countDigits(uint32_t value) {
  uint8_t digits = 1;
  for (uint32_t limit = 10; digits < 10 && value >= limit; limit *= 10) digits++;
  return digits;
}


void appendHex(uint32_t value, uint8_t digits) {
  while (digits > 0) appendChar("0123456789ABCDEF"[value >> 4 * --digits & 0xF]);
}


void appendChar(char c) {
  rawLine[rawLength++] = c;
}
