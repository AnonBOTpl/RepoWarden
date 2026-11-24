# Dodawanie języka

1. Skopiuj `locales/pl.json` do `locales/<kod>.json`. Użyj kodu BCP 47 (np. `de` lub `pt-BR`), zgodnego z nazwą pliku. Ustaw `code` i `name` (nazwę własną języka, np. `Deutsch`).
2. Przetłumacz wartości w `messages`, zachowując klucze i nazwy parametrów (`{version}` itd.). W wiadomościach mnogich użyj kategorii CLDR dla nowego języka. Zachowaj `other` i te same parametry w każdej formie.
3. Uruchom `npm run test:i18n`. Zbuduj aplikację ponownie, aby uwzględnić katalog również w Rust. Nowy język pojawi się w Ustawieniach bez rejestracji w kodzie.

Komponenty pokazują komunikaty za pomocą `t(code, params)`. Backend przesyła kody i parametry, a do natywnych komunikatów używa `i18n::render`. Nie zapisuj wyniku tłumaczenia jako danych aplikacji.
