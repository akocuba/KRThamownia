# Porównanie z Pythonem tylko na typowych poprawnych danych

[ADR-0001](0001-pilot-rust.md) wymagał, aby obie wersje przetwarzały te same pliki sesji włącznie z zakłóceniami. Zamierzamy zastąpić aplikację Pythonową, więc odtwarzanie jej reakcji na awarie byłoby kosztem bez dalszego użytku. Porównanie obejmuje typowe poprawne dane i trwa do decyzji o zastąpieniu.

## Rozważana alternatywa

Włączenie zakłóceń do wspólnego zestawu dałoby szersze porównanie. Wymagałoby jednak odtworzenia w Ruście reakcji Pythona albo opisywania różnic, które wprowadzamy świadomie. Przykładowo Python dopuszcza Start bez świeżej ramki OK, a Rust ma go odrzucać.

## Konsekwencje

Zakłócenia, utrata ramek, duplikaty, awarie i urwane pliki sprawdzają trwałe testy Rusta według uzgodnionych reguł. Zgodność z Pythonem niczego o nich nie dowodzi. Na typowych poprawnych danych każda niewyjaśniona różnica wymaga ustalenia przyczyny. Skrypt porównawczy jest tymczasowy i usuwamy go po decyzji o zastąpieniu.
