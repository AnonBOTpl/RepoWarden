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

## 2026-11-25 — Etap 2.5: Wielojęzyczność

- Dodano katalogi polski i angielski w `locales/`. Vite wykrywa je przez `import.meta.glob`, a `build.rs` osadza te same pliki w aplikacji natywnej. Zamiast `vue-i18n` użyto reaktywnego `t()` nad wspólnymi szablonami `{parametr}`. Vue używa `Intl`, a Rust używa ICU4X do reguł mnogich i formatowania liczb. Brak klucza korzysta z katalogu angielskiego, nieznany kod pokazuje ogólny błąd.
- `language` jest zapisywane osobno od pozostałych ustawień, bez podnoszenia `schemaVersion`. Brak pola oznacza `auto`. Tryb automatyczny używa podstawowego języka interfejsu Windows i wybiera angielski, gdy nie ma dopasowania. Zmiana aktualizuje `lang` dokumentu, interfejs, tooltipy i pozycje zasobnika bez restartu.
- Backend przesyła kody i parametry błędów i ostrzeżeń. Widok tłumaczy je przy renderowaniu, więc już wyświetlone komunikaty reagują na zmianę języka. Przy problemie z konfiguracją Rust używa tego samego komunikatu do powiadomienia systemowego. Powiadomienia o synchronizacji i trwała historia pozostają w Etapie 4c.
- Dodano `npm run test:i18n` oraz instrukcję `docs/ADDING_LANGUAGE.md`. W próbce `de.json` walidator wykrył celowo usunięty klucz, nadmiarowy klucz i błędną nazwę parametru. Test frontendu potwierdził angielską formę mnogą i format liczby po usunięciu tłumaczenia z próbki, a także zmianę formatu daty i liczb przy przełączeniu polskiego na angielski.
- Powiększono domyślne okno do 1080 × 760 pikseli logicznych, aby formularz Ustawień mieścił się bez przewijania. Tauri ogranicza rozmiar do obszaru roboczego ekranu.
- Test Windows 11 na odrębnym profilu potwierdził wybór polskiego przez `auto`, przełączanie na żywo interfejsu, tooltipu, menu zasobnika, modalu i już wyświetlonego błędu oraz zachowanie języka po restarcie. Przycisk zapisu Ustawień był widoczny bez przewijania w nowym domyślnym oknie. Próbka `de.json` pojawiła się w selektorze i zadziałała w zasobniku bez rejestracji w kodzie; usunięto ją po teście.
- Test Rust potwierdził tytuł i treść powiadomienia w obu językach oraz formy mnogie i format liczb. Automatyzacja Windows nie znalazła banera ani wpisu w centrum powiadomień w kompilacji testowej, więc nie potwierdzono wyświetlenia powiadomienia przez system.
- Weryfikacja: `cargo fmt --check`, `cargo check --locked`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` (11 testów), `npm run build` (`test:i18n`, `vue-tsc` oraz Vite) i `cargo build --locked --features tauri/custom-protocol` bez testowego nadpisania konfiguracji Tauri.

## 2026-11-25 — Etap 3: Dodawanie i edycja repozytoriów

- Uzgodniono, że GitHub REST API nadal dopuszcza tylko `GET` i `HEAD`. Transport Git przez HTTPS może używać `POST` wyłącznie do odczytowego `git-upload-pack` przy klonowaniu i pobieraniu. `git push` pozostaje zabroniony. Doprecyzowano to w `SPEC.md` (§4.1 i §9) oraz `AGENTS.md`. Odczyt listy gałęzi po HTTPS używa ogłoszenia referencji w odpowiedzi na `GET`.
- Dodano formularz repozytorium, natywny wybór folderu, podgląd wyniku walidacji ścieżki i wybór jednej, wielu lub wszystkich gałęzi. Trybem domyślnym jest `clone`; `watch` jest dostępny tylko w sekcji „Zaawansowane” i nie zapisuje ścieżki lokalnej. Lista pozwala edytować, włączać, wyłączać i usuwać wpisy. Filtruje po nazwie, sortuje po nazwie lub priorytecie i wyświetla po 20 pozycji na stronę. Sortowanie po aktywności wymaga danych z późniejszego etapu synchronizacji.
- Klon powstaje w katalogu roboczym i trafia do ścieżki docelowej dopiero po udanym pobraniu. Procesy Git działają w zadaniu Windows, które obejmuje także procesy potomne. Przerwanie lub przekroczenie limitu czasu nie publikuje klonu. Tworzenie katalogu roboczego nie uruchamia hooków, filtrów procesowych ani podmodułów. Zwykły zapis Ustawień nie nadpisuje listy repozytoriów.
- Podpięcie istniejącego katalogu weryfikuje `origin` bez modyfikacji konfiguracji Git. Usunięcie plików wymaga potwierdzenia, zgodnego `origin` i znacznika wiążącego UUID ze ścieżką i tożsamością katalogu. Zapis konfiguracji następuje przed kasowaniem plików; przy błędzie zapisu aplikacja próbuje przywrócić pierwotną ścieżkę. Pełne zamknięcie aplikacji jest blokowane podczas operacji na repozytorium. Okno można w tym czasie ukryć w zasobniku.
- Test Tauri/WebView2 na Windows 11 potwierdził klonowanie wszystkich trzech repozytoriów z `repos.example.json` w katalogach projektu, w tym komplet gałęzi zwróconych przez `ls-remote` jako `origin/*` i konfigurację klonu częściowego. Sprawdzono zapis z formularza, natywny dialog folderu i jego anulowanie, anulowanie bez publikacji klonu, zmianę aktywności wpisu, tryb `watch` bez kopii i ochronę podpiętego katalogu. Test 500 wpisów potwierdził paginację, filtr i sortowanie po priorytecie. Lista i formularz przeszły test zmiany z polskiego na angielski bez restartu. `Synchronizuj teraz` nadal pozostaje wyłączone do Etapu 4a.
- Weryfikacja: `cargo fmt --check`, `cargo check --locked --offline`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (18 testów), `npm run build` (`test:i18n`, `vue-tsc` i Vite) oraz kompilacja Tauri z `tauri/custom-protocol` bez testowego nadpisania konfiguracji.

## 2026-11-25 — Etap 4a: Synchronizacja Git, stan i baseline

- Ręczna synchronizacja działa z listy i menu zasobnika. Obsługuje jeden włączony klon lub wszystkie włączone klony kolejno według priorytetu. Nie uruchamia trybu `watch`, harmonogramu, śledzenia PR ani powiadomień o zmianach.
- Cykl porównuje ogłoszone referencje, pobiera zmiany tylko do `origin/*` i rozróżnia nowe commity, force-push oraz utworzenie i usunięcie gałęzi. Tryb `fetch-only` nie rusza lokalnych gałęzi. W `ff-safe` lokalne zmiany, trwająca operacja Git lub użycie gałęzi w innym worktree mogą zablokować aktualizację; pobranie nadal jest możliwe. Gałęzie nie są tworzone ani przełączane przez synchronizację.
- `state.json` jest zastępowany atomowo. Uszkodzony plik jest zachowany, a nowszy schemat blokuje zapis. Pierwszy udany cykl i zmiana zakresu śledzenia zapisują baseline bez zdarzeń. Zmiana SHA podczas fetchu nie przesuwa lokalnej gałęzi ani baseline. Niepełna historia płytkiego klonu nie jest podstawą do zgłoszenia force-pusha.
- Dziennik bieżącej sesji tłumaczy kody i parametry na żywo. Nie zapisuje surowego stderr ani trwałej historii zdarzeń. Lista sortuje po ostatniej wykrytej aktywności. Git używa poświadczeń z zaufanej konfiguracji systemowej lub użytkownika, a nie helperów z konfiguracji podpiętego repozytorium.
- Test Tauri/WebView2 w Windows 11 objął trzy repozytoria z `repos.example.json`. Potwierdził baseline bez zdarzeń, ponowne pobranie referencji wszystkich gałęzi klonu częściowego, odczyt stanu po restarcie, rzeczywiste pobranie z GitHuba i fast-forward z wcześniejszego commita oraz zmianę języka istniejącego dziennika. Testy Git zasymulowały zdalne zmiany bez `git push` i objęły również force-push, wybrane gałęzie, brudny indeks lub katalog, merge, rebase, drugi worktree i pliki ignorowane.
- RepoWarden blokuje własne równoległe operacje. Równoczesne przełączanie gałęzi przez innego klienta Git nie jest obsługiwane; ograniczenie opisano w `SPEC.md`.
- Weryfikacja: `cargo fmt --check`, `cargo check --locked --offline`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (30 testów), `npm run build` (`test:i18n`, `vue-tsc` i Vite) oraz kompilacja Tauri z `tauri/custom-protocol`.

## 2026-11-25 — Etap 4b: Pull Requesty, API i harmonogram

- PR mają osobny baseline, niezależny od dostępności tokena i powodzenia późniejszych żądań REST. ETag strony 1 pozwala pominąć odczyt przy `304`; kolejne strony są pobierane ze stałego endpointu, maksymalnie pięć. Błąd odczytu strony nie zmienia ETagu, kursora ani listy PR. Dziennik sesji rejestruje przejścia statusu, nie komentarze ani zmianę SHA PR.
- Decyzja użytkownika: `pr_pushed` pozostaje wyłączone w Etapie 4b. Przełącznik domyślnie wyłączony należy do Etapu 4c, razem z powiadomieniami o zmianach, trwałą historią i widokiem szczegółów.
- Klient wykonuje wyłącznie GET/HEAD, bez podążania za przekierowaniami. Pojedyncza kolejka REST uwzględnia nagłówki limitu i `Retry-After`; limity wtórne mają wykładniczy backoff. Blokada REST nie wstrzymuje Git. Poświadczenia nie trafiają do stanu ani dziennika.
- Harmonogram sprawdza terminy co 15 sekund. Ręczne i automatyczne zadania mają wspólny limit współbieżności; duplikaty ręcznych zgłoszeń dzielą wynik cyklu. Terminy korzystają z priorytetu, jittera, mnożnika adaptacyjnego i backoffu. Repozytoria niedostępne lub wymagające autoryzacji czekają na ręczną interwencję. Trzy kolejne błędy sieci wstrzymują kolejkę do pozytywnej próby połączenia. Synchronizacje klonów nie współbiegną z edycją lub usuwaniem repozytorium ani z synchronizacją innego worktree tego samego katalogu Git.
- `watch` odczytuje SHA przez `git ls-remote` i opcjonalnie wzbogaca zmianę przez REST `compare`. Nie klonuje ani nie aktualizuje lokalnych gałęzi. Bez szczegółów REST dziennik pokazuje zmianę SHA. Brak tokena dla aktywnego śledzenia PR jest widoczny na liście repozytoriów.
- Osobny budżet anonimowy nie blokuje żądań z tokenem. Brak uprawnień do PR lub `404` z endpointu PR zatrzymuje automatyczny odczyt PR, nie Git. Dla PR spoza baseline lub pamięci do wykrycia zdarzenia służy data utworzenia, zamknięcia lub scalenia. Sam komentarz nie wystarczy.
- Lokalny test HTTP sprawdził 100 repozytoriów z budżetem 5000 zapytań: 100 odczytów baseline wykorzystało 100 jednostek, 100 odpowiedzi `304` nie wykazało dalszego zużycia ani zdarzeń. Nie używano rzeczywistego tokena. Windows 11/WebView2 z trzema repozytoriami z `repos.example.json` potwierdził `offline`, automatyczne wznowienie po przywróceniu połączenia przez testowy proxy oraz `ls-remote` do GitHuba bez tworzenia checkoutów. Test sprawdził też baseline bez zdarzeń i teksty PL/EN.
- Test regresji Etapu 4a potwierdził rzeczywisty fetch, fast-forward i odczyt stanu po restarcie. Zdalny `main` przesunął się między dwoma przebiegami testu. Poprawiono lokalny skrypt: sprawdza, czy oczekiwany SHA jest przodkiem `HEAD`, oraz wymaga zgodności `HEAD`, `origin/main` i `state.json`.
- Weryfikacja: `cargo fmt --check`, `cargo check --locked --offline`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (52 testy), `npm run build` (`test:i18n`, `vue-tsc` i Vite) oraz kompilacja Tauri z `tauri/custom-protocol` bez testowego nadpisania konfiguracji.

## 2026-11-25 — Etap 4c: Zdarzenia, powiadomienia i widok szczegółów

- `EventBatcher` grupuje zdarzenia po 20 sekundach ciszy, ale nie czeka dłużej niż 60 sekund od pierwszego zdarzenia. Widoczne okno dostaje jeden toast, a ukryte lub zminimalizowane jedno powiadomienie Windows. Wyciszenie i filtry wpływają na powiadomienia, nie na historię. Ustawienia są sprawdzane także przed wysłaniem.
- Historia atomowo zapisuje maksymalnie 1000 zdarzeń w `events.json`. Zapis historii poprzedza zapis baseline, więc awaria historii nie przesuwa stanu gałęzi ani PR. Przy błędzie historii harmonogram zapisuje odstęp przed ponowieniem. Awaria między zapisami dwóch plików może powielić zdarzenie przy kolejnym cyklu; zapis nie obejmuje wspólnej transakcji. Bufor powiadomień nie jest odtwarzany po restarcie.
- Szczegóły klonu pokazują do pięciu commitów ze zweryfikowanego checkoutu, bez uwzględniania lokalnych commitów spoza śledzonych referencji. Tryb `watch` pokazuje tylko zapisane podglądy. Lista PR korzysta ze stanu, a historia ze zdarzeń trwałych. Opcja `notify.prPushed` jest domyślnie wyłączona, także w starszych konfiguracjach bez tego pola.
- W teście Windows 11/WebView2 20 zmian spowodowało jeden toast z trzema wierszami i licznikiem pozostałych zmian. Wyciszone repozytorium zapisało 21. wpis bez powiadomienia. Restart odtworzył historię bez ponownego wysyłania. Szczegóły pokazały właściwy commit i cztery statusy testowych PR. Teksty sprawdzono po polsku i angielsku. Dla okna ukrytego i zminimalizowanego każde powiadomienie znaleziono raz w historii powiadomień Windows. Dodatkowo sprawdzono podgląd świeżego klonu przed baseline oraz zachowanie obu uszkodzonych plików z osobnymi ostrzeżeniami.
- Weryfikacja: `cargo fmt --check`, `cargo check --locked --offline`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (58 testów), `npm run build` (walidacja PL/EN, `vue-tsc`, Vite) oraz kompilacja Tauri z `tauri/custom-protocol` bez testowego nadpisania konfiguracji.

## 2026-11-25 — Etap 5: Szlify, animacje i odporność

- Domyślne okno ma 1160 × 820 pikseli logicznych z ograniczeniem do obszaru roboczego ekranu. Zwiększono szerokość treści i odstępy, przeniesiono otwieranie szczegółów do nazwy repozytorium i zwinięto dziennik do jednego wiersza. Toast znajduje się pod przewijaną treścią. W niskim oknie pokazuje tytuł i pierwszy wpis; pełny opis jest w dzienniku. Nowa partia podmienia treść widocznego toasta bez ponownej animacji.
- Widoki i dialogi wchodzą lekkim przesunięciem i zmianą przezroczystości. Przycisk i wiersz zmieniają kolor bez zmiany rozmiaru. Status pulsuje tylko w `syncing`. Przy `prefers-reduced-motion: reduce` nie ma animacji, a statyczne sygnały pozostają.
- Komunikat o braku połączenia zapowiada automatyczne wznowienie, a limit API podaje termin odnowienia. Git rozróżnia niedostępność, uwierzytelnienie i brak dostępu do folderu. Tylko trwałe przekierowanie Git potwierdzone przez `HEAD` bez tokena wstrzymuje automatyczne cykle repozytorium; konfiguracja adresu pozostaje bez zmian. Tymczasowe przekierowania Git i REST korzystają z backoffu. Testy przeniesień i limitów korzystają z odpowiedzi lokalnego serwera HTTP, bez prywatnego repozytorium.
- Backend ogranicza odczyt wyjścia `gh` i usuwa użyty sekret z pól odpowiedzi REST przeznaczonych do wyświetlenia lub zapisu. Nieprawidłowa gałąź w starszej konfiguracji nie unieważnia innych wpisów. Kasowanie checkoutu na Windows jest powiązane z otwartymi uchwytami oraz ponowną kontrolą znacznika. Nie podąża za dowiązaniami ani nie próbuje ponownie przez ścieżkę. System plików może pozostawić część plików; aplikacja zgłasza ich lokalizację.
- Na Windows 11 sprawdzono natywny rozmiar okna oraz układ WebView2 przy 480 × 420: listę, dziennik, szczegóły, ustawienia, przewijanie, PL/EN i ograniczenie animacji. Lista 500 repozytoriów renderowała po 20 wpisów, poprawnie stronicowała i filtrowała. Testy potwierdziły przejście `offline` i automatyczne wznowienie, trwałą historię oraz powiadomienia dla ukrytego i zminimalizowanego okna. Zdalny `main` zmienił się między odczytami. Test grupowania ograniczono do kontrolowanego wyboru gałęzi, zachowując rzeczywisty odczyt GitHuba.
- Weryfikacja: `cargo fmt --check`, `cargo check --locked --offline`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (69 testów), `npm run build` (`test:i18n`, `vue-tsc`, Vite) i kompilacja Tauri z `tauri/custom-protocol` bez testowego nadpisywania konfiguracji. Końcowa powtórka WebView2 potwierdziła też widoczność jednego wiersza toasta przy 480 × 420.

## 2026-11-25 — Poprawki po Etapie 5: synchronizacja i formularze

- Lista pokazuje ostatnią próbę i planowany termin kolejnego sprawdzenia, w tym odroczenie po błędzie, lub powód wstrzymania. Harmonogram i widok korzystają z tej samej reguły wyznaczania terminu. Brak zdarzeń nie oznacza braku cyklu, a ostatnia próba nie jest datą udanej aktualizacji. Kolorowe etykiety opisują priorytety, stan repozytorium i statusy PR.
- Filtr PR reaguje na pole wyboru, nie na kliknięcie etykiety lub pustego obszaru w wierszu. Przycisk „Zamknij” w ustawieniach wraca do listy i oddaje fokus przyciskowi ustawień na pasku tytułu bez zapisywania formularza.
- Przy nowym klonie wybór folderu nadrzędnego dopisuje zweryfikowaną nazwę repozytorium. Formularz pokazuje pełną ścieżkę, a klonowanie nadal sprawdza cel i tworzy katalog dopiero po zapisie. Wybór dokładnej ścieżki pozostaje dostępny do podpięcia klonu.
- Na Windows 11 trzy świeżo dodane klony z `repos.example.json` i wysokim priorytetem ukończyły dwa cykle bez ręcznego uruchamiania. Przy drugim cyklu okno było ukryte w zasobniku. Test używał interwału 60 s i wyłączonego śledzenia PR, aby sprawdzać sam Git. Nie odtworzono usterki harmonogramu; domyślnych interwałów i zasad ponawiania nie zmieniono.
- WebView2 potwierdził kliknięcie poza filtrem PR, przełączanie filtra, zamknięcie ustawień z odzyskaniem fokusu, układ 480 × 420 oraz wybór folderu w natywnym dialogu. Weryfikacja: `cargo fmt --check`, `cargo check --locked --offline`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (70 testów), `npm run build` (`test:i18n`, `vue-tsc`, Vite) i kompilacja Tauri z `tauri/custom-protocol` bez nadpisywania konfiguracji.

## 2026-11-25 — Domyślny katalog klonów i weryfikacja pobierania

- Ustawienia zapisują opcjonalny `defaultCloneDir` w `config.json` bez zmiany wersji schematu. Wybór i czyszczenie katalogu wymagają zapisu formularza. Aktualizacja preferencji nie dotyka dotychczasowych ścieżek ani katalogów.
- Nowy formularz klonu pobiera podpowiedź z backendu po zmianie adresu. Ręczny wpis albo wskazanie folderu blokuje kolejne podpowiedzi w tym formularzu, także gdy starsze żądanie kończy się później. Podpowiedź nie dotyka dysku. Klonowanie i podpinanie nadal wymagają dotychczasowej walidacji ścieżki i nie zmieniają zasad `managedByApp`.
- Windows 11 i WebView2 potwierdziły wybór i wyczyszczenie katalogu, podpowiedzi dla `owner/repo` i URL, oba rodzaje nadpisania oraz brak zmian ścieżek istniejących klonów. Na klonie testowym z GitHuba zarówno cykl automatyczny, jak i ręczny przywróciły aktualne SHA w `origin/main` i `HEAD`. Do weryfikacji użyto referencji Git, nie daty modyfikacji katalogu. Nie zmieniono reguł synchronizacji.
- Weryfikacja: `cargo fmt --check`, `cargo check --locked --offline`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (72 testy), walidacja PL/EN, `vue-tsc`, Vite i `npm run tauri -- build --debug --no-bundle`.

## 2026-11-25 — Większe okno i formularz dodawania

- Domyślny rozmiar zwiększono do 1320 × 980 pikseli logicznych, zachowując ograniczenie do obszaru roboczego. Treść może rozciągnąć się do 1200 px.
- Formularz repozytorium ma szerokość do 840 px. Opcje klonowania i PR układają się obok siebie, gdy jest miejsce. Na małym ekranie przewijanie w pionie pozostaje dostępne, aby dało się dotrzeć do zapisu.
- Windows 11/WebView2 potwierdziły brak pasków przewijania formularza w PL i EN przy 1320 × 980 oraz dostęp do zapisu przy 480 × 420 bez poziomego przepełnienia. Przeszły `cargo check`, `cargo clippy`, `vue-tsc` i `npm run tauri -- build --debug --no-bundle`.

## 2026-11-28 — Poprawki UX i powiadomień po audycie

- Motyw: karta `#2b323c` na tle `#151619` (kontrast 1,40:1, wcześniej 1,16:1), obramowanie `#4d5764` (1,76:1 wobec karty, wcześniej 1,53:1) oraz nowe, ciemniejsze pole formularzy `--field: #22272f`. Pola edycyjne odcinają się teraz od karty, a karty od tła bez sztucznych gradientów.
- Wiersz listy ma tylko stałą akcję „Synchronizuj”; edycja, włączanie/wyłączanie i usuwanie przeniesiono do menu przycisku „więcej akcji” (ARIA `menu`, zamykanie klawiszem Escape i kliknięciem poza menu, powrót fokusu do przycisku).
- Lista pokazuje ostatni commit (temat i datę), a daty sprawdzeń i commitów są względne („5 minut temu”, „za 2 godziny”) z pełną datą w podpowiedzi. Przy nieudanej próbie wiersz pokazuje przyczynę z zapisanego stanu, więc nie trzeba otwierać dziennika ani szczegółów.
- `CommitPreview` ma opcjonalne `at`; `git log` zwraca `%cI`, a REST `compare` datę committera. Stan repozytorium zapisuje `lastCommit`, a `get_sync_activity` zwraca `lastCommit` i `lastError`. Odczyty Git dla listy zdarzają się tylko przy baseline, zmianie commitów lub braku zapisanego commita, nie przy każdym odświeżeniu; brakujący wpis uzupełnia najbliższy cykl, także dla repozytoriów z gotowym baseline.
- Usunięto toast w oknie (`ActivityToast`, zdarzenie `app://repo-activity`). Powiadomienia o zdarzeniach są wyłącznie systemowe i wysyłane także przy widocznym oknie; szczegóły nadal trafiają do dziennika i historii. `PLAN.md` i `SPEC.md` opisują nowe zachowanie.
- Ustawienia: interwały priorytetów są w minutach (zapis nadal w sekundach), a okno zbierania powiadomień (`notifications.batchWindowSeconds`) ma pole 0–600 s i walidację w backendzie. Typ `AppConfig` obejmuje `notifications` i `defaultUpdateMode`.
- Drobiazgi: odczyt historii zdarzeń nie ustawia już ogólnego błędu startu (ma własne ostrzeżenie), ostrzeżenia o plikach mają unikalne klucze, a lista pokazuje powód błędu także po restarcie.
- Weryfikacja: `cargo fmt --check`, `cargo check --locked --offline`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (72 testy) oraz `npm run build` (`test:i18n`, `vue-tsc`, Vite).
- Ograniczenia: linki do GitHuba w szczegółach nadal wymagają `tauri-plugin-opener` (nowa zależność, czeka na zgodę); zmiany nie były oglądane w uruchomionej aplikacji na Windows 11 — do sprawdzenia wzrokowego pozostaje kontrast, menu wiersza i układ przy 480 × 420.

## 2026-11-28 — Linki GitHub i wyróżnienie ostatniego commita

- Ostatni commit na liście ma własny akcent `--link: #9cc4ee` (jasny błękit) zamiast koloru tekstu; data obok pozostaje wyciszona. Ten sam kolor służy linkom w szczegółach, więc elementy klikalne są spójne z resztą motywu.
- Dodano `tauri-plugin-opener` oraz komendę `open_external_link`, która przyjmuje wyłącznie `https://github.com` bez portu i danych logowania; walidacja odbywa się w Ruście, a nie tylko w interfejsie.
- Klikalne są: temat ostatniego commita na liście, commity i PR w szczegółach oraz zdarzenia mające zapisany `url` (wcześniej generowany, ale nieużywany). Błąd otwarcia pokazuje `error.open_link` w widoku, bez blokowania reszty.
- Weryfikacja: `cargo fmt --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (72 testy) oraz `npm run tauri -- build --debug --no-bundle` z `test:i18n`, `vue-tsc` i Vite.
- Ograniczenia: otwieranie linków nie było testowane kliknięciem w działającej aplikacji (brak sterowania pulpitem); działa tylko dla adresów GitHub, co jest celowe.

## 2026-11-28 — Link do repozytorium w wierszu

- Ikona obok nazwy repozytorium otwiera `https://github.com/owner/repo` tą samą komendą `open_external_link`; błąd pokazuje `error.open_link`.
- Weryfikacja: build debug (`npm run tauri -- build --debug --no-bundle`) z `test:i18n`, `vue-tsc` i Vite; testy jednostkowe Rusta pominięte na prośbę użytkownika.

## 2026-11-30 — Wygląd zgodny z mockupem (bez nowych funkcji)

- Motyw przeszedł na ciemniejszą, bardziej płaską paletę z mockupu: tło `#0e1116`, karta `#161b22`, pole `#10161d`, obramowanie `#38414f` i tekst pomocniczy `#9aa4b2`. Obramowanie dobrano pod 1,72:1 wobec karty (mockupowe `#262d38` dawało 1,38:1), a `--muted` pod 6,87:1 — paleta jest ciemniejsza, ale nie kosztem czytelności.
- Paski przewijania są globalnie cienkie: przezroczysty tor, przyciemniony uchwyt `#2d3440` (jaśniejszy tylko przy najechaniu) i 3 px przezroczystego obramowania, więc uchwyt jest węższy niż obszar kliknięcia.
- Wiersz repozytorium ma układ czterech linii jak w mockupie: nazwa z linkiem, ścieżka w foncie monospace, ostatni commit, a pod nim badge priorytetu i statusu razem z czasami sprawdzeń w jednej linii. Nad tytułem listy pojawił się licznik pasujących repozytoriów, a pasek wyszukiwania i sortowania dostał dolną linię oddzielającą.
- Dziennik synchronizacji ma licznik wpisów przy tytule, a rozwinięta lista jest osadzona na tle strony.
- Animacja synchronizacji jest teraz jak w mockupie: kropka statusu pulsuje rozchodzącym się pierścieniem (`box-shadow`), a ikona „Synchronizuj wszystko” obraca się, dopóki trwa synchronizacja. Obie animacje są wyłączone przy `prefers-reduced-motion`.
- Nie dodawano Tailwinda ani nowych funkcji. Świadomie pominięto pigułki filtrów, pasek akcji w szczegółach i przestawienie modala — czekają na decyzję po ocenie wyglądu.
- Ustalenie dotyczące zachowania: `sync_now` z `repoId` zawęża listę do jednego repozytorium (`run_now` → `repos = vec![repo]`), więc przycisk w wierszu synchronizuje tylko to repo. Blokowanie pozostałych przycisków to wyłącznie globalna flaga `syncPending` w `App.vue`, nie zachowanie backendu.
- Weryfikacja: `cargo check` oraz `npm run tauri -- build --debug --no-bundle` z `test:i18n`, `vue-tsc` i Vite. Wyglądu nie oglądałem w uruchomionej aplikacji — ocena wzrokowa po stronie użytkownika.

## 2026-11-30 — Filtry stanu listy i pasek akcji w szczegółach

- Nad listą repozytoriów doszły pigułki filtrów „Wszystkie / Wysoki priorytet / Włączone / Wstrzymane” (grupa ARIA, `aria-pressed`), filtrujące po istniejących polach `priority` i `enabled`. Licznik przy tytule pokazuje teraz liczbę pasujących pozycji i ma opis `repos.matching` dla czytników ekranu.
- Widok szczegółów ma nagłówek jak w mockupie: powrót, nazwa repozytorium, badge priorytetu i stanu, ścieżka lokalna w foncie monospace oraz po prawej akcje „Synchronizuj” i „Otwórz na GitHubie”. Synchronizacja wysyła `sync` do `RepositoriesView`, które przekazuje je dalej do `App.vue` — ten sam łańcuch, którego używa wiersz listy, więc backend nie wymagał zmian.
- `RepositoryDetails` przyjmuje teraz cały obiekt `RepoConfig` (`repository`) zamiast `repoId`/`repoName`, więc priorytet, stan i ścieżka są dostępne bez rozszerzania `get_repo_details`.
- Nowe klucze i18n w PL i EN: `repos.matching`, `repos.filter`, `repos.filter_all|high|enabled|paused`, `details.actions`, `details.path`. Przeszedł `test:i18n`.
- Weryfikacja: `npm run tauri -- build --debug --no-bundle` (`test:i18n`, `vue-tsc`, Vite, Rust). Wyglądu i kliknięć nie sprawdzałem w działającej aplikacji — ocena po stronie użytkownika.

## 2026-11-30 — Dopracowanie wyglądu: sticky nagłówek, spójne kolory, modal

- Nagłówek szczegółów jest przyklejony do góry przewijanego obszaru (`position: sticky`, tło strony), więc powrót i akcje zostają widoczne przy długiej liście commitów.
- Ostrzeżenia i błędy korzystają z tokenów `--warning`, `--warning-bg`, `--warning-line`, `--danger` zamiast starych, brązowych wartości dobranych pod jaśniejszą kartę. Kolory czyta również dziennik synchronizacji i menu wiersza.
- Długie ścieżki w wierszu są jednolinijkowe z wielokropkiem i pełną wartością w podpowiedzi, zamiast łamać się w środku wyrazu.
- Ustawienia mają nagłówek oddzielony linią, jak lista repozytoriów, więc oba widoki wyglądają jak jedna aplikacja.
- Modal repozytorium: tryb „Klonuj / Tylko obserwuj” przeniesiony na górę jako przełącznik, gałęzie i powiadomienia są obramowanymi sekcjami, a pasek akcji jest przyklejony do dołu okna. Sekcja „Zaawansowane” zniknęła, bo nie zostało w niej żadne pole; podpowiedź o przejściu na obserwację pokazuje się pod przełącznikiem.
- Weryfikacja: `npm run tauri -- build --debug --no-bundle` (`test:i18n`, `vue-tsc`, Vite, Rust).

## 2026-11-30 — Stan synchronizacji per repozytorium, postęp i animacje

- Scheduler prowadzi listę identyfikatorów zadań aktualnie uruchomionych (`Queue::running`), wystawia ją komendą `get_syncing_repos` i emituje zdarzenie `app://syncing-repos` przy każdej zmianie. Lista jest sortowana i deduplikowana, więc payload jest stabilny.
- Lista repozytoriów blokuje teraz tylko wiersz, który faktycznie się synchronizuje, i podświetla go pulsującym obramowaniem. Przycisk „Synchronizuj wszystko” nadal korzysta z globalnego `syncPending`. Szczegóły dostają informację o synchronizacji swojego repozytorium, a nie całej aplikacji.
- `run_now` emituje `app://sync-progress { done, total }` przed startem i po każdym zakończonym repozytorium. Przycisk zbiorczy pokazuje „Synchronizuję 2/5…” zamiast samego obracającego się kółka; postęp znika po zakończeniu wywołania.
- Filtr stanu i sortowanie są zapamiętywane w `localStorage` pod kluczem `repowarden.repos-view`; odczyt waliduje wartości, a błąd zapisu nie przerywa filtrowania.
- Sortowanie „Ostatni commit” używa teraz daty ostatniego commita, a `lastActivityAt` jest tylko fallbackiem — wcześniej etykieta nie zgadzała się z danymi.
- Animacje: wiersze wchodzą łagodnie przy zmianie filtra (`TransitionGroup`), nowy wpis w dzienniku rozjaśnia się na 1,2 s, pigułki filtrów mają przejście koloru. Wszystko poza `prefers-reduced-motion`, gdzie pulsowanie wiersza zastępuje statyczne obramowanie.
- Weryfikacja: `cargo fmt --check`, `cargo clippy --locked --offline --all-targets -- -D warnings`, `cargo test --locked --offline` (72 testy), `npm run tauri -- build --debug --no-bundle` (`test:i18n`, `vue-tsc`, Vite). Zachowania w działającej aplikacji nie obserwowałem — ocena po stronie użytkownika.

## 2026-11-30 — Instalator NSIS i dokumentacja wejściowa

- Zbudowano instalator NSIS bez MSI: `npm run tauri -- build --bundles nsis` → `src-tauri/target/release/bundle/nsis/RepoWarden_0.1.0_x64-setup.exe` (4,09 MiB). `tauri.conf.json` nadal ma `targets: "all"`, więc pełny build nadal tworzy oba pakiety; brak MSI wynika z flagi CLI, nie ze zmiany konfiguracji.
- Dodano `README.md` (angielski) i `README-pl.md` (polski) z wzajemnymi linkami. Opisują funkcje, wymagania (Windows, Git, opcjonalnie `gh`), instalację, tryby repozytorium, uwierzytelnianie, katalog `%APPDATA%\com.repowarden.app`, komendy deweloperskie, dokumentację projektu i ograniczenia (w tym brak podpisu instalatora).
- `.gitignore` uzupełniono o `Thumbs.db` i `desktop.ini`; pozostałe wpisy (`node_modules`, `dist`, `src-tauri/target`, `config.json`, `state.json`, `events.json`, `*.log`) już pokrywały artefakty builda i dane lokalne.
- `generated-icons` pozostaje potrzebne: `src/components/TitleBar.vue` importuje z niego `32x32.png` do paska tytułu. `src-tauri/icons` to kopia dla bundlera i zasobnika; oba katalogi mają po 3,5 MB. Ewentualne usunięcie duplikatu wymaga zmiany importu na `src-tauri/icons/32x32.png` i decyzji użytkownika.
- Weryfikacja: build zakończony kodem 0, plik instalatora istnieje, w `bundle` nie ma żadnego `.msi`. Instalatora nie uruchamiałem, żeby nie zmieniać systemu.

## 2026-11-30 — Jedno źródło ikon, tylko NSIS i rozszerzone README

- Usunięto katalog `generated-icons`; `TitleBar.vue` importuje teraz `src-tauri/icons/32x32.png`, więc ikona okna, zasobnika i instalatora pochodzi z jednego miejsca. `PLAN.md` i `SPEC.md` opisują nowy układ.
- `bundle.targets` ustawiono na `["nsis"]` — zwykły `npm run tauri -- build` nie tworzy już MSI.
- README (PL i EN) rozszerzono o pierwsze uruchomienie, harmonogram, prywatność i bezpieczeństwo, tabelę rozwiązywania problemów oraz układ projektu. Zrzuty ekranu nie weszły do repo — zawierały nazwy prywatnych repozytoriów.
- Weryfikacja: `npm run tauri -- build --debug --no-bundle` (`test:i18n`, `vue-tsc`, Vite) po usunięciu katalogu ikon.
