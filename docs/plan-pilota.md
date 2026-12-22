# Plan implementacji pilota

Etapy wyznaczają kolejne demonstracje działającego programu. Szczegóły techniczne zawiera [architektura](architecture.md). O zastąpieniu Pythona decydujemy osobno po ocenie [ośmiu kryteriów](kryteria-pilota.md).

## Jak pracujemy

Każdy etap dzielimy przed rozpoczęciem na małe zadania. Wypróbujemy pionowe przekroje funkcjonalności (Vertical Slice). Wybieramy jedno zachowanie, przeprowadzamy je przez potrzebne moduły i pokazujemy wynik w teście lub działającym programie. Każde zadanie ma własny warunek ukończenia. Kolejne etapy uszczegóławiamy po zebraniu doświadczeń z poprzednich.

Na koniec etapu wspólnie przechodzimy od wejścia do wyniku, omawiamy mechanizmy Rusta, obsługę błędu i dowody z testów. Wskazujemy, co można uprościć. Samodzielne ćwiczenia na kodzie projektu są dobrowolne.

## 1. Od ramki do wyniku

Tworzymy workspace w `rust/` i pierwszą ścieżkę od bajtów przez adapter protokołu do obliczeń w rdzeniu. Wprowadzamy `tools/check.py` i CI z kontrolami dostępnymi na tym etapie.

Przykładowy podział prac, z osobnym testem dla każdego zachowania:

1. Uruchomić pierwsze obliczenie w rdzeniu. Dla 3000 RPM, −1000 g i ramienia 0,5 m otrzymujemy 4,903325 N·m i około 2,09439382 KM według reguły Pythona.
2. Uzyskać ten sam wynik z [ramki ze stanem OK](protocol.md#rozszerzony-format-ze-szkiców-w-repozytorium) podanej w dwóch porcjach. Pierwsza porcja nie daje próbki, po drugiej powstaje dokładnie jedna. Zakładamy aktywny pomiar.
3. Podać błędną ramkę i następną poprawną. Diagnostyka ujawnia błąd, a poprawny odczyt dociera do obliczeń.
4. Sprawdzić regułę przyjęcia na granicy 300 RPM. Dla 299 RPM mamy odczyt bez próbki, dla 300 RPM mamy próbkę.

**Ukończenie.** Test bez portu i GUI podaje ramkę w dwóch częściach. Powstaje jedna próbka ze sprawdzonym momentem i mocą. Sprawdzamy też błędną ramkę, ujemne obciążenie i granicę 300 RPM. Autor potrafi wskazać miejsce walidacji oraz wyjaśnić typy jednostek, `Result` i pożyczanie bajtów.

## 2. Sesja i odtwarzanie bez sprzętu

Dodajemy stan sesji i pomiaru, zegar, zapis SQLite, CLI oraz odtwarzacz porównawczy w Pythonie. Przygotowujemy małe deterministyczne wejścia dla obu dotychczasowych formatów.

**Ukończenie.** Plik `.krt` zachowuje bajty także uszkodzonych ramek, czasy, ustawienia i działania operatora. Dwa odtworzenia dają te same wyniki. Python i Rust przetwarzają ten sam plik. Test celowej różnicy wskazuje pierwsze rozbieżne zdarzenie. CLI zwraca tekst i JSON. Autor wyjaśnia przejście od `Command` przez zmianę stanu do `Effect` i obsługę kolejnego `Event`.

## 3. Rejestracja na żywo

Dodajemy port szeregowy, wątki pomiaru i zapisu, kanały oraz polecenia `devices`, `probe` i `record`. Zaczynamy od symulatora. Przy pierwszym dostępie do stanowiska zapisujemy strumień starej płytki przed zmianą firmware.

**Ukończenie techniczne.** Sesję z symulatora można odtworzyć w obu implementacjach. Sprawdzamy utratę połączenia, ciszę, restart, błąd zapisu i odzyskanie pliku. Autor potrafi wskazać właściciela portu i prześledzić los porcji bajtów przy pełnej kolejce.

**Próba stanowiskowa.** Osobno dokumentujemy porównanie na rzeczywistym strumieniu. Zachowujemy oryginał. Dla RPM/G porównujemy odbiór i interpretację odczytów. Samo połączenie wystarcza do zapisu sesji diagnostycznej, ale ten format nie potwierdza gotowości do Startu. Bez dostępu do płytki pozostawiamy próbę otwartą i kontynuujemy prace niezależne od sprzętu. Jeśli odzyskanie starego strumienia okaże się niemożliwe, dokumentujemy ograniczenie i wspólnie oceniamy jego wpływ.

**Wcześniejsze GUI.** Jeśli pojawi się okazja do prób u operatora, po etapie 3 przyspieszamy część etapu 5. W docelowym GUI udostępniamy wybór portu, połączenie, ustawienie ramienia, Start i Stop, RPM, moment, moc, stan zapisu i prosty wykres. Obowiązują te same warunki gotowości co w pełnej aplikacji.

## 4. Diagnostyka czujników

Po porównaniu na dotychczasowym strumieniu rozwijamy protokół według [ADR-0003](adr/0003-diagnostyka-czujnikow.md) i [ADR-0008](adr/0008-wersjonowanie-protokolu.md). Uzgadniamy format odpowiedzi na `V` i transmisji diagnostycznych, aktualizujemy symulator, firmware, adapter oraz CLI.

**Ukończenie.** Oba szkice kompilują się na Uno. Sprawdzamy na urządzeniu wpływ dodatkowej transmisji na pomiar, wykrywanie strat i niezależne włączanie obu źródeł. Z pliku można zdalnie prześledzić podejrzaną próbkę aż do dostępnych odczytów. Wcześniejsze pliki nadal dają się odtworzyć.

## 5. Pełny przebieg pracy operatora

GUI może powstawać po etapie 3 równolegle z diagnostyką. Dodajemy polski interfejs, ustawienia, wykresy, historię, porównanie, pakiet diagnostyczny i pozostałe polecenia CLI. Wzorcem wyglądu jest [prototyp GUI](prototyp-gui/WNIOSKI.md) na sztucznych danych.

**Ukończenie.** Operator wykonuje i opisuje pomiar, widzi jakość danych i stan zapisu, odnajduje wynik po ponownym otwarciu oraz porównuje dwa pomiary także z różnych sesji. Sprawdzamy trzeci pomiar i przypięcie odniesienia. Agent potrafi odtworzyć wynik z pakietu przez CLI. Autor wyjaśnia, które reguły są wspólne dla obu interfejsów.

## 6. Wydanie próbne i ocena

Ćwiczymy budowanie paczki bez tagu na zwykłym commicie. Dla wersji przeznaczonej na stanowisko stosujemy [procedurę wydania](architecture.md#wydania-na-stanowisko). Weryfikujemy Windows, dwugodzinną pracę, rzeczywiste zakłócenia, wskazania RPM oraz samodzielną obsługę przez operatora.

**Ukończenie.** Każde z ośmiu kryteriów ma wynik i dowód albo przyczynę braku weryfikacji. Niesprawdzone kryteria pozostają otwarte. Decyzję o przejściu na Rusta podejmujemy wspólnie po przeglądzie wyników. Do tego czasu zachowujemy działającą wersję Pythonową.
