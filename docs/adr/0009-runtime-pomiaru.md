# Jeden właściciel stanu pomiaru i osobny wątek zapisu

W pilocie desktopowym stosujemy trzy podstawowe wątki systemowe. `Measurement Thread` obsługuje port i jako jedyny modyfikuje aktywny stan pomiarowy, a `Main Thread` obsługuje GUI i `Storage Thread` zapisuje sesję. Ograniczone kanały oddzielają odbiór od opóźnień rysowania i zapisu, a sekwencyjny `Replay` w CLI korzysta z tych samych reguł bez uruchamiania wątków pomiaru na żywo.

## Rozważane warianty

Przy wspólnym wątku odbioru i zapisu synchronizacja pliku może zatrzymać odczyt portu. Podział portu, parsera i rdzenia na kolejne wątki zwiększyłby koszt ustalania kolejności zdarzeń. Dla jednego urządzenia nie mamy obecnie powodu, by dodawać środowisko asynchroniczne Tokio.

## Konsekwencje

Operacje portu i przetwarzania muszą pozostawiać czas na obsługę poleceń. Pełny kanał wymaga jawnej reakcji. Na stanowisku sprawdzimy odbiór, reakcję na Stop i kompletność zapisu przy spowolnionym dysku, wolnym GUI oraz włączonej diagnostyce.
