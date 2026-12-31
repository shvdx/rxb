use super::*;

use crate::gh::{Note, Verdict};

const LABEL: &str = "reviewers  ";

#[derive(Debug, PartialEq, Eq)]
pub struct Reviewer {
    name: String,
    said: Verdict,
}

pub fn reviewers_of(notes: &[Note], asked: &[String], author: &str) -> Vec<Reviewer> {
    let mut reviewers: Vec<Reviewer> = Vec::new();

    for note in notes {
        let Some(said) = note.verdict.filter(|&said| said != Verdict::Pending) else {
            continue;
        };

        if note.author == author || asked.contains(&note.author) {
            continue;
        }

        let known = reviewers
            .iter_mut()
            .find(|reviewer| reviewer.name == note.author);

        match known {
            Some(reviewer) if said != Verdict::Commented => reviewer.said = said,
            Some(_) => {}
            None => reviewers.push(Reviewer {
                name: note.author.clone(),
                said,
            }),
        }
    }

    reviewers.sort_by_key(|reviewer| reviewer.said == Verdict::Commented);
    reviewers.extend(asked.iter().map(|name| Reviewer {
        name: name.clone(),
        said: Verdict::Waiting,
    }));

    reviewers
}

pub fn reviewer_lines(reviewers: &[Reviewer], width: usize) -> Vec<Line<'static>> {
    let muted = palette::muted();
    let indent = LABEL.width();
    let room = width.saturating_sub(indent + " ·".width());

    let mut lines = Vec::new();
    let mut spans = vec![Span::styled(LABEL, muted)];
    let mut used = 0;

    for Reviewer { name, said } in reviewers {
        let said = verdict_span(*said);
        let name = cut_end(name, room.saturating_sub(said.width() + 1).max(1));
        let cols = name.width() + 1 + said.width();

        if used > 0 && used + 3 + cols > room {
            spans.push(Span::styled(" ·", muted));
            lines.push(Line::from(spans));

            spans = vec![Span::raw(" ".repeat(indent))];
            used = 0;
        }

        if used > 0 {
            spans.push(Span::styled(" · ", muted));
            used += 3;
        }

        spans.extend([
            Span::styled(name, Style::new().fg(Color::Blue)),
            Span::raw(" "),
            said,
        ]);
        used += cols;
    }

    if used > 0 {
        lines.push(Line::from(spans));
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(author: &str, verdict: Option<Verdict>) -> Note {
        Note {
            id: "PRR_1".to_owned(),
            author: author.to_owned(),
            age: "1 hour ago".to_owned(),
            at: 0,

            verdict,
            body: String::new(),
            is_own: false,
        }
    }

    fn reviewer(name: &str, said: Verdict) -> Reviewer {
        Reviewer {
            name: name.to_owned(),
            said,
        }
    }

    #[test]
    fn the_last_word_counts_and_a_later_comment_takes_nothing_back() {
        let notes = [
            note("bot", Some(Verdict::Commented)),
            note("mia", Some(Verdict::ChangesRequested)),
            note("pat", Some(Verdict::Approved)),
            note("mia", Some(Verdict::Approved)),
            note("mia", Some(Verdict::Commented)),
            note("me", Some(Verdict::Commented)),
            note("bo", None),
            note("al", Some(Verdict::Pending)),
            note("sam", Some(Verdict::Commented)),
            note("sam", Some(Verdict::ChangesRequested)),
        ];
        let asked = ["pat", "acme/core"].map(str::to_owned);

        assert_eq!(
            reviewers_of(&notes, &asked, "me"),
            [
                reviewer("mia", Verdict::Approved),
                reviewer("sam", Verdict::ChangesRequested),
                reviewer("bot", Verdict::Commented),
                reviewer("pat", Verdict::Waiting),
                reviewer("acme/core", Verdict::Waiting),
            ]
        );
        assert!(reviewers_of(&[], &[], "me").is_empty());
    }

    #[test]
    fn many_reviewers_wrap_between_two_names() {
        let reviewers = [
            reviewer("mia", Verdict::Approved),
            reviewer("bo", Verdict::ChangesRequested),
            reviewer("a-name-that-is-much-too-long", Verdict::Waiting),
        ];
        let text = |width: usize| -> Vec<String> {
            let lines = reviewer_lines(&reviewers, width);

            assert!(width < 32 || lines.iter().all(|line| line.width() <= width));

            lines.iter().map(Line::to_string).collect()
        };

        assert_eq!(
            text(50),
            [
                "reviewers  mia approved · bo changes requested ·",
                "           a-name-that-is-much-too-long waiting",
            ]
        );
        assert_eq!(
            text(36),
            [
                "reviewers  mia approved ·",
                "           bo changes requested ·",
                "           a-name-that-is… waiting",
            ]
        );
        assert_eq!(text(200).len(), 1);
        assert_eq!(text(5).len(), 3);
        assert!(reviewer_lines(&[], 80).is_empty());

        for width in 32..90 {
            text(width);
        }
    }
}
