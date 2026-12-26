//! The launcher's texts in the player's language: the English text is the key, as in `launcher/`.

use std::collections::HashMap;
use std::sync::OnceLock;

const LANGUAGES: &[(&str, &str)] = &[("fr", include_str!("../lang/fr.json"))];

static TEXTS: OnceLock<HashMap<String, String>> = OnceLock::new();

/// Picks the language of `locale` (`fr`, `fr-FR`, `fr_CA`); English when it isn't translated. The
/// first call wins.
pub fn set_locale(locale: &str) {
    let _ = TEXTS.set(texts(locale));
}

fn texts(locale: &str) -> HashMap<String, String> {
    let language = locale.split(['-', '_']).next().unwrap_or_default();
    LANGUAGES
        .iter()
        .find(|(code, _)| code.eq_ignore_ascii_case(language))
        .and_then(|(_, json)| serde_json::from_str(json).ok())
        .unwrap_or_default()
}

pub fn tr(text: &str) -> String {
    TEXTS
        .get()
        .and_then(|texts| texts.get(text))
        .map_or_else(|| text.to_owned(), Clone::clone)
}

/// [`tr`] with each `{name}` replaced by its value.
pub fn trf(text: &str, args: &[(&str, &str)]) -> String {
    let mut out = tr(text);
    for (name, value) in args {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_translation_keeps_every_argument() {
        let names = |text: &str| {
            let mut found: Vec<String> = text
                .split('{')
                .skip(1)
                .filter_map(|rest| rest.split_once('}').map(|(name, _)| name.to_owned()))
                .collect();
            found.sort();
            found
        };
        for (code, _) in LANGUAGES {
            let texts = texts(code);
            assert!(!texts.is_empty(), "{code} doesn't parse");
            for (english, translated) in texts {
                assert_eq!(names(&english), names(&translated), "{code}: {english}");
            }
        }
    }
}
