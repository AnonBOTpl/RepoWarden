# RepoWarden — Specyfikacja techniczna (`SPEC.md`)

Dokument precyzuje kontrakty danych, komendy Tauri v2, zdarzenia i reguły działania backendu (Rust) oraz frontendu (Vue 3). Jest uzupełnieniem `PLAN.md` (wymagania i etapy) i `AGENTS.md` (zasady pracy). W razie sprzeczności z `PLAN.md` zapytaj użytkownika.

**Główna i domyślna funkcja aplikacji: klonowanie repozytoriów na dysk (`mode: "clone"`) i ich lokalna aktualizacja. Tryb `watch` (bez kopii na dysku) jest wyłącznie opcją dodatkową, opisaną w §5.6.**

---

## 1. Architektura Tauri v2

### 1.1. Zależności (`src-tauri/Cargo.toml`)
- `tauri` v2 z funkcją `tray-icon`.
- `tauri-plugin-notification`, `tauri-plugin-dialog`, `tauri-plugin-single-instance`, `tauri-plugin-autostart` (+ odpowiedniki `@tauri-apps/plugin-*` po stronie JS tam, gdzie potrzebne).
- `reqwest` (`json`, `rustls-tls`), `tokio` (`sync`, `time`, `process`, `fs`, `rt-multi-thread`), `serde`, `serde_json`, `uuid`, `chrono`, `keyring`.

### 1.2. Uprawnienia (`src-tauri/capabilities/default.json`)
- `core:window:default`, `core:window:allow-minimize`, `core:window:allow-toggle-maximize`, `core:window:allow-close`, `core:window:allow-hide`, `core:window:allow-show`, `core:window:allow-set-focus`, `core:window:allow-start-dragging` (własny pasek tytułu, `decorations: false`).
- `notification:default`, `dialog:default`, uprawnienia autostartu zgodnie z dokumentacją wtyczki.

### 1.3. Ikony
Ikony leżą w `src-tauri/icons` i są skonfigurowane w `bundle.icon` (`32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.icns`, `icon.ico`). Tray (`TrayIconBuilder`) używa `app.default_window_icon()`, a pasek tytułu importuje `src-tauri/icons/32x32.png`; repo nie utrzymuje drugiej kopii ikon.

---

## 2. Okno i tray

- Nasłuchuj `tauri::WindowEvent::CloseRequested`.
- `closeBehavior == "ask"`: `api.prevent_close()` + emit `app://close-requested` (modal: **Zminimalizuj do tray** / **Zamknij całkowicie** / checkbox „Zapamiętaj mój wybór”, zapisuje `"tray"` lub `"exit"`).
- `closeBehavior == "tray"`: `prevent_close()` + `window.hide()`.
- Lewy klik na ikonę tray lub „Otwórz RepoWarden” w menu tray: `window.show()` + `window.set_focus()`. Menu tray: „Otwórz RepoWarden”, „Synchronizuj teraz”, „Zakończ”.
- Single-instance: druga instancja pokazuje okno pierwszej i kończy się.

---

## 3. Zdarzenia i powiadomienia

### 3.1. Model zdarzenia (`RepoEvent`)
```json
{
  "id": "uuid",
  "repoId": "uuid",
  "repoName": "owner/repo",
  "kind": "commits_pushed",
  "branch": "main",
  "prNumber": null,
  "title": null,
  "count": 3,
  "oldSha": "a1b2c3d",
  "newSha": "d4e5f6a",
  "commitsPreview": [{ "sha": "d4e5f6a", "subject": "Fix crash", "author": "Jan", "at": "2026-11-24T21:58:00Z" }],
  "url": "https://github.com/owner/repo/compare/a1b2c3d...d4e5f6a",
  "at": "2026-11-24T22:00:00Z"
}
```
Dozwolone `kind`: `commits_pushed`, `force_pushed`, `branch_created`, `branch_deleted`, `pr_opened`, `pr_ready` (draft → open), `pr_merged`, `pr_closed`, `pr_reopened`, `pr_pushed` (nowe commity w PR, domyślnie wyłączone), `repo_unavailable`. `commitsPreview` ma maks. 5 wpisów; `at` jest opcjonalną datą commita.

### 3.2. Baseline
Gdy `state.repos[id].baselineDone == false`, pierwszy udany odczyt Git zapisuje `remoteHeads` i ustawia `baselineDone = true` bez zdarzeń. Pull Requesty mają osobny `pullsBaselineDone`: brak tokena, blokada API lub błąd REST nie cofają udanego cyklu Git i nie kończą baseline PR. Pierwszy udany odczyt PR zapisuje `knownPrs`, kursor i ETag bez zdarzeń.

### 3.3. Filtrowanie
Per repozytorium: `muted` (brak powiadomień, zdarzenia nadal trafiają do logu) oraz `notify` (`commits`, `pullRequests`, `forcePush`, `branches`, `prPushed`). `prPushed` pozwala wykrywać i zgłaszać zmiany SHA w otwartych PR niezależnie od powiadomień o zmianach statusu. Brak pola oznacza `false`. Pozostałe zdarzenia odfiltrowane trafiają tylko do logu. Przed wysłaniem powiadomienia sprawdź bieżącą konfigurację, aby uwzględnić wyciszenie, zmianę filtrów i usunięcie repozytorium w czasie buforowania.

### 3.4. EventBatcher (powiadomienia zbiorcze)
- Backend zbiera zdarzenia w buforze. Flush następuje po `notifications.batchWindowSeconds` (domyślnie 20 s) ciszy lub najpóźniej po 60 s od pierwszego zdarzenia w buforze.
- Flush wysyła jedno powiadomienie systemowe (`app.notification().builder()`) z **tablicą** zdarzeń dopuszczonych do powiadomień, niezależnie od widoczności okna; aplikacja nie wyświetla toastów w oknie.
- Powiadomienie systemowe jest wysyłane także przy widocznym oknie; aplikacja nie pokazuje toastów.
- Treść powiadomienia zależy od liczby zdarzeń:
  - 1 zdarzenie: konkretny tytuł i treść.
  - więcej: tytuł „RepoWarden: N zmian w M repozytoriach”, treść to pierwsze 3 linie + „i K więcej”.
- Każde zdarzenie, niezależnie od grupowania, trafia osobno do logu (`events.json`, `app://log-entry`).
- Gdy w jednym cyklu repozytorium zyska więcej niż 20 nowych gałęzi, zgłoś jedno zdarzenie zbiorcze (`count`).

---

## 4. Uwierzytelnianie i GitHub REST API

### 4.1. Token
1. `gh auth token` w tle (Windows: `CREATE_NO_WINDOW = 0x08000000`). Kod `0` i niepusty wynik → źródło `"gh_cli"`.
2. Ręczny token: przechowywany w Windows Credential Manager przez crate `keyring` (service `RepoWarden`, user `github-token`). Komendy `set_manual_token` / `clear_manual_token`. **Nigdy** w `config.json`.
3. Brak tokena: działają operacje gita (klonowanie, aktualizacja, wykrywanie zmian); śledzenie PR wyłączone, UI pokazuje ostrzeżenie.
- Token trzymaj w pamięci tylko tak długo, jak potrzeba; nie loguj go; w logach i komunikatach błędów redaguj nagłówek `Authorization` oraz URL-e w formie `https://user:secret@host`.
- **GitHub REST API: wyłącznie GET/HEAD.** Wrapper nad `reqwest` odrzuca każdą inną metodę. Odczytowy transport Git przez HTTPS może używać POST wyłącznie do `git-upload-pack` (np. przy `git clone` i `git fetch`). `git push` pozostaje zabroniony.

### 4.2. Nagłówki
`User-Agent: RepoWarden`, `Accept: application/vnd.github+json`, `X-GitHub-Api-Version: 2022-11-28`, `Authorization: Bearer <token>` (gdy jest).

### 4.3. Endpointy
- Weryfikacja: `GET /user` (konto) i `GET /rate_limit` (limit; nie zużywa limitu).
- Pull Requesty: `GET /repos/{owner}/{repo}/pulls?state=all&sort=updated&direction=desc&per_page=30`.
- Tylko tryb opcjonalny `watch` (§5.6), szczegóły zmiany gałęzi: `GET /repos/{owner}/{repo}/compare/{old}...{new}` (pole `status`: `ahead` / `diverged` / `behind` / `identical`, `ahead_by`, lista commitów). Wywoływane tylko, gdy `ls-remote` wykrył zmianę SHA. Bez tokena: pokaż samą zmianę SHA bez szczegółów.
- Lista gałęzi do formularza: **nie przez API**, tylko `git ls-remote --heads` (sekcja 5).

### 4.4. Algorytm śledzenia PR
1. Żądanie strony 1 z `If-None-Match: <etags.pulls>`. `304` → koniec, brak zmian (z tokenem odpowiedź 304 nie zużywa głównego limitu).
2. `200` → odczytaj ETag strony 1. Pobieraj kolejne strony, jeśli `Link` zawiera `rel=next`, a ostatni `updated_at` jest większy niż `pullsCursor`. Składaj adres z własnego endpointu i numeru strony, nie z adresu w `Link`. Ogranicz odczyt do 5 stron i ostrzeż, gdy kolejne strony mogą zawierać zmiany. Zapisz ETag i kursor dopiero po udanym odczycie wszystkich wymaganych stron w tym limicie.
3. Dla każdego PR porównaj z `knownPrs[number]`:
   - brak wpisu → `pr_opened`, `pr_merged` albo `pr_closed`, jeśli odpowiednio `created_at`, `merged_at` lub `closed_at` jest nowsze od kursora. Samo `updated_at` nie uzasadnia zdarzenia dla starszego PR spoza baseline lub pamięci ostatnich 200 wpisów,
   - status `draft` → `open`: `pr_ready`,
   - `open` → `merged`: `pr_merged`,
   - `open` → `closed`: `pr_closed`,
   - `closed` → `open`: `pr_reopened`,
   - zmiana `head.sha` przy utrzymanym statusie `open` i włączonym `notify.prPushed`: `pr_pushed`. Zmiana statusu ma pierwszeństwo i nie generuje drugiego zdarzenia. Przy wyłączonej opcji zapisuj SHA bez zdarzenia.
   - zmiana samego `updatedAt` (komentarze, etykiety): **brak zdarzenia**, tylko aktualizacja stanu.
4. Mapowanie statusu: `draft == true` → `draft`; `merged_at != null` → `merged`; `state == "open"` → `open`; w przeciwnym razie `closed`.
5. Po przetworzeniu: `pullsCursor = max(updated_at)`; przytnij `knownPrs` do 200 wpisów (najpierw zamknięte, najstarsze).
6. Baseline: tylko strona 1, bez zdarzeń.
- Repozytoria z `trackPullRequests == false` w ogóle nie wykonują zapytań API (w trybie `watch` dotyczy to też `compare`).

### 4.5. Limity API
- Po **każdej** odpowiedzi REST aktualizuj współdzielony stan z nagłówków `x-ratelimit-limit`, `x-ratelimit-remaining` i `x-ratelimit-reset`. Żądania REST mają wspólną kolejkę: następne żądanie sprawdza blokadę po obsłużeniu nagłówków poprzedniego.
- `remaining` poniżej 5% limitu (lub < 50): wstrzymaj zadania wymagające API do `reset`, status `rate_limited` (zadania czysto gitowe, czyli klonowanie i aktualizacja, działają dalej).
- Odpowiedź `403` / `429` z `retry-after` lub `remaining == 0`: wstrzymaj do wskazanego czasu. Limit wtórny (komunikat o secondary rate limit): backoff ≥ 60 s, wykładniczo.
- Główny budżet anonimowy nie blokuje żądań z tokenem. Blokada wynikająca z limitu wtórnego jest wspólna.
- `401`, `403` bez limitu, `404` lub trwałe przekierowanie ze zweryfikowaną nową nazwą na `/pulls` po udanym Git: wstrzymaj odczyt PR do ręcznej synchronizacji, ale nie wstrzymuj Git. Brak dostępu do endpointu PR nie dowodzi, że repozytorium jest niedostępne.
- Nie podążaj za przekierowaniami REST. Po przekierowaniu tymczasowym lub bez zweryfikowanej nowej nazwy ponów próbę z backoffem. Weryfikacja połączenia pokazuje termin odnowienia budżetu użytego żądania, nie innego budżetu.

---

## 5. Lokalne operacje Git

### 5.1. Zasady wspólne
- Procesy przez `tokio::process::Command` z argumentami jako tablica (nigdy łańcuch powłoki), Windows: `CREATE_NO_WINDOW`.
- Środowisko: `GIT_TERMINAL_PROMPT=0`, `GCM_INTERACTIVE=never`, `LC_ALL=C`. Timeouty: `ls-remote` 60 s, `fetch` 300 s, `clone` 30 min (z możliwością anulowania). Po timeoucie zabij proces.
- Walidacja wejścia: `owner`/`repo` pasują do `^[A-Za-z0-9._-]+$`; URL musi być `https://github.com/owner/repo(.git)` (lub `git@github.com:owner/repo.git`); żaden argument nie zaczyna się od `-`; przed ścieżkami i URL-ami używaj `--`.
- Zawsze `--no-recurse-submodules`. Nigdy nie uruchamiaj niczego z zawartości repozytorium.
- Mapowanie błędów gita na kody: `auth_required`, `not_found`, `network`, `timeout`, `dubious_ownership` (błąd `safe.directory`), `git_missing`, `other`. W UI komunikat w wybranym języku. Operacje formularza zwracają tylko kod i bezpieczne parametry; log synchronizacji może dodatkowo zawierać przycięty i zredagowany stderr w oryginalnym języku.

### 5.2. Dodawanie repozytorium (domyślnie `mode: "clone"`)
`NewRepoInput.mode` domyślnie `"clone"`; `localPath` jest wymagany. `validate_local_path(path, url)` zwraca stan: `missing`, `empty`, `matching_repo`, `other_repo`, `non_empty_no_git`.
- `missing` / `empty`: klonowanie, `managedByApp = true`:
  - `branchesMode == "all"`: `git clone <url> <path>`,
  - `branchesMode == "selected"`: `git clone --single-branch --branch <pierwsza wybrana> <url> <path>`; pozostałe wybrane gałęzie pobiera pierwszy cykl synchronizacji (5.3) jawnymi refspecami,
  - z `--filter=blob:none`, gdy `partialClone == true`.
  - Przed klonowaniem sprawdź przez `ls-remote`, że wybrane gałęzie istnieją.
- `matching_repo`: zweryfikuj `git -C <path> remote get-url origin`, porównując **znormalizowane** adresy (https vs ssh, `.git`, wielkość liter w owner/repo). `managedByApp = false`. Nie zmieniaj konfiguracji remote użytkownika.
- `other_repo` i `non_empty_no_git`: odmów z czytelnym błędem.

### 5.3. Cykl synchronizacji (tryb `clone`)
1. `git ls-remote --heads origin`. Przefiltruj do śledzonych gałęzi (`selectedBranches` lub wszystkie).
2. Porównaj z `state.remoteHeads` (mapa gałąź → SHA). Bez różnic: koniec cyklu (bez `fetch`), PR wg 4.4.
3. Są różnice: pobierz:
   - `all`: `git fetch origin --prune --no-recurse-submodules` (wszystkie gałęzie dostępne lokalnie jako `origin/*`; **nie** tworzy lokalnych gałęzi),
   - `selected`: `git fetch origin --no-recurse-submodules +refs/heads/<b>:refs/remotes/origin/<b>` dla każdej wybranej gałęzi.
   - `state.remoteHeads` aktualizuj dopiero po **udanym** fetchu.
4. Wylicz zdarzenia na gałąź:
   - nowa gałąź → `branch_created`; zniknęła → `branch_deleted`,
   - `old` jest przodkiem `new` (`git merge-base --is-ancestor old new`, kod 0) → `commits_pushed`: `count` z `git rev-list --count old..new`, podgląd z `git log --format=%h%x1f%an%x1f%s -n 5 old..new`,
   - `old` nie jest przodkiem `new` (kod 1) → `force_pushed`,
   - brak obiektu `old` lokalnie lub zbyt krótka historia płytkiego klonu → traktuj jak `commits_pushed` bez liczby i podglądu. Nie aktualizuj lokalnej gałęzi bez potwierdzenia jej własnego fast-forwardu.
5. Zastosuj `updateMode` (5.4).
6. Zapisz zdarzenia do `events.json`, następnie zapisz `state.json`. Po udanym zapisie obu plików wyślij wpisy `app://log-entry` i przekaż zdarzenia do `EventBatcher`. Komunikaty o przebiegu cyklu trafiają tylko do dziennika sesji.

Pobieranie jawnie ogranicza zapis referencji do `refs/remotes/origin/*` i nie dziedziczy mapowania docelowych referencji z konfiguracji `origin`. Jeśli referencje po fetchu różnią się od ogłoszonych przez `ls-remote`, nie zmieniaj lokalnych gałęzi ani baseline i zgłoś konieczność ponowienia cyklu. `all` usuwa nieaktualne referencje śledzące. W `selected` brak wybranej gałęzi jest widoczny w stanie i dzienniku, lecz jej stara referencja śledząca nie jest usuwana. Jeśli referencja śledząca wymaga naprawy lub lokalna gałąź nadal pozostaje w tyle po pominiętej aktualizacji, cykl może odpowiednio pobrać dane lub ponowić fast-forward także bez nowej aktywności zdalnej.

### 5.4. Aktualizacja lokalnych gałęzi (`updateMode`)
- `ff-safe` (**domyślnie**): dla lokalnych gałęzi, których upstream to `origin/<b>` i które się przesunęły:
  - gałąź **nie** jest bieżąca (`HEAD`): jeśli lokalny SHA jest przodkiem zdalnego (`merge-base --is-ancestor`), wykonaj `git update-ref refs/heads/<b> <new> <old>` (zapis warunkowy: tylko gdy gałąź nadal wskazuje `<old>`),
  - gałąź jest bieżąca: tylko gdy `git status --porcelain` jest pusty **i** nie trwa merge/rebase/cherry-pick (brak `MERGE_HEAD`, `rebase-merge`, `rebase-apply`, `CHERRY_PICK_HEAD` w katalogu `.git`), wykonaj `git merge --ff-only origin/<b>`,
  - w pozostałych przypadkach (lokalne zmiany, rozbieżna historia, trwająca operacja) pomiń i dopisz do logu powód. Nie jest to błąd synchronizacji. Nie przesuwaj gałęzi używanej przez inny worktree. Fast-forward nie może nadpisać ignorowanych plików ani uruchamiać hooków, filtrów procesowych lub podmodułów.
- `fetch-only`: tylko pobieranie (krok 5.3.3), lokalne gałęzie pozostają bez zmian.
- Zabronione w każdym trybie: `checkout`/`switch`, tworzenie lokalnych gałęzi, `reset`, `clean`, `stash`, `pull`, `rebase`, `push`.
- RepoWarden blokuje własne równoległe operacje i ponownie sprawdza gałąź tuż przed aktualizacją. Nie przełączaj gałęzi w innym kliencie Git podczas synchronizacji tego samego katalogu: kontrola i `git merge` nie tworzą jednej transakcji obejmującej oba procesy.

### 5.5. Usuwanie repozytorium
- Usunięcie z obserwowania nie dotyka dysku.
- `deleteFiles == true` dozwolone tylko gdy `managedByApp == true`, ścieżka jest absolutna, nie jest korzeniem dysku ani katalogiem domowym, zawiera repozytorium Git z pasującym `origin`, a użytkownik potwierdził w UI. Backend dodatkowo sprawdza znacznik utworzenia klonu z identyfikatorem repozytorium, ścieżką i tożsamością katalogu oraz odrzuca dowiązania w ścieżce. Na Windows po odłączeniu checkoutu i zapisie konfiguracji ponownie zweryfikuj znacznik. Trzymaj otwarte uchwyty zweryfikowanego katalogu i jego rodziców, usuwaj wpisy przez uchwyty i nie podążaj za dowiązaniami. Atrybut „tylko do odczytu” zdejmuj tylko w `.git` i tylko z plików bez dodatkowych twardych dowiązań. Jeśli system plików odmówi, nie ponawiaj przez ścieżkę: zwróć `error.repo_delete_incomplete` z miejscem pozostałych plików.

### 5.6. Tryb opcjonalny `watch` (bez kopii na dysku)
Dodatkowa opcja, **nigdy** nie ustawiana domyślnie. W UI dostępna jako przełącznik trybu na górze formularza repozytorium (formularz zawsze startuje z `clone`).
- `localPath = null`, `managedByApp = false`; nic nie jest klonowane ani pobierane na dysk. `updateMode` i `partialClone` nie mają znaczenia.
- Wykrywanie zmian: `git ls-remote --heads <url>` i porównanie z `state.remoteHeads` (jak w 5.3.1–5.3.2).
- Szczegóły zmian: `compare` API (4.3); `status == "diverged"` / `"behind"` → `force_pushed`. Jeśli brak tokena, śledzenie PR jest wyłączone, API ma blokadę lub nie zwróciło porównania, zapisz zmianę SHA bez szczegółów. Repozytorium `watch` nie tworzy checkoutu; zdalne SHA i dane PR trafiają do wspólnego `state.json`.
- Śledzenie PR działa tak samo jak w trybie `clone` (4.4).
- Przejście `watch` → `clone` w edycji repozytorium wymaga wyboru folderu i przeprowadza klonowanie wg 5.2.

---

## 6. Harmonogram

### 6.1. Zasady
- Jeden tick co 15 s (nie osobne timery na repozytorium). Wybiera repozytoria z `nextCheckAt <= now`, najpierw wg priorytetu, potem wg zaległości.
- Maks. `maxConcurrency` równoległych zadań (domyślnie 3, zakres 1–6).
- Bazowe interwały wg priorytetu (ustawienia, min. 60 s): `high` 300 s, `normal` 1800 s, `low` 21600 s.
- `nextCheckAt = now + interwał × mnożnik ± 10% jitter`.
- Mnożnik adaptacyjny: po każdych 5 kolejnych cyklach bez zmian rośnie ×1,5 do maks. ×4; reset do ×1 po wykryciu zmiany. Zmiana interwału w ustawieniach kwalifikuje repozytorium do ponownego sprawdzenia przy najbliższym ticku, bez pomijania backoffu błędów.
- `sync_now(repoId)` ignoruje `nextCheckAt`, ale nie omija blokady API, stanu `offline` ani limitu równoległości. `sync_now(None)` kolejkuje wszystkie włączone repozytoria według priorytetu. Ręczne żądanie może dołączyć do trwającego cyklu danego repozytorium zamiast uruchamiać drugi. Klony i worktree współdzielące katalog Git nie synchronizują się równolegle.
- Po uśpieniu komputera zaległe repozytoria są obsługiwane stopniowo (limit równoległości).

### 6.2. Błędy
- Backoff per repozytorium: po kolejnych błędach 1, 2, 4, … do 60 min (`consecutiveErrors`). Po 3 błędach status repozytorium `error`.
- `auth_required` oraz `not_found`: wstrzymaj repozytorium do ręcznej interwencji (`lastSyncStatus` = odpowiedni kod, bez ponawiania w pętli), `not_found` zgłoś raz jako zdarzenie `repo_unavailable`. Brak dostępu może oznaczać usunięcie repozytorium lub brak uprawnień.
- Nieprawidłowy wybór gałęzi w starszej konfiguracji wstrzymuje wyłącznie dane repozytorium, bez usuwania konfiguracji.
- Brak sieci: po 3 następujących po sobie wynikach `network` ustaw globalny status `offline` i wstrzymaj uruchamianie cykli. Co 30 s wykonaj HEAD do GitHuba bez tokena i bez zmiany budżetu REST. Po odpowiedzi wznów harmonogram; zachowaj wyznaczone terminy i backoff repozytoriów.

### 6.3. Status globalny
`app://sync-status` oraz `get_sync_status()` zwracają obiekt `{ status, resetAt? }`. `status`: `idle` | `syncing` | `error` | `offline` | `rate_limited`. `resetAt` to znacznik Unix w sekundach, tylko dla `rate_limited`. `offline` ma pierwszeństwo przed `rate_limited`; blokada API nie wstrzymuje Git.

### 6.4. Przeniesione/usunięte repozytorium
Nie podążaj za przekierowaniem Git ani nie zmieniaj konfiguracji. Dla `301` lub `308` spróbuj potwierdzić nową nazwę przez `HEAD` do publicznej strony GitHuba, bez tokena. Trwałe przekierowanie do potwierdzonej nazwy dopisz do dziennika i wstrzymaj automatyczną synchronizację tego repozytorium. Przekierowania tymczasowe i niepotwierdzone zgłoś w dzienniku i ponów próbę z backoffem.

---

## 7. Kontrakty danych (katalog `app_config_dir`)

### 7.1. `config.json`
```json
{
  "schemaVersion": 1,
  "language": "auto",
  "closeBehavior": "ask",
  "authMode": "auto",
  "autostart": false,
  "maxConcurrency": 3,
  "intervals": { "high": 300, "normal": 1800, "low": 21600 },
  "defaultMode": "clone",
  "defaultUpdateMode": "ff-safe",
  "notifications": { "batchWindowSeconds": 20 },
  "repositories": [
    {
      "id": "uuid-v4",
      "owner": "xcl-dev",
      "repo": "xcl",
      "url": "https://github.com/xcl-dev/xcl.git",
      "mode": "clone",
      "localPath": "C:\\repos\\xcl",
      "partialClone": false,
      "managedByApp": true,
      "branchesMode": "selected",
      "selectedBranches": ["main"],
      "updateMode": "ff-safe",
      "priority": "normal",
      "trackPullRequests": true,
      "notify": { "commits": true, "pullRequests": true, "forcePush": true, "branches": false, "prPushed": false },
      "muted": false,
      "enabled": true
    }
  ]
}
```
Token **nie** występuje w tym pliku. Pole `authMode`: `"auto"` (gh → ręczny) lub `"manual"`. `mode`: `"clone"` (domyślny) lub `"watch"` (opcjonalny, §5.6). Dla `clone` pole `localPath` jest wymagane. Opcjonalne `defaultCloneDir` jest ścieżką bezwzględną do folderu bazowego klonów. Brak pola lub `null` oznacza brak ustawienia; zapis pustej opcji pomija to pole. Wybór lub wyczyszczenie ustawienia nie zmienia `schemaVersion` ani ścieżek istniejących repozytoriów. Zapis ustawienia nie tworzy, nie przenosi i nie usuwa katalogów.

### 7.2. `state.json`
```json
{
  "schemaVersion": 1,
  "repos": {
    "uuid-v4": {
      "baselineDone": true,
      "lastCheckedAt": "2026-11-24T22:00:00Z",
      "nextCheckAt": "2026-11-24T22:30:00Z",
      "lastSyncStatus": "ok",
      "lastError": null,
      "consecutiveErrors": 0,
      "unchangedStreak": 2,
      "remoteHeads": { "main": "a1b2c3d4e5f6" },
      "etags": { "pulls": "W/\"def456\"" },
      "pullsCursor": "2026-11-24T21:55:00Z",
      "knownPrs": {
        "123": { "status": "open", "headSha": "abc1234", "updatedAt": "2026-11-24T21:55:00Z", "title": "Fix crash" }
      }
    }
  }
}
```
`lastSyncStatus`: `ok` | `error` | `auth_required` | `not_found` | `rate_limited` | `paused` lub `null`. `lastActivityAt` (data lub `null`) służy do sortowania listy według ostatniej wykrytej aktywności. `source` wiąże baseline z URL-em, ścieżką i zakresem gałęzi. Zmiana któregokolwiek z tych elementów rozpoczyna nowy baseline. `pullsBaselineDone` i `pullsWithoutToken` to niezależne flagi PR. `pullsPaused` oznacza wstrzymanie odczytu PR (patrz §4.5). Wyłączenie śledzenia PR czyści stan PR przy następnym udanym cyklu Git. `scheduledInterval` zapisuje użyty bazowy interwał w sekundach. Brak nowych pól nie zmienia wersji schematu; repozytoria z Etapu 4a zachowują baseline Git, a baseline PR zaczynają od nowa.

### 7.3. `events.json`
Tablica `RepoEvent` (sekcja 3.1), maks. 1000 najnowszych wpisów w kolejności od najnowszego. Dziennik synchronizacji po restarcie odtwarza zdarzenia, nie komunikaty sesyjne o przebiegu cyklu. Zdarzenia zapisuj przed aktualizacją baseline, bez względu na filtry. Bufor powiadomień nie jest odtwarzany po restarcie.

### 7.4. Zasady zapisu
- Jeden właściciel zapisu za mutexem. Zapis atomowy: do pliku tymczasowego w tym samym katalogu, potem rename.
- Uszkodzony plik przy odczycie: zmień nazwę na `<plik>.corrupt-<timestamp>`, zacznij od wartości domyślnych i pokaż ostrzeżenie. Nie nadpisuj cicho.
- Pole `schemaVersion` służy do przyszłych migracji.

---

## 8. Komendy Tauri (`invoke`) i zdarzenia (`listen`)

### 8.1. Komendy
- `get_config() -> AppConfig`, `save_config(config) -> Result<(), Message>` (aktualizuje scheduler; nie zmienia preferencji języka).
- `check_git_available() -> { available: bool, version: Option<String> }`.
- `verify_github_connection() -> Result<AuthStatus, Message>` — `{ connected, source: "gh_cli" | "manual" | "none", username, rateLimitRemaining, rateLimitReset, error }`.
- `set_manual_token(token: String) -> Result<(), Message>`, `clear_manual_token() -> Result<(), Message>`.
- `fetch_remote_branches(repoUrl: String) -> Result<Vec<String>, Message>` — przez `git ls-remote --heads`.
- `validate_local_path(path: String, url: String) -> Result<PathCheck, Message>` (sekcja 5.2). `pick_repository_folder(repoUrl?: String) -> Result<Option<String>, Message>` otwiera natywny dialog. Bez URL zwraca dokładnie wskazany katalog. Z URL dopisuje zweryfikowaną nazwę repozytorium i sprawdza ścieżkę, nie tworząc plików.
- `suggest_clone_path(repoUrl: String) -> Result<Option<String>, Message>` składa ścieżkę z zapisanego `defaultCloneDir` i nazwy z poprawnego URL lub `owner/repo`. Nie wykonuje operacji na dysku. Bez katalogu bazowego lub dla niepełnego URL zwraca `null`. Formularz wywołuje komendę tylko dla nowego klonu, aż użytkownik zmieni ścieżkę ręcznie lub wskaże inny folder. `add_repository` nadal weryfikuje podaną ścieżkę zgodnie z §5.2.
- `add_repository(input: NewRepoInput) -> Result<RepoConfig, Message>` — `input.id` to UUID v4 generowany przed wysłaniem przez formularz, aby można było wywołać `cancel_clone(repoId)` przed otrzymaniem wyniku. Domyślnie klonuje lub podpina (`mode: "clone"`) w tle. Postęp: `app://log-entry` z `repoId`, `level: "info"` i kodem `git.clone_started` lub `git.clone_finished`.
- `update_repository(repoId, patch) -> Result<RepoConfig, Message>` — `patch` zawiera tylko edytowalne pola wejścia; nie przyjmuje `id`, `owner`, `repo` ani `managedByApp`. Zmiana ścieżki lub trybu nie usuwa poprzednich plików. `cancel_clone(repoId)` anuluje aktywne dodanie lub edycję do momentu publikacji klonu i zapisu konfiguracji.
- `remove_repository(repoId, deleteFiles: bool) -> Result<(), Message>`.
- `sync_now(repoId: Option<String>) -> Result<(), Message>` — kolejkuje włączone klony i repozytoria `watch` zgodnie z §6. Dostępna z listy i zasobnika.
- `get_sync_status() -> { status, resetAt? }` — aktualny status harmonogramu, patrz §6.3.
- `get_sync_activity() -> Map<repoId, { lastActivityAt, lastCheckedAt, nextCheckAt, pauseReason, lastAttemptFailed, lastError, lastCommit, pullsWithoutToken, pullsPaused }>` — dane bieżącego zakresu śledzenia. `lastCheckedAt` uwzględnia też nieudaną próbę. `nextCheckAt` jest terminem kwalifikacji do kolejki (nie gwarancją startu), uwzględnia backoff i zmiany interwału. `null` bez blokady oznacza gotowość do sprawdzenia. Dla wyłączonego lub wstrzymanego repo `nextCheckAt` jest `null`; `pauseReason` zawiera `auth_required`, `not_found`, `paused` lub `null`. Nowe repozytoria bez zapisanego stanu mogą nie mieć wpisu. `lastError` zawiera kod i parametry ostatniego błędu (lub `null`), a `lastCommit` — temat, autora i opcjonalną datę najnowszego śledzonego commita (lub `null`); oba pola pochodzą z zapisanego stanu, więc odczyt listy nie uruchamia Git.
- `get_sync_state_warning() -> Option<Message>` — ostrzeżenie o odczycie `state.json`.
- `get_repo_details(repoId) -> Result<RepoDetails, Message>` — `{ repoName, mode, commits, commitsWarning, pulls, trackPullRequests, pullsBaselineDone, pullsWithoutToken, pullsPaused, events }`. `clone`: do pięciu ostatnich commitów z zapisanych w stanie zdalnych SHA, a przed baseline z lokalnych referencji `origin/*` śledzonych gałęzi. Odczyt używa lokalnego Git bez pobierania. `watch`: do pięciu różnych podglądów z zapisanych zdarzeń, bez nowych zapytań REST; nie jest to pełna ani najnowsza historia gałęzi. `pulls` to lista `{ number, status, headSha, updatedAt, title }` z bieżącego stanu, od najnowszej zmiany. `events` zawiera historię przypisaną do bieżącego repozytorium.
- `get_events(limit: u32, repoId: Option<String>) -> Vec<RepoEvent>` — od najnowszego wpisu; `repoId = null` obejmuje całą historię.
- `get_events_warning() -> Option<Message>` — ostrzeżenie o odczycie `events.json`.
- `handle_close_action(action: "tray" | "exit", remember: bool) -> Result<(), Message>`.
- `get_language() -> Language`, `set_language(preference: String) -> Result<Language, Message>` (patrz §10).

### 8.2. Zdarzenia (`app.emit`)
- `app://close-requested` — modal zamykania.
- `app://sync-status` — obiekt `{ status, resetAt? }`, patrz §6.3.

- `app://repo-state-changed` — `{ repoId }`, odświeżenie listy/szczegółów.
- `app://log-entry` — pojedynczy wpis logu (zdarzenia, ostrzeżenia, postęp klonowania). Wpis synchronizacji zawiera `{repoId, repoName, at, level, code, params?}` oraz opcjonalne `event: RepoEvent`. Nie zawiera surowego stderr.

---

## 9. Bezpieczeństwo i odporność (lista kontrolna)
- Brak tokenów w plikach, logach i `DEVLOG.md`; redakcja `Authorization` i URL-i z poświadczeniami.
- GitHub REST API: wyłącznie GET/HEAD. Odczytowy transport Git przez HTTPS może używać POST wyłącznie do `git-upload-pack`. Zakaz `git push`.
- Walidacja `owner`/`repo`/URL/ścieżek; brak argumentów zaczynających się od `-`; tablice argumentów zamiast powłoki.
- Usuwanie plików tylko dla `managedByApp` (sekcja 5.5).
- Zapis atomowy konfiguracji i stanu; obsługa uszkodzonych plików.
- Timeouty i zabijanie zawieszonych procesów `git`; brak interaktywnych promptów.
- Aktualizacja lokalna nigdy nie narusza pracy użytkownika (sekcja 5.4).
- Pierwsza synchronizacja repozytorium nie generuje powiadomień.

## 10. Wielojęzyczność (i18n)

- `config.json.language` to `"auto"` lub kod języka z katalogu. Domyślnie `"auto"`; brak pola w starym pliku oznacza `"auto"`. `schemaVersion` pozostaje `1`. Nieobsługiwany zapisany kod nie unieważnia pliku; aplikacja wyświetla angielski.
- Vue importuje `locales/*.json` przez Vite. Skrypt budowania Rust osadza te same pliki w pliku wykonywalnym. Brak ręcznej rejestracji. Każdy katalog zawiera `code`, `name` (nazwę własną języka) oraz płaską mapę `messages`. Vue używa reaktywnego `t()` i `Intl` zamiast osobnej składni `vue-i18n`, aby Vue i Rust czytały te same szablony.
- Wiadomość ma tekst z parametrami `{name}` albo mapę kategorii CLDR (`one`, `few`, `many`, `other` itd.). `{count}` dostarcza liczbę do odmiany. Vue używa `Intl` do odmiany, liczb i dat. Rust używa ICU4X (dane CLDR) do odmiany i formatowania liczb w powiadomieniach.
- Windows ustala podstawowy język interfejsu użytkownika; dopasuj pełny kod, następnie mniej szczegółowy kod (np. `pl-PL` do `pl`). W braku dopasowania użyj `en`. `get_language()` zwraca `{ preference, locale }`. `set_language(preference)` zapisuje osobno tę preferencję, aktualizuje zasobnik i zwraca faktyczny język bez restartu.
- Niekompletne tłumaczenie w czasie działania korzysta z angielskiego, z regułami mnogimi języka tekstu. Nieznany kod daje ogólny komunikat zamiast klucza lub pustego tekstu. `npm run test:i18n` sprawdza kompletność katalogów, formy i parametry względem `pl.json`.
- Błędy domenowe komend mają kształt `Message`: `{ code, params? }`. `AuthStatus.error` jest listą `Message` (może być pusta). Ostrzeżenia `app://log-entry` zawierają `level` oraz pola `Message`. Tekst formatuje odbiorca przy wyświetlaniu. `config.json`, `state.json` i `events.json` przechowują dane, kody i parametry, nie tłumaczenia. `lastError`, jeśli nie jest `null`, zawiera kod, opcjonalne parametry i opcjonalny `stderr`. Stderr Git zachowuje oryginalny język po redakcji sekretów i przycięciu.
- W Etapie 2.5 systemowe powiadomienie może ostrzec o problemie z odczytem konfiguracji. Powiadomienia o zmianach repozytoriów i trwała historia pozostają w Etapie 4c.