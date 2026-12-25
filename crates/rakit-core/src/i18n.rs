//! UI translation. English text is the key; Bahasa Indonesia comes from RaKit's own
//! dictionary (`assets/locales/id.json`, carried over from the legacy app's `id.ts`).
//! Missing keys fall back to English, so new strings never show as blanks.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

const ID: &str = include_str!("../assets/locales/id.json");

static LANGUAGE: RwLock<Language> = RwLock::new(Language::English);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Language {
    English,
    Indonesian,
}

impl Language {
    pub fn from_code(code: &str) -> Self {
        match code {
            "id" => Self::Indonesian,
            _ => Self::English,
        }
    }
}

/// Switch the UI language. Callers re-render windows afterwards.
pub fn set_language(language: Language) {
    if let Ok(mut current) = LANGUAGE.write() {
        *current = language;
    }
}

pub fn language() -> Language {
    LANGUAGE
        .read()
        .map(|current| *current)
        .unwrap_or(Language::English)
}

fn dictionary() -> &'static HashMap<&'static str, &'static str> {
    static DICT: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    DICT.get_or_init(|| {
        let parsed: HashMap<String, String> =
            serde_json::from_str(ID).expect("bundled id.json is valid");
        parsed
            .into_iter()
            .map(|(key, value)| {
                let key: &'static str = Box::leak(key.into_boxed_str());
                let value: &'static str = Box::leak(value.into_boxed_str());
                (key, value)
            })
            .collect()
    })
}

/// Translate a UI string. Returns the English text when no translation applies.
pub fn t(text: &'static str) -> &'static str {
    match language() {
        Language::English => text,
        Language::Indonesian => dictionary().get(text).copied().unwrap_or(text),
    }
}

/// Translate text only known at run time, such as a backend error.
pub fn translate(text: &str) -> String {
    match language() {
        Language::English => text,
        Language::Indonesian => dictionary().get(text).copied().unwrap_or(text),
    }
    .to_owned()
}

/// Translate a string with `{0}`, `{1}`, … placeholders and fill them in.
pub fn tf(text: &'static str, args: &[&str]) -> String {
    let mut out = t(text).to_owned();
    for (index, arg) in args.iter().enumerate() {
        out = out.replace(&format!("{{{index}}}"), arg);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_and_falls_back() {
        set_language(Language::Indonesian);
        assert_eq!(t("Cancel"), dictionary()["Cancel"]);
        assert_eq!(
            t("Not in the dictionary at all"),
            "Not in the dictionary at all"
        );
        assert_eq!(
            tf("Signal sent to {0}.", &["zsh"]),
            dictionary()["Signal sent to {0}."].replace("{0}", "zsh")
        );
        set_language(Language::English);
        assert_eq!(t("Cancel"), "Cancel");
    }
}
