# Jawna wersja protokołu i możliwości urządzenia

Rozszerzony firmware diagnostyczny będzie podawał wersję protokołu, wersję firmware i obsługiwane funkcje. Wersja protokołu określa sposób interpretacji komunikatów, wersja firmware identyfikuje wydanie programu urządzenia, a lista możliwości pozwala ustalić dostępność diagnostyki poszczególnych czujników.

## Rozważana alternatywa

Python rozpoznaje dwa istniejące formaty po obecności pól. Dalsze zgadywanie wersji na podstawie pojedynczych ramek utrudniałoby odróżnienie zmiany formatu od uszkodzenia danych. Zachowujemy rozpoznawanie dotychczasowych formatów dla zgodności z istniejącymi urządzeniami i plikami sesji.

## Konsekwencje

Po połączeniu i wykrytym restarcie aplikacja pyta o identyfikację jednym bajtem `V`. Unikamy powtarzania stałych informacji w trakcie pomiaru i ryzyka interpretowania liter dłuższego zapytania jako poleceń. Możliwości urządzenia reprezentujemy 16-bitową maską `Capabilities`. Zachowujemy dostępne informacje w pliku sesji.

Jawnie nieobsługiwana wersja blokuje pomiar, ale pozwala zachować bajty do diagnostyki. Brak odpowiedzi wymaga osobnego sprawdzenia starszych formatów. Szczegóły opisuje [specyfikacja protokołu](../protocol.md).
