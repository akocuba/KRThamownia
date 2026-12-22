# Druga implementacja aplikacji pomiarowej w Ruście

Zatwierdziliśmy pilota w Ruście z [interfejsem graficznym i CLI](0007-cztery-pakiety.md). Przed zmianą aplikacji używanej na stanowisku sprawdzimy [osiem kryteriów pilota](../kryteria-pilota.md).

Zachowujemy aplikację Pythonową jako punkt odniesienia i tworzymy równoległą wersję w Ruście, aby nauczyć się języka i ocenić go w pracy z rzeczywistym stanowiskiem. Akceptujemy dodatkowy koszt dwóch implementacji na czas porównania, choć przy obecnym obciążeniu nie wykazaliśmy problemu z wydajnością Pythona.

Obie wersje porównujemy na tych samych plikach sesji w zakresie określonym w [ADR-0011](0011-zakres-porownania-z-pythonem.md). Eksport CSV zawiera już wybrane próbki, więc nie wystarcza do porównania obsługi wejścia. Decyzję o zastąpieniu aplikacji Pythonowej podejmiemy po ocenie wyników.
