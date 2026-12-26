# Architektura Hamowni

Dokument rozwija [decyzję o pilocie](adr/0001-pilot-rust.md) i [podział odpowiedzialności między pakietami](adr/0007-cztery-pakiety.md). Opisuje uzgodniony zakres pilota. [Słownik](../GLOSSARY.md) definiuje pojęcia pomiarowe.

[Plan pilota](plan-pilota.md) opisuje sześć etapów i warunki ich ukończenia. [Kryteria pilota](kryteria-pilota.md) służą do osobnej decyzji o zastąpieniu Pythona.

## Granice systemu

Jeden operator korzysta z jednego komputera i jednego stanowiska. Aplikacja obsługuje maksymalnie jedno aktywne połączenie z Arduino i jeden aktywny pomiar. W trakcie jednej próby stanowiskowej operator może kolejno rozpocząć i zakończyć kilka pomiarów.

Aplikacja służy do pomiaru i diagnostyki. Operator może zlecić tarowanie i reset wskazania RPM. Sterowanie obciążeniem, przepustnicą i zabezpieczeniami stanowiska pozostaje poza zakresem pilota.

Rdzeń obliczeń korzysta z wielkości fizycznych niezależnie od technologii czujnika. Firmware wyznacza RPM. Aplikacja nie wymaga wyboru czujnika przez operatora. Wymiana czujnika przy zachowaniu znaczenia, jednostek i czasu odniesienia odczytów nie zmienia reguł obliczania momentu i mocy.

## Pomiar i zdalna diagnostyka

Najpierw rejestrujemy strumień obecnego firmware i porównujemy Pythona z Rustem na tym samym wejściu. Następnie, bez czekania na gotowe GUI, rozszerzamy firmware zgodnie z [ADR-0003](adr/0003-diagnostyka-czujnikow.md).

- Płytka na stanowisku według operatora nadal wysyła starsze ramki RPM/G. Dla tego formatu obsługujemy odbiór, zapis sesji, diagnostykę, odtwarzanie i testy porównawcze z Pythonem. Nie możemy potwierdzić świeżości obciążenia ani zakończenia tary.
- Firmware w repozytorium wysyła również MS, SEQ i STATE. Pełna obsługa operatora wymaga protokołu pozwalającego potwierdzić gotowość.
- Przyszłe rozszerzenie diagnostyczne wprowadza [jawną wersję protokołu, wersję firmware oraz listę możliwości](adr/0008-wersjonowanie-protokolu.md). Oba dotychczasowe formaty pozostają bez przypisanej przez nas fikcyjnej wersji.

Po połączeniu i wykryciu restartu adapter na żywo będzie inicjował [identyfikację urządzenia](protocol.md#identyfikacja-urządzenia) komendą `V`. W etapie 3 program nie wysyła `V`, bo żaden szkic na nią nie odpowiada. Wersja protokołu określa sposób interpretacji danych, a 16-bitowa maska `Capabilities` dostępne funkcje. Jawnie nieobsługiwana wersja blokuje pomiar i automatyczne komendy. Operator otrzymuje ostrzeżenie, a zapis surowych danych trwa, o ile działa zapis sesji. Podczas odtwarzania identyfikacja pochodzi z pliku.

```mermaid
flowchart TD
    A["Arduino"] --> P["Podstawowe dane pomiarowe"]
    A -.-> H["Diagnostyka impulsów obrotowych"]
    A -.-> X["Dodatkowe dane HX711"]
    P --> R["Rejestracja odebranych bajtów na PC"]
    H --> R
    X --> R
    R --> N["Niezmienne dane źródłowe sesji"]
    N --> B["Analiza z ustawieniami odniesienia"]
    N --> C["Analiza z innymi ustawieniami"]
```

W sesji zapisujemy dostępne informacje o sposobie wyznaczania RPM, w tym rodzaj czujnika, liczbę impulsów na obrót, metodę i parametry przetwarzania sygnału. W rozszerzonym protokole źródłem jest deklaracja firmware w odpowiedzi na `V` po połączeniu i po wykrytym restarcie. Deklaracja opisuje konfigurację firmware. Fizyczne wskazania sprawdzamy [na stanowisku](kryteria-pilota.md#weryfikacja-wskazań-rpm). Brak danych nie uprawnia do przypisania czujnika na podstawie samego pola RPM.

Przerywane strzałki oznaczają niezależnie włączane źródła [diagnostyki szczegółowej](protocol.md#diagnostyka-szczegółowa). Docelowo oba są domyślnie wyłączone. Do czasu identyfikacji `V` szkic stanowiska wysyła je [zawsze](protocol.md#surowe-dane-czujników). Automatyczny zapis odebranych bajtów działa niezależnie od tego ustawienia. W pilocie zachowujemy tekst i 115200 bit/s. Na sprzęcie sprawdzimy kompletność danych, rozdzielczość czasową i wpływ diagnostyki na pomiar podstawowy przed ewentualną zmianą kodowania.

Ryzyko zgodności wykryte w [szkicu stanowiska](../hamownia_arduino_gotowy/hamownia_arduino_gotowy.ino) i [symulatorze](../hamownia_arduino_mock/hamownia_arduino_mock.ino) dotyczy jednobajtowych komend. Oba rozpoznają R wewnątrz hipotetycznego zapytania VERSION? jako reset RPM. Reakcji starszego firmware na stanowisku nie znamy.

## Organizacja Cargo Workspace

Wirtualny Cargo Workspace ma manifest `rust/Cargo.toml` i cztery pakiety w `rust/crates/`. Python, szkice Arduino i dotychczasowe testy pozostają w obecnych katalogach. Jeden wspólny `rust/Cargo.lock` przechowujemy w Git. Aktualizacje zależności podlegają przeglądowi i testom. Po utworzeniu workspace standardowe polecenie testów CI z katalogu repozytorium to `cargo test --workspace --locked --manifest-path rust/Cargo.toml`.

| Pakiet | Odpowiedzialność |
|---|---|
| `hamownia-core` | Domena i przypadki użycia wspólne dla obu programów |
| `hamownia-infrastructure` | Wspólne adaptery, w tym dostęp do portu COM i plików sesji |
| `hamownia-desktop` | GUI operatora oraz dobór i połączenie komponentów aplikacji desktopowej |
| `hamownia-cli` | Polecenia, wyniki tekstowe i JSON, kody zakończenia oraz dobór komponentów dla wybranej operacji |

Moduły grupujemy według odpowiedzialności. Przykładowe nazwy to `domain::measurement`, `domain::session` i `domain::quality`. Wydzielamy je w miarę pojawiania się kodu. Udostępniamy tylko operacje i typy potrzebne odbiorcom. Angielskie nazwy z kodu zachowujemy w polskiej dokumentacji. Komentarze w kodzie piszemy po angielsku. GUI i ustawienia operatora są po polsku.

### Dobór bibliotek

Wybrana biblioteka trafia do manifestu pakietu dopiero wraz z pierwszą funkcją, która jej potrzebuje. Wersje dobieramy przy implementacji i sprawdzamy na Windows. Tabela opisuje plan wykorzystania zależności.

| Pakiet lub obszar | Biblioteki i ich rola |
|---|---|
| `hamownia-core` | Obliczenia i stan korzystają ze standardowej biblioteki Rusta. `thiserror` pomaga implementować standardowe kontrakty typowanych błędów w pakietach, które ich potrzebują. |
| `hamownia-infrastructure` | `serialport` do synchronicznej obsługi portu i wyszukiwania urządzeń, `rusqlite` z opcją `bundled` do plików sesji, `uuid` do `SessionId`, `toml` do ustawień. |
| `hamownia-desktop` | `eframe` do uruchomienia okna, `egui` do interakcji i `egui_plot` do wykresów. |
| `hamownia-cli` | `clap` z opcją `derive` do argumentów, `serde` i `serde_json` do odpowiedzi. `try_parse()` umożliwia obsługę błędów zgodnie z kontraktem CLI. Pomoc i wyświetlenie wersji to poprawne wywołania. |
| Logi obu programów | `tracing` rejestruje zdarzenia z polami, `tracing-subscriber` filtruje i formatuje wpisy, `tracing-appender` odpowiada za pliki i rotację. Konfigurację inicjujemy przy uruchomieniu programu. |
| Testy | `proptest` w pakietach z testami właściwości i `egui_kittest` w aplikacji desktopowej jako zależności testowe. |

Przy wprowadzaniu `thiserror` pokażemy ręczną implementację prostego błędu i omówimy, co zastępuje makro.

### Wersjonowanie

Aplikacja (wspólne wydanie GUI i CLI) oraz firmware mają niezależne wersje według [SemVer](https://semver.org/lang/pl/). W pilocie stosujemy `0.x.y`. Przed wydaniem 1.0 określimy publiczne gwarancje zgodności, w tym dla CLI, odczytu danych i komunikacji ze stanowiskiem. O współpracy z urządzeniem decydują [protokół i obsługiwane funkcje](protocol.md). Poprawka wykresu może wymagać wydania samej aplikacji.

Protokół stanowiska, schemat pliku sesji, algorytm obliczeniowy i schemat JSON CLI mają osobne rosnące numery całkowite. Numer algorytmu zmieniamy przy zmianie reguł wpływających na wyniki. Dla JSON CLI zwiększamy `schema_version` wyłącznie przy zmianach niezgodnych ze starszymi odbiorcami. Zachowujemy rozpoznawanie wcześniejszych ramek bez jawnej wersji.

Każda kompilacja aplikacji zawiera identyfikator commita Git i profil kompilacji. Przy lokalnych zmianach źródeł dodajemy oznaczenie `dirty`, ponieważ sam commit nie wystarcza do odtworzenia takiej kompilacji. Dane te wraz z wersją aplikacji udostępniamy w GUI, CLI, metadanych sesji i paczce diagnostycznej. `hamownia-cli --version` i metadane sesji już je podają. Dane zbiera skrypt `build.rs` w `hamownia-cli`. `dirty` dotyczy plików w katalogu `rust/`, także nieśledzonych. Kompilacja bez dostępu do Git podaje commit i `dirty` jako nieznane.

### Composition Root

Każdy program ma własne miejsce inicjalizacji, w którym dobiera konkretne adaptery i łączy je z logiką aplikacji. Przy odtwarzaniu sesji CLI korzysta z czytnika pliku i zapisanej osi czasu bez otwierania portu COM. Przy pracy na żywo GUI korzysta z adaptera urządzenia po wybraniu połączenia. Wspólne funkcje tworzące komponenty mogą służyć obu programom. Reguły dopuszczenia Startu i obliczenia pozostają w `hamownia-core`.

### Kontrola jakości Rusta

Wszystkie cztery pakiety dziedziczą reguły z `[workspace.lints]` przez `[lints]` z `workspace = true`. Reguła `unsafe_code = "forbid"` dotyczy własnego kodu Rusta. Zależności zewnętrzne mogą wewnętrznie korzystać z `unsafe`.

Po utworzeniu workspace uruchamiamy z katalogu `rust/`:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
```

Stosujemy standardowy styl rustfmt i domyślne reguły Clippy uzupełnione o `clippy::unwrap_used` i `clippy::expect_used`. Dla testów włączamy w `clippy.toml` opcje `allow-unwrap-in-tests` i `allow-expect-in-tests`. W kodzie produkcyjnym wyjątek wymaga lokalnego uzasadnienia zgodnego z [zasadami obsługi błędów](#obsługa-błędów). W CI ostrzeżenia powodują niepowodzenie kontroli. Grupy `pedantic` oraz `restriction` pozostają poza globalnym zestawem.

Publiczne kontrakty o nieoczywistym zachowaniu opisujemy po angielsku w Rustdoc. Wyjaśniamy istotne jednostki, warunki brzegowe, znaczenie wyników i błędów. Tam, gdzie przykład ułatwia poprawne użycie API, sprawdzamy go jako doctest (`cargo test --workspace --doc --locked` z katalogu `rust/`). Nie ustalamy procentowego progu pokrycia dokumentacją.

Po zmianach zależności oraz okresowo w CI uruchamiamy `cargo-deny`. Sprawdzamy opublikowane ostrzeżenia dotyczące bibliotek, pochodzenie pakietów i zgodność licencji z konfiguracją projektu. Wyniki kontroli licencji raportujemy do przeglądu. Sama obecność kilku wersji zależności nie blokuje pracy. Narzędzie służy wyłącznie do kontroli projektu.

### Kontrola granic

Graf poniżej wyznacza dozwolone bezpośrednie zależności między pakietami. Test architektury sprawdza deklaracje w manifestach i graf rozwiązywany przez Cargo na podstawie `cargo metadata --format-version 1 --locked` z katalogu `rust/`. Przy ocenie zależności rozróżnia kod produkcyjny i testowy. Przykładowe naruszenia to dodanie biblioteki portu COM lub GUI do rdzenia oraz zależność CLI od aplikacji desktopowej. Dla zależności między pakietami workspace porównujemy ścieżkę z deklaracji z katalogiem właściwego manifestu, także gdy zależność opcjonalna jest nieaktywna. W rozwiązanym grafie sprawdzamy również identyfikator pakietu. Sprawdzamy także, czy testy `hamownia-core` działają samodzielnie.

## Zależności i odtwarzanie

```mermaid
flowchart TD
    desktop["hamownia-desktop"] --> core["hamownia-core"]
    cli["hamownia-cli"] --> core
    desktop --> infra["hamownia-infrastructure"]
    cli --> infra
    infra --> core
    desktop --> gui["egui, eframe, egui_plot"]
```

Strzałka prowadzi od pakietu do jego zależności. W jednym Cargo Workspace obie aplikacje korzystają z tych samych reguł protokołu, obliczeń i obsługi sesji i pomiarów. GUI przekazuje polecenia i prezentuje wyniki. CLI umożliwia prześledzenie drogi od wejścia do wyniku bez okna i podłączonego Arduino. Udostępnia tekst, stabilny JSON oraz udokumentowane kody zakończenia.

Plik sesji ze stanowiska ma umożliwić autorowi zbadanie problemu na innym komputerze. Dla każdej istotnej operacji pomiarowej trzeba móc ustalić, jakie dane i reguły doprowadziły do wyniku lub pominięcia odczytu.

Każda analiza korzysta z niezmienionych danych źródłowych sesji i daje osobny wynik. Zachowujemy znak odczytu obciążenia. W wariancie zgodnym z Pythonem wartość bezwzględną stosujemy przy obliczaniu siły. Docelowa reguła wykorzystania znaku i przyczyny ujemnych wskazań pozostają otwarte. Ponowne obliczenia są możliwe tylko w zakresie informacji zapisanych przez stanowisko i aplikację.

## Rdzeń i adaptery

Zgodnie z [ADR-0006](adr/0006-rdzen-i-adaptery.md) oddzielamy odpowiedzialności logiczne. Reguły sesji i pomiaru realizuje typ `Session` w `hamownia-core`. Przyjmuje `Command` i `Event` z czasem od początku sesji, a działania zwraca jako `Effect`.

| Obszar | Odpowiedzialność | Kierunek zależności |
|---|---|---|
| Domena | Wielkości fizyczne, obliczenia, reguły kwalifikacji próbek i oceny jakości | Bez zależności od interfejsów użytkownika, sprzętu, zegara systemowego i plików |
| Logika aplikacji | Obsługa poleceń i zdarzeń, przebieg sesji i pomiarów, koordynacja analiz i porównań | Korzysta z domeny i określa kontrakty wejść oraz działań |
| Powłoka i adaptery | Dostarczanie wejść, realizacja działań, raportowanie rezultatów, komunikacja z otoczeniem | Korzystają z kontraktów rdzenia i bibliotek technicznych |
| GUI i CLI | Tłumaczenie żądań operatora lub skryptu na polecenia, prezentacja wyników | Korzystają ze wspólnych przypadków użycia |

Port oznacza kontrakt na granicy aplikacji. Może nim być funkcja przyjmująca polecenie albo typ opisujący działanie. Stosujemy `trait`, gdy wymienność implementacji lub wspólne zachowanie dają konkretną korzyść.

### Granica protokołu i odtwarzania

W `hamownia-infrastructure` moduł `serial` jako jedyny otwiera port i tłumaczy jego błędy. `live` prowadzi nagranie i sprawdzenie urządzenia: czyta port, pilnuje ciszy i końca tary, a wątek zapisu otrzymuje dane przez kolejkę. Przyjmuje dowolny port z cechą `DevicePort` i dowolny zegar, więc testy używają portu sterowanego przez test. `session_file` rejestruje porcje przed interpretacją, także przy błędach parsera. `arduino_protocol` składa ramki, interpretuje komunikaty i koduje polecenia bez dostępu do portu. `raw_stream` czyta [surowe dane czujników](protocol.md#surowe-dane-czujników) i liczy luki w ich numeracji. Rdzeń ich nie dostaje, bo nie wpływają na pomiar. `recording` ustala kolejność: zapis porcji, interpretacja, decyzja `Session`. Zaokrągla przy tym czas do pełnych mikrosekund, czyli do dokładności pliku, żeby sesja na żywo i odtworzenie podejmowały te same decyzje. `replay` dostarcza zapisane porcje oraz pozostałe zdarzenia w kolejności z pliku. Obie ścieżki korzystają z tego samego parsera.

```mermaid
flowchart TD
    S["serial"] --> R["recording: zapis porcji przed parsowaniem"]
    R --> F["session_file"]
    R --> P["arduino_protocol"]
    P -->|Surowe linie| W["raw_stream: liczniki i luki"]
    F --> L["replay"]
    L -->|Odebrane bajty| P
    L -->|Pozostałe wejścia w kolejności sesji| A["hamownia-core"]
    P -->|Zdarzenia niezależne od Arduino| A
    A --> D["Analysis i wyniki"]
```

`hamownia-core` odpowiada za `Analysis`, w tym kwalifikację próbek i obliczenia. Otrzymuje znaczenie zdarzeń wraz z czasem i powiązaniem ze źródłem. Dla STALE adapter przekazuje niedostępność świeżego obciążenia i zachowuje dostępne RPM. Dla TARE_OK przekazuje fakt zakończenia tary. Szczegóły pisowni pól i komend pozostają w adapterze.

### Przebieg operacji

`Command` to żądanie kierowane do rdzenia, które reguły aplikacji mogą odrzucić. `Event` opisuje zaobserwowany fakt. `Effect` opisuje pracę zewnętrzną zleconą przez rdzeń powłoce. Samo utworzenie opisu nie wykonuje operacji. Polecenie lub zdarzenie może zmienić stan bez zlecania jakiegokolwiek działania zewnętrznego.

Poniższy diagram pokazuje przepływ informacji. Zwrócenie opisu działania nie tworzy zależności rdzenia od wykonującego je adaptera.

```mermaid
flowchart TD
    L["Obsługa na żywo"] --> I["Uporządkowane polecenia i zdarzenia"]
    R["Odtwarzanie sesji lub test"] --> I
    I --> A["Logika aplikacji"]
    A --> D["Reguły domenowe"]
    D --> A
    A --> V["Stan i wyniki dla GUI, CLI i testów"]
    A --> E["Opis działania"]
    E -->|Na żywo| X["Wykonanie przez powłokę"]
    X -->|Wynik operacji| I
    E -->|Odtwarzanie| C["Porównanie z historią bez sterowania sprzętem"]
```

Rdzeń może modyfikować własny stan. Nie wymaga kopiowania historii próbek przy każdym wejściu. Dla tego samego stanu początkowego, ustawień i kolejności wejść ma podejmować te same decyzje. Kolejność ma znaczenie także przy jednakowych znacznikach czasu.

### Przykład weryfikacji granicy

1. Operator żąda tary podczas pomiaru. Rdzeń odmawia i nie zleca wysyłki.
2. Przy połączonym, gotowym urządzeniu poza pomiarem rdzeń może zlecić tarę. Na żywo adapter tłumaczy to działanie na komendę urządzenia i zgłasza wynik wysyłki. Błąd wysyłki nie może dać potwierdzenia zakończenia tary.
3. Sukces wysyłki, odebranie TARE_OK i świeża ramka OK to odrębne fakty. W aktualnym protokole samo TARE_OK nie wystarcza do dopuszczenia Startu.
4. Podczas odtwarzania ponownie wyznaczamy działania, a rezultaty operacji i bajty urządzenia pochodzą z pliku sesji. Sprawdzamy, że żadne żądanie z historii nie trafia do fizycznego portu COM.

## Runtime i własność danych

Zgodnie z [ADR-0009](adr/0009-runtime-pomiaru.md) oba programy korzystają z tych samych bibliotek, lecz każdy proces ma własny stan i dobiera sposób wykonania do zadania. Poniższe strzałki pokazują przepływ informacji podczas pomiaru na żywo. Każdy kierunek może wymagać innej polityki dostarczania wiadomości.

```mermaid
flowchart TD
    G["Main Thread — egui"] -->|Polecenia operatora| M["Measurement Thread — serial, arduino_protocol, Core"]
    M -->|Snapshot i ostrzeżenia| G
    M -->|Sample Batch| G
    M -->|Porcje bajtów i historia zdarzeń| S["Storage Thread — zapis i synchronizacja"]
    S -->|Stan zapisu i błędy| M
```

`Measurement Thread` jest jedynym właścicielem otwartego portu COM oraz modyfikowalnego stanu bieżącej sesji i pomiaru. Otwiera port, odbiera i wysyła bajty oraz zamyka połączenie. Każda strzałka oznacza osobny kanał logiczny. Polecenia, dane do zapisu, potwierdzenia zapisu, stan i porcje próbek mają różne wymagania dotyczące dostarczenia.

Początkowy limit oczekiwania na odczyt wynosi 20 ms. Po upływie limitu bez danych wątek sprawdza polecenia i wraca do odczytu. Parser zachowuje fragment ramki. Ostrzeżenie po sekundzie ciszy ma osobny licznik. Na Windows sprawdzimy odbiór ramki podzielonej przerwą dłuższą niż 20 ms i czas reakcji na Stop przy milczącym urządzeniu oraz ciągłym napływie danych.

Właściciel pomiaru nadaje wejściom rosnący numer w ramach sesji zgodnie z kolejnością obsługi. Numer odróżnia także wejścia z tym samym czasem. Zachowujemy osobno czas odbioru i SEQ urządzenia. Po odebraniu porcji bajtów przekazujemy jej kopię do kolejki zapisu przed parsowaniem. Parser może korzystać z oryginalnego bufora. To prosty punkt wyjścia przy obecnej przepustowości portu.

Kanały mają ograniczoną pojemność. Polecenia Start i Stop oraz istotne błędy nie mogą znikać bez informacji dla operatora. Zaczynamy od `std::thread` i ograniczonych kolejek `std::sync::mpsc::sync_channel`. Wątek pomiarowy przekazuje dane do zapisu przez `try_send`. Zwykła kolejka FIFO nie zastępuje starszego stanu najnowszym. Dodatkową bibliotekę kanałów rozważymy przy wykazanej potrzebie.

Jeżeli kolejka zapisu jest pełna, `Measurement Thread` zgłasza błąd zapisu bez czekania na wolne miejsce. Kończy przekazywanie danych do ciągłej rejestracji tej sesji i oznacza zapis jako niekompletny. Zachowujemy już utrwalone dane. Późniejsze potwierdzenie zapisu wcześniejszej porcji nie usuwa ostrzeżenia. Pomiar i podgląd trwają zgodnie z [zasadami obsługi błędu zapisu](#rejestracja-i-odzyskiwanie). Nie wznawiamy rejestracji automatycznie.

Test zatrzymuje odbiorcę małej kolejki, doprowadza do jej przepełnienia i sprawdza dalszy odbiór próbek oraz obsługę Stop. Po odblokowaniu odbiorcy zapis nadal musi być oznaczony jako niekompletny.

GUI odświeża się niezależnie od odbioru. Osobno otrzymuje aktualny stan (`Snapshot`) oraz kolejne porcje próbek wykresu (`Sample Batch`). Nowsze wskazanie może zastąpić poprzednie. Pominięcie pośredniego odświeżenia nie usuwa próbek z historii. Początkowy cel do sprawdzenia podczas pracy to do 20–30 odświeżeń na sekundę przy zmieniających się danych.

Pętlą pomiaru dla okna jest `control` z `live/control.rs`. Stan (`SessionState`) i próbki krzywej są pod jednym `Mutex` w `SharedState`, dlatego nie trzeba łączyć dwóch kolejek. Okno kopiuje cały stan i tylko te próbki, których jeszcze nie ma. Krzywe wcześniejszych pomiarów sesji (`earlier_curves`) już się nie zmieniają, więc wszystkie kopie stanu je współdzielą. Okno nie składa ich samo, bo przy szybkim Stop i Start zgubiłoby ostatnie próbki. Pętla `record` jest osobna, bo kończy się po restarcie płytki i po błędzie zapisu, a `control` działa dalej. Czytanie portu, cisza, tara, zapis i `Recording` są wspólne. Po odbiorze etapu 3 ocenimy, czy przenieść `record` na wspólną pętlę.

Pętla decyduje też, gdzie linia wykresu się urywa. `CurvePoint::starts_line` jest ustawione, gdy od poprzedniej próbki minęło co najmniej 1000 ms czasu pomiaru albo była między nimi ramka STALE lub TARING. Próbki w 5,000 s i 5,999 s są więc połączone, a w 5,000 s i 6,000 s już nie. Odczyt poniżej progu RPM linii nie urywa. Dla formatu RPM/G stan podaje tylko prędkość, bo stary szkic po awarii wagi powtarza ostatnie obciążenie.

Wczytanie wyniku historycznego do porównania podczas pomiaru powinno być możliwe bez ponownego przetworzenia całego strumienia. Na początek nie tworzymy stałego `Analysis Thread`. Sprawdzimy responsywność na realistycznych plikach. Kosztowna analiza nie powinna blokować `Measurement Thread`.

### Zgodność GUI i CLI

Oba programy korzystają ze wspólnej implementacji `Replay`, parsera i `Analysis`. CLI może przetwarzać plik sekwencyjnie w jednym wątku. Dla automatycznych testów i diagnostyki CLI ma też umożliwiać wykrywanie portów, sprawdzenie urządzenia i rejestrację sesji przez te same moduły co GUI. Dany port otwiera jeden proces naraz. Zajęty port zgłaszamy wywołującemu. Analiza pliku działa bez otwierania portu i bez komunikacji z działającym GUI.

Interfejsy odpowiadają za dobór wejścia i prezentację, a wspólne biblioteki za reguły i domyślne ustawienia pomiarowe. Automatyczny test przechodzi przez oba interfejsy dla tej samej sekwencji wejść i wersji algorytmu. Sprawdza zgodność ustawień domyślnych oraz porównuje przyjęte próbki, ich czasy, powody pominięć, maksima i ostrzeżenia przed formatowaniem wyników. Powtarzamy test z jawnie podaną konfiguracją. Pierwotny wynik historyczny i ponowna analiza z innymi ustawieniami mogą się różnić.

### Potwierdzenie zapisu i Graceful Shutdown

Rozróżniamy przyjęcie do kolejki, zapis do pliku, udaną synchronizację z nośnikiem i błąd. Potwierdzenia synchronizacji mogą być zbiorcze. Samo wysłanie wiadomości do `Storage Thread` nie uprawnia GUI do pokazania „Zapisano”. W `StorageState` „zapisane” oznacza transakcję SQLite zakończoną z `synchronous = FULL`, osobno dla ostatniego zdarzenia, liczby wyników pomiarów i końca sesji. Pole `waiting` podaje wiek najstarszych danych, które jeszcze na to czekają. Po pierwszym błędzie pole `failed` zostaje ustawione do końca sesji, także gdy później zatwierdzą się wcześniejsze porcje. Gdy pliku nie udało się utworzyć, `has_file` ma wartość `false` i od początku nic nie jest zapisywane, ale pomiary są możliwe.

Przy normalnym zamykaniu kończymy aktywny pomiar, zatrzymujemy odbiór i przekazujemy ostatnie dane sesji. `Storage Thread` opróżnia kolejkę i synchronizuje plik. Po potwierdzeniu wyniku aplikacja zwalnia zasoby i kończy pracę wątków. Po udanym zapisie GUI zamyka się bez pytania. Podczas oczekiwania pozostaje responsywne i pokazuje postęp. Jeśli zapis się nie udał, operator może zapisać dostępne wyniki w innym miejscu (zapis ratunkowy powstanie po pierwszej wersji okna), zamknąć mimo ostrzeżenia lub anulować zamknięcie okna. Anulowanie nie wznawia zakończonego pomiaru. Gdy zapis trwa dłużej niż 5 s, okno można zamknąć bez czekania, a dane oczekujące na zapis przepadają. Zapis odzyskanych wyników nie przywraca brakujących bajtów sesji.

### Obsługa błędów

Wskazujemy, która operacja się nie udała, znaną przyczynę i wpływ na dalszą pracę. Jeśli przyczyna pozostaje nieznana, podajemy zaobserwowany problem. Przykładowo pełna kolejka nie dowodzi awarii dysku. Informacja musi dotrzeć do GUI lub CLI również wtedy, gdy zawiodła sama ścieżka zapisu. Dla rzadkich błędów zaczynamy od prostej reakcji i czytelnego komunikatu. Rozbudowę mechanizmów odzyskiwania uzasadniamy skutkami awarii lub doświadczeniami ze stanowiska.

Dla przewidywalnych niepowodzeń stosujemy `Result`. Odrębne typy błędów wprowadzamy tam, gdzie odbiorca potrzebuje rozróżnienia, np. dla pomiaru, protokołu, pliku sesji i urządzenia. Typy błędów bibliotek pozostają w adapterach. W kodzie produkcyjnym każde `unwrap()` lub `expect()` wymaga wskazania, dlaczego konstrukcja programu wyklucza `Err` lub `None`. W testach dopuszczamy przerwanie testu, gdy oczekiwany sukces nie nastąpił.

GUI pokazuje krótki komunikat po polsku, umożliwia rozwinięcie szczegółów technicznych i skopiowanie ich do schowka. Log techniczny rejestruje również problemy sprzed rozpoczęcia sesji. Zdarzenia potrzebne do odtworzenia pomiaru pozostają w pliku sesji. W `tracing-appender` ustawiamy rotację dzienną i początkowy limit 14 plików technicznych. Sprawdzimy rozmiar logów podczas prób długotrwałych. Limit dotyczy liczby plików, bez gwarancji konkretnego rozmiaru lub liczby dni historii. Rotacja nigdy nie usuwa plików sesji.

### Diagnostyka zdalna

GUI umożliwia przygotowanie lokalnego pakietu ZIP również wtedy, gdy problem wystąpił przed nawiązaniem połączenia. Operator widzi listę składników i wybiera, czy dołączyć jedną sesję. Pakiet obejmuje dostępne informacje potrzebne do diagnozy danego problemu, np. odpowiedni fragment logu, wersje programu i urządzenia, istotne ustawienia oraz podsumowanie braków. Przed dołączeniem pliku sesji informujemy, że zawiera również opisy i notatki. Pomijamy zbędne dane użytkownika. Operator sam decyduje o przekazaniu archiwum. Aplikacja działa lokalnie bez telemetrii zewnętrznej i automatycznej wysyłki.

Po poprawnym zamknięciu plik sesji można dołączyć bezpośrednio. Bieżącą sesję można dołączyć po zatrzymaniu pomiaru bez rozłączania Arduino. Tworzymy spójną kopię przez SQLite Online Backup API. W podsumowaniu zaznaczamy, że sesja w chwili kopiowania była otwarta. Jeśli kopia się nie uda, informujemy operatora o braku sesji w pakiecie. Nie kopiujemy bezpośrednio otwartej bazy. GUI proponuje zapis ZIP na pulpicie i pozwala wybrać inne miejsce.

Wpisy techniczne dotyczące sesji identyfikujemy przez `SessionId` oraz, gdy mają zastosowanie, numer pomiaru i numer zdarzenia. Identyfikatory uzupełniają istniejące wpisy. Nie generujemy wpisu dla każdej próbki ani nie powielamy surowego strumienia. Domyślnie zapisujemy `ERROR`, `WARN` i `INFO`. Na żądanie włączamy również `DEBUG`. W pilocie pomijamy `TRACE`. Rejestrujemy istotne zdarzenia i zmiany stanu, ograniczając powtarzające się komunikaty. Przykładowo rejestrujemy początek ciszy i powrót danych bez wpisu po każdym przekroczeniu limitu czasu odczytu portu.

Testy obejmują pakiet bez połączenia, kopię otwartej sesji po Stop, odmowę zapisu kopii i serię timeoutów. Sprawdzamy czytelność kopii, dalszy zapis oryginału, poprawność informacji o brakach i liczbę komunikatów o tej samej przerwie.

## CLI i automatyzacja

`hamownia-cli` udostępnia przypadki użycia stopniowo, wraz z implementacją wspólnych bibliotek. Działają `devices`, `probe`, `record`, `recover` i `replay`. Pozostałe są planowane.

| Polecenie | Zadanie |
|---|---|
| `devices` | Lista portów i urządzeń |
| `probe` | Sprawdzenie urządzenia i protokołu |
| `record` | Rejestracja sesji na żywo |
| `recover` | Czytelna kopia przerwanego nagrania |
| `inspect` | Odczyt metadanych i spisu pomiarów |
| `replay` | Odtworzenie zdarzeń według zapisanej kolejności i czasu |
| `analyze` | Ponowne obliczenia wybranym algorytmem |
| `diagnose` | Ocena jakości danych i komunikacji |
| `explain` | Prześledzenie pochodzenia próbki |
| `compare` | Porównanie pomiarów lub wyników analiz |
| `validate` | Sprawdzenie poprawności pliku sesji |

Operacje na plikach domyślnie pozostawiają źródło i konfigurację bez zmian. Nie otwierają portu. Zapis wyniku wymaga jawnego żądania. Jeżeli odczyt wymaga odzyskania bazy po awarii, CLI informuje o tym zamiast samoczynnie modyfikować oryginał. Rejestracja na żywo jest jawnym żądaniem zapisu.

CLI działa bez pytań interaktywnych. Przy błędnym wywołaniu wskazuje problem, którego argumentu lub wartości dotyczy i jak poprawić wywołanie. Wynik jest dostępny jako tekst lub JSON. W trybie JSON `stdout` zawiera wyłącznie odpowiedź w JSON. Logi, postęp i dodatkowe komunikaty diagnostyczne trafiają do `stderr`. Odpowiedź o błędzie zawiera stabilny kod tekstowy w `error.code`, zrozumiały opis w `error.message` i kontekst zależny od operacji. Skrypty podejmują decyzje na podstawie kodów. Zmiana treści komunikatu nie zmienia znaczenia kodu.

Wszystkie odpowiedzi JSON mają wspólne pole `schema_version`. Wartość początkowa wynosiła 1, od usunięcia `probe.line_ending` 2, a od pomiarów z biegiem 3, bo `torque_nm` przestał oznaczać zawsze pompę. Numer zwiększamy przy zmianie niezgodnej ze starszymi odbiorcami, np. usunięciu pola lub zmianie jednostki. Dodanie opcjonalnego pola zachowuje numer. Odbiorcy pomijają nieznane pola. Wersja dotyczy struktury i znaczenia odpowiedzi CLI niezależnie od wersji aplikacji, algorytmu i pliku sesji. W pilocie CLI emituje jeden aktualny format.

### Nagrywanie i sprawdzanie urządzenia

```text
hamownia-cli devices [--json]
hamownia-cli probe PORT [--json]
hamownia-cli record PORT PLIK [--duration SEKUNDY] [--arm METRY --gear BIEG] [--chain ZĘBY] [--tare] [--json]
```

`devices` podaje nazwy portów i identyfikatory USB bez otwierania portów. Pusta lista to kod 0.

`probe` łączy się i tylko słucha: do 10 s na pierwszą rozpoznaną linię, potem 5 s. Po co najmniej sekundzie ciszy w pierwszych 10 s liczy rozpoznane linie od nowa, bo wcześniejsze pochodzą zwykle sprzed restartu. Niczego nie wysyła i nie tworzy pliku.

`record` tworzy nowy plik sesji. Postęp co 5 s i ostrzeżenia trafiają na `stderr`, podsumowanie na `stdout`. Komunikaty wypisuje osobny wątek, bo zaznaczenie tekstu w konsoli Windows wstrzymuje każdy program, który do niej pisze, a odbiór ma trwać. Reguły:

| Sytuacja | Zachowanie |
|---|---|
| Koniec | Upływ `--duration` (1–86400 pełnych sekund od połączenia) albo Enter, co nastąpi pierwsze. Po terminie nie zaczyna się nowy odczyt, a dane z odczytu już trwającego zostają |
| Brak terminala | Wymagany `--duration`. Linia na wejściu działa jak Enter, a sam koniec wejścia nie kończy nagrania. W terminalu Ctrl+Z działa jak Enter |
| Istniejący plik | Odmowa przed otwarciem portu. Gdy portu nie da się otworzyć, plik nie powstaje |
| Cisza | Sekunda bez zwykłych danych, także gdy płyną surowe. Jedno ostrzeżenie, nagranie trwa. Limit to 1 s, ale przed Startem nie wcześniej niż 10 s od połączenia, a w RPM/G nie wcześniej niż 5 s po wysłaniu tary, bo stary firmware podczas niej milczy. Ten wyjątek jest tymczasowy i zniknie razem z obsługą RPM/G na żywo. Podczas ciszy program co sekundę sprawdza, czy system nadal wykazuje port |
| Błąd lub zniknięcie portu | Plik zamknięty z powodem `connection_lost`. Program nie łączy się ponownie |
| Błąd zapisu | Nagranie się kończy i nic więcej nie jest dopisywane. Komunikat podaje ostatnie zapisane zdarzenie. Plik pozostaje niezamknięty |
| Pełna kolejka zapisu (10 000 porcji) | Odbiór się kończy, a program zapisuje kolejkę przez najwyżej 10 s. Plik pozostaje niezamknięty |
| Ctrl+C, zamknięcie okna, zabicie procesu | Plik niezamknięty. Porcje zatwierdzamy co sekundę od pierwszej oczekującej, więc ginie najwyżej ostatnia partia |
| Dane nierozpoznane | Nagranie trwa, podsumowanie ostrzega, kod 0 |

Połączenie włącza DTR, co zwykle restartuje Uno i zaczyna tarę. Ciężar położony podczas tary zafałszowałby wszystkie odczyty, dlatego program prosi o odciążenie przed połączeniem i zgłasza „można obciążyć” dopiero po końcu tary:

| Format | Warunek końca tary |
|---|---|
| Rozszerzony | Dwie kolejne ramki `STATE:OK` z kolejnymi SEQ. Inna ramka i błędna linia zaczynają liczenie od nowa. Surowe linie między ramkami, także uszkodzone, niczego nie zmieniają |
| RPM/G | 10 s od połączenia i dwie kolejne poprawne linie w odstępie poniżej 1 s |

Po komunikacie sekunda ciszy, cofnięcie SEQ lub ramka TARING może oznaczać restart. Program prosi wtedy o odciążenie i liczy warunek od nowa, dla RPM/G razem z 10 s od powrotu danych. `--tare` wysyła `t` raz po spełnieniu warunku ze startu. Komunikat pojawia się wtedy po `TARE_OK` i dwóch kolejnych ramkach OK, a w RPM/G po co najmniej 5 s i dwóch kolejnych liniach. Komunikaty nie zmieniają pliku ani kodu zakończenia. Limity są wartościami początkowymi do sprawdzenia na stanowisku.

`--arm` z `--gear` dodaje do nagrania jeden pomiar z podanym ramieniem i biegiem. `--chain` i `--ratio` działają jak w [`replay`](#odpowiedź-replay). Start i Stop wykonuje program, bo w CLI nie ma przycisków. Bez tych opcji w nagraniu nie ma pomiaru.

| Sytuacja z `--arm` | Zachowanie |
|---|---|
| Start | Sam, razem z „można obciążyć”, gdy ostatnia linia jest ramką `STATE:OK`. Po odmowie program ponawia próbę dopiero z następną linią. Z `--tare` dopiero po potwierdzeniu wysłanej tary. `--duration` liczy się od Startu |
| Brak gotowości przez 30 s od połączenia | Koniec nagrania, `not_ready` i kod 4, a gdy nie przyszedł żaden bajt, `no_data` i kod 4. Dotyczy też RPM/G, które nie ma stanu. Plik jest zamknięty, bez pomiaru |
| Przerwa w danych po Starcie | Po 1 s ostrzeżenie, że urządzenie nie przysyła danych, a pomiar trwa. Od Startu program nie pisze „odciąż” ani „można obciążyć”, bo pomiar wymaga obciążenia |
| Upływ czasu lub Enter | Stop, zapis wyniku, rozłączenie, kod 0. Enter przed Startem kończy nagranie bez pomiaru, także z kodem 0, chyba że nie przyszedł żaden bajt (`no_data`, kod 4) |
| Utrata połączenia lub restart płytki | Pomiar kończy się z wynikiem do tej chwili, a z nim nagranie. Kod 4 |
| Błąd zapisu | Koniec od razu, kod 3. Podsumowanie pokazuje wynik policzony do tej chwili z dopiskiem „wynik niezapisany”. Gdy błąd dotyczy tylko końca sesji, wynik jest w pliku i dopisku nie ma. Gdy zapis nie skończył się w 10 s, dopisek mówi, że nie wiadomo, i każe sprawdzić plik przez `replay`. Po utracie połączenia może zabraknąć samego wyniku, a plik jest wtedy zamknięty |
| Samo `--arm` bez biegu, sam bieg bez `--arm` albo nieprawidłowa wartość | `invalid_arguments` i kod 2, przed otwarciem portu i utworzeniem pliku |

Pomiar w CLI można powtórzyć, dlatego błąd zapisu i restart płytki kończą od razu całe nagranie. W GUI pomiar i podgląd trwają mimo błędu zapisu ([Zakres i trwałość zapisu](#zakres-i-trwałość-zapisu)), a po restarcie rejestracja trwa dalej ([Cykl życia pomiaru](#cykl-życia-pomiaru)).

Plik zawiera wszystko, co system przekazał programowi. Biblioteka portu nie zgłasza przepełnienia bufora sterownika ani błędów transmisji, więc takiej straty program nie wykryje. W formacie rozszerzonym widać ją jako brakujące SEQ, a w RPM/G najwyżej jako błędną linię.

W JSON odpowiedź `devices` ma pole `ports`, `probe` pole `probe`, a `record` pole `recording`. Przy błędzie po utworzeniu pliku te same dane nagrania są w `error.context`.

| Pole | Wartości |
|---|---|
| `recording.end` | `duration_reached`, `requested`, `connection_lost`, `storage_stopped`, a z `--arm` także `not_ready` i `device_restarted` |
| `recording.closed` | Czy zapisano koniec sesji |
| `recording.format`, `probe.format` | `rpm_g`, `extended`, `null` bez rozpoznanych odczytów. Mieszane formaty: w `recording` `mixed`, w `probe` `null` |
| `recording.tare` | `not_requested`, `not_reached` (nie wysłano), `sending_failed`, `sent` (bez potwierdzenia), `confirmed` |
| `recording.raw_data`, `probe.raw_data`, `session.raw_data` w `replay` | `edges`, `lost_edges`, `load_readings`, `lost_load_readings`, `zeros`, `damaged_lines`. `null`, gdy płytka nie przysłała surowych danych. `recognized_lines` ich nie obejmuje |
| `recording.load_allowed` | Czy na końcu był spełniony warunek „można obciążyć”. Po Starcie liczony tak samo, choć komunikatów nie widać |
| `recording.measurement` | Tylko z `--arm`. `null`, gdy pomiar się nie rozpoczął. `status`, `arm_m`, `gear`, `chain`, `gear_ratio`, `started_at_us`, `ended_at_us`, `sample_count`, `skipped`, `max_torque` i `max_power` mają nazwy i jednostki jak w `replay`. `result_saved` mówi, czy wynik jest w pliku. `null` oznacza, że zapis nie skończył się w 10 s i nie wiadomo |

Testy procesu używają programu `examples/test_port.rs`. To te same polecenia, ale z portami opisanymi w plikach tekstowych. Wydawany program nie zawiera portu testowego. O wyniku testu z prawdziwym programem lub wątkiem decyduje stan albo kolejność, np. dane zatwierdzone w pliku, a nie szybkość komputera. Reguły czasu, np. zatwierdzanie co sekundę, sprawdzamy na symulowanym zegarze. Limit czasu służy w takim teście tylko do przerwania zawieszonego programu.

### Odzyskiwanie przerwanego nagrania

```text
hamownia-cli recover PLIK KOPIA [--json]
```

Proces przerwany podczas zatwierdzania porcji zostawia dziennik `-journal` z niedokończoną transakcją. `replay` zgłasza wtedy `recovery_required`. `recover` kopiuje oba pliki, wycofuje transakcję w kopii i sprawdza ją tak jak `replay`. Dopiero wtedy kopia dostaje podaną nazwę, wcześniej ma końcówkę `.partial`. Oryginał i dziennik pozostają bez zmian. Czytelny plik daje zwykłą kopię. `recover` uruchamiamy po zakończeniu nagrania, bo długie kopiowanie mogłoby zablokować jego zapis.

Istniejąca kopia, jej dziennik lub plik `.partial` to `file_exists` i kod 3, bez zmiany tych plików. W JSON pole `recovery` zawiera `source`, `file`, `rolled_back` (czy wycofano transakcję), `events`, `last_event_us` i `closed`.

### Odpowiedź `replay`

Domyślnie `replay` podaje podsumowanie. `--details` dodaje próbki i ocenę każdej odebranej linii, a `--json` zmienia tekst na JSON. Nazwy pól zawierają jednostki, a czasy są w pełnych mikrosekundach.

| Pole | Treść |
|---|---|
| `session` | Pochodzenie i kompletność zapisu. `started_at_unix_ms` to zegar komputera w UTC, a `port` ma `null` dla sesji spoza portu szeregowego. `closed: false` oznacza brak zapisanego końca. `rejected_requests` podaje zapisane odmowy z powodem, `stream` liczniki linii, a `unfinished_line` zakres bajtów po ostatnim LF |
| `replay` | Wersja algorytmu użyta do odtworzenia, próg i lista `mismatches`. Każda niezgodność ma `kind`, numer zdarzenia `event`, wartość `recorded` i `replayed` |
| `measurements` | Status, ramię, `gear`, `chain`, `gear_ratio`, granice, powody pominięcia ramek, `stream` pomiaru oraz pełne próbki `max_torque` i `max_power`. Bez próbek oba maksima mają `null` |
| `measurements[].original` | Wynik pierwotny: `start_event`, `matches`, `status`, `ended_at_us`, `sample_count`, `differing_samples`, `skipped`, `stream`, `max_torque`, `max_power`. `null`, gdy nie ma go w pliku |
| `unmatched_results` | Zapisane wyniki pomiarów, których Start bieżące reguły odrzucają. Te same pola, a `matches` i `differing_samples` mają `null`. Do tego `gear`, `chain` i `gear_ratio` z zapisanego Startu, o znaczeniu jak w `measurements` |
| `recalculated` | Tylko z `--gear` lub `--ratio`. `gear`, `chain` (`engine_teeth`, `pump_teeth`), `gear_ratio` i `measurements` z `number`, `max_torque`, `max_power`, a z `--details` także `samples`. Tu `torque_nm` dotyczy wału silnika, a `pump_torque_nm` pompy. `gear` i `chain` mają `null` przy `--ratio` |
| `measurements[].samples`, `lines` | Tylko z `--details`. Linia ma `kind` równe `frame`, `legacy_reading`, `confirmation`, `raw_edges`, `raw_load`, `raw_zero` albo `invalid`. Ramka ma `decision`, a błędna linia `error`. Pole `error` ma też ramka z decyzją `calculation_failed`, dlatego błędne linie rozpoznajemy po `kind` |

W pomiarze z biegiem `torque_nm` i `power_km` dotyczą wału silnika, a `pump_torque_nm` pompy. Pliki ze schematem 1 i 2 nie zawierają biegu. Wtedy `gear`, `chain` i `gear_ratio` mają `null`, `torque_nm` dotyczy pompy, a `power_km` jest zawyżone o przełożenie. Tekst pisze „Maks. moment na pompie” i „Moc: nieznana bez biegu, zapisano 37,70 KM”. Moc na silniku podaje przeliczenie, które nie zmienia pliku ani sprawdzenia zgodności. Tak samo można poprawić bieg podany przez pomyłkę, a tekst wymienia wtedy także bieg z pliku:

```text
hamownia-cli replay silnik.krt --gear 6
hamownia-cli replay silnik.krt --gear 6 --chain 15/52
hamownia-cli replay silnik.krt --ratio 13.2
```

`--chain` podaje zęby łańcucha na silniku i pompie, od 5 do 99, domyślnie 14/52. `--ratio` zastępuje `--gear`. Podana wartość dotyczy wszystkich pomiarów w pliku. Przeliczamy próbki z odtworzenia, a maksima wybieramy ponownie tą samą regułą. Nagranie bez pomiaru daje „Nic nie przeliczono: nagranie nie zawiera pomiaru” i kod 0.

Wartości, na których mogą polegać skrypty:

| Pole | Wartości |
|---|---|
| `measurements[].status` | `stopped`, `connection_lost`, `device_restarted`, `interrupted` |
| `session.disconnect_reason` | `requested`, `connection_lost` albo `null` bez zapisanego końca |
| `session.rejected_requests[].request` | `set_arm`, `set_drivetrain`, `start`, `stop`, `tare`, `reset_rpm` |
| `session.rejected_requests[].reason` | `not_connected`, `measurement_active`, `no_active_measurement`, `arm_not_set`, `drivetrain_not_set`, `awaiting_confirmation`, `no_fresh_reading`, `reading_too_old` |
| `replay.mismatches[].kind` | `algorithm_version`, `decision`, `start_arm_m`, `start_drivetrain`, `start_threshold_rpm`, `unexpected_send`, `missing_send_result`. Dla `decision` pola `recorded` i `replayed` mają `accepted` albo powód odmowy z listy wyżej |
| `lines[].decision` | `sampled`, `outside_measurement`, `below_threshold`, `load_unavailable`, `calculation_failed`, `repeated`, `conflicting`, `device_restarted` |
| `lines[].error` błędnej linii | `line_too_long`, `invalid_encoding`, `missing_carriage_return`, `missing_field`, `unexpected_field`, `invalid_number`, `extra_field`, `unsupported_state`, `damaged_raw_data`, `invalid_rpm`, `invalid_load` |
| `lines[].error` ramki | `overflow`, tylko przy `calculation_failed` |

Liczniki w `stream` nie sumują się do liczby strat. Uszkodzona ramka jest liczona w `invalid_lines`, a jej numer także w `missing_sequence_numbers`. Przykładowo uszkodzona SEQ 4 i nieodebrana SEQ 5 dają jedną błędną linię i dwa brakujące numery, choć ubyły dwie ramki. Uszkodzona surowa linia jest w `invalid_lines` i `damaged_lines`, a jej zbocza lub odczyt także w utraconych, gdy następna linia pokaże lukę. Linie RPM/G są zwykłymi odczytami (`legacy_readings`) tylko w sesji bez ramek rozszerzonych. W pozostałych sesjach liczymy je jako `format_mismatches`, bo stanowisko nie zmienia formatu w czasie połączenia.

Status `interrupted` ma pomiar bez zapisanego końca, bez podawania przyczyny. Zakres bajtów `end` nie obejmuje ostatniej pozycji. Wykonanie polecenia (kod zakończenia), kompletność zapisu (`session`) i zgodność z zapisem (`replay.mismatches`, `measurements[].original.matches`) oceniamy osobno. Niezgodności nie zmieniają kodu 0.

W trybie JSON także błąd trafia na `stdout`, z `error.code`, `error.message` i `error.context`. W trybie tekstowym błąd trafia na `stderr`. Jeśli nie uda się zapisać wyniku na `stdout`, np. na pełnym dysku, program w obu trybach podaje przyczynę na `stderr` i kończy pracę kodem 1. Gdy odbiorca zamknął potok, kod też wynosi 1, ale bez komunikatu.

| `error.code` | Kod zakończenia |
|---|---|
| `invalid_arguments` | 2 |
| `file_exists`, `file_not_created`, `write_failed`, `storage_overloaded` | 3 |
| `port_unavailable`, `port_list_failed`, `no_data`, `unrecognized_data`, `connection_lost`, `not_ready`, `device_restarted` | 4 |
| `internal_error` | 5 |
| `file_not_found`, `file_unreadable`, `not_a_session`, `unsupported_schema`, `recovery_required`, `invalid_event`, `invalid_result`, `invalid_metadata`, `database_error` | 3 |
| `output_failed` | 1 |

### Kody zakończenia CLI

| Kod | Znaczenie |
|---|---|
| 0 | Operacja zakończona pomyślnie, także gdy analiza wykryła zakłócenia |
| 1 | Pozostały błąd wykonania |
| 2 | Nieprawidłowe argumenty |
| 3 | Problem z plikiem lub formatem danych |
| 4 | Problem z urządzeniem lub komunikacją |
| 5 | Wykryty i obsłużony błąd wewnętrzny aplikacji |

Kod zakończenia opisuje wykonanie polecenia. Jakość pomiaru opisuje jego wynik. Test procesu rozróżnia pomyślną analizę zakłóconej sesji (0), brak wymaganego argumentu (2) i wskazanie nieistniejącego pliku (3). Kod 5 nie gwarantuje przechwycenia paniki lub awarii procesu.

Testy procesu CLI sprawdzają odczyt JSON przy włączonych logach, zakończenie bez oczekiwania na użytkownika przy braku argumentu oraz niezmienność pliku źródłowego i ustawień podczas analizy.

## Rejestracja i odzyskiwanie

Zgodnie z [ADR-0004](adr/0004-plik-sesji.md) połączenie wyznacza granice sesji. Start i Stop wyznaczają granice pomiaru wewnątrz sesji.

### Plik sesji i tożsamość danych

Każda sesja ma własną bazę SQLite w pliku `.krt` zgodnie z [ADR-0010](adr/0010-sqlite-plik-sesji.md). Po poprawnym zamknięciu wystarcza jeden plik. Po awarii zachowujemy pliki pomocnicze SQLite do czasu odzyskania danych. Aplikacja przegląda pliki w katalogu i odczytuje ich metadane bez centralnej bazy sesji.

Przy rozpoczęciu sesji nadajemy jej `SessionId` typu UUID. Pomiar identyfikujemy przez `SessionId` i rosnący numer w sesji. Zmiana nazwy lub skopiowanie pliku zachowuje te wartości. Kopie tej samej sesji mogą różnić się opisami lub kompletnością danych.

Ponowna analiza domyślnie działa w pamięci i nie zmienia pliku źródłowego. Trwały zapis jej wyniku wymaga jawnego żądania. Format takiego zapisu pozostaje otwarty.

Test przenosi poprawnie zamknięty plik do pustego katalogu pod inną nazwą i sprawdza identyfikatory, opisy oraz wyniki. Po ponownej analizie porównuje zawartość pliku z kopią sprzed analizy.

### Obsługa SQLite

Moduł `session_file` w `hamownia-infrastructure` korzysta z synchronicznej biblioteki `rusqlite` z opcją `bundled`. SQLite kompilujemy razem z aplikacją. Środowisko budowania na Windows potrzebuje kompilatora C, a stanowisko operatora nie wymaga osobnej instalacji SQLite. Bibliotekę wykonawczą C dołączamy statycznie (`rust/.cargo/config.toml`), więc nie wymaga też pakietu Visual C++. Zapytania SQL i typy biblioteki pozostają wewnątrz adaptera.

W pilocie używamy `PRAGMA journal_mode = DELETE`. Podczas zapisu SQLite może utworzyć obok pliku sesji dziennik `-journal`. Po awarii kopiujemy bazę razem z dziennikiem, a SQLite wycofuje niedokończoną transakcję w kopii. Na każdym połączeniu zapisującym ustawiamy `PRAGMA synchronous = FULL`. SQLite odpowiada za synchronizację danych i dziennika. Na Windows sprawdzimy koszt zatwierdzenia transakcji i wpływ na kolejkę zapisu. Porównanie z `NORMAL` ma sens, jeśli pomiary wykażą problem z wydajnością.

Pole `PRAGMA application_id` zawiera stały znacznik pliku sesji `0x484B5254` (HKRT w ASCII). Sprawdzamy go przed wersją schematu. Baza SQLite bez tego znacznika nie jest plikiem sesji, także gdy ma taki sam numer wersji. Znacznik nie zmienia się razem ze schematem.

Pole `PRAGMA user_version` zawiera rosnący numer całkowity wersji schematu pliku sesji. Obsługiwaną starszą wersję czytamy bez zmiany zawartości. Jeśli potrzeba migracji, wykonujemy ją na kopii. Dla nieobsługiwanej wersji zgłaszamy jej numer i kończymy odczyt bez zgadywania struktury. Testy obejmują zachowanie oryginału po odczycie, udanej i nieudanej migracji oraz odmowie otwarcia nowszego schematu.

#### Schemat v3

Każda zmiana schematu oznacza nowy numer. Schemat 1 powstał przed pierwszą wizytą na stanowisku i zawiera tylko tabele `session` i `events`. Schemat 2 dodaje do nich tabele `measurements` i `samples`. Schemat 3 dodaje w `events` bieg, zęby łańcucha i przełożenie. Czytnik obsługuje wszystkie trzy, a nowe pliki mają schemat 3. Program, który zna tylko wcześniejsze schematy, odmawia otwarcia nowszego pliku. Przyjęty Start bez przełożenia w schemacie 3 jest błędem pliku, bo inaczej moc byłaby po cichu zawyżona. Odczytu schematu 1 pilnuje test na pliku `crates/hamownia-infrastructure/tests/files/schema-1.krt`, nagranym raz przez program z commita f9f9fb0 na porcie testowym. Pliku nie tworzymy ponownie. Tak samo `schema-2.krt`, nagrany przez commit 2373c90, pilnuje dokładnych wartości pomiaru zapisanego bez biegu.

| Tabela | Zawartość |
|---|---|
| `session` | Jeden wiersz: `session_id` (UUID jako tekst), `started_at_unix_ms` (zegar komputera na początku sesji, UTC, bez wpływu na wyniki), `application_version`, `application_commit` i `application_dirty` (NULL, gdy nieznane), `application_profile` (`debug` lub `release`), `algorithm_version`, `port_name`, `baud_rate`, `dtr` (ustawienie żądane przy otwarciu), `usb_id` (np. `1A86:7523` dla układu CH340 lub `2341:0043` dla oryginalnego Uno, NULL poza USB). Sesja spoza portu ma NULL we wszystkich czterech polach portu |
| `events` | Wejścia sesji w kolejności `number` od 1 bez luk, z czasem `at_us` w mikrosekundach od początku sesji i rodzajem `kind` |
| `measurements` | Jeden wiersz na zakończony pomiar. Klucz `start_event` to numer zdarzenia z przyjętym Startem. Dalej `status` (`stopped`, `connection_lost`, `device_restarted`), `ended_at_us`, liczniki linii (`frames`, `repeated`, `conflicting`, `missing`, `invalid_lines`, `legacy_readings`), liczniki pominiętych ramek (`below_threshold`, `load_unavailable`, `calculation_failed`) oraz numery próbek z maksimami `max_torque_sample` i `max_power_sample` (NULL bez próbek) |
| `samples` | Próbki pomiaru `start_event` z numerem `number` od 1: `elapsed_us` od Startu, `rpm`, `load_g` ze znakiem, `torque_nm` i `power_km` (na silniku, a w schemacie 2 moment na pompie i moc zawyżona) oraz zakres bajtów ramki od `stream_start` do `stream_end` (bez ostatniej pozycji) |

| `kind` | Dodatkowe kolumny |
|---|---|
| `connected` | Brak. Zawsze pierwsze zdarzenie, w czasie 0 |
| `bytes_received` | `stream_position`, `bytes` |
| `set_arm` | `arm_m`, `rejection` |
| `set_drivetrain` | `gear`, `chain_engine_teeth`, `chain_pump_teeth` (wszystkie trzy NULL, gdy podano samo przełożenie), `gear_ratio`, `rejection` |
| `start` | `arm_m` (NULL, gdy ramienia nie ustawiono), kolumny jak w `set_drivetrain` (NULL, gdy biegu nie podano), `min_sample_rpm`, `rejection` |
| `stop`, `tare`, `reset_rpm` | `rejection` |
| `command_sent` | `device_command`, `succeeded` |
| `disconnected` | `disconnect_reason`. Zawsze ostatnie zdarzenie i znacznik zamknięcia sesji |

`rejection` zawiera powód odmowy, a NULL oznacza przyjęcie. Kolumny nieużywane przez dany rodzaj mają NULL. Czytnik odrzuca plik z luką w numerach, malejącym czasem, nieciągłą pozycją bajtów albo wartością w niewłaściwej kolumnie i podaje numer zdarzenia. Plik nie ma sum kontrolnych, więc zmiana dowolnego pola na inną poprawną wartość może pozostać niewykryta.

[Wynik pierwotny](adr/0005-wynik-pierwotny.md) zapisujemy raz, po zdarzeniu, które zakończyło pomiar: Stopie, utracie połączenia lub restarcie urządzenia. Trafia do pliku w całości albo wcale. Gdy program zostanie zabity podczas pomiaru lub zapis się nie powiedzie, w pliku zostają bajty do ostatniej zatwierdzonej porcji, bez wyniku. Ramię, bieg, przełożenie i próg są w zdarzeniu Start, a wersja algorytmu w tabeli `session`, więc ich nie powtarzamy. Wynik wiążemy z numerem zdarzenia Start, bo kolejność pomiarów zależy od reguł. Jeśli nowe reguły odrzucą pierwszy Start, drugi pomiar stanie się pierwszym, ale jego Start zachowa numer.

Plik otwieramy tylko do odczytu, bez trybu `immutable`, który pomija dziennik i może pokazać niezatwierdzone zmiany. Jeśli dziennik wymaga wycofania transakcji, zgłaszamy potrzebę odzyskania i nie zmieniamy żadnego z obu plików. Kopię tworzy [`recover`](#odzyskiwanie-przerwanego-nagrania).

### Dziennik i pochodzenie danych

Jeden dziennik `events` porządkuje porcje bajtów, działania operatora i pozostałe zdarzenia według numeru w sesji. Przy odtwarzaniu rozróżniamy wejścia sterujące przebiegiem i zapisane rezultaty służące do porównania. Na przykład zapis próby wysłania komendy nie inicjuje ponownej wysyłki.

Zachowujemy surowe porcje, pierwotne próbki z wartościami wejściowymi (w tym G ze znakiem), podsumowania i diagnostykę. Nie utrwalamy osobnej kopii wszystkich sparsowanych ramek. Parser może je odtworzyć z porcji. Późniejsza interpretacja nie zastępuje pierwotnych decyzji.

Każda porcja ma pozycję w strumieniu bajtów odebranych od początku sesji. Próbka i diagnostyka konkretnej ramki wskazują dokładny zakres jej bajtów w tym strumieniu. Zakres może przecinać granice porcji. Przy luce w SEQ nie przypisujemy bajtów brakującej ramce. Test sprawdza odzyskanie identycznych bajtów dla podzielonej ramki oraz kilku ramek w jednej porcji.

Diagnostyka obejmuje również okresy poza pomiarami. Zachowujemy pierwotne oznaczenia odczytu jako podejrzanego. Wynik pierwotny zawiera liczbę ramek pominiętych z każdego powodu, bez powodu dla pojedynczej ramki. Powód dla ramki podaje ponowna analiza według bieżących reguł. Przyjęcie wynika z istnienia próbki. Ostrzeżenie może dotyczyć także przyjętej próbki.

CLI udostępni wyjaśnienie pochodzenia wybranej próbki (polecenie `explain`). Pokaże źródłowe bajty, zinterpretowane wartości, ustawienia, walidację, wzory, wartości pośrednie i wynik. Rozróżni dane utrwalone od odtworzonych i wskaże brak źródła lub niedostępność historycznego algorytmu. Przy innym progu RPM test sprawdzi, czy polecenie odróżnia zapisaną próbkę od ramki pominiętej w ponownej analizie, a pierwotne liczniki pominięć pokazuje obok nowych.

### Zakres i trwałość zapisu

- Przed parsowaniem zachowujemy bajty każdej porcji zwróconej przez port, w tym błędy i fragmenty ramek. Rejestrujemy czas odbioru na komputerze oraz kolejność względem innych zdarzeń.
- Zapisujemy przebieg połączenia, polecenia operatora wpływające na pomiar, próby wysłania komend i ich rezultaty, granice pomiarów, zmiany ustawień, błędy komunikacji i wykryte straty danych. Potwierdzenie z urządzenia może nadejść później albo wcale.
- Utrwalamy rozpoczęcie i zakończenie sesji oraz każdego pomiaru osobno. Po odzyskaniu pliku brak potwierdzenia zakończenia sesji sygnalizujemy operatorowi. Pomiar z zapisanym początkiem bez końca pokazujemy jako przerwany. Nie przypisujemy przyczyny bez dowodów. Wcześniejsze zakończone pomiary zachowują swój status. Test przerywa proces podczas kolejnego pomiaru i sprawdza te rozróżnienia po ponownym otwarciu pliku.
- Utrwalamy wersje formatu, aplikacji i algorytmów oraz dostępne informacje o urządzeniu, firmware, czujnikach, tarze, kalibracji, geometrii stanowiska i ustawieniach pomiaru. Braki oznaczamy jawnie.
- Po awarii aplikacji lub komputera odzyskujemy poprawnie utrwaloną część pliku sesji. Wątek zapisu grupuje dane w transakcje i zatwierdza oczekujące zmiany co około sekundę oraz przy Stop i zamknięciu pliku sesji. To cel do sprawdzenia na Windows. Przy zaniku zasilania utracony fragment może być dłuższy. Operacje dyskowe nie powinny blokować odbioru z portu.
- Gdy zapis jest niedostępny, operator widzi stały komunikat z przyczyną. Start działa bez dodatkowego potwierdzenia. Pomiar i podgląd trwają, aplikacja zachowuje próbki w granicach dostępnej pamięci i umożliwia zapis uratowanych wyników w innym miejscu. Oznacza zapis jako niekompletny i jawnie zgłasza utratę danych. Test wymusza błąd zapisu przy działającym porcie i sprawdza te zachowania.

Odtwarzanie korzysta z zapisanej kolejności i czasu zdarzeń. Przy tych samych ustawieniach i wersji algorytmu wynik ma być powtarzalny niezależnie od tempa odtwarzania. W porównaniach stosujemy [początkowe tolerancje numeryczne](#tolerancje-numeryczne). Przypadek testowy obejmuje Start między dwiema częściami jednej ramki oraz analogiczny przypadek ze Stop.

Moduł `replay` w `hamownia-infrastructure` podaje zapisane wejścia tym samym regułom co sesja na żywo. Wyniki pochodzą z odtworzonego stanu i z reguł algorytmu zapisanego w pliku. Algorytm 1 nie zna biegu. Algorytm 2 odrzuca Start bez biegu i liczy moc na wał silnika. Plik z nieznanym, nowszym algorytmem odtwarzamy bieżącymi regułami i zgłaszamy różnicę. Zapisane ustawienia i decyzje służą do porównania, a każda niezgodność trafia na listę:

- inna wersja algorytmu,
- inna decyzja dla polecenia operatora, czyli przyjęcie zamiast odmowy, odmowa zamiast przyjęcia lub inny powód,
- ramię albo bieg z przełożeniem zapisane przy Starcie różne od ustawionych wcześniej w sesji,
- próg RPM zapisany przy Starcie różny od bieżącego,
- wynik wysyłki bez pasującego żądania albo, w zamkniętej sesji, żądanie tary lub resetu bez wyniku wysyłki.

Osobno porównujemy wynik pierwotny z odtworzonym: status, koniec, liczniki, maksima i próbki, z [tolerancjami numerycznymi](#tolerancje-numeryczne). Pomiary łączymy po numerze zdarzenia Start:

| Sytuacja | Tekst `replay` |
|---|---|
| Wartości zgodne | `Wynik pierwotny: zgodny` |
| Różnice | `Wynik pierwotny: RÓŻNI SIĘ` i tylko różniące się wartości, dla próbek ich liczba i czas pierwszej |
| Nagranie bez wyniku, np. schemat 1 lub zabity program | `Wynik pierwotny: brak w pliku` |
| Bieżące reguły odrzucają Start | Niezgodność decyzji oraz `Zapisany wynik bez odpowiednika w odtworzeniu` z liczbą próbek i maksimami |

Przykładowo po ustawieniu ramienia 0,5 m i zapisie 0,7 m przy Starcie odtworzenie liczy z 0,5 m i zgłasza obie wartości. Plik bez znacznika zamknięcia zachowuje status wcześniejszych pomiarów. Pomiar bez zapisanego końca pozostaje w odtworzeniu aktywny, bo nie znamy czasu ani przyczyny przerwania. Odbiorca wyniku pokazuje go jako przerwany.

## Cykl życia pomiaru

Stan połączenia, gotowość urządzenia, aktywność pomiaru i stan zapisu opisujemy oddzielnie. Przykładowo błąd zapisu podczas pomiaru zmienia stan zapisu, a pomiar trwa dalej. Wyjątkiem jest [`record --arm`](#nagrywanie-i-sprawdzanie-urządzenia).

```mermaid
stateDiagram-v2
    [*] --> BezPomiaru
    BezPomiaru --> Aktywny: Start przy gotowym urządzeniu i poprawnej konfiguracji
    Aktywny --> Aktywny: Chwilowa cisza lub STALE
    Aktywny --> BezPomiaru: Stop
    Aktywny --> BezPomiaru: Utrata połączenia lub wykryty restart
```

Diagram przedstawia aktywność pomiaru. Historia zachowuje każdy zakończony lub przerwany pomiar, także bez próbek. Sposób zakończenia i liczba przyjętych próbek to odrębne informacje.

- **Przed Startem.** W protokole z repozytorium wymagamy połączenia, ramki ze stanem OK odebranej mniej niż 1000 ms przed Startem (wartość do weryfikacji na stanowisku) bez późniejszej STALE, TARING, tary ani resetu RPM oraz poprawnej konfiguracji, w tym dodatniej, skończonej długości ramienia i wybranego biegu. Bez biegu nie liczymy też bieżącego momentu ani mocy. Po żądaniu tary lub resetu RPM potrzebna jest nowa ramka OK, odebrana po potwierdzeniu z urządzenia. Przy obu żądaniach czekamy na oba potwierdzenia. Po błędzie wysyłki wystarcza nowa ramka OK po zgłoszeniu błędu, o ile nie czekamy na potwierdzenie wcześniejszego, wysłanego żądania. Wynik wysyłki trafia do rdzenia przed bajtami odebranymi po niej. Potwierdzenie podane wcześniej traktujemy jako niezamówione. Gdy potwierdzenie zaginie, operator ponawia żądanie. Znane ograniczenie: po dwóch żądaniach tary wystarcza jedno `TARE_OK`, bo szkic po szybkim ponowieniu potwierdza raz. Jeśli drugie żądanie dotrze do urządzenia dopiero po Starcie, tara zmieni zero w trakcie pomiaru. Ramka ujawniająca restart i powtórzony SEQ nie odnawiają gotowości. Próg RPM nie blokuje Startu. Odbiór starszej ramki RPM/G potwierdza komunikację, ale nie wystarcza do potwierdzenia gotowości.
- **Przycisk Start.** Rdzeń przyjąłby też ramkę OK wysłaną tuż przed restartem, który następuje po połączeniu. Dlatego program z przyciskiem pyta o gotowość `StartGate` z `live/gate.rs`. Bramka wymaga końca tary, czyli dwóch kolejnych ramek OK, tak jak `record --arm`, oraz świeżego odczytu w rdzeniu. Ten sam wynik zmienia tekst na ekranie i przycisk. Po 1000 ms bez danych znów potrzebne są dwie ramki OK, bo cisza może ukrywać restart. Reguły rdzenia, odtwarzanie i wersja algorytmu się nie zmieniają. Pierwsza gotowość kończy też tolerancję 10 s ciszy po połączeniu. Gotowość po restarcie sprawia, że okno nie podaje go już jako przyczyny późniejszego braku gotowości.
- **Przycisk Tara.** Jest dostępny wtedy co Start, ale bez ramienia i biegu. Po kliknięciu `StartGate` czeka na `TARE_OK` i dwie kolejne ramki OK. Pętla wysyła jedną tarę naraz i pomija drugi klik. Po 5 s bez `TARE_OK` (`CONFIRMATION_LIMIT`, ten sam limit co w `record --tare`, do sprawdzenia na stanowisku) operator może ponowić tarę, dopóki płytka przysyła dane. Spóźnione potwierdzenie nadal się liczy. Po błędzie wysyłki wystarczą dwie kolejne ramki OK, chyba że czekamy na wcześniej wysłaną tarę. W `record --tare` końca tary po błędzie wysyłki nie zgłaszamy, bo nikt jej nie ponowi. `TARE_OK` usuwa z ekranu ostatni moment i moc, bo liczono je z innym zerem. Tara odrzucona przez rdzeń w trakcie pomiaru trafia do pliku, a zatrzymana przez bramkę nie. Resetu RPM okno nie ma.
- **Start.** Operator rozpoczyna nowy pomiar. Ustalamy na jego czas długość ramienia, bieg z przełożeniem, próg RPM, regułę znaku, parametry filtrów, współczynniki i wersję algorytmu. Do zakończenia pomiaru odrzucamy z podaniem powodu tarowanie, reset RPM oraz zmianę ramienia i biegu. Przykładowo pomiar rozpoczęty z ramieniem 0,5 m zachowuje je po żądaniu 0,6 m.
- **Dobór próbek.** Wariant zgodny z Pythonem przyjmuje poprawne odczyty od 300 RPM włącznie. Spadek poniżej progu nie kończy pomiaru. Zachowujemy także odczyty poniżej progu, aby porównać wpływ różnych progów na tych samych danych. Docelową wartość zweryfikujemy na stanowisku.
- **Nacisk na wagę.** Okno pokazuje nacisk w kilogramach, zaokrąglony do 0,1, a tekst i kolor biorą się z tej samej liczby. Ostrzeżenie patrzy na wielkość bez znaku: włącza się od 7,0 kg, zmienia tekst od granicy 9,0 kg i gaśnie poniżej 6,5 kg. Wartości uzgodniono z użytkownikiem 26.12.2026, drgania od silnika trzeba sprawdzić na stanowisku. Stan liczy `Indicators` przy każdej ramce, a nie okno przy odświeżaniu, bo zajęte okno mogłoby pominąć ramkę. Ramka STALE odbiera liczbę od razu, ale ostrzeżenie zostaje do 1000 ms od ostatniego świeżego odczytu. Tara, rozłączenie i stary format RPM/G gaszą je od razu. **Ograniczenie:** liczba jest przyrostem od ostatniej tary. Po tarze przy 5 kg ostrzeżenie pojawi się dopiero przy 12 kg na tensometrze, a program tego nie wykrywa.
- **Przerwa w danych.** Przy braku świeżego odczytu HX711 lub sekundzie bez zwykłych danych (surowe linie się nie liczą, wartość do weryfikacji na stanowisku) ostrzegamy operatora i oznaczamy nieaktualne wskazania. W oknie moment, moc i nacisk tracą wartość od razu, a po 1000 ms bez świeżego odczytu wagi pasek jest żółty: „Pomiar 1 trwa, brak odczytu wagi”. Pomiar trwa. Sama cisza nie kończy pomiaru. Nie dodajemy zastępczych próbek ani nie łączymy wykresu przez lukę. Po powrocie poprawnych danych wznawiamy przyjmowanie próbek.
- **Stop.** Zachowujemy pomiar bez ręcznego eksportu. Kolejny Start nie usuwa poprzedniego pomiaru. Przy zerowej liczbie próbek zachowujemy granice pomiaru i dostępne odczyty bez wyznaczania fikcyjnych maksimów.
- **Przerwanie.** Utrata połączenia lub wykryty restart Arduino przerywa aktywny pomiar i zachowuje dotychczasowe wyniki. Utrata połączenia kończy również sesję. Po restarcie przy otwartym porcie rejestracja trwa dalej. Kolejny pomiar wymaga ponownego potwierdzenia gotowości i nowego Startu.

W wariancie zgodnym z Pythonem o przynależności ramki do pomiaru decyduje kolejność odbioru końca linii względem Start i Stop. Ramka rozpoczęta przed Startem i zakończona w trakcie pomiaru podlega ocenie. Ramka zakończona po Stop pozostaje tylko w danych sesji. Tę samą kolejność stosujemy przy odtwarzaniu.

Test graniczny dla wariantu zgodnego z Pythonem obejmuje kolejno 299, 300, 200 i 450 RPM w jednym pomiarze. Przy poprawnych odczytach obciążenia oczekujemy czterech odczytów źródłowych i dwóch próbek pomiaru (300 oraz 450 RPM). Powtórzenie z samymi wartościami poniżej 300 RPM powinno zachować pomiar bez próbek.

## Model domenowy i jednostki

W bibliotece `hamownia-core` kluczowe wielkości fizyczne reprezentujemy własnymi typami opakowującymi `f64` (wzorzec newtype). Tworzenie wartości wymaga sprawdzenia jej zakresu. Wszystkie wielkości muszą być skończone, także po obliczeniach. Zaokrąglamy dopiero przy prezentacji. Zachowujemy precyzję dostępną na wejściu, bez odtwarzania cyfr utraconych w urządzeniu.

| Wielkość | Jednostka | Dodatkowy warunek |
|---|---|---|
| Prędkość obrotowa | obr./min (RPM) | Co najmniej zero |
| Długość ramienia | m | Większa od zera |
| Przełożenie | brak | Obroty silnika na obrót pompy, większe od zera |
| Wskazanie obciążenia | g | Zachowujemy znak |
| Siła | N | Znak zależy od reguły obliczeń |
| Moment obrotowy | N·m | Znak zależy od reguły obliczeń |
| Moc | KM (konie mechaniczne metryczne) | Typ `Power` przechowuje w pilocie wartość w KM |

W pilocie zachowujemy wzór i kolejność działań z [measurement.py](../measurement.py). Moc w KM obliczamy jako `rpm * torque_nm / 7023.5`. Dla 3000 RPM, −1000 g, ramienia 0,5 m i reguły wartości bezwzględnej otrzymujemy 9,80665 N, 4,903325 N·m i około 2,09439382 KM. Prezentacja 2,09 KM nie zmienia wartości w obliczeniach.

Ten wzór (algorytm 1) zawyża moc o przełożenie, bo obroty mierzymy na wale silnika, a moment na pompie. Nowe pomiary liczymy algorytmem 2, czyli najpierw wyznaczamy moment na silniku, zgodnie z [ADR-0012](adr/0012-moc-na-wale-silnika.md):

```text
przełożenie = (zęby pompy / zęby silnika) * (75 / 19) * (zębatka wtórna / pierwotna biegu)
moment_silnika = moment_pompy / przełożenie
moc = rpm * moment_silnika / 7023.5
```

Dla 9000 RPM, −5000 g, ramienia 0,6 m, 6. biegu i łańcucha 14/52 przełożenie wynosi 13,576. Moment 29,42 N·m na pompie daje 2,17 N·m na silniku i 2,78 KM zamiast 37,70 KM. Strat w napędzie nie uwzględniamy. Tak samo liczą okno, `record` i [`replay --gear`](#odpowiedź-replay). Przełożenie zapisujemy razem z biegiem, więc późniejsza poprawka tabeli zębów nie zmieni wyników w dawnych plikach.

Oddzielamy interpretację komunikatu, poprawność liczbową odczytu, ocenę jego wiarygodności i decyzję o przyjęciu próbki. Plik sesji zachowuje wejście niezależnie od wyniku tych kroków.

```mermaid
flowchart TD
    B["Bajty z portu lub pliku sesji"] --> K["Rozpoznanie komunikatu"]
    K -->|Potwierdzenie| S["Aktualizacja stanu"]
    K -->|Błąd lub brak świeżego odczytu| D["Diagnostyka"]
    K -->|Dane pomiarowe| W["Walidacja wielkości"]
    W -->|Błąd| D
    W -->|Odczyt pomiarowy| O["Ocena wiarygodności i reguły pomiaru"]
    O -->|Pominięcie| D
    O -->|Przyjęcie po udanych obliczeniach| P["Próbka pomiaru"]
    O -->|Błąd obliczeń| D
```

W firmware z repozytorium pole G równe zero przy STALE oznacza brak świeżego wskazania. Test powinien odróżniać ten przypadek od rzeczywistego zera przy OK. Poprawny odczyt 299 RPM może zasilać podgląd mimo pominięcia w pomiarze z progiem 300 RPM. Samo przekroczenie progu nie potwierdza wiarygodności fizycznej.

### Częstotliwość odczytów i transmisji

Rozdzielamy tempo pozyskiwania danych, odstęp między transmisjami, dopuszczalny wiek odczytu i tempo odświeżania GUI. Zmiana jednego parametru nie zmienia automatycznie pozostałych. Kilka odczytów może trafić do jednej ramki lub jednego odświeżenia wykresu. Zachowujemy czasy pozyskania poszczególnych odczytów, gdy urządzenie je podaje.

Po potwierdzeniu zgodności z Pythonem przeprowadzimy [eksperyment z częstotliwością próbkowania](kryteria-pilota.md#wpływ-częstotliwości-próbkowania). Dotychczasowe tempo około 5 ramek na sekundę jest punktem odniesienia. Docelową częstotliwość dobierzemy na podstawie wyników ze stanowiska.

## Czas i odtwarzanie

Zachowujemy dwa źródła czasu. Komputer rejestruje odbiór porcji bajtów i działania operatora na wspólnej osi czasu od początku sesji. Zachowujemy również czas urządzenia, gdy występuje w ramce. W [firmware](../hamownia_arduino_gotowy/hamownia_arduino_gotowy.ino) pole MS dla OK dotyczy pozyskania odczytu, a dla TARING i STALE chwili przygotowania ramki. Zegary mają różne początki, więc różnica ich bezwzględnych wskazań nie wyznacza opóźnienia transmisji.

Czas pomiaru wyliczamy. W wariancie zgodnym z [Pythonem](../hamownia.py) pierwsza poprawnie rozpoznana ramka z MS po Starcie ustala początkowy odstęp według czasu komputera, jeszcze przed oceną stanu czujnika i progu RPM. Odstępstwem od Pythona jest identyczna powtórka ostatniej ramki poprzedniego pomiaru, która zostaje w diagnostyce sesji i nie ustala zegara. Dalej dodajemy różnice MS z uwzględnieniem zawinięcia licznika. Dla starszego protokołu korzystamy z czasu komputera względem Startu. Przy odtwarzaniu używamy zapisanych czasów zdarzeń.

Test odtwarzania powinien objąć trzy poprawne ramki odebrane razem, z MS równym 1000, 1200 i 1400. Jeżeli pierwsza trafiła do aplikacji 0,6 s po Starcie, oczekiwane czasy pomiaru to 0,6 s, 0,8 s i 1,0 s niezależnie od tempa odtwarzania.

## Przetwarzanie i jakość danych

W `hamownia-core` oddzielamy walidację, wykrywanie anomalii, filtrowanie i wyznaczanie wyniku. Na początek wystarczą osobne funkcje i moduły. Walidacja sprawdza możliwość użycia danych. Wykrywanie anomalii opisuje wątpliwości bez modyfikowania wartości. Algorytm określa, które odczyty dopuścić do obliczeń i jak je przetworzyć.

Wariant porównawczy zachowuje obliczenia Pythona bez dodatkowego filtrowania. Oznaczenie podejrzanego odczytu samo w sobie nie zmienia przyjęcia próbki ani wartości maksymalnych. Inne warianty mogą inaczej potraktować ten sam odczyt. Filtry eksperymentalne oceniamy najpierw na tych samych zapisanych sesjach, zanim dopuścimy je do pracy na żywo. Progi wykrywania zakłóceń dobierzemy na podstawie rzeczywistych danych i właściwości stanowiska. Na tym etapie zweryfikujemy także próg przyjęcia próbki 300 RPM, zachowany w wariancie porównawczym.

### Filtry i stan pomiaru

Wspólny `trait` dla wymiennych filtrów wydzielimy przy drugiej rzeczywistej implementacji. Kontrakt oprzemy na potrzebach obu algorytmów. Wariant porównawczy może początkowo korzystać ze zwykłych funkcji.

Każdy Start rozpoczyna pomiar z pustą pamięcią filtrów wyniku. Diagnostyka sesji zachowuje ciągłość. Po utracie ciągłości danych resetujemy pamięć filtra danego toru. Sam reset nie kończy pomiaru. Kryteria przerwy i zachowanie przy braku historii określa konkretny algorytm.

Na żywo stosujemy filtry przyczynowe. Odtwarzanie tej samej wersji algorytmu zachowuje kolejność i dostępność danych z pomiaru na żywo. Eksperymentalna analiza historyczna może dodatkowo korzystać z późniejszych odczytów. W pilocie parametry eksperymentalne udostępniamy wyłącznie w CLI. Do porównania zachowujemy w pamięci wartości wejściowe i przetworzone bez automatycznego zapisu eksperymentu do pliku sesji.

Testy sprawdzają niezależność kolejnych pomiarów, reset tylko dotkniętego przerwą toru oraz przyczynowość. Dla filtra przyczynowego zmiana końcówki sesji nie może zmienić wyników obliczonych przed tą zmianą.

### Informacja o jakości danych

Rozróżniamy dane nieprawidłowe, odczyty podejrzane oraz odczyty bez wykrytych zastrzeżeń. Nieprawidłowe dane, np. G równe NaN, nie uczestniczą w obliczeniach. Decyzję o wykorzystaniu odczytu podejrzanego podejmuje reguła analizy. Próg RPM jest osobnym warunkiem przyjęcia próbki.

Dla próbki, odczytu podejrzanego i pominiętych danych ma być możliwe wskazanie źródłowych bajtów w sesji oraz odtworzenie ustawień, zastosowanych reguł i powodów decyzji. Jedna ramka może obejmować kilka porcji, a jedna porcja kilka ramek. Samo SEQ nie wystarcza do identyfikacji, bo może się powtórzyć po restarcie lub w ogóle nie wystąpić. Przy utracie części zapisu wskazujemy brak źródła zamiast domyślać się jego treści.

Oceniamy osobno RPM i obciążenie. Wątpliwe obciążenie wpływa na wiarygodność momentu i mocy. Wątpliwe RPM wpływa na moc oraz położenie punktu na osi obrotów. Samo obliczenie wartości momentu z siły i ramienia pozostaje niezależne od RPM. Dla każdego maksimum wskazujemy osobno, czy pochodzi z podejrzanej próbki, oraz czego dotyczy zastrzeżenie. GUI i CLI przekazują to ostrzeżenie wraz z wynikiem.

Dla każdego pomiaru zliczamy przyjęte próbki i powody pominięcia danych. Oddzielamy prawidłowe odczyty poniżej progu RPM od problemów z odczytem czujnika, błędów ramek i duplikatów. Luki w SEQ dotyczą ramek, których nie zaobserwowano w ciągu numerów. Liczymy je osobno. Sam udział pominiętych danych nie określa wiarygodności wyniku.

## Interfejs operatora

Jedno okno `hamownia-desktop` udostępnia trzy widoki. W każdym podczas aktywnego pomiaru widać jego stan i przycisk Stop. Start i Stop mają osobne skróty klawiaturowe. Przyciski i skróty wysyłają te same polecenia i podlegają tym samym regułom dostępności.

- **Pomiar** jest widokiem domyślnym. Operator widzi z odległości RPM, moment, moc i stan pomiaru. Ma też dostęp do stanu urządzenia i zapisu, odczytów pomocniczych, maksimów oraz wykresu. Układ uwzględnia rozmiar okna i skalowanie Windows.
- **Historia** udostępnia sesje, pomiary, opisy i porównania.
- **Diagnostyka** pokazuje informacje o urządzeniu, jakości sygnałów i komunikacji. Pozwala włączyć dodatkowe strumienie diagnostyczne.

Każdy pomiar otrzymuje nazwę domyślną z numerem i godziną rozpoczęcia, np. „Pomiar 3 — 14:41:12”. Po Stop podsumowanie pokazuje czas, liczbę próbek, jakość danych i dostępne maksima wraz z odpowiadającymi im RPM. Operator może zmienić nazwę, dodać notatkę lub od razu rozpocząć kolejny pomiar bez zamykania okna dialogowego. Zmiana nazwy zachowuje numer pomiaru.

### Stan i organizacja GUI

`hamownia-desktop` buduje widok na podstawie ostatniego potwierdzonego `Snapshot`. Po wysłaniu Start może wyświetlić oczekiwanie. Aktywny pomiar pokazuje dopiero po potwierdzeniu przez logikę aplikacji. Test obejmuje odmowę Startu oraz przerwanie pomiaru bez kliknięcia Stop.

Dziś pakiet ma jeden prosty widok pomiaru z portem, ramieniem, biegiem, liczbami, maksimami, listą pomiarów, wykresem i stanem zapisu. `link` uruchamia wątek, który otwiera port, tworzy plik i prowadzi pętlę `control`. `screen` zamienia `SessionState` na gotowe teksty i dostępność przycisków, dlatego stany ekranu sprawdzamy bez okna. `app` rysuje pola i przyciski, które wysyłają polecenia lub wybierają porównanie. `view` rysuje resztę opisu oraz przyciski samego widoku wykresu: „Moment”, „Moc”, „Całość” i „Duży wykres”, a `chart` wykres. `viewport` pamięta widoczny zakres, ukrytą krzywą i duży wykres, a `cursor` wybiera próbkę przy kursorze. Oba nie znają okna, więc ich reguły sprawdzamy osobno. `comparison` ostrzega, gdy porównywane pomiary mają różne ramię, bieg lub łańcuch, np. „Różny bieg: 5 i 6”. Pierwsza jest wartość oglądanego pomiaru. `gear` ma listę biegów z zębami łańcucha. Przy liczbach stoi bieg i ramię, z którymi je policzono, np. „6. bieg, ramię 0,6 m”. Pola ramienia i biegu obsługujemy w każdej klatce przed przyciskiem i klawiszem Start, więc Start używa wartości, które widać. Rozłącz i Połącz mają wspólne miejsce, dlatego kolejny klik w ciągu 0,5 s nic tam nie robi.

Kolory, czcionki i położenia są w `theme`. Rozmiary liczymy w jednostkach, których okno 1600×900 ma 100×56,25, więc mniejsze okno pokazuje ten sam układ. Tekst rysowany w ustalonym miejscu nie odsuwa sąsiadów, dlatego `paint` daje mu dozwoloną szerokość: za długi najpierw się zmniejsza, potem traci koniec, a całość widać po najechaniu myszą. Test w `view` sprawdza najdłuższe teksty z obiema czcionkami w siedmiu rozmiarach, od najmniejszego okna 780×440 do 1920×800, także przy innych proporcjach. Niebieska ramka wokół przycisku oznacza fokus klawiatury. W pytaniach wypełniony jest tylko „Anuluj”, który niczego nie usuwa. Bahnschrift czytamy z katalogu Windows i nie dołączamy pliku. Logo `assets/logo-krt.png` to biały kształt przygotowany raz z `docs/prototyp-gui/makiety/zasoby/krt.svg`, a kolor nadaje program.

Osie wykresu zaczynają się od zera i kończą na pierwszej linii siatki nad największą widoczną wartością obu pomiarów. Obejmują co najmniej 2000 RPM i 1 N·m lub KM, żeby szum nie wypełniał wykresu. Bez próbek pokazują 14 000 RPM i 5 N·m lub KM. W trwającym pomiarze tylko rosną, chyba że operator ukryje krzywą albo zmieni porównanie. Wybrane powiększenie RPM pozostaje bez zmian. Kreskowanie obejmuje RPM między końcem jednej części linii a początkiem następnej.

`hamownia-desktop.exe` używa portów COM i zapisuje sesje w `Dokumenty\Hamownia\Sesje`, np. `2026-12-23 14-41-12.krt`. Godzina jest lokalnym początkiem sesji. Zajęta nazwa dostaje dopisek ` (2)`. Program szuka katalogu `Documents` w profilu użytkownika, więc nie uwzględnia Dokumentów przeniesionych w inne miejsce, np. do OneDrive. Bez pliku łączy się i mierzy, ale od początku pokazuje „BEZ ZAPISU” z przyczyną.

Ponowne połączenie i zamknięcie okna usuwają wyniki z ekranu. Jeśli zakończonego pomiaru z próbkami nie ma w pliku, program najpierw pyta. Pyta też o pomiar, który przerwał błąd programu, bo w pliku są wtedy najwyżej jego surowe dane bez wyniku. Zapis pomiaru zakończonego tuż przed takim błędem jest „niepotwierdzony”, bo wątek zapisu mógł go jeszcze dokończyć. Ekran podaje wtedy ścieżkę pliku bez stanu zapisu. Gdy zapis przy zamykaniu trwa ponad 5 s, te same pomiary wymienia obok „Zamknij mimo to”. Ekran czyści dopiero nowa sesja, a nie sama próba połączenia. Zamykanie obsługuje `App::update`, wywoływane także przy zminimalizowanym oknie.

Bez płytki okno otwiera przykład z portami próbnymi:

```powershell
cargo run --locked --manifest-path rust\Cargo.toml -p hamownia-desktop --example test_window
```

Port `PRÓBNY` powtarza na zmianę słabszy i mocniejszy przebieg. Port `PRÓBNY, duży nacisk` dochodzi w pierwszym przebiegu do 7,4 kg, w drugim do 9,3 kg, i chwilę trzyma 7,4 kg przy RPM 0. Po pierwszym przebiegu jego waga pokazuje bez obciążenia 35 g, aż do tary. Wszystkie porty odpowiadają na tarę. Na portach `PRÓBNY, tara bez potwierdzenia` i `PRÓBNY, błąd wysyłki tary` pierwsza próba się nie udaje, a następna działa. Pozostałe porty na liście pokazują po jednej awarii, np. `PRÓBNY, cisza` lub `PRÓBNY, błąd zapisu`. Program dla operatora ich nie zawiera. Okno ma stały napis o danych próbnych, a pliki `PROBNE 0001.krt` i następne trafiają do `rust\target\probne`. Nazwa portu zostaje w pliku, więc `replay` ją wypisuje także po zmianie nazwy pliku.

Ten sam przykład zapisuje zrzuty okna do oceny wyglądu. Sam prowadzi pomiar, nie używa myszy ani klawiatury i zamyka się po ostatnim zrzucie. Zamiast `przebieg` można podać inną scenę, np. `awaria`, `pytania` lub `fokus`; pełną listę wypisuje polecenie z samym słowem `zrzuty`. Na końcu można dopisać rozmiar, np. `1280x720`, skalę `skala=1.25` i `czcionka-zastepcza`. Skala zmienia tylko to okno, więc nie zastępuje próby ze skalowaniem ustawionym w Windows. Zmienna `HAMOWNIA_ZRZUTY_POZYCJA`, np. `1920,0`, ustawia lewy górny róg okna, więc zrzuty mogą powstawać na drugim ekranie. Zminimalizowane okno czeka na przywrócenie:

```powershell
cargo run --locked --manifest-path rust\Cargo.toml -p hamownia-desktop --example test_window -- zrzuty rust\target\zrzuty przebieg
```

`UiState` przechowuje wybrany widok, widoczność serii, przybliżenie i roboczą treść edytowanej notatki. Zmiana widoku nie wpływa na pomiar. Operacje pomiarowe z GUI, skrótów i CLI przechodzą przez ten sam mechanizm `Command`. Ostateczną decyzję o dopuszczeniu operacji podejmuje `hamownia-core`.

Moduły `views` grupują ekrany pomiaru, historii i diagnostyki. Współdzielone elementy, np. wykres i kontrolki pomiaru, wydzielamy do `widgets` w miarę potrzeb. `app` łączy widoki z obsługą poleceń i aktualizacją stanu.

### Ustawienia między uruchomieniami

Zapamiętujemy port ostatniego udanego połączenia, ramię, bieg i zęby łańcucha ostatniego przyjętego Startu, rozmiar okna i jego maksymalizację, ukrytą krzywą oraz duży wykres. Po uruchomieniu wykres zawsze pokazuje cały zakres, a porównanie wraca do poprzedniego pomiaru. Katalog sesji i położenie okna odkładamy. Uruchomienie programu nie otwiera automatycznie portu i nie wznawia pomiaru. Zmiana preferencji nie modyfikuje ustawień zapisanych w historii pomiarów.

Na Windows ustawienia użytkownika przechowujemy w `%LOCALAPPDATA%\Hamownia\settings.toml`, a logi w podkatalogu `logs`. Domyślny katalog sesji to `Hamownia\Sesje` w systemowym folderze Dokumenty. Docelowo operator może wskazać inny katalog w GUI, a aplikacja zapamięta wybór dla kolejnych sesji.

Przy pierwszym uruchomieniu operator ustawia długość ramienia w metrach i wybiera bieg. Zęby łańcucha to na początku 14/52. Przed Startem widzi obowiązujące wartości. Jeżeli nie da się wczytać poprawnych ustawień, aplikacja ostrzega i stosuje zastępcze preferencje wyglądu. Parametry wpływające na wynik, których nie udało się odczytać, wymagają ponownego potwierdzenia przed Startem. Sprawdzamy to również przy uszkodzonym pliku TOML.

Ramię z poprzedniego uruchomienia wpisujemy do pola z dopiskiem „Wartość z poprzedniego razu”. Start działa bez ponownego wpisywania. Dopisek znika po zmianie pola albo po przyjętym Starcie, a tara, rozłączenie i odrzucony Start go nie usuwają. Przykład: po Starcie z 0,60 m operator wpisuje 0,70 m i zamyka program bez Startu. Następnym razem zobaczy 0,6. Ramię 0, ujemne lub nieczytelne daje puste pole i ostrzeżenie. Bieg działa tak samo i ma osobny dopisek. Bieg spoza 1–6 lub zęby spoza 5–99 dają brak wyboru. Ustawienia zapisane przed wprowadzeniem biegu przywracają ramię, a bieg trzeba wybrać.

Odczyt i zapis są w `settings` w `hamownia-infrastructure`. Każdą wartość sprawdzamy osobno, więc zły port nie usuwa ramienia. Zapisuje osobny wątek: najpierw nowy plik obok, potem zamiana nazwy. Dlatego wolny dysk nie wstrzymuje okna ani pomiaru, a przerwany zapis nie psuje poprzednich ustawień. Zamykane okno najpierw kończy sesję, a potem czeka na ustawienia najwyżej 1 s. Nieudany zapis zgłasza czerwony tekst pod listą portów, bo następnym razem okno może mieć starsze ramię lub bieg. Przykład `test_window` ma własne ustawienia obok plików próbnych.

Jeżeli zapamiętany port jest dostępny, GUI zaznacza go i czeka na polecenie Połącz. Gdy portu brakuje, informuje o tym i umożliwia wybór dostępnego portu. Nie wybiera samodzielnie innego urządzenia. Tak samo działa Odśwież, gdy zniknie port wybrany w trakcie pracy. Jedyny port na liście zaznaczamy sam tylko wtedy, gdy żadnego jeszcze nie wybrano.

## Porównanie pomiarów

Zakres pilota obejmuje wspólny wykres, wartości maksymalne i ostrzeżenia o różnicach ustawień oraz algorytmów. Interpolację, różnice punkt po punkcie i analizę statystyczną odkładamy.

Główny wykres ma wspólną oś RPM, lewą oś momentu w N·m i prawą oś mocy w KM. Operator może ukrywać poszczególne serie. W porównaniu dwóch pomiarów wykres zawiera do czterech krzywych. Przy każdej wielkości skala jest wspólna dla obu pomiarów. Test wykresu sprawdzi zgodność wartości na obu osiach z próbkami również po zmianie skali.

Wskazanie kursorem pokazuje najbliższą rzeczywistą próbkę widocznej serii wraz z oznaczeniem pomiaru, RPM, momentem, mocą, czasem i ewentualnymi zastrzeżeniami. Nie interpolujemy wartości między próbkami. Test obejmuje powtarzające się RPM, różne czasy i dwie serie z różnych pomiarów po przybliżeniu.

Podczas pomiaru wykres domyślnie dopasowuje zakres do danych. Operator może przybliżać i przesuwać wykres. Ręczna zmiana zakresu zawiesza automatyczne dopasowanie do czasu wybrania „Całość”. Odbiór próbek i zapis trwają również poza widocznym zakresem.

Kółko myszy zmienia zakres RPM wokół kursora, od całości do 800 RPM, a przeciąganie go przesuwa. Skala momentu i mocy się nie zmienia. Zakres zostaje po nowym Starcie, zmianie odniesienia i w następnej sesji, aż do „Całość” lub podwójnego kliknięcia. Gdy bieżący punkt trwającego pomiaru jest poza zakresem, przy „Całość” stoi „Pomiar poza widokiem”. Całość obejmuje też porównywany pomiar.

Silnik może minąć te same obroty kilka razy, dlatego dla każdego przejścia bierzemy próbkę najbliższą w RPM. Spośród przejść równie bliskich, z dokładnością do jednej jednostki okna, decyduje wysokość kursora. Liczą się tylko widoczne krzywe i próbki w zakresie, a wyjście obrotów poza zakres kończy przejście. Poza wykresem odczytu nie ma, także podczas przeciągania, które nadal przesuwa zakres. Czas próbki liczymy od Startu. Zastrzeżeń do pojedynczej próbki okno jeszcze nie pokazuje.

Duży wykres zasłania pola liczb i listę pomiarów. Stan, przyciski i zapis zostają na swoich miejscach. Escape zamyka najpierw otwartą listę, a następne zmniejsza wykres.

Operator może wyłączyć odniesienie, włączyć automatyczne porównanie z poprzednim pomiarem lub przypiąć wybrany pomiar odniesienia do czasu jego zmiany bądź odpięcia. Przy nowym Starcie tryb automatyczny wybiera ostatni prawidłowo zakończony pomiar z próbkami w bieżącej sesji. Pomija pomiary puste i przerwane. Jeśli nie ma odpowiedniego odniesienia, pokazujemy tylko bieżący pomiar. Przypięte odniesienie może pochodzić z innej sesji. Na wykresie identyfikujemy najwyżej dwa pomiary. Zmiana odniesienia nie usuwa pomiarów z historii.

Test z trzema kolejnymi pomiarami sprawdza, że przy trzecim widzimy drugi i trzeci w trybie automatycznym, a pierwszy i trzeci po przypięciu pierwszego. Jeżeli drugi był pusty lub przerwany, automatycznym odniesieniem dla trzeciego jest pierwszy zakończony z próbkami.

W oknie działa dziś porównanie w obrębie jednego uruchomienia programu, bez otwierania plików. Regułę poprzedniego pomiaru i różnicę ramienia ma `comparison` w `hamownia-core`, a wybór operatora `comparison` w `hamownia-desktop`. Odniesienie jest linią przerywaną. Zmiana wyboru działa także w trakcie pomiaru. Po ponownym połączeniu przypięty pomiar zostaje tylko wtedy, gdy jest zapisany. Niezapisany lub niepotwierdzony znika razem z poprzednią sesją i wraca tryb automatyczny. Próg RPM i algorytm są w jednym uruchomieniu stałe, więc ich różnice sprawdzimy razem z odczytem dawnych sesji.

GUI odpowiada za wybór pomiarów i rysowanie przebiegów, w tym kolory, osie i legendę. Wspólne reguły porównywania wyników i wykrywanie różnic ustawień należą do `hamownia-core`. CLI może przekazać te same ustalenia jako tekst lub JSON.

Operator może nadać pomiarowi nazwę i dodać notatkę o zmianach w silniku. Aktualną treść przechowujemy w pliku sesji bez historii edycji. Edycja opisu zachowuje dane źródłowe, ustawienia pomiaru i [wynik pierwotny](adr/0005-wynik-pierwotny.md).

Operator wybiera dwa pomiary z jednej lub różnych sesji i ogląda moment oraz moc względem RPM na wspólnym wykresie. Porównanie zakończonych pomiarów działa bez Arduino. Można też nałożyć bieżący pomiar na wynik wcześniejszego pomiaru. Przy różnych algorytmach lub ustawieniach przetwarzania aplikacja ostrzega o możliwym wpływie na przebiegi i pozwala kontynuować. To samo ostrzeżenie obejmuje znane, istotne różnice w sposobie pomiaru, np. zmianę uśredniania RPM. Sama zmiana oznaczenia modelu czujnika lub brak metadanych nie potwierdza takiej różnicy.

W pilocie zapis i porównanie zapewniają pliki sesji z wynikami pomiarów. Import i eksport CSV pozostają poza zakresem. Porównanie implementacji wykorzystuje wspólne pliki sesji z [typowymi poprawnymi danymi](adr/0011-zakres-porownania-z-pythonem.md).

## Weryfikacja wyników

- **Zgodność z Pythonem.** Obie implementacje przetwarzają ten sam plik sesji z typowymi poprawnymi danymi przy tych samych ustawieniach. Rozbieżności oceniamy według [kryteriów pilota](kryteria-pilota.md).
- **Poprawność fizyczna.** Wzory, jednostki i wyniki sprawdzamy także na niezależnie wyznaczonych przykładach. Obie implementacje mogą dzielić ten sam błąd. Zgodność obliczeń nie potwierdza kalibracji stanowiska.

### Poziomy testów

- Testy jednostkowe `hamownia-core` obejmują obliczenia, walidację, stan pomiaru i reguły jakości bez GUI, portu i SQLite.
- Testy integracyjne łączą parser, rdzeń i adapter zapisu. Sprawdzają wynik po ponownym otwarciu rzeczywistej bazy SQLite w katalogu tymczasowym.
- Testy całego procesu uruchamiają CLI i sprawdzają wynik, JSON, kody zakończenia, komunikaty oraz zachowanie pliku źródłowego.
- Próby sprzętowe obejmują Arduino z symulatorem, docelowy firmware oraz rzeczywiste stanowisko. Oddzielnie oceniamy komunikację i poprawność fizyczną wskazań.

Test regresyjny umieszczamy na poziomie, który odtwarza błąd. [Zasady poprawek](../AGENTS.md#poprawki-błędów) wymagają sprawdzenia, czy test wykrywa właściwy problem, gdy można to wykonać. W repozytorium utrzymujemy niewielkie sesje referencyjne, początkowo syntetyczne, później także wybrane fragmenty rzeczywistych sesji. Sesje syntetyczne przechowujemy jako opisy scenariuszy w kodzie testów, a pliki `.krt` generuje z nich aktualny zapis sesji w katalogu tymczasowym. Wyjątkiem są wzorce starszych schematów, bo aktualny zapis nie potrafi ich odtworzyć. Ramki obu formatów przygotowujemy ręcznie według [protokołu](protocol.md#formaty-bez-jawnego-numeru-wersji), a podział na porcje i celowe zakłócenia dodaje kod scenariusza. Test porównuje format ramek rozszerzonych z wyjściem szkiców uruchamianych na komputerze przez `tests/firmware/simulate.cpp`. Zapisane wyjście szkiców jest w `tests/firmware/*_output.txt`, a test firmware pilnuje jego zgodności ze szkicami. Pliki `.krt` do ręcznych prób tworzy `cargo run -p hamownia-infrastructure --example generate_sessions` z katalogu `rust/`. Symulacja nie sprawdza wyznaczania RPM z impulsów Halla ani podziału bajtów na porcje przez port na Windows. Przypadki obejmują przebieg prawidłowy, ujemne obciążenie, skoki RPM, uszkodzone i brakujące ramki, przerwanie pomiaru oraz restart urządzenia.

### Testy właściwości i awarii

Używamy `proptest` jako zależności testowej (`dev-dependencies`) w pakietach, które jej potrzebują. Testujemy zależności fizyczne, podział strumienia na porcje, zawijanie liczników, przejścia stanów i deterministyczne odtwarzanie. Przykładowo przy stałej kolejności bajtów zmiana granic porcji nie może zmienić linii rozpoznanych przez parser. Test dotyczy składania ramek. Przesunięcie Startu względem końca ramki może zmienić decyzję o przyjęciu próbki. W pilocie odkładamy osobną infrastrukturę fuzzingu.

W integracji korzystamy z rzeczywistego parsera, obliczeń i SQLite. Zegar oraz źródło danych kontrolujemy w testach wymagających powtarzalnego czasu i kolejności. Wymuszamy rozłączenie, restart urządzenia, przeciążenie kolejki, błąd zapisu i przerwanie procesu podczas zapisu do tymczasowej bazy. Sprawdzamy skutki dla operatora, stan pomiaru, ujawnienie strat i możliwość odczytu zatwierdzonych danych. Przerwanie procesu nie odtwarza fizycznego zaniku zasilania.

Raport pokrycia kodu testami służy do wyszukiwania pominiętych przypadków, szczególnie w obliczeniach, protokole i cyklu pomiaru. Na początku nie ustalamy wymaganego procentu pokrycia.

### Porównanie próbka po próbce

Skrypt `python tools/compare_with_python.py PLIK.krt` jest tymczasowy, uruchamiany ręcznie i służy wyłącznie ocenie zgodności przed decyzją o zastąpieniu Pythona. Po tej decyzji go usuwamy. Uruchamia niezmieniony `hamownia.py` z atrapami okna i portu, tak jak testy w `tests/test_desktop.py`, i podmienia odczyt bieżącego czasu. Korzysta w ten sposób z istniejącego parsera, reguł przyjmowania próbek i obliczeń. Dostarcza z pliku `.krt` oryginalne porcje bajtów i działania operatora w zapisanej kolejności. Zegar sesji zastępuje odczyty bieżącego czasu już przed Startem. Obie implementacje otrzymują te same wejścia i ustawienia. Python nie zna biegu, więc przy pomiarze z przełożeniem jego moment porównujemy z momentem na pompie, a moment i moc podzielone przez przełożenie z wynikiem [na wale silnika](adr/0012-moc-na-wale-silnika.md). Pomiar bez biegu porównujemy wprost. Raport identyfikuje wersję kodu Pythona, wersję algorytmu Rusta i pierwszą rozbieżność wraz ze zdarzeniem źródłowym, zakresem bajtów, polem i obiema wartościami albo stroną, po której brakuje próbki. Plik, którego nie da się porównać, podaje z nazwą i przechodzi do następnego. Kod 0 oznacza zgodność, 1 różnicę, a 2 brak możliwości porównania co najmniej jednego pliku, także z powodu nieoczekiwanego błędu skryptu. Polecenia odrzucone w zapisie skrypt pomija po obu stronach, więc w sesji RPM/G porównuje same odczyty. Test `python -m unittest tools.test_compare_with_python` celowo zmienia wynik Rusta i sprawdza wskazaną różnicę. Uruchamiamy go ręcznie, poza `tools/check.py`.

Zakres wspólny obejmuje tylko typowe poprawne dane zgodnie z [ADR-0011](adr/0011-zakres-porownania-z-pythonem.md). Zakłócenia, utratę ramek, duplikaty, awarie i urwane pliki sprawdzają trwałe testy Rusta. W zakresie wspólnym sprawdzamy dokładnie liczbę i kolejność próbek, numery ramek, stany i decyzje o przyjęciu. Porównujemy również RPM, obciążenie, czas, siłę, moment, moc oraz maksima i ich próbki źródłowe. Dla wyników zmiennoprzecinkowych stosujemy tolerancje zależne od wielkości przed zaokrągleniem do prezentacji. Weryfikujemy je na sesjach referencyjnych i docelowych platformach. Osobno dokumentujemy uzasadnione różnice.

Niezależne testy wzorów sprawdzają jednostki i wartości odniesienia. Przy stałej sile podwojenie ramienia podwaja moment. Przy stałym momencie podwojenie RPM podwaja moc. Zerowy moment lub zerowe RPM dają zerową moc. Regułę dla zera testujemy bezpośrednio w obliczeniach, niezależnie od progu przyjęcia próbki.

### Tolerancje numeryczne

Dla skończonych wartości `a` i `b` sprawdzamy `abs(a - b) <= max(abs_tol, rel_tol * max(abs(a), abs(b)))`. Początkowa tolerancja bezwzględna wynosi 1e-9 w jednostce porównywanej wielkości dla RPM, g, N, N·m i KM. Dla czasu pomiaru wynosi 1e-6 s. Dla wyników obliczeń stosujemy dodatkowo tolerancję względną 1e-12. Wartości odczytane wprost z ramki sprawdzamy z tolerancją bezwzględną. Przed zmianą tolerancji ustalamy przyczynę przekroczenia i dokumentujemy uzasadnienie.

Maksima momentu i mocy wyznaczamy niezależnie. Przy dokładnym remisie zachowujemy pierwszą próbkę w kolejności pomiaru, jak w `Run.append` w Pythonie. Tolerancje testowe nie wpływają na wybór maksimum. Test obejmuje remis i dwa różne wyniki wyglądające identycznie po zaokrągleniu.

### Folder na wizytę

`python tools/build_visit_folder.py --board-copy ODCZYT.hex` tworzy `dist/wizyta-2`: komplet, który działa na laptopie przy stanowisku bez instalacji i internetu. Zawiera `hamownia-cli.exe`, `hamownia.exe`, avrdude, nowy program płytki i program sprzed zmiany jako `.hex`, skrypty z `tools/visit`, nagranie wzorcowe, instrukcję, wersje, licencje i sumy SHA-256. Skrypt niczego nie pobiera. Odmawia przy niezatwierdzonych zmianach, innych wersjach narzędzi Arduino i programie, który wymaga bibliotek spoza Windows, np. `VCRUNTIME140.dll`. Na końcu uruchamia `sprawdz-folder.cmd`, bez okna `hamownia.exe`. Pamięć płytki odczytaną podczas pierwszej wizyty podajemy ścieżką, bo nie ma jej w repozytorium. Skrypt sprawdza jej sumę i przygotowuje z niej `stary-program.hex` do przywracania. Pełny odczyt leży osobno w `kopia-24-12` i służy tylko do porównania z płytką.

Katalog `szkice-arduino` zawiera źródło nowego programu razem z biblioteką HX711. Służy do wglądu i późniejszej kompilacji. Przy stanowisku płytkę zapisuje tylko avrdude, z plików `.hex`, bo daje to dokładnie sprawdzony program. Źródła programu sprzed zmiany nie mamy, więc Arduino IDE i tak by go nie przywróciło.

`zapis-awaryjny` zapisuje bajty portu bez interpretacji i niezależnie od kodu w Ruście. Służy jako wzorzec dla `record` i narzędzie zapasowe. `podglad-portu` pokazuje linie bez surowych danych czujników i wysyła `t`.

`przygotuj-przywracanie` wycina z pełnego odczytu pamięci płytki sam program. Pełnego odczytu nie zapisujemy z powrotem, bo zawiera bootloader, a Optiboot z pakietu Arduino kasuje każdą stronę, której adres dostanie, także własną. Skrypt bierze tylko dane poniżej 0x7000, gdzie zaczyna się największa możliwa sekcja startowa ATmega328P. Odmawia, gdy przed tą granicą nie ma pustej strony, bootloader nie zaczyna się pod jednym z adresów ustawianych bitami BOOTSZ albo wektor startu nie prowadzi do programu. Zasady sprawdza `tests/test_visit_scripts.py`, na Windows także w CI.

### Wspólna kontrola jakości

Programista, agent i CI uruchamiają `python tools/check.py` z katalogu głównego repozytorium. Skrypt wywołuje istniejące narzędzia bez automatycznych poprawek. Kolejne kontrole dodajemy wraz z funkcjami, których dotyczą. Python jest potrzebny do tej procedury deweloperskiej. Operator korzystający z wydania aplikacji w Ruście nie musi go instalować.

Skrypt uruchamia rustfmt, Clippy, kontrolę granic pakietów, samodzielne testy rdzenia, testy workspace z doctestami, regresję Pythona i symulację firmware. Przy dodaniu zależności sprawdzamy reguły w `tools/check.py` dla danego pakietu i rodzaju zależności. Po zmianie zależności lokalnie uruchamiamy `python tools/check.py --deny`. W CI osobne zadanie wykonuje tę samą kontrolę zależności przez `cargo deny --locked check` z katalogu `rust/`. W `rust/deny.toml` pomijamy przy kontroli licencji prywatne pakiety workspace z `publish = false`. Zależności zewnętrzne nadal podlegają kontroli. Lista `allow` zawiera tylko licencje potrzebne obecnym bibliotekom. Nowa licencja zatrzymuje kontrolę do czasu przeglądu.

Każda wymagana kontrola ma wynik `OK` (przeszła), `FAIL` (wykryła problem) lub `BLOCKED` (nie udało się jej wykonać) z przyczyną problemu. Kod zakończenia skryptu wynosi zero wyłącznie po przejściu wszystkich wymaganych kontroli. Przykładowo przed testami firmware sprawdzamy dostępność `g++`, bo przy jego braku `unittest` pomija te testy i zwraca sukces. Próby wymagające fizycznego stanowiska uruchamiamy osobno.

### Automatyzacja i próby przed wydaniem

[Hamownia CI](../.github/workflows/ci.yml) uruchamia testy i kompilację obu szkiców po pushu, przy pull requestach i ręcznie. Zadania dla obu systemów i obu szkiców są niezależne. W logach każdego zadania `uno` sprawdzamy wynik kompilacji dla `arduino:avr:uno` i zużycie pamięci. Używamy Arduino CLI 1.2.0, Arduino AVR Boards 1.8.8 i biblioteki HX711 Arduino Library 0.7.5 dla szkicu stanowiska.

Zadanie `audit` sprawdza zależności po zmianie manifestów Cargo, pliku blokady, konfiguracji cargo-deny lub samego workflow. Przy braku podstawy porównania oraz przy ręcznym uruchomieniu zawsze wykonuje audyt. W poniedziałki o 04:17 UTC harmonogram uruchamia sam audyt.

GitHub Actions uruchamia wspólną kontrolę jakości na Linux i Windows. Linux służy do sprawdzania przenośnej części projektu używanej także przez agentów, w tym logiki, CLI, odtwarzania i testów firmware. Windows obejmuje też budowanie aplikacji docelowej i testy specyficzne dla platformy. W pilocie dostarczamy GUI dla Windows.

Oprócz symulacji na komputerze CI kompiluje oba szkice przez Arduino CLI dla Arduino Uno i raportuje zajętość pamięci programu oraz statycznego RAM. Raport nie określa maksymalnego zużycia stosu ani zachowania pod obciążeniem. Te właściwości wymagają prób urządzenia.

Przy zmianach kodu automatycznie uruchamiamy testy jednostkowe, integracyjne, właściwości, regresji, CLI, symulację firmware na komputerze oraz wybrane scenariusze GUI. W `hamownia-desktop` testy rysują okno do pamięci przez `egui::Context::run_ui` z symulowanymi klawiszami i kliknięciami. Awarie urządzenia i zapisu, pytania oraz zamykanie okna sprawdzamy przez `egui_kittest`. Sprawdzamy gotowość do Startu, blokadę ramienia, dostępność Stop w każdym widoku, ostrzeżenia o zapisie i maksimach oraz wybór odniesienia. Wykresy sprawdzamy przez dane, przeliczenia współrzędnych i interakcje. Odkładamy porównywanie zrzutów piksel po pikselu. Wygląd, skalowanie i zachowanie natywnego okna sprawdzamy ręcznie na Windows.

Na żądanie wykonujemy próby z portem COM, Arduino z symulatorem i firmware stanowiska, czujnikami oraz komputerem operatora. Przed istotnym wydaniem wykonujemy dwugodzinny test ciągłej pracy z symulatorem. Obserwujemy pamięć, CPU, rozmiar pliku, kolejki, straty danych i responsywność GUI. Na koniec otwieramy zapisaną sesję i sprawdzamy kompletność wyników. Przed zastąpieniem Pythona rozważymy dłuższą próbę.

### Dystrybucja na Windows

Na pilota przygotowujemy ZIP z GUI, CLI, krótką instrukcją, opisem zmian i wymaganymi licencjami. Wariant x64 wymaga potwierdzenia zgodności komputera operatora. Przed przekazaniem sprawdzamy uruchomienie rozpakowanej paczki na czystym Windows bez środowiska deweloperskiego.

Operator ręcznie rozpakowuje nowe wydanie do osobnego katalogu i zachowuje poprzednie. Sesje i ustawienia pozostają poza katalogiem programu. Przy powrocie do wcześniejszego wydania uwzględniamy zgodność współdzielonych ustawień i ograniczenia odczytu nowszych sesji. Migracje sesji wykonujemy na kopiach.

Firmware aktualizujemy ręcznie, niezależnie od aplikacji. GUI informuje o zgodności i dostępności diagnostyki. W pilocie nie wgrywa firmware.

### Wydania na stanowisko

Używamy dwóch niezależnych wersji produktu i informacji o obsługiwanym protokole. Nie utrzymujemy listy rekomendowanych par aplikacji i firmware. Numery schematów i algorytmu służą do interpretacji danych. Kontrolę automatyczną ograniczamy do prostych porównań numerów i istniejących testów zgodności. Znaczenie zmian sprawdzamy podczas przeglądu.

1. W trakcie pracy dopisujemy do `CHANGELOG.md` krótkie informacje po polsku o nowych funkcjach, poprawkach i istotnych zmianach zgodności. Do zwykłych prób wystarcza identyfikator commita.
2. Wyłącznie dla wersji przeznaczonej na fizyczne stanowisko oznaczamy wybrany commit tagiem, np. `app-v0.3.0` lub `firmware-v0.2.1`. Są to niezależne wydania. Opublikowanego tagu nie przesuwamy.
3. GitHub Actions sprawdza zgodność tagu z wersją wydawanego komponentu i uruchamia kontrole jakości. Dla aplikacji sprawdza też wspólną wersję GUI i CLI, wykonuje testy w profilu `release`, buduje paczkę Windows w tym profilu i przygotowuje szkic wydania w GitHub Releases. Symbole PDB z tej samej kompilacji zachowujemy prywatnie, poza ZIP dla operatora.
4. Przed ręczną publikacją sprawdzamy gotową paczkę i opis zmian. Przekazanie jej na stanowisko wymaga osobnej decyzji. W pilocie rezygnujemy z podpisywania kodu i zakupu certyfikatu. Windows może wyświetlić ostrzeżenie o nieznanym wydawcy.
