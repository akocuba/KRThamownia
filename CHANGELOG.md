# Zmiany

Zmiany widoczne dla operatora i użytkownika CLI. Wersje aplikacji i firmware numerujemy niezależnie.

## Aplikacja, nieopublikowane

### Dodano

- Program z oknem `hamownia-desktop.exe`: połączenie z portem COM, ramię, bieg, Start i Stop (F5, F8), bieżące RPM, moment i moc, maksima, wykres oraz lista pomiarów. Zapisuje każdą sesję w `Dokumenty\Hamownia\Sesje`. Programu nie sprawdzono jeszcze na płytce.
- Okno pokazuje ciszę, restart płytki, utratę połączenia i błąd zapisu. Pomiar trwa mimo ciszy i błędu zapisu. Gdy przez sekundę nie ma świeżego odczytu wagi, pasek pomiaru jest żółty. Linia wykresu urywa się tam, gdzie zabrakło danych, a przerwa jest zakreskowana.
- Okno ma wygląd z prototypu: duże liczby, stan na kolorowym pasku, logo oraz osobne osie momentu i mocy. Całość skaluje się z oknem, które ma co najmniej 780×440 punktów. Bez czcionki Bahnschrift z Windows używa własnej, szerszej. Przycisk wybrany klawiszem Tab ma niebieską ramkę, a powód nieudanej operacji jest czerwony.
- Okno pyta, zanim ponowne połączenie lub zamknięcie usunie wyniki, których nie ma w pliku, także po błędzie programu w trakcie pomiaru. Przy długim zapisie wymienia te pomiary obok „Zamknij mimo to”.
- Przycisk Tara w oknie zeruje wagę w trakcie sesji, poza pomiarem. „Gotowy” wraca po potwierdzeniu płytki i dwóch świeżych odczytach. Gdy płytka nie potwierdzi tary w 5 s albo nie uda się wysłać polecenia, okno prosi o ponowienie.
- Okno porównuje bieżący pomiar z poprzednim zakończonym w tej sesji: przerywane krzywe i drugi wiersz maksimów. Z listy można wybrać inny pomiar sesji albo wyłączyć porównanie. Wybrany pomiar zostaje także po ponownym połączeniu, jeśli jest zapisany. Przy różnym ramieniu, biegu lub łańcuchu okno ostrzega i podaje obie wartości.
- Wykres w oknie można przybliżyć kółkiem myszy i przesunąć. „Całość” lub podwójne kliknięcie pokazuje wszystko. Gdy trwający pomiar jest poza widocznym zakresem, okno o tym informuje.
- Po wskazaniu wykresu okno podaje najbliższą próbkę obu pomiarów: moment, RPM, moc i czas od Startu.
- Moment lub moc można ukryć na wykresie. „Duży wykres” zajmuje miejsce liczb i listy pomiarów, Escape go zmniejsza.
- Okno pokazuje „Nacisk teraz, kg” ze znakiem, także przed wybraniem ramienia i biegu, przy stojącym silniku i po Stopie. Od 7,0 kg kafelek i pasek są żółte: „Nacisk blisko granicy: 7,4 z 9 kg”, a od 9,0 kg „Nacisk osiągnął granicę: 9,3 z 9 kg”. Ostrzeżenie gaśnie poniżej 6,5 kg, widać je też przy dużym wykresie, a stan pomiaru stoi pod nim mniejszym pismem. Okno tylko ostrzega i niczego nie zatrzymuje. Liczba to przyrost od ostatniej tary, nie cały ciężar na wadze.
- Program z oknem pamięta port, ramię, bieg, zęby łańcucha, rozmiar okna, ukrytą krzywą i duży wykres. Ramię i bieg pochodzą z ostatniego przyjętego Startu i mają dopisek „Wartość z poprzedniego razu”, dopóki operator ich nie zmieni albo nie zacznie pomiaru. Gdy brakuje zapamiętanego portu, okno prosi o wybór i nie zaznacza innego.
- `hamownia-cli devices` wypisuje porty szeregowe z identyfikatorami USB bez otwierania portów.
- `hamownia-cli probe <PORT>` słucha urządzenia i podaje format danych, liczbę linii oraz odstęp między nimi. Niczego nie wysyła.
- `hamownia-cli record <PORT> <PLIK>` nagrywa surowe dane do nowego pliku sesji. Kończy po `--duration` lub po Enter. Informuje o ciszy, utracie połączenia i chwili, od której można obciążyć tensometr. `--tare` wysyła jedną tarę. Nagrywanie sprawdzono na porcie testowym, jeszcze nie na płytce.
- `record --arm <METRY> --gear <BIEG>` wykonuje jeden pomiar: Start następuje sam po tarze, a `--duration` liczy się od Startu. Podsumowanie podaje maksymalny moment i moc wraz z RPM. Gdy płytka nie jest gotowa przez 30 s, nagranie kończy się kodem 4.
- `hamownia-cli recover <PLIK> <KOPIA>` tworzy czytelną kopię przerwanego nagrania. Oryginał pozostaje bez zmian.
- `hamownia-cli` na Windows nie wymaga instalacji pakietu Visual C++.
- `hamownia-cli replay <PLIK>` odtwarza zapisaną sesję `.krt` bez stanowiska i bez zmiany pliku. Podaje kompletność zapisu, jakość danych, statusy pomiarów oraz maksymalny moment i moc wraz z RPM.
- Podsumowanie wymienia odrzucone polecenia operatora z powodem. Linie RPM/G wśród ramek rozszerzonych zgłasza jako niezgodność formatu.
- Moment i moc dotyczą wału silnika. Obroty mierzymy na silniku, a siłę na pompie, więc dotychczasowa moc była zawyżona, na 6. biegu 13,6 raza. Start wymaga biegu 1–6. Łańcuch 14/52 można zmienić w liście biegów. Zmiana ustawień jest możliwa tylko poza pomiarem, a każdy pomiar zachowuje swój bieg.
- `record --arm` bez biegu kończy się kodem 2 przed otwarciem portu. Tak samo bieg bez `--arm`.
- `replay --gear <BIEG>` przelicza na wał silnika dawne nagrania bez biegu albo z biegiem podanym przez pomyłkę. `--chain 15/52` podaje inny łańcuch, a `--ratio` samo przełożenie. Plik pozostaje bez zmian. Straty w napędzie nie są uwzględnione.
- Dla dawnych nagrań bez biegu `replay` opisuje moment jako moment na pompie, a zapisaną moc jako nieznaną bez biegu.
- Osie RPM, momentu i mocy dopasowują się do największych widocznych wartości obu pomiarów. W trakcie pomiaru tylko rosną.
- `--details` pokazuje próbki i ocenę każdej odebranej linii. `--json` podaje ten sam wynik dla skryptów.
- Różnice między zapisanymi a odtworzonymi ustawieniami, decyzjami i wersją algorytmu są jawnie wymienione.
- Plik sesji (schemat 3) przechowuje bieg, łańcuch i przełożenie oraz wynik każdego zakończonego pomiaru, tak jak policzono go na żywo. `replay` porównuje go z odtworzonym i wymienia różnice. Pliki ze schematem 1 i 2 nadal się otwierają, a wcześniejsze wersje programu nie otworzą nowych plików.
- `replay` podaje datę i godzinę początku sesji (UTC), port oraz wersję programu, który ją zapisał.
- `probe`, `record` i `replay` pokazują liczbę odebranych, utraconych i uszkodzonych surowych danych czujników, a w `--json` pole `raw_data`. Pełne dane są w pliku sesji.
- `--version` podaje także commit, lokalne zmiany źródeł i profil kompilacji.
- Kod 4 oznacza problem z urządzeniem: niedostępny port, brak danych, brak gotowości do pomiaru, restart płytki podczas pomiaru lub utratę połączenia.
- Odpowiedzi `--json` mają `schema_version` 3. W pomiarach z biegiem `torque_nm` dotyczy silnika, a `pump_torque_nm` pompy. `probe` nie podaje już zakończenia linii (`probe.line_ending`).
- Kod 2 oznacza błędne argumenty, a 3 problem z plikiem, np. brak pliku, nowszy schemat lub zapis wymagający odzyskania.

## Firmware stanowiska, nieopublikowane

Nie sprawdzono jeszcze na płytce.

### Dodano

- Płytka wysyła każde zbocze czujnika obrotów i każdy surowy odczyt wagi, także pominięte w pomiarze. Utrata jest widoczna w numeracji.

### Poprawiono

- RPM wynika z całego obrotu. Fałszywe impulsy tuż po prawdziwym i pojedynczy zgubiony impuls nie zmieniają wskazania. Po starcie RPM pojawia się po pięciu impulsach.
