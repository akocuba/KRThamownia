# Wnioski z próby stylu GUI Hamowni KRT

Wzorzec wyglądu do [etapu 5](../plan-pilota.md#5-pełny-przebieg-pracy-operatora). Dane są sztuczne. Kod prototypu nie przechodzi do produktu i nie należy do workspace w `rust/`.

Uruchomienie z katalogu `docs/prototyp-gui`:

```powershell
cargo run --locked --manifest-path prototyp-egui/Cargo.toml
```

**Styl A2 (ciemne tło, pomarańczowe pola, duży wykres) da się zrobić w egui bez istotnych ustępstw w wyglądzie.** Gotowych elementów egui używają tylko listy wyboru, pole ramienia i logo. Pola wartości, pasek stanu, przyciski i kreskowanie są rysowane własnym kodem, a powiększanie wykresu jest własną logiką.

Prototyp działa na sztucznych danych i jest do wyrzucenia. Do produktu przechodzą wnioski z tego pliku, nie kod.

## Co powstało

- Makiety czterech wariantów. Tu jest tylko wybrana, `makiety/a2-barwy-na-ciemnym.html`. Wariant C odpadł, z B przeszedł duży, czytelny wykres.
- Prototyp: `prototyp-egui`. Startuje z odtwarzanym pomiarem, F1–F4 przełączają cztery stany.
- Zrzuty z egui: `zrzuty/1` do `zrzuty/8`.
- Skrypty z `narzedzia/`, wymienione w nagłówkach plików z danymi, nie są tu skopiowane.
- Użyte wersje: Rust 1.100.1, eframe i egui_extras 0.38.1, egui_plot 0.39.0.

## Co egui oddaje dobrze

- **Duże liczby i polskie znaki.** Jeden plik czcionki Bahnschrift daje krój zwykły, gruby i zwężony.
- **Logo KRT** jako grafika wektorowa (SVG), ostre w obu sprawdzonych rozmiarach okna.
- **Ścięte pola i skośny pasek stanu.** To zwykłe wielokąty, kilka linii kodu na kształt. Nie trzeba ich prostować.
- **Wykres.** Linia ciągła i przerywana, dwie osie, polski zapis liczb, znaczniki próbek.
- **Skalowanie** z oknem: sprawdzone 1600×900 i 1280×720.
- **Szybkość.** W trakcie odtwarzania około 33 klatek/s, praca procesora na klatkę: mediana 2,1 ms, 95% klatek do 5,3 ms. To pomiar wersji nieoptymalizowanej na tym komputerze, przy 50 próbkach. Nie mówi nic o długich sesjach.
- **Rozmiar.** Wersja wydaniowa to jeden plik exe, 16,6 MB. Pierwsza pełna kompilacja trwała około półtorej minuty.

## Co wymaga pracy albo wypada słabiej

| Element | Co się dzieje | Rozwiązanie w prototypie |
|---|---|---|
| Układ ekranu | Tekst rysowany ręcznie nie odsuwa sąsiadów. „maks. 20,3” najpierw weszło na dużą liczbę. | Położenia liczone od szerokości okna. Trzeba oglądać zrzuty z najdłuższymi wartościami. |
| Powiększanie wykresu | Domyślna obsługa myszy w egui_plot nie pilnuje naszych zasad (granice 0–14 000 RPM, najwęższy zakres 800 RPM). | Wyłączona. Zakres trzyma aplikacja. |
| Tytuły osi | egui_plot obraca tytuł osi pionowej. | Tytuły rysowane nad wykresem. |
| Kreskowanie przerwy w danych | Brak wypełnienia wzorem. | Zestaw ukośnych linii przyciętych do prostokąta. |
| Czcionka | Bahnschrift siedzi w wierszu za wysoko. | Przesunięcie w dół o 0,1 wysokości pisma. |
| Lista wyboru | Rozwinięta ma lekko zaokrągloną ramkę i cień, inaczej niż reszta ekranu. | Zostawione, do poprawy w stylu. |
| Zmiany w bibliotece | Kilka nazw w wersji 0.38 jest już oznaczonych jako przestarzałe. | Przypiąć wersje, aktualizować osobną zmianą. |

## Co przenieść do etapu GUI

1. **Pole „teraz” pokazuje tylko świeżą wartość.** Bez odczytu: szare pole, kreska i mały dopisek „ostatnio 20,1”. Stara liczba nie może wyglądać jak bieżąca.
2. **Linia wykresu urywa się w przerwie danych**, a przerwa jest zakreskowana. Nie łączymy punktów po obu stronach.
3. **Kursor wskazuje najbliższą prawdziwą próbkę** i podaje jej RPM. Nic nie jest wyliczane pomiędzy próbkami.
4. **Stałe znaczenia.** Biały to moment, pomarańczowy to moc. Linia ciągła to bieżący pomiar, przerywana to porównanie.
5. **Porównanie z wczytanym pomiarem jest na głównym ekranie**, bo to najczęstsze użycie. Tabela nad wykresem jest zarazem legendą.
6. **Stop jest w tym samym miejscu** także przy powiększonym wykresie i przy braku odczytu.
7. **Ekran dostaje gotowy opis stanu** (faza, wartości lub ich brak, próbki, przerwy) i tylko go rysuje. Dzięki temu cztery stany dało się wywołać bez portu.
8. **Zrzuty wszystkich stanów z wiersza poleceń** warto mieć też w produkcie. Tak znalazły się nachodzące napisy.

## Do rozstrzygnięcia

- **Czcionka.** Prototyp czyta Bahnschrift z katalogu Windows. Nie dołączać tego pliku do programu bez sprawdzenia licencji. Do wyboru: czytać z systemu albo dołączyć otwartą czcionkę z krojem zwężonym. Bez pliku prototyp ma przejść na domyślną czcionkę egui, ale tego nie uruchamiałem.
- **Uwagi operatora.** Operator dostał osobną paczkę z podglądem, której tu nie ma. Czeka na jego opinię.

## Czego nie sprawdzono

- Prawdziwego portu, zapisu i długich pomiarów.
- Komputera przy stanowisku, jego karty graficznej i ekranu, w tym czytelności z odległości i w słońcu.
- Skalowania Windows innego niż na tym komputerze i obsługi samą klawiaturą.
- Zakładek Historia i Diagnostyka. W prototypie to tylko napisy. Przycisk Rozłącz też nic nie robi.

Sprawdzone próbą `cargo run --locked -- --proba` z katalogu `prototyp-egui` (nadpisuje `zrzuty/8-lista-porownania.png`) (sztuczne ruchy myszy w prawdziwym oknie): kursor, kółko, przeciąganie, Całość, ukrycie krzywej, Powiększ i Escape, lista porównania, podwójne kliknięcie, Start, Stop w trakcie pomiaru, nieaktywny Stop oraz pełny przebieg pomiaru z przerwą.
