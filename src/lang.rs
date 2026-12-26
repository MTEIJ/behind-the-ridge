//! Interface languages: ui/languages.txt, one line per language. "auto" follows the display language of Windows.
use std::sync::OnceLock;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::LPARAM;
use windows::Win32::Globalization::*;
use windows::Win32::System::SystemInformation::GetLocalTime;

static TABLE: &str = include_str!("../ui/languages.txt");

/// One row of the table, and the locale for dates.
#[derive(Clone, Debug)]
pub struct Lang { row: Vec<&'static str>, locale: String }

fn rows() -> &'static Vec<Vec<&'static str>> {
    static R: OnceLock<Vec<Vec<&'static str>>> = OnceLock::new();
    R.get_or_init(|| TABLE.trim_start_matches('\u{feff}').lines().filter(|l| !l.is_empty()).map(|l| l.split('|').collect()).collect())
}
/// (code, own name) of every language.
pub fn all() -> impl Iterator<Item = (&'static str, &'static str)> { rows()[1..].iter().map(|r| (r[0], r[1])) }

/// Case and accents don't matter: "francais" finds Français.
pub fn contains(text: &str, part: &str) -> bool {
    let part = part.trim();
    if part.is_empty() || text.to_lowercase().contains(&part.to_lowercase()) { return true }
    let wide = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let flags = FIND_FROMSTART | LINGUISTIC_IGNORECASE.0 | LINGUISTIC_IGNOREDIACRITIC.0;
    unsafe { FindNLSStringEx(PCWSTR::null(), flags, &wide(text), &wide(part), None, None, None, LPARAM(0)) >= 0 }
}
/// Finds a language by its own name, its English name, its name in the language of Windows, or its code.
pub fn matches(code: &str, part: &str) -> bool {
    let name = |kind| unsafe {
        let mut b = [0u16; 128];
        let n = GetLocaleInfoEx(&HSTRING::from(code), kind, Some(&mut b)) as usize;
        String::from_utf16_lossy(&b[..n.saturating_sub(1)])
    };
    code.eq_ignore_ascii_case(part.trim()) || all().any(|(c, own)| c == code && contains(own, part))
        || contains(&name(LOCALE_SENGLISHLANGUAGENAME), part) || contains(&name(LOCALE_SLOCALIZEDLANGUAGENAME), part)
}

fn system() -> String {
    unsafe {
        let (mut count, mut len) = (0, 0);
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR::null(), &mut len).is_err() { return "en".into() }
        let mut b = vec![0u16; len as usize];
        if GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, PWSTR(b.as_mut_ptr()), &mut len).is_err() { return "en".into() }
        String::from_utf16_lossy(b.split(|c| *c == 0).next().unwrap_or_default())
    }
}
/// The table row for a Windows language name such as nl-BE, zh-TW or sr-Latn-RS.
fn find(name: &str) -> usize {
    let n = name.to_ascii_lowercase();
    let base = n.split('-').next().unwrap_or_default();
    let code = match base {
        "zh" if ["hant", "tw", "hk", "mo"].iter().any(|s| n.contains(s)) => "zh-hant",
        "zh" => "zh-hans",
        "pt" if n == "pt-br" => "pt-br",
        "pt" => "pt-pt",
        "no" | "nn" => "nb",
        "sr" | "bs" => "sr-latn",
        "fil" => "en",
        b => b,
    };
    rows().iter().position(|r| r[0].eq_ignore_ascii_case(code)).filter(|i| *i > 0).unwrap_or(1)
}
pub fn get(setting: &str) -> Lang {
    let name = if setting.eq_ignore_ascii_case("auto") || setting.is_empty() { system() } else { setting.to_string() };
    let row = rows()[find(&name)].clone();
    // The region of the system language decides how a date is written (26 December or December 26).
    let locale = if name.eq_ignore_ascii_case("en") { "en-GB".into() } else if row[0] == "en" && !name.starts_with("en") { "en-GB".into() } else { name };
    Lang { row, locale }
}
impl Lang {
    pub fn t(&self, key: &str) -> &'static str {
        let i = rows()[0].iter().position(|k| *k == key).unwrap_or_else(|| panic!("no text called {key}"));
        self.row[i]
    }
    pub fn weather(&self, code: i64) -> &'static str {
        self.t(match code {
            0 | 1 => "clear", 2 => "partly", 3..=44 => "overcast", 45..=50 => "fog", 51..=55 => "drizzle", 56..=60 | 66..=70 => "freezing",
            61..=65 => "rain", 71..=79 | 85..=94 => "snow", 80..=84 => "showers", _ => "thunder",
        })
    }
    /// Today, the way this language writes it: weekday, day and month.
    pub fn date(&self) -> String {
        unsafe {
            let locale = HSTRING::from(self.locale.as_str());
            let mut b = [0u16; 128];
            let n = GetLocaleInfoEx(&locale, LOCALE_SMONTHDAY, Some(&mut b)) as usize;
            let day = String::from_utf16_lossy(&b[..n.saturating_sub(1)]);
            let day = if day.is_empty() { "d MMMM".to_string() } else { day };
            let pattern = match self.row[0] {
                "zh-Hans" | "zh-Hant" | "ja" | "ko" | "hu" | "lt" | "lv" => format!("{day} dddd"),
                _ if day.starts_with('M') => format!("dddd, {day}"),
                _ => format!("dddd {day}"),
            };
            let now = GetLocalTime();
            let n = GetDateFormatEx(&locale, ENUM_DATE_FORMATS_FLAGS(0), Some(&now), &HSTRING::from(pattern), Some(&mut b), PCWSTR::null()) as usize;
            let s = String::from_utf16_lossy(&b[..n.saturating_sub(1)]);
            let mut c = s.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_is_complete() {
        let n = rows()[0].len();
        assert!(rows().len() > 30);
        for r in rows() {
            assert_eq!(r.len(), n, "{}", r[0]);
            assert!(r.iter().all(|f| !f.trim().is_empty()), "{}", r[0]);
        }
        for (code, _) in all() { assert_eq!(get(code).t("update").matches("{}").count(), 1, "{code}"); assert!(!get(code).date().is_empty()) }
    }
    #[test]
    fn languages_can_be_searched() {
        for (code, part) in [("de", "deut"), ("de", "German"), ("nl", "neder"), ("ja", "日本"), ("fr", "Franc"), ("nl", "")] { assert!(matches(code, part), "{code} {part}") }
        assert!(!matches("de", "zzz") && !matches("nl", "suomi"));
    }
    #[test]
    fn windows_names_find_their_language() {
        for (name, code) in [("nl-BE", "nl"), ("zh-TW", "zh-Hant"), ("zh-CN", "zh-Hans"), ("pt-BR", "pt-BR"), ("pt-PT", "pt-PT"), ("nn-NO", "nb"), ("sr-Latn-RS", "sr-Latn"), ("xx-YY", "en"), ("de-AT", "de")] {
            assert_eq!(rows()[find(name)][0], code, "{name}");
        }
    }
}
