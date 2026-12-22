# Kiedy wersja w Ruście może zastąpić wersję w Pythonie

Kryteria [pilota](adr/0001-pilot-rust.md) dotyczą obu [interfejsów](adr/0007-cztery-pakiety.md). Pozostają do sprawdzenia po implementacji.

- [ ] Aplikacja współpracuje z rzeczywistym stanowiskiem. Sprawdziliśmy [wskazania RPM](#weryfikacja-wskazań-rpm).
- [ ] Wersja w Ruście zachowuje dotychczasowe funkcje użytkowe. Zapis i porównywanie wyników zapewniają [pliki sesji](architecture.md#porównanie-pomiarów). Import i eksport CSV są poza zakresem pilota. Operator potrafi nałożyć bieżący pomiar na wcześniejszy oraz bez Arduino porównać na wspólnym wykresie moment i moc względem RPM dla dwóch wybranych pomiarów z jednej sesji i z dwóch różnych sesji.
- [ ] Obie wersje przetwarzają te same pliki sesji z [typowymi poprawnymi danymi](adr/0011-zakres-porownania-z-pythonem.md) przy tych samych ustawieniach. Wyniki mieszczą się w [uzgodnionych tolerancjach](architecture.md#tolerancje-numeryczne) dla porównywanych wielkości albo każda rozbieżność ma udokumentowane uzasadnienie.
- [ ] Sprawdziliśmy zachowanie na sesjach z zakłóceniami, w tym wpływ skoków RPM i obciążenia na wyniki. Test wersji w Ruście z oznaczoną podejrzaną próbką sprawdza maksima oraz to, czy GUI i CLI wskazują zastrzeżenia przy właściwym maksimum. Zgodność z maksimami Pythona nie jest tu wymagana.
- [ ] Operator potrafi samodzielnie uruchomić aplikację na stanowisku, wykonać pomiar, nadać mu nazwę, dodać notatkę i po ponownym otwarciu pliku sesji odnaleźć wynik pierwotny.
- [ ] Testy automatyczne obejmują obliczenia, obsługę danych wejściowych i przebieg sesji i pomiarów. Wyniki [prób przed wydaniem](architecture.md#automatyzacja-i-próby-przed-wydaniem) obejmują test ciągłej pracy.
- [ ] CLI pozwala bez otwierania okna odtworzyć sesję i odczytać wynik jako tekst lub JSON. Automatyczny test rozróżnia pomyślną analizę sesji z zakłóceniami od błędu uruchomienia analizy na podstawie udokumentowanych kodów zakończenia.
- [ ] Autor potrafi samodzielnie prześledzić drogę od odczytu do wyniku w kodzie i wyjaśnić podział odpowiedzialności między pakietami.

## Weryfikacja wskazań RPM

Przy uruchomieniu stanowiska i po zmianie sposobu pomiaru obrotów porównujemy wskazania z niezależnym obrotomierzem. Wynik dołączamy do dokumentacji próby.

1. Zapisz identyfikator sesji, konfigurację toru RPM, przyrząd odniesienia, jego dokładność i czas reakcji. Przed próbą określ dopuszczalną różnicę z uwzględnieniem dokładności przyrządu i potrzeb pomiaru.
2. Dla kilku ustalonych prędkości z zakresu pracy porównaj wskazania dotyczące tego samego wału i przedziału czasu. Zapisz obie wartości oraz różnicę w obr./min.
3. Przy zmianach prędkości porównaj przebiegi w czasie. Uwzględnij opóźnienie i uśrednianie obu przyrządów. Jeśli porównanie czasowe jest niemożliwe, oznacz tę część jako niesprawdzoną.
4. Odnotuj wynik i rozbieżności. Przy przekroczeniu uzgodnionej tolerancji sprawdź konfigurację i powtórz próbę po korekcie. Sama zgodność Pythona i Rusta nie potwierdza poprawności wskazań stanowiska.

## Wpływ częstotliwości próbkowania

Po uzyskaniu zgodności z Pythonem przeprowadzimy eksperyment na zapisanej sesji.

1. Ustal rzeczywiste odstępy między odczytami, kompletność danych i dostępność czasowo powiązanych wskazań RPM oraz obciążenia. Porównanie mocy ogranicz do zakresu, dla którego oba tory dostarczają wystarczających danych.
2. Zachowaj oryginał. Przygotuj warianty o mniejszej częstotliwości z tej samej próby. Opisz filtrację przed redukcją częstotliwości, ryzyko aliasingu i wpływ wyboru chwili pierwszej próbki. Nie uzupełniaj luk fikcyjnymi odczytami.
3. Porównaj charakterystyki, maksima, odpowiadające im RPM, szum i wpływ filtrów. Odnotuj ustawienia i wnioski. Zmniejszanie częstotliwości w analizie nie zastępuje testu różnych fizycznych trybów pracy HX711.
