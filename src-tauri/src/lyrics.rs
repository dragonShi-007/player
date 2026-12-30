use serde_json::Value;

pub fn valid_language(code: &str) -> bool {
    let languages: Value =
        serde_json::from_str(include_str!("../../src/learning/lyrics-languages.json"))
            .expect("invalid lyrics languages");
    languages[code].is_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supported_languages_are_distinct_from_detection_modes() {
        assert!(valid_language("ja"));
        assert!(valid_language("en"));
        assert!(!valid_language("auto"));
        assert!(!valid_language("mixed"));
        assert!(!valid_language("unknown"));
    }
}
