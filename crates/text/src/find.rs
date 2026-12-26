use std::{iter, ops::Range};

pub fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    matches_in(text, query).collect()
}

pub fn matches_in(text: &str, query: &str) -> impl Iterator<Item = Range<usize>> {
    let fold = !query.chars().any(char::is_uppercase);
    let (hay, needle) = (text.as_bytes(), query.as_bytes());
    let mut at = 0;

    iter::from_fn(move || {
        if needle.is_empty() {
            return None;
        }

        while at + needle.len() <= hay.len() {
            let start = at;
            let window = &hay[start..start + needle.len()];
            let hit = if fold {
                window.eq_ignore_ascii_case(needle)
            } else {
                window == needle
            };

            if hit {
                at += needle.len();
                return Some(start..at);
            }

            at += 1;
        }

        None
    })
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
