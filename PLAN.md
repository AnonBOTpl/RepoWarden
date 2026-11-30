# RepoWarden — Plan projektu

## 1. Czym jest RepoWarden (kontekst dla agenta)

**RepoWarden** to lekka, natywna aplikacja desktopowa na Windows 11. Jej **główną i domyślną funkcją jest klonowanie wybranych repozytoriów GitHuba na dysk i automatyczne utrzymywanie ich lokalnych kopii w aktualnym stanie**, z obsługą jednej, wielu wybranych lub wszystkich gałęzi każdego repozytorium. Przy okazji aplikacja wykrywa nowe commity, zmiany gałęzi i zmiany w Pull Requestach oraz informuje o nich powiadomieniami.

Aplikacja **nie zastępuje GitHuba ani klienta Git**. To mały, niezależny „strażnik”, który działa w tle (zasobnik systemowy) i niczego nie modyfikuje poza własnymi plikami oraz, w sposób w pełni bezpieczny, lokalnymi kopiami repozytoriów.

Docelowe użycie:
- projekty własne użytkownika,
- **duża liczba cudzych repozytoriów** (dziesiątki do setek). To główne wymaganie architektoniczne: aplikacja musi być oszczędna dla limitów API GitHuba, dysku i procesora (m.in. klony bez blobów, wykrywanie zmian przez git zamiast API).

Aplikacja nigdy nie wykonuje akcji zapisujących na GitHubie (brak star, watch, komentarzy, push). Tylko odczyt. Nie generuje powiadomień po stronie właściciela repozytorium.

## 2. Kluczowe zasady projektowe (obowiązują w całym projekcie)

1. **Klonowanie na dysk jest trybem głównym i domyślnym.** Każde nowo dodane repozytorium domyślnie jest klonowane na dysk i aktualizowane lokalnie. Tryb `watch` (bez kopii na dysku) jest tylko opcją dodatkową, dostępną jako przełącznik w formularzu repozytorium, i nigdy nie jest wybrany domyślnie.
2. **Git przed API.** Zmiany gałęzi i commitów wykrywaj przez `git ls-remote` / `git fetch` (nie zużywa limitu REST API, obejmuje wszystkie gałęzie jednym wywołaniem). GitHub REST API służy tylko do Pull Requestów oraz (tylko w opcjonalnym trybie `watch`) do `compare`.
3. **Bezpieczna aktualizacja lokalna.** Domyślnie `ff-safe`: aplikacja przesuwa lokalne gałęzie tylko wtedy, gdy jest to czysty fast-forward i nie narusza pracy użytkownika. Nie dotyka zmian w katalogu roboczym, nie tworzy lokalnych gałęzi, nie przełącza gałęzi, nie robi `reset`/`clean`/`stash`/`pull`. Alternatywa: `fetch-only` (tylko pobieranie). Szczegóły w `SPEC.md` §5.
4. **Pierwsza synchronizacja repozytorium to baseline.** Zapisuje stan bez generowania powiadomień.
5. **Powiadamiaj o zdarzeniach, nie o szumie.** Domyślnie PR generuje powiadomienie tylko przy realnej zmianie statusu (nowy, gotowy do review, merged, closed, reopened). Zmiany commitów w otwartym PR można włączyć osobno. Komentarze nie generują zdarzeń.
6. **Powiadomienia są zbiorcze.** Zdarzenia z jednego cyklu trafiają do jednego powiadomienia. Pełna lista zdarzeń zawsze trafia do logu.
7. **Harmonogram z priorytetami.** Częściej sprawdzane są ważne repozytoria, rzadziej pozostałe. Z limitem równoległości, jitterem i backoffem przy błędach.
8. **Tokeny nigdy nie trafiają do plików konfiguracyjnych ani logów.**

## 3. Stack technologiczny

- **Desktop:** Tauri 2 (backend Rust w `src-tauri`).
- **Frontend:** Vue 3 (Composition API, TypeScript).
- **Ikony UI:** `lucide-vue-next`. **Animacje:** `@vueuse/motion` + `<Transition>` + lekkie przejścia CSS.
- **UI:** własne, minimalistyczne komponenty (bez ciężkich bibliotek UI).
- **Rust:** `reqwest` (json, rustls-tls), `tokio`, `serde`/`serde_json`, `uuid`, `chrono`, `keyring` (poświadczenia w Windows Credential Manager), `tauri-plugin-notification`, `tauri-plugin-dialog`, `tauri-plugin-single-instance`, `tauri-plugin-autostart`.
- **Git:** systemowy plik wykonywalny `git` uruchamiany jako proces (bez bibliotek typu libgit2).
- Szczegóły techniczne: `SPEC.md`.

## 4. Zasoby projektu

Ikony (m.in. `32x32.png`, `64x64.png`, `128x128.png`, `128x128@2x.png`, `icon.ico`, `icon.icns`, `icon.png`, kafelki `Square*Logo.png`) leżą w `src-tauri/icons` i są podpięte pod Tauri 2 (`tauri.conf.json`, `bundle.icon`). Ten sam zestaw służy jako ikona okna (`src/components/TitleBar.vue` importuje `32x32.png`) oraz zasobnika (`app.default_window_icon()`); nie utrzymujemy drugiej kopii w katalogu głównym.

Plik `repos.example.json` zawiera przykładową konfigurację zgodną z `SPEC.md` (repozytoria testowe: `xcl-dev/xcl`, `Marvisak/VIctory`, `fxceless/victory-fork`, wszystkie w domyślnym trybie klonowania).

## 5. Wygląd i UX

- **Motyw:** ciemny, „miękki nowoczesny desktop” (grafity/czernie, karty odróżnione od tła, bez sztucznych gradientów). Etykiety priorytetów i stanów łączą kolor z tekstem.
- **Gęstość informacji:** niska. Spokojny układ, niewiele elementów na widoku, duże odstępy.
- **Rozmiar okna:** domyślnie 1320 × 980 pikseli logicznych, z ograniczeniem do obszaru roboczego ekranu. Formularz dodawania mieści się bez przewijania w domyślnym oknie. Przy mniejszym oknie lub dodatkowych polach przewijanie pozostaje dostępne bez poziomego przepełnienia. Dziennik zajmuje pełną wysokość panelu dopiero po rozwinięciu. Powiadomienia o zdarzeniach są systemowe (Windows), a szczegóły trafiają do dziennika; w oknie nie ma toastów.
- **Własny pasek tytułu:** przyciski minimalizuj / maksymalizuj / zamknij, wskaźnik statusu (`idle`, `syncing`, `error`, `offline`, `rate_limited`), przycisk ustawień.
- **Animacje:** krótkie przejścia widoków, paneli i menu, subtelny puls tylko przy synchronizacji, zmiana koloru przy najechaniu. Bez opóźniania akcji. Przy `prefers-reduced-motion: reduce` pozostają statyczne sygnały stanu.
- **Lista repozytoriów:** przy dużej liczbie (setki) musi być wydajna: wyszukiwanie/filtr po nazwie, sortowanie (ostatnia aktywność, nazwa, priorytet), wirtualizacja lub paginacja listy. Pokazuje ostatni commit (temat i datę), datę ostatniego sprawdzenia oraz planowany termin kolejnego lub powód wstrzymania. W wierszu widoczna jest tylko akcja synchronizacji; edycja, włączanie i usuwanie są w menu.

## 6. Zachowanie okna, tray i powiadomień

- Przycisk `X` pokazuje modal: **Zminimalizuj do tray** / **Zamknij całkowicie** + opcja „Zapamiętaj mój wybór”.
- Aplikacja startuje z Windowsem (opcja w ustawieniach) i może działać tylko jedna jej instancja.
- Powiadomienia (zbiorcze, patrz `SPEC.md` §3): wyłącznie **powiadomienie systemowe Windows**, niezależnie od widoczności okna; bez toastów w aplikacji. Szczegóły zdarzeń trafiają do dziennika.
- Typy zdarzeń: nowe commity, force-push, nowa/usunięta gałąź (domyślnie wyłączone w powiadomieniach), PR: nowy / gotowy do review / merged / closed / reopened. Użytkownik może per repozytorium wyciszyć repozytorium lub wyłączyć wybrane typy.

## 7. Uwierzytelnianie

- **Priorytet 1:** token z `gh auth token` (jeśli `gh` zainstalowany i zalogowany).
- **Priorytet 2:** ręczny Personal Access Token, przechowywany w Windows Credential Manager (nie w pliku konfiguracyjnym).
- **Bez tokena:** działa klonowanie i śledzenie commitów/gałęzi przez git dla publicznych repozytoriów. Śledzenie PR jest wyłączone (UI pokazuje ostrzeżenie), bo limit bez tokena to 60 zapytań/h.
- Ustawienia mają sekcję statusu: poprawność tokena, nazwa konta, pozostały limit API, wykryta wersja `git`.
- Uwaga: autoryzacja operacji `git` (prywatne repozytoria) jest osobna od tokena API i opiera się na skonfigurowanym w systemie credential managerze gita.

## 8. Zarządzanie repozytoriami

- **Dodawanie:** URL (`https://github.com/owner/repo`) lub `owner/repo` + wybór folderu na dysku. Przy nowym klonie wybór folderu nadrzędnego proponuje podfolder o nazwie repozytorium. Można też wskazać dokładny folder, np. do podpięcia istniejącego klonu. Opcjonalny folder bazowy w ustawieniach automatycznie proponuje ścieżkę tylko dla nowych klonów. W wersji 1 obsługiwany jest tylko `github.com`.
- **Tryb pracy repozytorium (`mode`):**
  - **`clone` (domyślny, główna funkcja):** lokalna kopia na dysku. Klon, jeśli folder nie istnieje lub jest pusty; podpięcie istniejącego repozytorium po weryfikacji `origin`. Opcja `partialClone` (klon bez blobów, oszczędza dysk przy dużej liczbie repozytoriów).
  - `watch` (opcjonalny, zaawansowany): bez lokalnej kopii, tylko wykrywanie zmian i powiadomienia. Dostępny na górze formularza repozytorium jako przełącznik trybu; formularz zawsze startuje z `clone`.
- **Gałęzie:** jedna, wiele wybranych lub „wszystkie”. „Wszystkie” oznacza śledzenie i pobieranie wszystkich gałęzi zdalnych (dostępnych lokalnie jako `origin/*`) i **nigdy** nie tworzy automatycznie lokalnych gałęzi ani ich nie przełącza.
- **Aktualizacja lokalna (`updateMode`):** `ff-safe` (domyślnie) lub `fetch-only`.
- **Priorytet** (`high` / `normal` / `low`), wyciszenie, filtry powiadomień, opcja `trackPullRequests`.
- **Usuwanie:** z obserwowania; usunięcie plików z dysku tylko dla katalogów sklonowanych przez aplikację (`managedByApp`), z potwierdzeniem.

## Języki aplikacji

- Polski i angielski korzystają ze wspólnych katalogów Vue i Rust. Nowy język wymaga jednego pliku z kodem i nazwą własną, bez ręcznego utrzymywania listy.
- Ustawienia oferują wybór jawny lub automatyczny według języka systemu. Brak obsługi języka systemu albo brak tłumaczenia oznacza fallback do angielskiego. Zmiana działa na żywo także w zasobniku i tooltipach.
- Tłumacz kody przy wyświetlaniu, również w historii. Formatuj liczby, daty i formy mnogie w wybranym języku. Nie tłumacz nazwy RepoWarden ani danych zewnętrznych.

## 9. Etapy wdrożenia

Po każdym etapie: wpis w `DEVLOG.md` i lokalny commit (zgodnie z `AGENTS.md`). Nie przechodź do następnego etapu bez ukończenia kryteriów bieżącego.

### Etap 1: Szkielet aplikacji, ikony, okno i tray
- Inicjalizacja Tauri 2 + Vue 3 + TypeScript, instalacja `lucide-vue-next` i `@vueuse/motion`.
- Rejestracja wtyczek: notification, dialog, single-instance, autostart.
- Ikony z `src-tauri/icons` (okno i tray). Ciemny motyw bazowy, własny pasek tytułu.
- Zasobnik systemowy i modal zamykania okna (tray vs wyjście, zapamiętanie wyboru).
- Warstwa trwałości: odczyt/zapis `config.json` (zapis atomowy, obsługa uszkodzonego pliku; patrz `SPEC.md` §7).
- **Kryteria ukończenia:** apka startuje, ma własny pasek tytułu, ikonę w tray, działa modal zamykania, druga instancja się nie uruchamia, konfiguracja zapisuje się i odczytuje.

### Etap 2: Ustawienia i autoryzacja GitHub
- Widok ustawień: interwały dla priorytetów, limit równoległości, zachowanie przy zamykaniu, autostart, token.
- Pobieranie tokena z `gh` CLI z fallbackiem na ręczny token w Windows Credential Manager.
- Wykrywanie `git` (wersja) i weryfikacja połączenia z GitHubem (konto, limit API). Wskaźnik statusu na pasku tytułu.
- **Kryteria ukończenia:** przycisk testu połączenia pokazuje konto i limit; brak `git` lub tokena jest komunikowany czytelnie; token nie występuje w żadnym pliku ani logu.

### Etap 2.5: Wielojęzyczność (i18n)
- Przenieś wszystkie teksty Etapów 1–2 do wspólnych katalogów dla Vue i Rust, także błędy, walidację, tooltipy, zasobnik i powiadomienia.
- Dodaj wybór języka w Ustawieniach i zapis w konfiguracji. Formatuj daty, liczby i liczby mnogie według wybranego języka. Przechowuj kody i parametry, nie tłumaczenia.
- **Kryteria ukończenia:** wszystkie teksty Etapów 1–2 działają po polsku i angielsku, w tym zasobnik i powiadomienia; język zmienia się bez restartu, a tryb automatyczny wybiera język systemu; tymczasowy trzeci język pojawia się na liście po dodaniu katalogu i co najwyżej jednej linii rejestracji, po czym zostaje usunięty; test spójności wykrywa celowy brak klucza i sprawdza nadmiarowe klucze oraz parametry; istnieje instrukcja dodawania języka.

### Etap 3: Dodawanie i edycja repozytoriów (klonowanie)
- Formularz dodawania/edycji: URL lub `owner/repo`, wybór folderu (dialog), wybór gałęzi (lista z `ls-remote`: jedna / wiele / wszystkie), `updateMode`, `partialClone`, priorytet, filtry powiadomień. Tryb domyślny to `clone`; opcja `watch` jako przełącznik na górze formularza.
- Walidacja ścieżki (pusty / istniejące repo z pasującym `origin` / inne repo / niepusty folder bez `.git`), klonowanie w tle z możliwością anulowania.
- Lista repozytoriów (filtr, sortowanie, wydajna przy setkach pozycji), edycja, włączanie/wyłączanie, usuwanie.
- **Kryteria ukończenia:** można dodać repozytoria z `repos.example.json` (klonowane na dysk, w tym jedno z wszystkimi gałęziami), lista działa płynnie, usuwanie nie kasuje cudzych katalogów, `watch` jest dostępny jako przełącznik trybu i nie jest domyślny; wszystkie teksty widoczne dla użytkownika przechodzą przez i18n.

### Etap 4a: Silnik git: aktualizacja lokalna, stan i baseline
- Cykl dla trybu `clone`: wykrywanie zmian przez `git ls-remote --heads`, pobieranie przez `git fetch`, aktualizacja lokalna wg `updateMode` (`ff-safe` / `fetch-only`), obsługa jednej / wielu / wszystkich gałęzi.
- Wyliczanie zdarzeń: nowe commity, force-push, nowa/usunięta gałąź.
- `state.json`, baseline przy pierwszej synchronizacji, mapowanie błędów gita na czytelne kody.
- Komenda `sync_now`; wyniki widoczne w logu (jeszcze bez powiadomień).
- **Kryteria ukończenia:** po zewnętrznym pushu `sync_now` pobiera zmiany i (w `ff-safe`) bezpiecznie przesuwa lokalne gałęzie; force-push jest odróżniony; repozytorium z lokalnymi zmianami lub trwającym merge/rebase nie zostaje naruszone; w trybie „wszystkie gałęzie” pobierane są wszystkie `origin/*` bez tworzenia lokalnych gałęzi; pierwsza synchronizacja nie generuje zdarzeń; wszystkie teksty widoczne dla użytkownika przechodzą przez i18n.

### Etap 4b: Pull Requesty, API i harmonogram
- Śledzenie PR przez REST z ETag i paginacją; wykrywanie przejść statusów (bez szumu od komentarzy).
- Obsługa limitów API (nagłówki, `retry-after`, limity wtórne), status `rate_limited`.
- Harmonogram: tick, priorytety, jitter, limit równoległości, backoff przy błędach, wykrywanie braku sieci (`offline`).
- Opcjonalny tryb `watch`: wykrywanie zmian bez lokalnej kopii, szczegóły przez `compare` API.
- **Kryteria ukończenia:** 100 repozytoriów testowych nie przekracza limitów; odpowiedzi 304 nie generują zdarzeń; po utracie sieci aplikacja przechodzi w `offline` i wznawia pracę sama; repozytorium w trybie `watch` działa bez tworzenia czegokolwiek na dysku; wszystkie teksty widoczne dla użytkownika przechodzą przez i18n.

### Etap 4c: Zdarzenia, powiadomienia i widok szczegółów
- `EventBatcher` (powiadomienia zbiorcze), in-app toast i powiadomienia systemowe, filtry per repozytorium i wyciszanie.
- Trwały log zdarzeń (`events.json`).
- Widok szczegółów repozytorium: ostatnie commity, lista PR (`open`, `draft`, `merged`, `closed`), log zdarzeń.
- **Kryteria ukończenia:** 20 zmian w jednym cyklu daje jedno powiadomienie; wyciszone repozytorium nie powiadamia, ale loguje; widok szczegółów pokazuje poprawne dane; wszystkie teksty widoczne dla użytkownika przechodzą przez i18n.

### Etap 5: Szlify, animacje, odporność
- Animacje i mikrointerakcje, weryfikacja odstępów i niskiej gęstości informacji.
- Obsługa błędów sieci, uprawnień, usuniętych/przeniesionych repozytoriów i limitów API z czytelnymi komunikatami.
- Przegląd bezpieczeństwa (tokeny w logach, walidacja wejścia, usuwanie plików).
- **Kryteria ukończenia:** weryfikacja wyglądu oraz obsługi błędów i bezpieczeństwa; wszystkie teksty widoczne dla użytkownika przechodzą przez i18n.

### Etap 6 (opcjonalny, tylko po wyraźnym poleceniu użytkownika)
- Śledzenie nowych wydań (releases) i tagów.
- Grupowanie zapytań PR przez GraphQL.
- Import/eksport konfiguracji.