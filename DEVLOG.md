# RepoWarden — dziennik prac

## 2026-11-25 — Etap 1: Szkielet aplikacji, ikony, okno i tray

- Uruchomiono projekt oparty na Tauri 2, Vue 3 i TypeScript. Dodano ciemny motyw, własny pasek tytułu oraz ikony okna i zasobnika z `generated-icons`.
- Backend obsługuje zamknięcie okna zarówno z paska tytułu, jak i z systemu. Modal pozwala ukryć okno w zasobniku lub zakończyć proces. Druga instancja przekazuje sterowanie pierwszej.
- Zarejestrowano wtyczki powiadomień, dialogów, pojedynczej instancji i autostartu. Przycisk „Ustawienia” ma podpowiedź „Dostępne wkrótce”. „Synchronizuj teraz” jest widoczne w zasobniku. Oba elementy są nieaktywne.
- `config.json` używa kontraktu §7.1 `SPEC.md`. Zapis jest serializowany przez mutex i atomowo podmienia plik; stan w pamięci zmienia się dopiero po udanym zapisie. Uszkodzony plik trafia do kopii `config.json.corrupt-<timestamp>`, a interfejs pokazuje ostrzeżenie. Nieobsługiwana wersja lub błąd odczytu blokują zapis, aby zachować oryginał.
- Zachowano wymagane w planie `lucide-vue-next`, mimo oznaczenia pakietu jako przestarzałego w npm. Zainstalowano `@vueuse/motion`; krótkie animacje Etapu 1 wykonuje CSS z uwzględnieniem preferencji ograniczonego ruchu.
- Weryfikacja: `cargo check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` (5 testów, w tym odczyt i ponowny zapis `repos.example.json`) oraz `npm run build` (`vue-tsc` i Vite) zakończyły się pomyślnie.
- Test okna na Windows 11 użył osobnego profilu w projekcie. Potwierdził wszystkie kryteria etapu: start, własny pasek tytułu, ikonę i menu zasobnika, obie akcje modalu, zakończenie drugiej instancji po aktywacji pierwszej oraz zapis i odczyt wyboru po restarcie. Potwierdził też ostrzeżenie i zachowanie kopii uszkodzonego pliku.
