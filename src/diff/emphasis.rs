use std::ops::Range;

use similar::{Algorithm, DiffTag, capture_diff_slices};

use super::Line;

pub fn marks(lines: &[Line]) -> Vec<Vec<Range<usize>>> {
    let mut out = vec![Vec::new(); lines.len()];
    let mut i = 0;

    while i < lines.len() {
        let dels = i;

        while i < lines.len() && matches!(lines[i], Line::Del { .. }) {
            i += 1;
        }

        let adds = i;

        while i < lines.len() && matches!(lines[i], Line::Add { .. }) {
            i += 1;
        }

        if i == dels {
            i += 1;
            continue;
        }

        for (del, add) in (dels..adds).zip(adds..i) {
            let (Line::Del { line: old, .. }, Line::Add { line: new, .. }) =
                (&lines[del], &lines[add])
            else {
                unreachable!("pairs hold a removed and an added line")
            };

            (out[del], out[add]) = changed(old, new);
        }
    }

    out
}

fn changed(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (old_tokens, new_tokens) = (tokens(old), tokens(new));
    let (old_starts, new_starts) = (starts(&old_tokens), starts(&new_tokens));
    let (mut old_marks, mut new_marks) = (Vec::new(), Vec::new());

    for op in capture_diff_slices(Algorithm::Myers, &old_tokens, &new_tokens) {
        let (tag, old_span, new_span) = op.as_tag_tuple();

        if tag == DiffTag::Equal {
            continue;
        }

        if !old_span.is_empty() {
            old_marks.push(old_starts[old_span.start]..old_starts[old_span.end]);
        }

        if !new_span.is_empty() {
            new_marks.push(new_starts[new_span.start]..new_starts[new_span.end]);
        }
    }

    (old_marks, new_marks)
}

fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut word: Option<usize> = None;

    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() || c == '_' {
            word.get_or_insert(i);
            continue;
        }

        if let Some(start) = word.take() {
            out.push(&text[start..i]);
        }

        out.push(&text[i..i + c.len_utf8()]);
    }

    if let Some(start) = word {
        out.push(&text[start..]);
    }

    out
}

fn starts(tokens: &[&str]) -> Vec<usize> {
    let mut out = Vec::with_capacity(tokens.len() + 1);
    let mut at = 0;

    out.push(at);

    for token in tokens {
        at += token.len();
        out.push(at);
    }

    out
}
