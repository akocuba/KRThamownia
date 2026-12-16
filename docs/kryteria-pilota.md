# Kiedy wersja w Ruście może zastąpić wersję w Pythonie

Kryteria [pilota](adr/0001-pilot-rust.md) dotyczą obu [interfejsów](adr/0002-granica-interfejsu.md). Pozostają do sprawdzenia po implementacji.

- [ ] Aplikacja współpracuje z rzeczywistym stanowiskiem.
- [ ] Wersja w Ruście obsługuje dotychczasowe funkcje aplikacji.
- [ ] Obie wersje przetwarzają te same nagrania przy tych samych ustawieniach. Wyniki mieszczą się w uzgodnionych tolerancjach dla porównywanych wielkości albo każda rozbieżność ma udokumentowane uzasadnienie.
- [ ] Sprawdziliśmy zachowanie na nagraniach z zakłóceniami, w tym wpływ skoków odczytu na wyniki.
- [ ] Operator potrafi samodzielnie uruchomić aplikację na stanowisku i zapisać pomiar.
- [ ] Testy automatyczne obejmują obliczenia, obsługę danych wejściowych i przebieg sesji.
- [ ] CLI pozwala bez otwierania okna odtworzyć nagranie i odczytać wynik jako tekst lub JSON. Automatyczny test rozróżnia pomyślną analizę zakłóconego nagrania od błędu uruchomienia analizy na podstawie udokumentowanych kodów zakończenia.
- [ ] Autor potrafi samodzielnie prześledzić drogę od odczytu do wyniku w kodzie i wyjaśnić podział odpowiedzialności między pakietami.
