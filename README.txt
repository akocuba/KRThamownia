HAMOWNIA — URUCHOMIENIE I TESTY

Windows
  EXE nie jest wersjonowany. Po zbudowaniu znajdziesz go w dist\hamownia.exe.
  Ze źródeł: Python 3.13 z Tkinterem. W katalogu projektu wykonaj:
    python -m venv .venv
    .\.venv\Scripts\python -m pip install -r requirements.txt
    .\.venv\Scripts\python hamownia.py
  Budowanie EXE:
    .\.venv\Scripts\python -m PyInstaller --clean --noconfirm hamownia.spec

Arduino
  W Arduino IDE wybierz model swojej płytki i jej port COM.
  Zainstaluj HX711 Arduino Library (bogde) 0.7.5 przez menedżer bibliotek.
  Otwórz hamownia_arduino_gotowy\hamownia_arduino_gotowy.ino i wybierz Wgraj.
  Do symulacji na drugiej płytce służy hamownia_arduino_mock.
  Ustawienia istniejącego stanowiska: DOUT 6, SCK 5, Hall 2, jeden magnes na obrót,
  214,4 jednostki na gram. Kompilację sprawdzono dla Uno / ATmega328P.
  Przy starcie i po poleceniu tary pozostaw nieobciążony tensometr na 20 odczytów.
  PC potwierdzi zakończenie tary po odebraniu TARE_OK.

Pomiar i CSV
  Wybierz port, połącz, ustaw długość ramienia w metrach i rozpocznij pomiar.
  Próbki od 300 RPM trafiają do pomiaru. Stop zachowuje je do zapisu.
  Pole G zachowuje znak. Do wyliczenia siły domyślnie używana jest wartość bezwzględna.
  Nowy firmware wysyła MS (millis odczytu), SEQ (numer wysłanej ramki)
  oraz STATE (OK, TARING lub STALE). Do zapisu trafiają tylko ważne próbki.
  Linie P, W i Z to surowe dane czujników (docs/protocol.md). Program w Pythonie
  je pomija i pokazuje tylko w polu Raw.
  Dla pierwszej ramki czas pomiaru uwzględnia odstęp od Startu do odbioru na PC.
  Kolejne odstępy pochodzą z zegara urządzenia. Braki SEQ są zliczane.
  Stary format RPM/G pozostaje obsługiwany z czasem odbioru na PC.
  Starszy firmware nie przesyła stanu HX711 ani potwierdzenia tary.
  CSV zachowuje separator średnik, UTF-8 z BOM i pierwotne osiem kolumn.
  Na końcu dodano device_ms i device_seq. Dla starego firmware są puste.
  Do porównania wykresów można wczytywać także poprzednie CSV.

Nagrywanie surowych danych (hamownia-cli, Rust)
  Budowanie w katalogu rust: cargo build --release
  Program: rust\target\release\hamownia-cli.exe
    hamownia-cli devices
    hamownia-cli probe COM3
    hamownia-cli record COM3 nagranie.krt --duration 60
    hamownia-cli record COM3 pomiar.krt --arm 0.5 --gear 6 --duration 60
    hamownia-cli replay nagranie.krt
    hamownia-cli replay dawny-pomiar.krt --gear 6
    hamownia-cli recover nagranie.krt kopia.krt
  Odciąż tensometr przed probe i record, bo połączenie zwykle uruchamia tarę.
  Obciąż dopiero po komunikacie "Można obciążyć". Enter kończy nagranie.
  Nowy szkic przysyła też surowe dane czujników. Podsumowanie podaje ich liczbę
  i straty ("Surowe dane").
  --arm z --gear wykonuje jeden pomiar z ramieniem w metrach i podanym biegiem.
  Łańcuch inny niż 14/52 podaj przez --chain, np. --chain 15/52. Start następuje sam po
  tarze, a czas liczy się od Startu. Wymaga formatu z polem STATE.
  Ctrl+C przerywa je bez zamknięcia pliku. Jeśli replay zgłosi potrzebę
  odzyskania, użyj recover. Nie usuwaj wtedy pliku nagranie.krt-journal.

Program z oknem (hamownia-desktop, Rust)
  Budowanie jak wyżej. Program: rust\target\release\hamownia-desktop.exe
  Przed Startem podaj ramię i wybierz bieg, na którym pracuje silnik.
  Bez płytki, z portami próbnymi (w katalogu rust):
    cargo run --locked -p hamownia-desktop --example test_window

Wizyta na stanowisku
  Komplet bez instalacji: python tools\build_visit_folder.py --board-copy ODCZYT.hex
  ODCZYT.hex to pamięć płytki z pierwszej wizyty. Wynik: dist\wizyta-2. Kroki opisuje INSTRUKCJA.txt w tym folderze.

Testy w katalogu projektu
    python -m unittest discover -s tests -v
  Testy aplikacji używają kontrolowanego portu i zastępników widżetów.
  Testy obu szkiców wymagają g++ z obsługą C++17 w PATH. Przy jego braku
  unittest je pomija. Sprzęt USB nie jest potrzebny.
