use std::{ops::Range, sync::RwLock};

static QUERY: RwLock<String> = RwLock::new(String::new());

pub fn set(query: &str) {
    let mut current = QUERY.write().expect("query lock");

    current.clear();
    current.push_str(query);
}

pub fn query() -> String {
    QUERY.read().expect("query lock").clone()
}

pub fn ranges(text: &str) -> Vec<Range<usize>> {
    matches(text, &QUERY.read().expect("query lock"))
}

pub fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }

    let fold = !query.chars().any(char::is_uppercase);
    let (hay, needle) = (text.as_bytes(), query.as_bytes());
    let mut out = Vec::new();
    let mut at = 0;

    while at + needle.len() <= hay.len() {
        let window = &hay[at..at + needle.len()];
        let hit = if fold {
            window.eq_ignore_ascii_case(needle)
        } else {
            window == needle
        };

        if hit {
            out.push(at..at + needle.len());
            at += needle.len();
        } else {
            at += 1;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_case_and_non_overlapping() {
        assert_eq!(matches("Foo foo FOO", "foo"), [0..3, 4..7, 8..11]);
        assert_eq!(matches("Foo foo FOO Foo", "Foo"), [0..3, 12..15]);
        assert_eq!(matches("aaaa", "aa"), [0..2, 2..4]);
        assert_eq!(matches("é é", "é"), [0..2, 3..5]);
        assert!(matches("abc", "").is_empty());
    }
}
