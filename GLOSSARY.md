# Hamownia

Podczas próby na hamowni mierzymy prędkość obrotową i obciążenie, aby wyznaczyć moment obrotowy i moc.

## Praca na stanowisku

**Próba stanowiskowa** — fizyczne badanie obiektu na hamowni. W ramach jednej próby operator może wykonać kilka **pomiarów**.

**Sesja** — okres od połączenia ze stanowiskiem do rozłączenia wraz z historią danych, zdarzeń i ustawień. Może obejmować wiele **pomiarów** albo samą diagnostykę.

**Pakiet diagnostyczny** — zestaw informacji wybranych do zdalnego wyjaśnienia problemu. Może zawierać **plik sesji** lub dotyczyć problemu, który wystąpił przed rozpoczęciem **sesji**.

**Plik sesji** — przenośny zapis jednej **sesji**, obejmujący również dane sprzed pierwszego **pomiaru**, między pomiarami i po ostatnim pomiarze.

**Identyfikator sesji** — stałe oznaczenie **sesji**, zachowane we wszystkich kopiach **pliku sesji** niezależnie od nazwy i lokalizacji.

**Numer pomiaru** — kolejny numer **pomiaru** w obrębie jednej **sesji**. W różnych sesjach ten sam numer może oznaczać różne pomiary.

**Gotowość do Startu** — stan, w którym można rozpocząć **pomiar**. Wymaga połączenia, braku trwającego pomiaru, znanej długości ramienia, wybranego biegu, niedawnego świeżego odczytu ze stanowiska i braku oczekiwania na potwierdzenie tary lub resetu RPM.

**Pomiar** — część **sesji** od rozpoczęcia zbierania próbek przez operatora do zatrzymania lub przerwania. Każdy pomiar ma stałe ustawienia wpływające na wynik.

**Czas urządzenia** — chwila wskazana przez zegar stanowiska. Dla świeżego odczytu obciążenia określa moment jego pozyskania.

**Czas odbioru** — chwila odebrania danych przez aplikację, liczona od początku **sesji**.

**Czas pomiaru** — czas, jaki upłynął od rozpoczęcia konkretnego **pomiaru** do danej chwili w jego przebiegu.

## Dane i wyniki

**Porcja bajtów** — dane otrzymane w jednym odczycie ze stanowiska. Mogą obejmować fragment **ramki**, jedną ramkę lub kilka ramek.

**Ramka** — pojedynczy komunikat stanowiska wyodrębniony zgodnie z protokołem. Jedna ramka może dotrzeć w kilku **porcjach bajtów**.

**Dziennik zdarzeń** — uporządkowana historia odbioru danych, działań operatora i pozostałych zdarzeń w **sesji**.

**Odczyt surowy** — wartość otrzymana przez aplikację ze stanowiska przed filtrowaniem i obliczeniami w aplikacji. Może zawierać zakłócenia.

**Odczyt pomiarowy** — zinterpretowane wskazania prędkości obrotowej i obciążenia dla jednej chwili, spełniające podstawowe wymagania liczbowe. Odczyt może budzić wątpliwości co do wiarygodności lub nie spełniać warunków przyjęcia do **pomiaru**.

**Wykrywanie anomalii** — rozpoznawanie przesłanek, że **odczyt pomiarowy** może być niewiarygodny. Ocenę prędkości obrotowej i obciążenia wykonujemy osobno.

**Filtrowanie** — przetwarzanie odczytów w celu ograniczenia wpływu zakłóceń na wynik. Zachowujemy **odczyty surowe**, aby sprawdzić wpływ filtra na przebieg i maksima.

**Filtr przyczynowy** — filtr, który wyznacza wartość dla danej chwili wyłącznie na podstawie bieżącego i wcześniejszych odczytów.

**Odczyt podejrzany** — **odczyt pomiarowy**, którego wiarygodność fizyczna budzi zastrzeżenia, na przykład ze względu na nagły skok obciążenia. Sama wątpliwość nie przesądza o pominięciu odczytu.

**Diagnostyka impulsów obrotowych** — analiza impulsów, na podstawie których stanowisko wyznacza prędkość obrotową. Pozwala badać zakłócenia niezależnie od rodzaju czujnika generującego impulsy.

**Dane diagnostyczne czujników** — dodatkowe informacje o poszczególnych odczytach obciążenia i impulsach obrotów, które pozwalają badać zakłócenia między kolejnymi wskazaniami stanowiska.

**Surowe dane czujników** — każde zauważone zbocze czujnika obrotów i każdy odczyt wagi przed przeliczeniem na gramy, z numerem i czasem płytki. Nie wpływają na **pomiar**.

**Moment na pompie** — moment obrotowy wyznaczony z siły na ramieniu pompy, za skrzynią i łańcuchem.

**Moment na silniku** — **moment na pompie** podzielony przez **przełożenie**, bez uwzględnienia strat w napędzie. Z niego liczymy moc.

**Przełożenie** — liczba obrotów wału silnika na jeden obrót pompy. Zależy od biegu i zębów łańcucha.

**Próbka pomiaru** — zestaw wartości przyjętych dla jednej chwili **pomiaru**, wraz z wyliczonym momentem obrotowym i mocą.

**Próg przyjęcia próbki** — minimalna prędkość obrotowa, przy której odczyt spełniający pozostałe wymagania może stać się **próbką pomiaru**.

**Pomiar bez próbek** — **pomiar**, w którym nie przyjęto żadnej **próbki pomiaru**, nawet jeśli dotarły **odczyty surowe**. Nie ma dla niego przebiegu ani wartości maksymalnych.

**Wynik pierwotny** — przebieg momentu obrotowego i mocy wraz z wartościami maksymalnymi wyznaczonymi podczas **pomiaru**, a także jego status, koniec i liczniki ramek. Późniejsza **analiza sesji** daje osobny wynik.

**Analiza sesji** — przetworzenie danych **sesji** według wybranych reguł i ustawień. Jedna sesja może być podstawą wielu analiz.

**Pomiar odniesienia** — wcześniejszy **pomiar**, z którym operator porównuje drugi pomiar. Może pochodzić z tej samej lub innej **sesji**.

**Porównanie pomiarów** — zestawienie przebiegów momentu obrotowego i mocy w funkcji prędkości obrotowej dla dwóch **pomiarów** z tej samej **sesji** lub z różnych sesji.
