# Zmiany

Zmiany widoczne dla operatora i użytkownika CLI. Wersje aplikacji i firmware numerujemy niezależnie.

## Aplikacja, nieopublikowane

### Dodano

- `hamownia-cli replay <PLIK>` odtwarza zapisaną sesję `.krt` bez stanowiska i bez zmiany pliku. Podaje kompletność zapisu, jakość danych, statusy pomiarów oraz maksymalny moment i moc wraz z RPM.
- Podsumowanie wymienia odrzucone polecenia operatora z powodem. Linie RPM/G wśród ramek rozszerzonych zgłasza jako niezgodność formatu.
- `--details` pokazuje próbki i ocenę każdej odebranej linii. `--json` podaje ten sam wynik dla skryptów.
- Różnice między zapisanymi a odtworzonymi ustawieniami, decyzjami i wersją algorytmu są jawnie wymienione.
- `replay` podaje datę i godzinę początku sesji (UTC), port oraz wersję programu, który ją zapisał.
- `--version` podaje także commit, lokalne zmiany źródeł i profil kompilacji.
- Kod 2 oznacza błędne argumenty, a 3 problem z plikiem, np. brak pliku, nowszy schemat lub zapis wymagający odzyskania.
