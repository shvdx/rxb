use super::*;

use std::sync::mpsc::Receiver;

use crate::gh::{self, Edit, Posted, Thread, ThreadAct, Threads};

const THREAD_COLS_MAX: u16 = 84;
const THREAD_MARK_COLS: usize = 2;

pub struct ThreadPick {
    threads: Vec<usize>,
    at: usize,
}

pub struct Acting {
    pub doing: &'static str,
    pub started: &'static str,
    done: &'static str,
    failed: &'static str,

    body: String,
    receiver: Receiver<Posted<Threads>>,
}

impl ThreadPick {
    pub fn new(threads: Vec<usize>) -> ThreadPick {
        assert!(!threads.is_empty());

        ThreadPick { threads, at: 0 }
    }

    fn follow(&self, old: &[Thread], fresh: &[Thread]) -> Option<ThreadPick> {
        let place = |&index: &usize| {
            let id = &old[index].id;

            fresh.iter().position(|thread| thread.id == *id)
        };
        let picked = place(&self.threads[self.at])?;

        let threads: Vec<usize> = self.threads.iter().filter_map(place).collect();
        let at = threads.iter().position(|&index| index == picked)?;

        Some(ThreadPick { threads, at })
    }
}

pub fn editing(number: u32, edit: Edit, new: String) -> Acting {
    Acting {
        doing: "changing the comment",
        started: "changing the comment",
        done: "comment changed",
        failed: "comment not changed",

        body: new.clone(),
        receiver: gh::edit_reply(diff::root(), number, edit, new),
    }
}

#[cfg(test)]
impl Acting {
    pub fn sample(receiver: Receiver<Posted<Threads>>) -> Acting {
        Acting {
            doing: "replying",
            started: "sending the reply",
            done: "reply sent",
            failed: "reply not sent",

            body: String::new(),
            receiver,
        }
    }
}

pub fn acting(number: u32, thread: &Thread, act: ThreadAct) -> Acting {
    let (doing, started, done, failed) = match act {
        ThreadAct::Reply(_) => (
            "replying",
            "sending the reply",
            "reply sent",
            "reply not sent",
        ),
        ThreadAct::Resolve => (
            "resolving",
            "resolving the thread",
            "thread resolved",
            "thread not resolved",
        ),
        ThreadAct::Unresolve => (
            "unresolving",
            "unresolving the thread",
            "thread unresolved",
            "thread not unresolved",
        ),
    };
    let body = match &act {
        ThreadAct::Reply(body) => body.clone(),
        ThreadAct::Resolve | ThreadAct::Unresolve => String::new(),
    };
    let receiver = gh::act_on_thread(diff::root(), number, thread.id.clone(), act);

    Acting {
        doing,
        started,
        done,
        failed,
        body,
        receiver,
    }
}

pub fn sync_acting(
    acting: &mut Option<Acting>,
    threads: &mut Threads,
    pick: &mut Option<ThreadPick>,
) -> Option<Synced> {
    let acted = gh::answer(&acting.as_ref()?.receiver)?;
    let Acting {
        done, failed, body, ..
    } = acting.take().expect("acting is running");

    Some(match acted {
        Ok(Ok(fresh)) => {
            *pick = pick
                .take()
                .and_then(|pick| pick.follow(&threads.list, &fresh.list));
            *threads = fresh;
            Synced::Notice(done.to_owned())
        }
        Ok(Err(err)) => Synced::Notice(stale(done, &err)),
        Err(err) => not_sent(failed, &err, &body),
    })
}

pub fn threads_at_cursor(patch: &Patch, nav: Nav, threads: &[Thread]) -> Vec<usize> {
    let count = if nav.is_split {
        patch.rows.len()
    } else {
        patch.lines.len()
    };

    if nav.cursor >= count {
        return Vec::new();
    }

    let shown = shown_lines(patch, nav, nav.cursor);

    threads
        .iter()
        .enumerate()
        .filter(|(_, thread)| !thread.is_outdated)
        .filter(|(_, thread)| {
            line_at(patch, &thread.path, thread.end).is_some_and(|at| shown.contains(&at))
        })
        .map(|(index, _)| index)
        .collect()
}

pub fn thread_key(pick: &mut Option<ThreadPick>, threads: &[Thread], code: KeyCode) -> PullFlow {
    let Some(picked) = pick.as_mut() else {
        return PullFlow::Done;
    };

    let index = picked.threads[picked.at];
    let thread = &threads[index];

    match code {
        KeyCode::Char('j') | KeyCode::Down => {
            picked.at = (picked.at + 1).min(picked.threads.len() - 1);
            PullFlow::Done
        }
        KeyCode::Char('k') | KeyCode::Up => {
            picked.at = picked.at.saturating_sub(1);
            PullFlow::Done
        }
        KeyCode::Char('r') if thread.can_reply => {
            *pick = None;
            PullFlow::Reply(index, reply_template(thread))
        }
        KeyCode::Char('r') => PullFlow::Notice("you can't reply to this thread".to_owned()),
        KeyCode::Char('x') => {
            let act = if thread.is_resolved {
                (thread.can_unresolve, ThreadAct::Unresolve)
            } else {
                (thread.can_resolve, ThreadAct::Resolve)
            };

            match act {
                (true, act) => {
                    *pick = None;
                    PullFlow::Act(index, act)
                }
                (false, _) => PullFlow::Notice("you can't change this thread".to_owned()),
            }
        }
        KeyCode::Esc | KeyCode::Enter | KeyCode::Char('q') => {
            *pick = None;
            PullFlow::Done
        }
        _ => PullFlow::Done,
    }
}

fn reply_template(thread: &Thread) -> String {
    let quoted: Vec<String> = thread
        .comments
        .iter()
        .flat_map(|comment| {
            let head = format!("# {} wrote:", comment.author);
            let body = comment.body.lines().map(|line| format!("#   {line}"));

            iter::once(head).chain(body)
        })
        .collect();

    format!(
        "\n# Reply on {}; it posts right away.\n{COMMENT_HEAD}\n#\n{}\n",
        span_label(&thread_span(thread)),
        quoted.join("\n")
    )
}

pub fn thread_span(thread: &Thread) -> LineSpan {
    LineSpan {
        path: thread.path.clone(),
        start: thread.start,
        end: thread.end,
    }
}

pub fn draw_thread_pick(frame: &mut Frame, area: Rect, pick: &ThreadPick, threads: &[Thread]) {
    let width = THREAD_COLS_MAX.min(area.width.saturating_sub(4));
    let cols = (width as usize).saturating_sub(2 + THREAD_MARK_COLS);
    let (rows, ranges) = pick_rows(pick, threads, cols);

    let height = (rows.len() as u16 + 2).min(area.height.saturating_sub(4));
    let shown = height.saturating_sub(2) as usize;
    let picked = ranges[pick.at].clone();
    let top = if picked.end > shown {
        picked.start.min(picked.end - shown)
    } else {
        0
    };

    let first = &threads[pick.threads[0]];
    let mut title = span_label(&thread_span(first));

    if pick.threads.len() > 1 {
        title.push_str(&format!(" · {} threads", pick.threads.len()));
    }

    let popup = centered(area, width, height);
    let inner = draw_popup(frame, popup, &title);

    for (y, row) in (inner.y..inner.bottom()).zip(&rows[top..]) {
        frame.render_widget(row, row_rect(inner, y));
    }

    let thread = &threads[pick.threads[pick.at]];
    let resolve = if thread.is_resolved {
        "unresolve"
    } else {
        "resolve"
    };
    let hints = format!(" j/k thread · r reply · x {resolve} · esc close ");
    let footer = Rect {
        x: popup.x + 2,
        y: popup.bottom().saturating_sub(1),
        width: popup.width.saturating_sub(4),
        height: 1,
    };

    frame.render_widget(Line::styled(hints, palette::muted()), footer);
}

fn pick_rows(
    pick: &ThreadPick,
    threads: &[Thread],
    cols: usize,
) -> (Vec<Line<'static>>, Vec<Range<usize>>) {
    let muted = palette::muted();

    let mut rows = Vec::new();
    let mut ranges = Vec::new();

    for (k, &index) in pick.threads.iter().enumerate() {
        let thread = &threads[index];
        let mark = if k == pick.at {
            Span::styled("▌ ", Style::new().fg(Color::Blue))
        } else {
            Span::raw("  ")
        };
        let start = rows.len();

        for (j, comment) in thread.comments.iter().enumerate() {
            let resolved = if j == 0 && thread.is_resolved {
                " · resolved"
            } else {
                ""
            };

            rows.push(Line::from(vec![
                mark.clone(),
                Span::styled(comment.author.clone(), Style::new().fg(Color::Blue)),
                Span::styled(format!(" · {}{resolved}", comment.age), muted),
            ]));

            for piece in word_wrap(&comment.body, cols) {
                rows.push(Line::from(vec![mark.clone(), Span::raw(piece)]));
            }
        }

        ranges.push(start..rows.len());
        rows.push(Line::raw(""));
    }

    rows.pop();

    assert_eq!(ranges.len(), pick.threads.len());

    (rows, ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::review::Side;

    const PATCH: &str = "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,3 +1,3 @@\n a\n-b\n+c\n d\n";

    fn threads() -> Vec<Thread> {
        let mut gone = Thread::sample("f", (Side::Right, 3), "gone");

        gone.is_outdated = true;

        vec![
            Thread::sample("f", (Side::Right, 3), "first"),
            gone,
            Thread::sample("f", (Side::Left, 2), "old b"),
            Thread::sample("f", (Side::Right, 3), "second"),
        ]
    }

    #[test]
    fn the_cursor_line_picks_its_open_threads() {
        let screen = Screen::new(Patch::new(diff::parse(PATCH)));
        let mut nav = screen.nav;
        let line = |code_text: &str| {
            screen
                .patch
                .lines
                .iter()
                .position(|line| code(line) == Some(code_text))
                .expect("line")
        };

        nav.cursor = line("d");
        assert_eq!(threads_at_cursor(&screen.patch, nav, &threads()), [0, 3]);

        nav.cursor = line("b");
        assert_eq!(threads_at_cursor(&screen.patch, nav, &threads()), [2]);

        nav.cursor = line("a");
        assert!(threads_at_cursor(&screen.patch, nav, &threads()).is_empty());

        nav.cursor = screen.patch.lines.len();
        assert!(threads_at_cursor(&screen.patch, nav, &threads()).is_empty());
    }

    #[test]
    fn popup_keys_move_reply_and_resolve() {
        let mut threads = threads();
        let mut pick = Some(ThreadPick::new(vec![0, 3]));

        assert_eq!(
            thread_key(&mut pick, &threads, KeyCode::Char('j')),
            PullFlow::Done
        );
        assert_eq!(
            thread_key(&mut pick, &threads, KeyCode::Char('j')),
            PullFlow::Done
        );
        assert_eq!(pick.as_ref().map(|pick| pick.at), Some(1));
        assert_eq!(
            thread_key(&mut pick, &threads, KeyCode::Char('x')),
            PullFlow::Act(3, ThreadAct::Resolve)
        );
        assert!(pick.is_none());

        threads[0].is_resolved = true;
        pick = Some(ThreadPick::new(vec![0]));
        assert_eq!(
            thread_key(&mut pick, &threads, KeyCode::Char('x')),
            PullFlow::Act(0, ThreadAct::Unresolve)
        );

        threads[0].can_reply = false;
        pick = Some(ThreadPick::new(vec![0]));
        assert_eq!(
            thread_key(&mut pick, &threads, KeyCode::Char('r')),
            PullFlow::Notice("you can't reply to this thread".to_owned())
        );
        assert!(pick.is_some());
        assert_eq!(
            thread_key(&mut pick, &threads, KeyCode::Esc),
            PullFlow::Done
        );
        assert!(pick.is_none());

        pick = Some(ThreadPick::new(vec![3]));

        let PullFlow::Reply(3, template) = thread_key(&mut pick, &threads, KeyCode::Char('r'))
        else {
            panic!("expected a reply");
        };

        assert!(template.starts_with("\n# Reply on f R3; it posts right away.\n"));
        assert!(template.ends_with("# al wrote:\n#   second\n"));
        assert_eq!(comment_body(&template), "");
    }

    #[test]
    fn an_open_popup_follows_its_thread_into_a_new_list() {
        let threads = |ids: &[&str]| -> Vec<Thread> {
            ids.iter()
                .map(|&id| Thread {
                    id: id.to_owned(),
                    ..Thread::sample("f", (Side::Right, 3), id)
                })
                .collect()
        };
        let old = threads(&["a", "b", "c", "d"]);
        let pick = ThreadPick {
            threads: vec![1, 2, 3],
            at: 1,
        };
        let follow = |ids: &[&str]| {
            let pick = pick.follow(&old, &threads(ids))?;

            Some((pick.threads, pick.at))
        };

        assert_eq!(follow(&["a", "b", "c", "d"]), Some((vec![1, 2, 3], 1)));
        assert_eq!(follow(&["c", "d"]), Some((vec![0, 1], 0)));
        assert_eq!(follow(&["d", "new", "c", "b"]), Some((vec![3, 2, 0], 1)));
        assert_eq!(follow(&["a", "b", "d"]), None);
        assert_eq!(follow(&[]), None);
    }

    #[test]
    fn a_finished_thread_change_replaces_the_threads_or_reports() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut threads = Threads {
            list: threads(),
            hidden: 2,
            viewer: String::new(),
        };
        let mut acting = Some(Acting {
            doing: "resolving",
            started: "resolving the thread",
            done: "thread resolved",
            failed: "thread not resolved",
            body: String::new(),
            receiver,
        });

        assert_eq!(sync_acting(&mut acting, &mut threads, &mut None), None);

        sender.send(Ok(Ok(Threads::default()))).expect("send");

        assert_eq!(
            sync_acting(&mut acting, &mut threads, &mut None),
            Some(Synced::Notice("thread resolved".to_owned()))
        );
        assert!(threads.list.is_empty());
        assert_eq!(threads.hidden, 0);
        assert!(acting.is_none());

        let (sender, receiver) = std::sync::mpsc::channel();

        acting = Some(Acting::sample(receiver));
        sender
            .send(Err(io::Error::other("GraphQL: no")))
            .expect("send");

        assert_eq!(
            sync_acting(&mut acting, &mut threads, &mut None),
            Some(Synced::Failed {
                title: "reply not sent".to_owned(),
                text: "GraphQL: no".to_owned(),
            })
        );
    }

    #[test]
    fn popup_rows_mark_the_picked_thread() {
        let mut threads = threads();

        threads[3].is_resolved = true;

        let pick = ThreadPick {
            threads: vec![0, 3],
            at: 1,
        };
        let (rows, ranges) = pick_rows(&pick, &threads, 40);
        let text: Vec<String> = rows.iter().map(Line::to_string).collect();

        assert_eq!(
            text,
            [
                "  al · 1 hour ago",
                "  first",
                "",
                "▌ al · 1 hour ago · resolved",
                "▌ second",
            ]
        );
        assert_eq!(ranges, [0..2, 3..5]);
    }
}
