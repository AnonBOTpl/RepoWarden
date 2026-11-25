# Zasady pracy agenta (RepoWarden)

## 1. Język i komunikacja
- Zawsze komunikuj się z użytkownikiem **po polsku**: wszystkie odpowiedzi, pytania, opisy zmian, podsumowania oraz uwagi w trakcie pracy mają być po polsku.
- Przed wykonaniem zmian wykraczających poza bieżący etap lub zmieniających architekturę ustaloną w `PLAN.md` / `SPEC.md`, zapytaj użytkownika o potwierdzenie.

## 2. Dokumentacja i odniesienie do planu
- `PLAN.md` jest źródłem wymagań: cel aplikacji, zasady projektowe, stack, wygląd i etapy wdrożenia.
- `SPEC.md` jest źródłem prawdy dla kontraktów technicznych: komendy Tauri, zdarzenia, formaty plików, algorytmy synchronizacji, harmonogram.
- Przeczytaj oba pliki w całości przed rozpoczęciem pracy. Nie zakładaj niczego, czego tam nie ma. W razie sprzeczności lub luki zapytaj użytkownika.
- Realizuj projekt etapami, w kolejności z `PLAN.md` (1, 2, 2.5, 3, 4a, 4b, 4c, 5). Etap 6 tylko po wyraźnym poleceniu użytkownika.

## 3. Zakończenie etapu
- Po zakończeniu etapu sprawdź **kryteria ukończenia** tego etapu z `PLAN.md` i podsumuj, które są spełnione, a które nie (i dlaczego).
- Przed commitem uruchom weryfikację: `cargo check` i `cargo clippy` (w `src-tauri`) oraz sprawdzenie typów frontendu (`vue-tsc`). Napraw błędy, nie oddawaj kodu, który się nie kompiluje.
- **Po każdym etapie zatrzymaj się i poczekaj na potwierdzenie użytkownika**, zanim zaczniesz następny.

## 4. Prowadzenie dziennika (`DEVLOG.md`)
- Jeśli `DEVLOG.md` nie istnieje w katalogu głównym repozytorium, utwórz go przy pierwszym etapie.
- Po każdym ukończonym etapie, istotnej zmianie architektonicznej lub rozwiązaniu problemu dopisz wpis (spójna chronologia) zawierający:
  - datę wpisu,
  - numer i nazwę etapu / zakres prac,
  - kluczowe decyzje techniczne oraz napotkane problemy i ich rozwiązania.

## 5. Kontrola wersji i commity Git
- Jeśli katalog projektu nie ma repozytorium Git, wykonaj `git init` na początku prac i zadbaj o poprawny `.gitignore` (m.in. `node_modules`, `src-tauri/target`, pliki tymczasowe, lokalne sekrety/tokeny oraz `config.json` i `state.json` z danymi testowymi).
- **Po każdym ukończonym etapie wykonaj lokalny `git commit`** obejmujący zmiany z etapu oraz zaktualizowany `DEVLOG.md`.
- Stosuj czytelne komunikaty commitów (np. `feat(etap-1): szkielet aplikacji, custom titlebar i obsluga tray`).
- Nie wykonuj `git push` bez wyraźnego polecenia użytkownika.

## 6. Standardy kodu i bezpieczeństwo
- Nie wpisuj na stałe tekstów widocznych dla użytkownika. Wszystkie komunikaty aplikacji, także błędy, tooltipy, zasobnik i powiadomienia, przechodzą przez i18n. Nazwa „RepoWarden” i oryginalne dane zewnętrzne nie są tłumaczone.
- Dostarczaj kompletne, spójne pliki bez pomijania fragmentów kodu placeholderami.
- Nie zapisuj ani nie loguj tokenów GitHuba w jawnej formie: w kodzie, logach aplikacji, plikach konfiguracyjnych, `DEVLOG.md` ani komunikatach commitów.
- Dbaj o niską złożoność komponentów UI i spójny ciemny styl zgodny z `PLAN.md`.
- GitHub REST API: wyłącznie `GET`/`HEAD`. Odczytowy transport Git przez HTTPS może używać `POST` wyłącznie do `git-upload-pack`. `git push` jest zabroniony.

## 7. Testowanie i operacje na dysku
- Testuj na repozytoriach z `repos.example.json` i na katalogach tymczasowych lub testowych wewnątrz projektu.
- Nie wykonuj operacji klonowania, aktualizacji ani usuwania na katalogach spoza folderu projektu bez zgody użytkownika.
- Nie uruchamiaj destrukcyjnych komend (np. rekurencyjne usuwanie, `git reset --hard`, `git clean`) poza folderem projektu.
- Używaj składni odpowiedniej dla Windows 11 (PowerShell/cmd), nie zakładaj powłoki Linux.