# Logika pomiarowa niezależna od interfejsu

Pierwszy interfejs pilota napiszemy w Ruście i ograniczymy do czytelnej obsługi stanowiska. Od początku oddzielamy obsługę protokołu, obliczenia i reguły sesji od bibliotek graficznych, aby móc odtwarzać pomiary bez otwierania okna i wymienić interfejs bez przepisywania tych reguł.

Interfejs przekazuje polecenia użytkownika i prezentuje wyniki. Logika pomiarowa nie odwołuje się do kontrolek, a odczyty na żywo i z nagrania podlegają tym samym regułom przetwarzania.

W jednym Cargo Workspace wydzielamy trzy pakiety. Biblioteka `hamownia-core` zawiera wspólne reguły i obliczenia. Aplikacja `hamownia-desktop` korzysta z `egui`, `eframe` i `egui_plot`, a `hamownia-cli` umożliwia diagnostykę, odtwarzanie nagrań i porównywanie wyników bez okna. Obie aplikacje zależą od biblioteki, dzięki czemu możemy testować te same reguły bez bibliotek graficznych.

## Automatyzacja diagnostyki

CLI udostępnia czytelny tekst dla operatora oraz stabilny format JSON i udokumentowane kody zakończenia dla skryptów, testów i agentów. Agent z dostępem do terminala może samodzielnie odtworzyć usterkę i sprawdzić poprawkę na tym samym nagraniu.

Odkładamy MCP, ponieważ w pilocie utrzymywalibyśmy dwa sposoby wywoływania tych samych operacji. Do integracji możemy wrócić jako do osobnego eksperymentu lub gdy potrzebny będzie dostęp z klienta bez terminala. Wspólna biblioteka pozwoli wtedy wykorzystać istniejące obliczenia.
