# Jeden samowystarczalny plik sesji na połączenie

Aplikacja rejestruje dane automatycznie od połączenia do rozłączenia, ponieważ przyczyna zakłócenia może wystąpić jeszcze podczas tarowania lub między pomiarami. W jednym przenośnym pliku zachowujemy dokładne porcje odebranych bajtów przed interpretacją, ich czas i kolejność względem działań operatora, zdarzenia komunikacji oraz dostępną konfigurację. Umożliwia to deterministyczne odtworzenie i wielokrotną analizę poza stanowiskiem.

## Konsekwencje

Zapis obejmuje także okresy bez aktywnego pomiaru i zajmuje więcej miejsca niż eksport próbek. Trzeba utrwalać dane w trakcie pracy, aby po awarii można było odzyskać prawidłowo zapisany fragment nawet bez zamknięcia pliku sesji.
