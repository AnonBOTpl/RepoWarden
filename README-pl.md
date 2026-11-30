# RepoWarden

Mała, natywna aplikacja na Windows, która klonuje repozytoria GitHub na dysk i utrzymuje lokalne kopie w aktualnym stanie, informując o nowych commitach, zmianach gałęzi i aktualizacjach pull requestów.

English: [README.md](README.md)

RepoWarden nie jest klientem Git ani klientem GitHuba. To działający w tle „strażnik” obserwowanych repozytoriów: siedzi w zasobniku systemowym, bezpiecznie odświeża lokalne klony i wyłącznie odczytuje dane z GitHuba.

## Funkcje

- **Klonowanie i aktualizacja** — repozytoria są klonowane na dysk (opcjonalnie jako klon częściowy, bez zawartości plików) i odświeżane według harmonogramu.
- **Bezpieczne aktualizacje lokalne** — domyślny tryb `ff-safe` przesuwa lokalną gałąź tylko przy czystym fast-forward. Aplikacja nigdy nie uruchamia `reset`, `clean`, `stash` ani `pull`, nie tworzy lokalnych gałęzi i ich nie przełącza.
- **Wykrywanie tylko do odczytu** — zmiany gałęzi i commitów są wykrywane przez `git ls-remote` / `git fetch`, więc REST API GitHuba służy wyłącznie do pull requestów. Żadnych gwiazdek, komentarzy ani pushy.
- **Śledzenie pull requestów** — przejścia statusów (otwarty, gotowy do przeglądu, scalony, zamknięty, ponownie otwarty) z opcjonalnymi powiadomieniami o zmianach commitów; komentarze są pomijane.
- **Harmonogram z priorytetami** — repozytoria o wysokim, zwykłym i niskim priorytecie mają różne interwały, z limitem równoległości, jitterem i backoffem przy błędach.
- **Zbiorcze powiadomienia Windows** — jedno powiadomienie systemowe na cykl synchronizacji; pełna historia zostaje w dzienniku synchronizacji i historii zdarzeń.
- **Zasobnik systemowy** — zamknięcie okna może ukryć aplikację w zasobniku, a aplikacja może startować razem z Windowsem.
- **Szczegóły repozytorium** — ostatnie commity, pull requesty z filtrem statusu i historia zdarzeń, z bezpośrednimi linkami do GitHuba.
- **Dwa języki** — polski i angielski, przełączane na żywo, z automatycznym wykrywaniem języka systemu.

## Wymagania

- Windows 11 (Windows 10 z WebView2 również powinien działać).
- [Git for Windows](https://git-scm.com/download/win) dostępny w `PATH` — RepoWarden uruchamia systemowy program `git` i nie dołącza własnej implementacji Gita.
- Opcjonalnie: [GitHub CLI](https://cli.github.com/) (`gh`) zalogowany, żeby aplikacja mogła sama odczytać token.

Budowanie ze źródeł wymaga dodatkowo Node.js i Rusta — patrz [Budowanie ze źródeł](#budowanie-ze-źródeł).

## Instalacja

Uruchom instalator NSIS:

```
src-tauri/target/release/bundle/nsis/RepoWarden_0.1.0_x64-setup.exe
```

Instalator nie jest podpisany certyfikatem, więc Windows SmartScreen może poprosić o potwierdzenie przy pierwszym uruchomieniu. W tym buildzie powstaje wyłącznie pakiet NSIS — bez MSI.

Po pierwszym starcie dodaj repozytorium przez adres GitHub lub zapis `owner/repo`, wybierz folder lokalny i gałęzie do śledzenia. W tym samym formularzu ustawisz priorytet, tryb aktualizacji lokalnej i filtry powiadomień dla repozytorium.

## Pierwsze uruchomienie

1. Uruchom RepoWarden. Okno pojawia się po przygotowaniu backendu; później zamknięcie okna chowa aplikację w zasobniku (zależnie od wybranego zachowania).
2. Kliknij **Dodaj repozytorium** i wklej `https://github.com/właściciel/repo` albo samo `właściciel/repo`.
3. Wybierz tryb na górze formularza: **Klonuj na dysk** (domyślnie) lub **Tylko obserwuj** — drugi nie zapisuje plików.
4. Wskaż folder lokalny. Przy folderze nadrzędnym klon trafia do podfolderu o nazwie repozytorium; przy dokładnym folderze istniejący klon jest akceptowany tylko wtedy, gdy jego `origin` pasuje do adresu.
5. Wybierz gałęzie (wszystkie lub listę) oraz opcjonalnie priorytet, tryb aktualizacji lokalnej, klon częściowy i filtry powiadomień.
6. Zapisz. Nowy klon powstaje w tle i można go anulować z okna; istniejący klon jest podpinany po walidacji.
7. Pierwsza udana synchronizacja zapisuje tylko stan początkowy — nie wysyła powiadomień o commitach, które już były.

Gdy repozytorium wymaga uwagi, wiersz pokazuje ostatni commit, czas ostatniego i następnego sprawdzenia oraz powód ostatniego błędu. Pełna historia zostaje w dzienniku synchronizacji na dole.

## Jak to działa

1. Zmiany są wykrywane na podstawie zdalnych referencji Git — jedno wywołanie `ls-remote` obejmuje wszystkie gałęzie.
2. W trybie `clone` lokalny klon jest pobierany, a w trybie `ff-safe` przesuwany tylko wtedy, gdy fast-forward nie narusza Twojej pracy.
3. Stan pull requestów jest odczytywany przez REST API GitHuba z ETagami i paginacją.
4. Zdarzenia z jednego cyklu trafiają do jednego powiadomienia; szczegóły lądują w dzienniku.
5. Pierwsza udana synchronizacja repozytorium zapisuje tylko stan początkowy i nie powiadamia.

### Tryby repozytorium

| Tryb | Znaczenie |
|---|---|
| `clone` (domyślny) | Lokalna kopia na dysku, odświeżana w tle. |
| `watch` (zaawansowany) | Bez lokalnej kopii — tylko wykrywanie zmian i powiadomienia. |

Tryb `watch` jest dostępny w formularzu repozytorium i nigdy nie jest domyślny. Gałęzie zdalne są śledzone jako `origin/*`; RepoWarden nigdy nie tworzy ani nie przełącza lokalnych gałęzi.

## Harmonogram

- Każdy priorytet (wysoki, zwykły, niski) ma własny interwał ustawiany w **Ustawieniach** w minutach (minimum jedna minuta).
- Jednocześnie sprawdzanych jest od 1 do 6 repozytoriów, zależnie od limitu równoległości.
- Błędy powodują backoff, a powtarzające się błędy sieci przełączają globalny status na `offline`; aplikacja sama sprawdza połączenie i wznawia pracę.
- Po osiągnięciu limitu API GitHub pasek tytułu pokazuje `rate_limited` z czasem odnowienia, a sprawdzanie PR wznawia się później.
- Powiadomienia z jednego cyklu są łączone w jedno powiadomienie systemowe; okno zbierania (0–600 s) decyduje, jak długo zbierane są zdarzenia. Pełna lista zawsze trafia do dziennika i historii zdarzeń.
- Ręczna synchronizacja ignoruje harmonogram i wstrzymanie repozytorium, ale respektuje limit równoległości.

## Uwierzytelnianie GitHub

Aplikacja próbuje dwóch źródeł tokena, w tej kolejności:

1. `gh auth token`, gdy GitHub CLI jest zainstalowany i zalogowany.
2. Ręczny Personal Access Token przechowywany w **Menedżerze poświadczeń Windows**.

Tokeny nigdy nie trafiają do `config.json`, `state.json`, logów ani powiadomień. Bez tokena klonowanie i śledzenie commitów/gałęzi nadal działa dla publicznych repozytoriów przez Git; śledzenie pull requestów jest wstrzymane, bo limit API bez tokena to 60 zapytań na godzinę.

Uwierzytelnianie Gita dla prywatnych repozytoriów jest osobne od tokena API i korzysta z konfiguracji poświadczeń Git w systemie.

## Dane lokalne

Wszystko, co RepoWarden zapisuje, znajduje się w katalogu konfiguracji aplikacji:

```
%APPDATA%\com.repowarden.app\
```

- `config.json` — repozytoria, harmonogram i ustawienia interfejsu,
- `state.json` — stan synchronizacji każdego repozytorium (ostatni commit, gałęzie, backoff, baseline),
- `events.json` — historia zdarzeń,
- `config.json.corrupt-*` / `state.json.corrupt-*` — zachowane kopie uszkodzonych plików.

Pliki ustawień i stanu są zapisywane atomowo, a uszkodzony plik jest odkładany, nie nadpisywany. Lokalne klony leżą tam, gdzie je wskazałeś.

## Prywatność i bezpieczeństwo

- RepoWarden nigdy nie zapisuje niczego na GitHubie: wywołania REST to `GET`/`HEAD`, a transport Git jest tylko do odczytu (bez `push`).
- Tokeny są czytane z `gh` albo przechowywane w **Menedżerze poświadczeń Windows**; nie pojawiają się w `config.json`, `state.json`, logach, komunikatach błędów ani powiadomieniach.
- Lokalne klony są aktualizowane wyłącznie czystym fast-forwardem (`ff-safe`) albo pobieraniem (`fetch-only`). Katalogi z niezapisanymi zmianami, trwającymi operacjami i rozbieżną historią są pomijane, a nie modyfikowane.
- Usunięcie repozytorium kasuje pliki tylko dla klonów utworzonych przez aplikację i tylko po potwierdzeniu.
- Linki zewnętrzne są walidowane w Rustcie i ograniczone do `https://github.com`.

## Rozwiązywanie problemów

| Objaw | Co zrobić |
|---|---|
| „Nie znaleziono programu Git” | Zainstaluj Git for Windows, upewnij się, że `git` jest w `PATH`, i uruchom RepoWarden ponownie. |
| „Śledzenie PR wstrzymane: brak tokena GitHub” | Zaloguj się przez `gh` albo wklej Personal Access Token w Ustawieniach. Śledzenie gałęzi działa bez tokena. |
| „Folder nie jest pusty i nie zawiera pasującego repozytorium Git” | Wybierz pusty folder albo wskaż istniejący klon, którego `origin` pasuje do repozytorium. |
| „Repozytorium jest niedostępne lub zostało usunięte” | Sprawdź adres i uprawnienia, a potem uruchom ręczną synchronizację. |
| Status `offline` | Aplikacja sprawdza połączenie co 30 sekund i wznawia pracę sama. |
| Status `rate_limited` | Poczekaj do czasu odnowienia limitu z podpowiedzi; sprawdzanie PR wznawia się później. |
| SmartScreen blokuje instalator | Build nie jest podpisany: wybierz **Więcej informacji → Uruchom mimo to** albo zbuduj aplikację samodzielnie. |
| Okno znika po zamknięciu | Zostało ukryte w zasobniku. Użyj menu zasobnika, żeby je otworzyć lub zakończyć aplikację; zachowanie zmienisz w Ustawieniach. |
| Drugie uruchomienie nic nie robi | Działa tylko jedna instancja; istniejące okno jest wysuwane na wierzch. |

## Budowanie ze źródeł

Wymagania: Node.js `^20.19` lub `>=22.12` (wymóg Vite 7), Rust stable z toolchainem MSVC oraz Git for Windows.

Układ projektu:

```
src/               frontend Vue 3 (komponenty, i18n, motyw)
src-tauri/src/     backend Rusta: komendy Tauri, synchronizacja, harmonogram, GitHub
src-tauri/icons/   ikony wspólne dla paska tytułu, zasobnika i instalatora
locales/           katalogi tłumaczeń pl.json i en.json
docs/              dodatkowa dokumentacja (dodawanie języka)
PLAN.md SPEC.md DEVLOG.md AGENTS.md
```

```bash
npm ci
npm run tauri -- build --bundles nsis
```

Instalator pojawi się w `src-tauri/target/release/bundle/nsis/`. Użyj `npm run tauri -- build`, jeśli chcesz też pakiet MSI.

Przydatne komendy:

| Komenda | Cel |
|---|---|
| `npm run dev` | Serwer deweloperski Vite dla samego frontendu. |
| `npm run tauri -- dev` | Cała aplikacja w trybie deweloperskim. |
| `npm run build` | Test katalogów tłumaczeń, sprawdzenie typów (`vue-tsc`) i produkcyjny build frontendu. |
| `npm run typecheck` | Samo sprawdzenie typów TypeScript/Vue. |
| `npm run test:i18n` | Weryfikuje, że oba katalogi tłumaczeń mają te same klucze i parametry. |
| `cd src-tauri && cargo test` | Testy jednostkowe Rusta. |
| `cd src-tauri && cargo clippy --all-targets -- -D warnings` | Linty Rusta, ostrzeżenia traktowane jak błędy. |

## Dokumentacja projektu

- [`PLAN.md`](PLAN.md) — wymagania produktu, zasady projektowe i etapy wdrożenia.
- [`SPEC.md`](SPEC.md) — kontrakty techniczne: komendy, zdarzenia, formaty plików, algorytm synchronizacji, harmonogram.
- [`DEVLOG.md`](DEVLOG.md) — chronologiczny dziennik decyzji i poprawek.
- [`AGENTS.md`](AGENTS.md) — zasady pracy dla kontrybutorów i agentów kodujących.

## Ograniczenia

- Tylko Windows; interfejs i instalator są przygotowane pod Windows 11.
- W tej wersji obsługiwany jest wyłącznie `github.com`.
- Aplikacja nigdy nie zapisuje niczego na GitHubie: wywołania REST to `GET`/`HEAD`, a transport Git jest tylko do odczytu.
- Śledzenie wydań i tagów, grupowanie GraphQL oraz import/eksport konfiguracji nie są zaimplementowane (opcjonalny etap 6 w `PLAN.md`).
- Instalator nie jest podpisany, więc SmartScreen może ostrzec przy pierwszym uruchomieniu.
