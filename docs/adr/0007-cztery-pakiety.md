# Cztery pakiety oddzielają reguły pomiaru od wspólnych adapterów

W jednym Cargo Workspace wydzielamy `hamownia-core` z domeną i logiką aplikacji oraz `hamownia-infrastructure` ze współdzielonymi adapterami. Oba programy, `hamownia-desktop` i `hamownia-cli`, korzystają bezpośrednio z obu bibliotek, a infrastruktura zależy od rdzenia. Dzięki temu możemy testować [reguły pomiarowe](0006-rdzen-i-adaptery.md) bez zależności od bibliotek GUI, portu COM i zapisu plików sesji.

## Rozważane warianty

Ta decyzja zastępuje ADR-0002. Wcześniejszy podział na trzy pakiety oddzielał GUI i CLI od obliczeń, ale umieszczenie wspólnych adapterów w tej samej bibliotece co domena udostępniłoby jej zależności techniczne również modułom domenowym. Akceptujemy dodatkowy manifest i konieczność utrzymania publicznego interfejsu między bibliotekami, aby Cargo i kontrola zależności w CI chroniły tę granicę.

## Interfejsy

Pierwsze GUI w Ruście ograniczamy do czytelnej obsługi stanowiska. Używamy `egui`, `eframe` i `egui_plot`. GUI i CLI przekazują polecenia i prezentują wyniki. Obsługa protokołu, obliczenia oraz reguły pomiaru pozostają niezależne od kontrolek, a dane na żywo i z pliku sesji podlegają tym samym regułom. Pozwala to odtwarzać sesje i porównywać wyniki bez otwierania okna oraz wymienić GUI bez przepisywania obliczeń.

## Automatyzacja diagnostyki

CLI udostępnia czytelny tekst dla operatora oraz stabilny format JSON i udokumentowane kody zakończenia dla skryptów, testów i agentów. Agent z dostępem do terminala może samodzielnie odtworzyć usterkę i sprawdzić poprawkę na tym samym pliku sesji.

Odkładamy MCP, ponieważ w pilocie utrzymywalibyśmy dwa sposoby wywoływania tych samych operacji. Do integracji możemy wrócić jako do osobnego eksperymentu lub gdy potrzebny będzie dostęp z klienta bez terminala. Biblioteka `hamownia-core` pozwoli wtedy wykorzystać istniejące obliczenia.
