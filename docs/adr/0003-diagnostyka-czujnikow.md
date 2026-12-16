# Diagnostyka czujników równolegle z pomiarem

Obecne Arduino przekazuje najwyżej pięć ramek na sekundę, przez co zdalna analiza zakłóceń pomija zdarzenia między ramkami. Zachowujemy podstawowy strumień pomiarowy i dodajemy do niego niezależnie włączane dane z HX711 oraz diagnostykę impulsów obrotowych (obecnie z czujnika Halla), aby badać zakłócenia podczas tej samej próby. Przy przeciążeniu pierwszeństwo ma pomiar podstawowy, a utratę dodatkowych danych trzeba wykryć, odnotować w pliku sesji i ujawnić operatorowi oraz podczas późniejszej analizy.

## Rozważana alternatywa

Trzy rozłączne tryby pracy upraszczają wybór zakresu transmisji, ale przełączenie na szczegółową diagnostykę mogłoby pozbawić nas równoległego wyniku zwykłego pomiaru. Sporadycznego zakłócenia może nie udać się powtórzyć.

## Konsekwencje

Przed użyciem na stanowisku trzeba sprawdzić, czy dodatkowa transmisja nie opóźnia odczytów i podstawowych ramek. Kompletność danych diagnostycznych oceniamy oddzielnie od jakości pomiaru.
