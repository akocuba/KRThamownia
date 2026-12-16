# Każdy plik sesji jest osobną bazą SQLite

Dla każdej [sesji](0004-plik-sesji.md) tworzymy osobny plik SQLite z rozszerzeniem `.krt`. Transakcje pozwalają zachować spójność zapisu, a zapytania umożliwiają wczytanie [wyniku pierwotnego](0005-wynik-pierwotny.md) wybranego pomiaru bez odtwarzania całej sesji. Akceptujemy zależność od SQLite i utrzymanie wersjonowanego schematu.

## Rozważane warianty

JSON Lines ułatwia dopisywanie zdarzeń, ale utrudnia edycję opisów i wymaga kodowania dowolnych bajtów. Własny format binarny wymagałby zaprojektowania indeksów i odzyskiwania po awarii.

## Konsekwencje

Po poprawnym zamknięciu do przeniesienia sesji wystarcza jeden plik. Podczas pracy i po awarii SQLite może potrzebować plików pomocniczych. Dostęp do SQLite pozostaje w `hamownia-infrastructure`.
