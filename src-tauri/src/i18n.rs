use icu_decimal::{input::Decimal, DecimalFormatter};
use icu_locale_core::Locale;
use icu_plurals::{PluralCategory, PluralRules};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, sync::LazyLock};

pub const AUTO: &str = "auto";
const ENGLISH: &str = "en";
const UNKNOWN: &str = "error.unknown";
const SOURCES: &[&[u8]] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));

#[derive(Clone, Debug, Serialize)]
pub struct Message {
    pub code: &'static str,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<&'static str, Value>,
}

impl From<&'static str> for Message {
    fn from(code: &'static str) -> Self {
        Self {
            code,
            params: BTreeMap::new(),
        }
    }
}

impl Message {
    pub fn with(code: &'static str, key: &'static str, value: impl Into<Value>) -> Self {
        Self {
            code,
            params: BTreeMap::from([(key, value.into())]),
        }
    }
}

#[derive(Deserialize)]
struct Catalog {
    code: String,
    messages: BTreeMap<String, Translation>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Translation {
    Text(String),
    Plural(BTreeMap<String, String>),
}

static CATALOGS: LazyLock<BTreeMap<String, BTreeMap<String, Translation>>> = LazyLock::new(|| {
    SOURCES
        .iter()
        .map(|bytes| {
            let catalog: Catalog = serde_json::from_slice(bytes).expect("Invalid embedded locale");
            (catalog.code, catalog.messages)
        })
        .collect()
});
static PLACEHOLDER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\{([a-zA-Z][a-zA-Z0-9_]*)\}").unwrap());

pub fn supported(code: &str) -> bool {
    CATALOGS.contains_key(code)
}

fn resolve(preference: &str, system: Option<&str>) -> &'static str {
    fn lookup(code: &str) -> Option<&'static str> {
        CATALOGS
            .keys()
            .find(|key| key.eq_ignore_ascii_case(code))
            .map(String::as_str)
    }
    if preference != AUTO {
        return lookup(preference).unwrap_or(ENGLISH);
    }
    let Some(mut candidate) = system else {
        return ENGLISH;
    };
    loop {
        if let Some(code) = lookup(candidate) {
            return code;
        }
        let Some((parent, _)) = candidate.rsplit_once('-') else {
            return ENGLISH;
        };
        candidate = parent;
    }
}

pub fn effective(preference: &str) -> &'static str {
    let system = if preference == AUTO {
        system_language()
    } else {
        None
    };
    resolve(preference, system.as_deref())
}

#[cfg(windows)]
fn system_language() -> Option<String> {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

    let (mut count, mut length) = (0, 0);
    // Query the required size, then read the double-NUL-terminated UTF-16 list.
    unsafe {
        if GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut length,
        ) == 0
        {
            return None;
        }
        let mut buffer = vec![0u16; length as usize];
        if GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            buffer.as_mut_ptr(),
            &mut length,
        ) == 0
        {
            return None;
        }
        buffer
            .split(|unit| *unit == 0)
            .next()
            .filter(|name| !name.is_empty())
            .map(String::from_utf16_lossy)
    }
}

#[cfg(not(windows))]
fn system_language() -> Option<String> {
    None
}

pub fn render(locale: &str, message: &Message) -> String {
    [locale, ENGLISH]
        .into_iter()
        .find_map(|code| render_in(code, message))
        .or_else(|| render_in(ENGLISH, &UNKNOWN.into()))
        .expect("Missing English generic message")
}

fn render_in(code: &str, message: &Message) -> Option<String> {
    let entry = CATALOGS.get(code)?.get(message.code)?;
    let locale: Locale = code.parse().ok()?;
    let template = match entry {
        Translation::Text(text) => text,
        Translation::Plural(forms) => {
            let count = number(message.params.get("count")?)?;
            let rules = PluralRules::try_new_cardinal(locale.clone().into()).ok()?;
            let category = match rules.category_for(&count) {
                PluralCategory::Zero => "zero",
                PluralCategory::One => "one",
                PluralCategory::Two => "two",
                PluralCategory::Few => "few",
                PluralCategory::Many => "many",
                PluralCategory::Other => "other",
            };
            forms.get(category)?
        }
    };
    if template.trim().is_empty() {
        return None;
    }
    let mut missing = false;
    let text = PLACEHOLDER.replace_all(template, |part: &Captures<'_>| {
        let value = message.params.get(&part[1]);
        if let Some(value) = value.and_then(Value::as_str) {
            value.to_owned()
        } else if let Some(value) = value.and_then(number) {
            DecimalFormatter::try_new(locale.clone().into(), Default::default())
                .ok()
                .map_or_else(
                    || value.to_string(),
                    |formatter| formatter.format(&value).to_string(),
                )
        } else {
            missing = true;
            String::new()
        }
    });
    (!missing).then(|| text.into_owned())
}

fn number(value: &Value) -> Option<Decimal> {
    match value {
        Value::Number(value) => value.to_string().parse().ok(),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_selection_matches_system_and_falls_back() {
        assert_eq!(resolve(AUTO, Some("pl-PL")), "pl");
        assert_eq!(resolve(AUTO, Some("es-MX")), "en");
        assert_eq!(resolve(AUTO, None), "en");
        assert_eq!(resolve("en", Some("pl-PL")), "en");
        assert_eq!(resolve("unknown", Some("pl-PL")), "en");
    }

    #[test]
    fn configuration_notification_formats_the_same_data_in_both_languages() {
        let title = "notification.configuration".into();
        let warning = Message::with(
            "error.config_recovered",
            "backup",
            "config.json.corrupt-123",
        );
        assert_eq!(render("pl", &title), "Ostrzeżenie dotyczące konfiguracji");
        assert_eq!(render("en", &title), "Configuration warning");
        assert!(render("pl", &warning).starts_with("Uszkodzona konfiguracja"));
        assert!(render("en", &warning).starts_with("The damaged configuration"));
        assert!(render("en", &warning).contains("config.json.corrupt-123"));
        assert_eq!(
            serde_json::to_value(warning).unwrap(),
            serde_json::json!({"code": "error.config_recovered", "params": {"backup": "config.json.corrupt-123"}})
        );
    }

    #[test]
    fn notification_text_uses_cldr_and_local_numbers() {
        let changes =
            |code, count: u64| render(code, &Message::with("notification.changes", "count", count));
        for (count, expected) in [
            (0, "0 zmian"),
            (1, "1 zmiana"),
            (2, "2 zmiany"),
            (5, "5 zmian"),
            (12, "12 zmian"),
            (22, "22 zmiany"),
        ] {
            assert_eq!(changes("pl", count), expected);
        }
        assert_eq!(changes("en", 1), "1 change");
        assert_eq!(changes("en", 1234), "1,234 changes");
        assert_eq!(changes("pl", 12345), "12\u{a0}345 zmian");
        assert_eq!(changes("missing", 3), "3 changes");
        assert_eq!(
            render("pl", &"invalid.code".into()),
            "The operation failed."
        );
    }
}
