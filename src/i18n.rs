use topcoat::{
    context::Cx,
    router::request::{headers, uri},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Chinese,
    English,
}

impl Language {
    pub fn from_code(code: &str) -> Self {
        if code.eq_ignore_ascii_case("en") {
            Self::English
        } else {
            Self::Chinese
        }
    }

    pub const fn code(self) -> &'static str {
        match self {
            Self::Chinese => "zh",
            Self::English => "en",
        }
    }

    pub const fn html_lang(self) -> &'static str {
        match self {
            Self::Chinese => "zh-CN",
            Self::English => "en",
        }
    }

    pub const fn text(self, chinese: &'static str, english: &'static str) -> &'static str {
        match self {
            Self::Chinese => chinese,
            Self::English => english,
        }
    }
}

pub fn language_from_request(cx: &Cx) -> Language {
    if let Some(code) = query_language(uri(cx).query()) {
        return Language::from_code(code);
    }

    headers(cx)
        .get("accept-language")
        .and_then(|value| value.to_str().ok())
        .and_then(accept_language)
        .unwrap_or(Language::Chinese)
}

pub fn language_href(path: &str, language: Language) -> String {
    format!("{path}?lang={}", language.code())
}

fn query_language(query: Option<&str>) -> Option<&str> {
    query?.split('&').find_map(|part| {
        let (key, value) = part.split_once('=')?;
        (key == "lang" && (value.eq_ignore_ascii_case("zh") || value.eq_ignore_ascii_case("en")))
            .then_some(value)
    })
}

fn accept_language(value: &str) -> Option<Language> {
    let mut best = None;

    for (index, part) in value.split(',').enumerate() {
        let mut pieces = part.split(';');
        let language = pieces.next()?.trim();
        let code = language.split('-').next()?.to_ascii_lowercase();
        let language = match code.as_str() {
            "en" => Language::English,
            "zh" => Language::Chinese,
            _ => continue,
        };
        let quality = pieces
            .find_map(|parameter| parameter.trim().strip_prefix("q="))
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(1.0);

        if quality <= 0.0 {
            continue;
        }

        let replace = best.is_none_or(|(best_quality, best_index, _)| {
            quality > best_quality || (quality == best_quality && index < best_index)
        });
        if replace {
            best = Some((quality, index, language));
        }
    }

    best.map(|(_, _, language)| language)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::field_reassign_with_default)]

    use super::*;

    #[test]
    fn explicit_language_codes_are_case_insensitive() {
        assert_eq!(Language::from_code("EN"), Language::English);
        assert_eq!(Language::from_code("zh"), Language::Chinese);
    }

    #[test]
    fn accept_language_prefers_quality_then_header_order() {
        assert_eq!(
            accept_language("en-US;q=0.8,zh-CN;q=1"),
            Some(Language::Chinese)
        );
        assert_eq!(
            accept_language("en-US;q=1,zh-CN;q=1"),
            Some(Language::English)
        );
    }
}
