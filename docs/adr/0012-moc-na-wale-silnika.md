# Moment i moc liczymy na wał silnika

Czujnik obrotów mierzy wał silnika, a waga siłę na ramieniu pompy, za skrzynią i łańcuchem. Pierwszy wzór mnożył moment pompy przez obroty silnika, więc zawyżał moc o przełożenie. Moment pompy dzielimy przez przełożenie wybranego biegu i dopiero z niego liczymy moc. Dzielenie jest w `hamownia-core`, aby okno, CLI, wykres i maksima korzystały z jednego wyniku.

## Rozważana alternatywa

Dzielenie przy wyświetlaniu byłoby mniejszą zmianą, ale każde miejsce pokazujące moment lub moc musiałoby o nim pamiętać. Pominięcie jednego dałoby zawyżoną moc.

## Konsekwencje

Wynik wymaga znajomości biegu, dlatego nowe pomiary nie zaczną się bez niego. Bieg, zęby łańcucha i samo przełożenie zapisujemy przy każdym pomiarze. Stanowisko nie mierzy obrotów pompy, więc program nie wykryje złego biegu. Straty w skrzyni i łańcuchu pomijamy, bo nikt ich nie zmierzył, dlatego prawdziwa moc na wale jest większa od podanej. Zęby skrzyni pochodzą z karty homologacyjnej i wymagają potwierdzenia na stanowisku. Dawne pliki zachowują [wynik pierwotny](0005-wynik-pierwotny.md), a moc z podanym biegiem jest osobnym przeliczeniem.
