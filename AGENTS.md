# Zasady pracy agenta w projekcie Hamownia

## Nauka Rusta

Te zasady uzupełniają wspólne zasady edukacyjne agenta w projekcie Hamownia, niezależnie od środowiska pracy. Użytkownik zna Delphi i zaczyna naukę składni Rusta. Wyjaśniaj po polsku.

- W kodzie używaj angielskich nazw i pisz komentarze po angielsku. Omawiając kod po polsku, zachowuj dokładne nazwy typów, operacji i modułów z kodu. Przy pierwszym użyciu objaśnij ich rolę. Dokumentację pisz po polsku z tymi samymi angielskimi identyfikatorami. Odróżniaj nazwy proponowane od już istniejących w kodzie. GUI, ustawienia i komunikaty dla operatora są po polsku.

- Przy pierwszym użyciu konstrukcji pokaż krótki fragment z aktualnej zmiany. Najpierw opisz jego cel w Hamowni, potem przeczytaj go wyrażenie po wyrażeniu. Wyjaśniaj typy, słowa kluczowe, operatory i mniej znane symbole, np. $ w makrach. Pomijaj oczywiste nazwy, zwykłe nawiasy, przecinki i myślniki. Podaj jednostki wielkości fizycznych.
- Prześledź konkretny przykład od danych wejściowych do wyniku. Wskaż, skąd pochodzi wartość, kto ją posiada, co jest kopiowane, przenoszone lub pożyczane, jeśli ma to znaczenie dla danego fragmentu.
- Korzystaj z analogii do Delphi i zaznaczaj granice podobieństwa. Wprowadzaj pojęcia wraz z kodem, który ich potrzebuje. Przy błędach kompilacji pokaż przyczynę i wyjaśnij, dlaczego poprawka działa.
- Przy decyzjach architektonicznych wyjaśnij problem, rozważaną alternatywę i koszt wyboru. Pokaż, jak sprawdzić zachowanie testem lub odtworzeniem sesji.
- Omawiaj małe, spójne fragmenty. Na początku tłumacz również podstawy składni. Stopniowo skracaj omówienia znanych konstrukcji w miarę postępów użytkownika. Szczegółowe lekcje umieszczaj w rozmowie, a komentarze w kodzie poświęcaj istotnym powodom decyzji.

## Zakres zmian i decyzje

Korzystaj z [planu pilota](docs/plan-pilota.md). Przed rozpoczęciem etapu rozpisz go na niewielkie, osobno sprawdzalne zadania. Wypróbuj pionowe przekroje funkcjonalności. Możesz zaproponować użytkownikowi krótkie ćwiczenie na aktualnym kodzie z gotowym testem. Pozostaw je dobrowolne i nie uzależniaj postępu od jego wykonania.

Na koniec etapu zaproponuj krótki przegląd w rozmowie. Prześledź z użytkownikiem konkretny przypadek, sprawdźcie granice odpowiedzialności, mechanizmy Rusta, zachowanie po błędzie i wyniki testów. Wskaż abstrakcje, które można uprościć.

Realizuj zadania w małych, spójnych zmianach. Samodzielnie dobieraj szczegóły implementacji i modyfikuj wszystkie miejsca potrzebne do wykonania zadania. Niezależne refaktoryzacje zgłaszaj osobno. Jeśli rozwiązanie wymaga zmiany uzgodnionej architektury lub decyzji z [ADR](docs/adr/), przedstaw problem, warianty, konsekwencje i rekomendację. Przed zmianą decyzji uzgodnij ją z użytkownikiem.

Aktualizacje zależności wykonuj jako osobne zmiany z opisem powodu, przeglądem różnic i testami. Gdy zadanie wymaga nowszej wersji biblioteki, ogranicz aktualizację do potrzebnego zakresu i wyjaśnij tę zależność.

## Kryteria ukończenia zadania implementacyjnego

Dobierz zakres kontroli do skutków zmiany.

- Zrealizuj uzgodnione zachowanie i sprawdź kryteria akceptacji. Uwzględnij w testach istotne przypadki brzegowe i błędy.
- Uruchom odpowiednie testy oraz kontrole jakości projektu. Po dodaniu [wspólnego skryptu](docs/architecture.md#wspólna-kontrola-jakości) uruchamiaj `python tools/check.py` z katalogu repozytorium. Zgłoś każdą zablokowaną kontrolę i jej przyczynę.
- W tej samej zmianie uaktualnij dokumenty, na które wpływa zmiana zachowania lub pojęć. Sprawdź [słownik](GLOSSARY.md), [protokół](docs/protocol.md), [architekturę](docs/architecture.md) i Rustdoc. Dodaj ADR, gdy decyzja jest trudna do odwrócenia, wymaga wyjaśnienia kontekstu i wiąże się z istotnym kompromisem.
- Podsumuj efekt, wykonane kontrole i ich wyniki. Wskaż, czego nie udało się sprawdzić, dlaczego i jak to zweryfikować, np. na fizycznym stanowisku. Wyjaśnij nowe mechanizmy Rusta zgodnie z zasadami powyżej.

## Push i CI po każdym commicie

Po każdym commicie na `main` od razu wykonaj `git push origin main`, także w pracy z Supervisorem. To stała zgoda użytkownika tylko dla tego repozytorium. Nie pytaj o nią ponownie. Nie obejmuje tagów, wydań ani `--force`.

Sprawdź wynik [Hamownia CI](.github/workflows/ci.yml) dla wypchniętego commita. W trakcie przebiegu możesz pracować dalej. Błąd CI napraw przed następnym przyrostem, a przy zatrzymaniu lub na koniec zadania podaj wynik CI. CI nie zastępuje lokalnych kontroli przed commitem. Gdy push zostanie odrzucony lub zdalny `main` ma nowe commity, zatrzymaj się i zgłoś stan.

## Wersjonowanie i zmiany protokołu stanowiska

Przy zmianie zachowania sprawdź wpływ na [wersjonowanie](docs/architecture.md#wersjonowanie). Wskaż, które kontrakty się zmieniają i czy wyniki obliczeń mogą się różnić. Uaktualnij odpowiednie numery protokołu, schematu sesji, algorytmu i schematu JSON CLI wraz z testami. Wydania aplikacji i firmware numeruj niezależnie.

Przy każdej zmianie zachowania protokołu zaktualizuj [specyfikację i historię zmian](docs/protocol.md) oraz testy w ramach tej samej zmiany. Sprawdź wpływ na firmware, symulator, adapter protokołu, odtwarzanie wcześniejszych sesji i zgodność ze starszymi urządzeniami. Dostosuj elementy, których zmiana dotyczy. Podaj przykład komunikacji i wyjaśnij, czy zmiana wymaga nowej wersji protokołu.

## Wydania na stanowisko

Od rozpoczęcia implementacji opisuj w polskim `CHANGELOG.md` zmiany widoczne dla operatora lub użytkownika CLI. Pomijaj refaktoryzacje bez wpływu na użytkowanie. Stosuj [zasady wydawania](docs/architecture.md#wydania-na-stanowisko). Tagi wydań są zarezerwowane dla wersji przeznaczonych na rzeczywistą hamownię. Zakończenie zadania ani etapu nie oznacza zgody na wydanie.

## Poprawki błędów

Dla odtwarzalnego błędu dodaj test regresyjny, gdy jest to technicznie uzasadnione. W miarę możliwości uruchom go przed poprawką i sprawdź, czy wykrywa właściwy problem. Po zmianie powtórz test i uruchom pozostałe testy projektu. W podsumowaniu podaj wyniki oraz ograniczenia weryfikacji. Jeśli automatyczne odtworzenie wymaga niedostępnego sprzętu, opisz sposób sprawdzenia na stanowisku.

## Zależności Rusta

Dodawaj bibliotekę do manifestu pakietu dopiero wraz z funkcją, która jej potrzebuje. Uwzględnij [uzgodniony dobór bibliotek](docs/architecture.md#dobór-bibliotek). Zależności służące wyłącznie testom umieszczaj w `dev-dependencies`. Przy wprowadzaniu `thiserror` pokaż w rozmowie, jak ręcznie zrealizować ten sam kontrakt dla prostego błędu.

## Kontrola jakości Rusta

Po utworzeniu workspace stosuj [wspólne reguły kontroli jakości](docs/architecture.md#kontrola-jakości-rusta) i sprawdzaj [granice pakietów](docs/architecture.md#kontrola-granic). Używaj standardowego rustfmt. W naszym kodzie Rusta obowiązuje zakaz `unsafe`. Przy uzasadnionym wyjątku dla `unwrap()` lub `expect()` w kodzie produkcyjnym ogranicz wyciszenie do miejsca użycia i wyjaśnij, dlaczego błąd lub brak wartości jest tam wykluczony. Zachowaj kontrolę w pozostałej części pakietu.

Opisuj w Rustdoc po angielsku istotne kontrakty publiczne i nieoczywiste reguły, szczególnie jednostki, granice i zachowanie w razie błędu. Dodawaj wykonywalne przykłady, gdy ułatwiają poprawne użycie API. Przy zmianach zależności uwzględnij kontrolę ostrzeżeń, źródeł i licencji przez `cargo-deny` zgodnie z [zasadami projektu](docs/architecture.md#kontrola-jakości-rusta).
