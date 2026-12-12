// MOCK HAMOWNI
// Wysyła dane w formacie:
// RPM:1234.5;G:750.0

const unsigned long SEND_INTERVAL_MS = 200;
unsigned long lastSendTime = 0;

// Czas jednego cyklu mocka
// 0-12 s  -> rozpędzanie
// 12-15 s -> spadek obrotów
// 15-18 s -> postój
const unsigned long CYCLE_TIME_MS = 18000;

float lerp(float a, float b, float t) {
  return a + (b - a) * t;
}

void setup() {
  Serial.begin(115200);
}

unsigned long sequenceNumber = 0;
float tareOffset = 0;
bool tarePending = false;
bool resetPending = false;

void loop() {
  while (Serial.available()) {
    char c = Serial.read();
    if (c == 't' || c == 'T') tarePending = true;
    if (c == 'r' || c == 'R') resetPending = true;
  }
  unsigned long now = millis();

  if (now - lastSendTime >= SEND_INTERVAL_MS) {
    lastSendTime = now;

    unsigned long cycleTime = now % CYCLE_TIME_MS;

    float rpm = 0.0;
    float grams = 0.0;

    // --- RPM ---
    if (cycleTime < 12000) {
      // rozpędzanie od 0 do 15500 RPM przez 12 sekund
      float t = cycleTime / 12000.0;
      rpm = lerp(0.0, 15500.0, t);
    } else if (cycleTime < 15000) {
      // spadek obrotów od 15500 do 0 przez 3 sekundy
      float t = (cycleTime - 12000) / 3000.0;
      rpm = lerp(15500.0, 0.0, t);
    } else {
      // postój
      rpm = 0.0;
    }

    // --- NACISK / WAGA W GRAMACH ---
    // Udajemy charakterystykę silnika:
    // nisko: mało
    // środek/góra: więcej
    // bardzo wysoko: lekki spadek
    if (rpm < 1500) {
      grams = 0.0;
    } else if (rpm < 5000) {
      float t = (rpm - 1500.0) / (5000.0 - 1500.0);
      grams = lerp(300.0, 3500.0, t);
    } else if (rpm < 10000) {
      float t = (rpm - 5000.0) / (10000.0 - 5000.0);
      grams = lerp(3500.0, 6200.0, t);
    } else if (rpm < 13000) {
      float t = (rpm - 10000.0) / (13000.0 - 10000.0);
      grams = lerp(6200.0, 5800.0, t);
    } else {
      float t = (rpm - 13000.0) / (15500.0 - 13000.0);
      grams = lerp(5800.0, 4200.0, t);
    }

    // Mały sztuczny szum, żeby wykres nie był idealnie komputerowy
    float noise = random(-80, 81);
    grams += noise;

    if (grams < 0) {
      grams = 0;
    }

    // --- WYSYŁANIE W DOKŁADNYM FORMACIE ---
    if (tarePending) {
      tareOffset = grams;
      tarePending = false;
      Serial.println("TARE_OK");
    }
    if (resetPending) {
      rpm = 0;
      resetPending = false;
      Serial.println("RPM_RESET_OK");
    }
    Serial.print("RPM:");
    Serial.print(rpm, 1);

    Serial.print(";G:");
    Serial.print(grams - tareOffset, 1);
    Serial.print(";MS:");
    Serial.print(now);
    Serial.print(";SEQ:");
    Serial.print(sequenceNumber++);
    Serial.println(";STATE:OK");
  }
}