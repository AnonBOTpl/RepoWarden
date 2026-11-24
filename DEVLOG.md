# RepoWarden — dziennik prac

## 2026-11-25 — Etap 1: Szkielet aplikacji, ikony, okno i tray

Lokalny commit: `e4605a5`.

- Uruchomiono projekt oparty na Tauri 2, Vue 3 i TypeScript. Dodano ciemny motyw, własny pasek tytułu oraz ikony okna i zasobnika z `generated-icons`.
- Backend obsługuje zamknięcie okna zarówno z paska tytułu, jak i z systemu. Modal pozwala ukryć okno w zasobniku lub zakończyć proces. Druga instancja przekazuje sterowanie pierwszej.
- Zarejestrowano wtyczki powiadomień, dialogów, pojedynczej instancji i autostartu. Przycisk „Ustawienia” ma podpowiedź „Dostępne wkrótce”. „Synchronizuj teraz” jest widoczne w zasobniku. Oba elementy są nieaktywne.
- `config.json` używa kontraktu §7.1 `SPEC.md`. Zapis jest serializowany przez mutex i atomowo podmienia plik; stan w pamięci zmienia się dopiero po udanym zapisie. Uszkodzony plik trafia do kopii `config.json.corrupt-<timestamp>`, a interfejs pokazuje ostrzeżenie. Nieobsługiwana wersja lub błąd odczytu blokują zapis, aby zachować oryginał.
- Zachowano wymagane w planie `lucide-vue-next`, mimo oznaczenia pakietu jako przestarzałego w npm. Zainstalowano `@vueuse/motion`; krótkie animacje Etapu 1 wykonuje CSS z uwzględnieniem preferencji ograniczonego ruchu.
- Weryfikacja: `cargo check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` (5 testów, w tym odczyt i ponowny zapis `repos.example.json`) oraz `npm run build` (`vue-tsc` i Vite) zakończyły się pomyślnie.
- Test okna na Windows 11 użył osobnego profilu w projekcie. Potwierdził wszystkie kryteria etapu: start, własny pasek tytułu, ikonę i menu zasobnika, obie akcje modalu, zakończenie drugiej instancji po aktywacji pierwszej oraz zapis i odczyt wyboru po restarcie. Potwierdził też ostrzeżenie i zachowanie kopii uszkodzonego pliku.

## 2026-11-25 — Etap 2: Ustawienia i autoryzacja GitHub

- Włączono przycisk „Ustawienia”. Widok pozwala zapisać interwały i limit równoległości, zachowanie przy zamykaniu, autostart i tryb wyboru tokena. „Synchronizuj teraz” pozostaje nieaktywne.
- W trybie automatycznym aplikacja najpierw próbuje pobrać token z `gh` dla `github.com`, bez odświeżania w wersjach CLI z flagą `--no-refresh`. Jeśli CLI nie dostarczy tokena, aplikacja korzysta z ręcznego PAT w Menedżerze poświadczeń Windows. Tryb ręczny pomija `gh`. Ręczny PAT trafia do magazynu dopiero po akceptacji przez GitHub.
- Test połączenia wykrywa wersję Git, sprawdza konto i pozostały limit API przez `GET /user` oraz `GET /rate_limit`, a wynik aktualizuje stan na pasku tytułu. Backend blokuje metody inne niż GET/HEAD i przekierowania. UI nie otrzymuje tokena z magazynu ani surowych błędów API.
- Wtyczka autostartu służy do odczytu stanu. Zapis backendu używa tej samej biblioteki, ale cytuje ścieżkę EXE i rejestruje start dla bieżącego użytkownika. Jeśli zapis konfiguracji się nie powiedzie, backend próbuje przywrócić poprzedni stan autostartu.
- Weryfikacja: `cargo check --locked`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` (7 testów), `npm run build` (`vue-tsc` i Vite) oraz `cargo build --locked --features tauri/custom-protocol` bez nadpisywania konfiguracji Tauri. Testy Rust sprawdzają m.in. zapis, odczyt i usunięcie testowego poświadczenia oraz blokadę metod zapisujących w kliencie API.
- Test okna na Windows 11 użył osobnego profilu i `repos.example.json`. Potwierdził konto i limit API z zalogowanego `gh`, brak `gh` i `git` na testowym `PATH`, zachowanie przy niezalogowanym `gh` (atrapa procesu bez zmiany prawdziwego logowania) oraz odrzucenie nieprawidłowego PAT. Po teście pole PAT było puste, a wartość testowa nie wystąpiła w konfiguracji ani na wyjściu procesu. Potwierdzono też zapis ustawień bez zmian repozytoriów, odczyt po restarcie, włączenie i wyłączenie wpisu autostartu oraz nieaktywne menu „Synchronizuj teraz”.
