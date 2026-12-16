# Druga implementacja aplikacji pomiarowej w Ruście

Zatwierdziliśmy pilota w Ruście z [interfejsem graficznym i CLI](0002-granica-interfejsu.md). Przed zmianą aplikacji używanej na stanowisku sprawdzimy [osiem kryteriów pilota](../kryteria-pilota.md).

Zachowujemy aplikację Pythonową jako punkt odniesienia i tworzymy równoległą wersję w Ruście, aby nauczyć się języka i ocenić go w pracy z rzeczywistym stanowiskiem. Akceptujemy dodatkowy koszt dwóch implementacji na czas porównania, choć przy obecnym obciążeniu nie wykazaliśmy problemu z wydajnością Pythona.

Obie wersje mają przetwarzać te same nagrania surowego strumienia ze stanowiska, włącznie z zakłóceniami. Eksport CSV zawiera już wybrane próbki, więc nie wystarcza do porównania obsługi wejścia. Decyzję o zastąpieniu aplikacji Pythonowej podejmiemy po ocenie wyników.
