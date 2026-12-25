# Hamownia KRT

[![Hamownia CI](https://github.com/akocuba/KRThamownia/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/akocuba/KRThamownia/actions/workflows/ci.yml)

Program do pomiaru momentu i mocy silnika na hamowni. Arduino odczytuje obroty i siłę na ramieniu, a program na komputerze liczy z nich moment i moc, rysuje wykres i zapisuje całą sesję.

![Okno operatora z dwoma porównanymi pomiarami, dane próbne](docs/obrazy/okno-operatora.png)

*Okno wersji w Ruście. Dane próbne, nie ze stanowiska.*

## Stan

W repozytorium są dwie wersje programu:

| Wersja | Gdzie | Stan |
|---|---|---|
| Python | [`hamownia.py`](hamownia.py) | Obecna wersja. Zostaje do czasu decyzji o zastąpieniu |
| Rust | [`rust/`](rust) | Następca w budowie. Działa z symulowaną płytką, z prawdziwą jeszcze go nie sprawdzono |

O zmianie wersji zdecyduje [osiem kryteriów](docs/kryteria-pilota.md). Żadne nie jest jeszcze zamknięte.

## Co potrafi wersja w Ruście

- Prowadzi operatora przez tarę, Start i Stop. Start jest możliwy dopiero, gdy płytka potwierdzi gotowość.
- Pokazuje na żywo RPM, moment i moc, a na wykresie porównuje dwa pomiary tej samej sesji.
- Zapisuje odebrane dane do pliku `.krt`. Pomiar można z niego odtworzyć bez stanowiska.
- Ostrzega o ciszy, restarcie płytki, utracie połączenia i błędzie zapisu. Błąd zapisu nie przerywa pomiaru.
- Ma też wiersz poleceń z wynikiem jako tekst lub JSON.

## Wypróbuj bez płytki

Potrzebne są Windows i [Rust](https://rustup.rs) z narzędziami MSVC.

```powershell
cd rust
cargo run --locked -p hamownia-desktop --example test_window
```

Wybierz port `PRÓBNY`, kliknij „Połącz”, wpisz ramię, np. `0,5`, wybierz bieg i po komunikacie „Gotowy” naciśnij Start. Pozostałe porty na liście symulują awarie.

Uruchomienie z prawdziwą płytką, wersję w Pythonie, wgrywanie szkicu i polecenia CLI opisuje [README.txt](README.txt).

## Jak to działa

```mermaid
flowchart LR
  A["Arduino"] -->|ramki przez USB| I["infrastructure: port, protokół, plik"]
  I --> C["core: reguły pomiaru i obliczenia"]
  C --> I
  I --> D["desktop: okno operatora"]
  I --> L["cli: wiersz poleceń"]
  I <--> F[("plik .krt")]
```

Strzałki pokazują przepływ danych. Reguły pomiaru w `core` nie znają portu, plików, okna ani zegara, więc nagrana sesja przechodzi przez te same reguły co pomiar na żywo.

| Katalog | Zawartość |
|---|---|
| [`rust/crates/`](rust/crates) | Cztery pakiety nowej wersji |
| [`hamownia_arduino_gotowy/`](hamownia_arduino_gotowy) | Szkic płytki na stanowisko |
| [`hamownia_arduino_mock/`](hamownia_arduino_mock) | Szkic płytki, która udaje stanowisko |
| [`tests/`](tests), [`tools/`](tools) | Testy Pythona, szkiców i skryptów oraz narzędzia projektu |
| [`docs/`](docs) | [Architektura](docs/architecture.md), [protokół](docs/protocol.md), [plan](docs/plan-pilota.md) i [decyzje](docs/adr) |

Pojęcia wyjaśnia [słownik](GLOSSARY.md), a zmiany dla użytkownika [CHANGELOG](CHANGELOG.md).

## Rozwój

```powershell
python -m pip install -r requirements.txt
python tools/check.py
```

Skrypt sprawdza format, Clippy, granice między pakietami oraz testy Rusta, Pythona i szkiców. Testy szkiców wymagają `g++` w `PATH`. CI uruchamia te same kontrole na Windows i Linuksie, a osobno kompiluje oba szkice dla Arduino Uno.
