use std::ops::Range;

use similar::{DiffTag, capture_diff_slices};

pub fn emphasis(lines: &[super::Line]) -> Vec<Vec<Range<usize>>> {
    let mut out = vec![Vec::new(); lines.len()];
    let mut i = 0;

    while i < lines.len() {
        let dels = i;
        while i < lines.len() && matches!(lines[i], super::Line::Del { .. }) {
            i += 1;
        }

        let adds = i;
        while i < lines.len() && matches!(lines[i], super::Line::Add { .. }) {
            i += 1;
        }

        if i == dels {
            i += 1;
            continue;
        }

        for (o, n) in (dels..adds).zip(adds..i) {
            let (super::Line::Del { line: old, .. }, super::Line::Add { line: new, .. }) =
                (&lines[o], &lines[n])
            else {
                unreachable!()
            };

            (out[o], out[n]) = changed(old, new);
        }
    }

    out
}

fn changed(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (a, b) = (tokens(old), tokens(new));
    let (at_a, at_b) = (starts(&a), starts(&b));
    let (mut ra, mut rb) = (Vec::new(), Vec::new());

    for op in capture_diff_slices(similar::Algorithm::Myers, &a, &b) {
        let (tag, ia, ib) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            continue;
        }

        if !ia.is_empty() {
            ra.push(at_a[ia.start]..at_a[ia.end]);
        }

        if !ib.is_empty() {
            rb.push(at_b[ib.start]..at_b[ib.end]);
        }
    }

    (ra, rb)
}

fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut word: Option<usize> = None;

    for (i, c) in text.char_indices() {
        if c.is_alphanumeric() || c == '_' {
            word.get_or_insert(i);
            continue;
        }

        if let Some(s) = word.take() {
            out.push(&text[s..i]);
        }

        out.push(&text[i..i + c.len_utf8()]);
    }

    if let Some(s) = word {
        out.push(&text[s..]);
    }

    out
}

fn starts(tokens: &[&str]) -> Vec<usize> {
    let mut out = Vec::with_capacity(tokens.len() + 1);
    let mut at = 0;
    out.push(at);

    for t in tokens.iter() {
        at += t.len();
        out.push(at);
    }

    out
}
