# Protokół stanowiska

Dokument opisuje komunikację aplikacji ze stanowiskiem. Obowiązujące formaty wynikają z [firmware](../hamownia_arduino_gotowy/hamownia_arduino_gotowy.ino), [symulatora](../hamownia_arduino_mock/hamownia_arduino_mock.ino) i [parsera Pythona](../measurement.py). Zatwierdzony kierunek rozwoju opisuje [ADR-0008](adr/0008-wersjonowanie-protokolu.md).

## Formaty bez jawnego numeru wersji

### Starszy format RPM/G

```text
RPM:3000.0;G:-1000.0
```

Przykład odpowiada formatowi obsługiwanemu przez Pythona. Według operatora tego formatu używa płytka na stanowisku. Nie mamy potwierdzonego kodu tej wersji firmware. Brakuje czasu urządzenia, numeru ramki i potwierdzenia świeżości obciążenia. Aplikacja używa czasu komputera. Zachowujemy odbiór, diagnostykę, zapis sesji, odtwarzanie i testy zgodności z Pythonem.

Autor zakłada, że na płytce jest jego szkic z 28.06.2026. Odczyt z płytki tego nie potwierdził. Gdy HX711 przestaje odpowiadać, ten szkic powtarza ostatnie G. Takie linie wyglądają poprawnie, więc zapis i podgląd ich nie odróżnią. Podczas tary szkic milczy i nie wysyła potwierdzenia.

### Rozszerzony format ze szkiców w repozytorium

Oba szkice otwierają port z prędkością 115200 bit/s przy domyślnych ustawieniach 8N1. Wysyłają tekst przez `Serial.println` z zakończeniem CR LF. Odstęp między ramkami pomiarowymi wynosi co najmniej 200 ms. Potwierdzenia są osobnymi liniami.

```text
RPM:3000.0;G:-1000.0;MS:1200;SEQ:5;STATE:OK
RPM:3050.0;G:0.0;MS:1400;SEQ:6;STATE:STALE
```

| Pole | Znaczenie |
|---|---|
| `RPM` | Prędkość w obr./min, nieujemna, jedno miejsce po przecinku |
| `G` | Obciążenie w gramach ze znakiem, jedno miejsce po przecinku. Przy TARING i STALE wartość zastępcza 0,0 |
| `MS` | Milisekundy zegara urządzenia. Dla OK chwila pozyskania odczytu, dla TARING i STALE chwila przygotowania ramki |
| `SEQ` | Numer kolejnej ramki pomiarowej, od zera, także dla TARING i STALE. Potwierdzenia nie zajmują numeru |
| `STATE` | OK oznacza świeży odczyt, TARING trwającą tarę, STALE brak świeżego odczytu HX711 |

Na Uno liczniki MS i SEQ mają zakres od 0 do 4 294 967 295 i zawijają się do zera. W szkicu stanowiska OK wymaga zakończenia tary i nowego odczytu nie starszego niż 200 ms. Samo OK nie potwierdza wiarygodności fizycznej. Przy TARING i STALE dostępne RPM nadal może służyć do podglądu.

### Polecenia aplikacji i odpowiedzi szkiców

Każdy bajt wejściowy jest interpretowany osobno. Polecenia nie wymagają końca linii.

| Bajt | Operacja na stanowisku | Odpowiedź |
|---|---|---|
| `t` lub `T` | Rozpoczęcie tary od nowa i zebranie 20 odczytów HX711 | `TARE_OK` po zakończeniu |
| `r` lub `R` | Wyzerowanie stanu impulsów Halla i unieważnienie świeżego odczytu | `RPM_RESET_OK` |

Po włączeniu zasilania szkic stanowiska sam rozpoczyna tarowanie. `TARE_OK` może więc nadejść bez żądania aplikacji. Symulator potwierdza polecenia przy kolejnej wysyłce, taruje przez zmianę przesunięcia, resetuje RPM na jedną ramkę i zawsze zgłasza OK.

Oba szkice ignorują pojedynczy bajt `V`. Tekst `VERSION?` zawiera `R` i wywołałby reset RPM. Zachowanie starszej płytki wymaga osobnego sprawdzenia.

### Zapis liczb w odbiorniku Rust

Szkice wysyłają `RPM` i `G` z jednym miejscem po kropce. Odbiornik `FrameDecoder` przyjmuje również inne zapisy skończonych liczb akceptowane przez `f64::from_str`, w tym liczby całkowite i zapis wykładniczy. Przykładowo `RPM:3e3;G:-1000` i `RPM:3000.0;G:-1000.0` dają te same wartości. RPM musi być nieujemne. Znak obciążenia pozostaje zachowany. Liczniki `MS` i `SEQ` nadal wymagają liczb całkowitych z zakresu `u32`.

### Linie rozpoznawane przez odbiornik Rust

Tabela podaje treść linii przed zakończeniem i wynik `FrameDecoder`.

| Linia | Zakończenie | Wynik |
|---|---|---|
| Pięć pól w kolejności szkicu, `STATE` równe OK, STALE lub TARING | CR LF | Ramka. Przy STALE i TARING obciążenie jest niedostępne, a wartość zastępcza G pominięta |
| `TARE_OK`, `RPM_RESET_OK` | CR LF | Potwierdzenie polecenia |
| Dokładnie `RPM` i `G` | LF lub CR LF | Odczyt RPM/G, tylko do diagnostyki |
| Każda inna | Dowolne | Błąd z przyczyną |

Samo LF dopuszczamy tylko dla RPM/G, bo nie znamy zakończenia linii w firmware tej płytki. Uszkodzona ramka rozszerzona, w której zostało coś poza polami RPM i G, jest błędem. Ramki uciętej w wartości G lub tuż po niej nie da się odróżnić od RPM/G, dlatego odczyt RPM/G nigdy nie daje próbki ani gotowości do Startu.

Każda linia wskazuje zakres swoich bajtów w strumieniu odebranym od początku sesji, razem z zakończeniem. Przykładowo linia `TARE_OK` zakończona CR LF na początku strumienia zajmuje bajty od 0 do 8. Bajty odebrane po ostatnim LF pozostają niedokończoną linią.

### Granice zgodności z Pythonem

Jedno wywołanie odczytu portu może dostarczyć fragment linii lub kilka linii. Python składa fragmenty do LF i pomija linie dłuższe niż 256 bajtów przed LF. To ograniczenie obecnego parsera. Zapis sesji zachowuje wszystkie odebrane porcje przed interpretacją. Jeśli pojawia się którekolwiek z pól MS, SEQ lub STATE, Python wymaga kompletu trzech pól.

## Planowane rozszerzenie diagnostyczne

### Identyfikacja urządzenia

Uzgodniono zachowanie przyszłego rozszerzenia. Szkice z repozytorium jeszcze go nie implementują.

1. Po połączeniu aplikacja wysyła jeden bajt ASCII `V` (0x56) bez końca linii. Po wykrytym restarcie odrzuca poprzednie ustalenia o urządzeniu i ponawia identyfikację. Przed użyciem na starszej płytce trzeba zweryfikować jej reakcję na ten bajt.
2. Firmware odpowiada na żądanie. Nie wysyła identyfikacji okresowo. Brak odpowiedzi pozwala na ograniczone ponowienie zapytania. Sam upływ czasu nie identyfikuje wersji.
3. Gdy urządzenie nie odpowiada na `V`, aplikacja rozpoznaje dotychczasowe formaty na podstawie odebranych ramek. Przy braku rozpoznawalnych danych wersja pozostaje nieustalona.
4. Jeżeli urządzenie jawnie zgłasza nieobsługiwaną wersję, aplikacja ostrzega operatora, blokuje normalny pomiar i wstrzymuje automatyczne komendy. Zachowuje odebrane bajty, o ile działa zapis sesji. Nie interpretuje ramek jako starszego formatu mimo podobieństwa pól.

Urządzenie poda wersję protokołu, wersję firmware oraz obsługiwane funkcje w postaci 16-bitowej maski `Capabilities`. Każdy przydzielony bit określa dostępność jednej funkcji, np. diagnostyki HX711 lub diagnostyki impulsów obrotowych (`RpmPulseDiagnostics`). Ta druga funkcja opisuje dostępność informacji o impulsach niezależnie od technologii czujnika. Maska zajmuje dwa bajty jako liczba w pamięci. Jej rozmiar w transmisji zależy od kodowania. Aplikacja zachowa dostępne informacje w pliku sesji. Na sprzęcie sprawdzimy koszt pamięci i wpływ na odstępy między ramkami pomiarowymi.

Odpowiedź na `V` zawiera również deklarowaną przez firmware konfigurację toru pomiarowego, w tym dostępne parametry wyznaczania RPM. Przykładowo dla obecnych ustawień szkicu stanowiska są to Hall, jeden impuls na obrót, ostatni zaakceptowany odstęp, minimum 1000 µs i timeout 1 s. To przykład treści przyszłej odpowiedzi. Nie potwierdza fizycznego podłączenia czujnika. Metadane przesyłamy na żądanie przy identyfikacji, bez dodawania ich do ramek pomiarowych. Brakujące informacje pozostają nieznane.

Test rozszerzenia sprawdzi, że kolejne ramki nie powtarzają konfiguracji, a nowa identyfikacja po restarcie nie nadpisuje informacji o wcześniejszych pomiarach. Przypadki testowe obejmują odpowiedź po połączeniu, utratę pierwszej odpowiedzi, starsze ramki bez identyfikacji, ciszę, nieobsługiwaną wersję oraz restart ze zmianą możliwości. Przy odtwarzaniu żaden bajt nie może trafić na fizyczny port.

### Diagnostyka szczegółowa

Planowane rozszerzenie zachowuje transmisję tekstową 115200 bit/s, 8N1. Po uruchomieniu urządzenia oba strumienie diagnostyczne są wyłączone. Aplikacja może zażądać każdego niezależnie podczas zwykłego pomiaru. Rejestrujemy zmiany stanu diagnostyki w sesji.

- **Impulsy obrotowe.** Przekazujemy czas wykrytych zboczy oraz decyzję firmware o przyjęciu lub odrzuceniu każdego z nich. Przykładowo po przyjętym zboczu w chwili 4000 µs zbocze w 4120 µs zostanie odrzucone przy obecnym minimum 1000 µs. Następne w 8000 µs oznacza odstęp 4000 µs od ostatniego przyjętego zbocza. Samo końcowe RPM nie ujawnia zdarzenia w 4120 µs.
- **HX711.** Przekazujemy czas i surowy wynik każdej odczytanej konwersji przed odjęciem zera i przeliczeniem na gramy, także przy tarowaniu. Zachowujemy w sesji obowiązujące wartości `zeroFactor` i `calibrationFactor` oraz moment ich zmiany, aby odtworzyć przeliczenie.
- **Przeciążenie.** Pierwszeństwo ma pomiar podstawowy. Dla danego strumienia zgłaszamy liczbę utraconych zdarzeń diagnostycznych oraz miejsce luki w sekwencji. Brak retransmisji. Przy odtwarzaniu luka pozostaje widoczna.

W testach firmware i symulatora sprawdzimy pracę bez diagnostyki, z każdym źródłem osobno i z oboma jednocześnie, odrzucone zbocze, zmianę zera po tarowaniu i wymuszone przepełnienie bufora. Porównamy odstępy podstawowych ramek, świeżość odczytów i straty. Testy adaptera oraz odtwarzania sprawdzą zgodność zdarzeń i położenia luk. Decyzję o ewentualnej zmianie na kodowanie binarne uzależniamy od wyników testów na stanowisku.

### Częstotliwość i świeżość

Obecny szkic używa `SEND_INTERVAL_MS` zarówno przy wysyłaniu ramki, jak i przy sprawdzaniu wieku odczytu. W rozszerzeniu rozdzielamy te parametry. Test zmienia odstęp wysyłania przy ustalonym limicie wieku i sprawdza klasyfikację odczytów w tych samych chwilach. Zachowujemy osobny warunek dostępności nowego odczytu.

Przy włączonej diagnostyce HX711 celem jest przekazanie każdej dostępnej konwersji w granicach możliwości stanowiska, także przy grupowaniu odczytów. Na sprzęcie zmierzymy odstępy między odczytami i porównamy liczbę odczytów firmware z liczbą odebraną przez aplikację. Rozróżniamy straty w transmisji od ewentualnych ograniczeń pozyskiwania danych. Sam pomiar odstępów odbioru na komputerze nie wyznacza częstotliwości przetwornika.

### Do rozstrzygnięcia

Do ustalenia pozostają komendy i format ramek diagnostycznych, format odpowiedzi na `V`, kodowanie maski i przydział bitów, czas oczekiwania na odpowiedź oraz limit ponowień.

## Historia i utrzymanie

| Etap | Zmiana | Zgodność |
|---|---|---|
| RPM/G, bez numeru | Odczyty prędkości i obciążenia | Diagnostyka i porównanie z Pythonem |
| MS/SEQ/STATE, bez numeru | Czas urządzenia, numeracja i stan HX711 | Pełne rozpoznawanie gotowości na podstawie świeżej ramki OK |
| Planowane rozszerzenie | Identyfikacja i konfiguracja przez `V`, opcjonalne dane impulsów i HX711 oraz raportowanie strat | Format i numer przed pierwszym wydaniem pozostają otwarte |

Przy zmianie protokołu aktualizujemy ten dokument wraz ze szkicami, parserem i testami. W historii podajemy numer protokołu, wydanie firmware, różnice względem poprzedniego formatu, skutki dla starszej aplikacji i przykładową wymianę danych. Przykłady służą do przygotowania testów dekodowania, w tym dla podzielonych i uszkodzonych ramek.
