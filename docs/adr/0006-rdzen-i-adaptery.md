# Rdzeń pomiarowy przetwarza uporządkowane wejścia i opisuje działania

Stosujemy architekturę heksagonalną z podziałem na deterministyczny rdzeń i powłokę wykonującą operacje zewnętrzne (Functional Core, Imperative Shell). GUI, CLI i testy korzystają z tych samych przypadków użycia, a rdzeń na podstawie stanu i kolejnych wejść decyduje o zmianach stanu i opisuje wymagane działania. Dzięki temu odtwarzanie sesji pozwala sprawdzić decyzje aplikacji bez odczytu bieżącego zegara i wysyłania komend do sprzętu.

## Rozważana alternatywa

Rdzeń mógłby sam wywoływać przekazane mu interfejsy urządzenia i zapisu. Wymagałoby to zastępników podczas odtwarzania i osobnego przechwytywania wywołań do porównania z historią sesji.

## Konsekwencje

Musimy jawnie opisać działania istotne dla pomiaru i przekazać ich rezultaty z powrotem do rdzenia. Koszt tego podziału sprawdzimy na tarowaniu, porównując obsługę poprawnej sekwencji, błędu wysyłki i odtworzenia bez sprzętu. Proste obliczenia pozostają funkcjami.
