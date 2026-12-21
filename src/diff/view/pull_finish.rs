use super::*;

use std::sync::mpsc::{Receiver, TryRecvError};

use crate::diff::gh::{self, Finish};

const FINISH_PICK: &str = " m merge · s squash · r rebase · x close · esc cancel ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FinishAsk {
    Pick,
    Confirm(Finish),
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum FinishStep {
    Ask(FinishAsk),
    Go(Finish),
    Cancel,
}

pub(super) struct Finishing {
    pub(super) doing: &'static str,
    done: &'static str,
    failed: &'static str,
    receiver: Receiver<io::Result<()>>,
}

pub(super) fn finish_key(ask: FinishAsk, code: KeyCode) -> FinishStep {
    let confirm = |finish| FinishStep::Ask(FinishAsk::Confirm(finish));

    match (ask, code) {
        (FinishAsk::Pick, KeyCode::Char('m')) => confirm(Finish::Merge),
        (FinishAsk::Pick, KeyCode::Char('s')) => confirm(Finish::Squash),
        (FinishAsk::Pick, KeyCode::Char('r')) => confirm(Finish::Rebase),
        (FinishAsk::Pick, KeyCode::Char('x')) => confirm(Finish::Close),
        (FinishAsk::Confirm(finish), KeyCode::Enter) => FinishStep::Go(finish),
        _ => FinishStep::Cancel,
    }
}

pub(super) fn finishing(number: u32, finish: Finish) -> Finishing {
    let (doing, done, failed) = match finish {
        Finish::Merge => ("merging", "merged", "merge failed"),
        Finish::Squash => ("squashing", "squashed and merged", "squash failed"),
        Finish::Rebase => ("rebasing", "rebased and merged", "rebase failed"),
        Finish::Close => ("closing", "closed", "close failed"),
    };

    Finishing {
        doing,
        done,
        failed,
        receiver: gh::finish_pr(diff::root(), number, finish),
    }
}

pub(super) fn sync_finishing(finishing: &mut Option<Finishing>) -> Option<Result<String, Synced>> {
    let running = finishing.as_ref()?;
    let sent = match running.receiver.try_recv() {
        Ok(sent) => sent,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err(io::Error::other("gh stopped")),
    };
    let Finishing { done, failed, .. } = finishing.take().expect("finishing is running");

    Some(match sent {
        Ok(()) => Ok(done.to_owned()),
        Err(err) => Err(Synced::Failed {
            title: failed.to_owned(),
            text: err.to_string(),
        }),
    })
}

pub(super) fn finish_question(ask: FinishAsk, number: u32, base: &str) -> String {
    assert!(number > 0);

    let question = match ask {
        FinishAsk::Pick => return FINISH_PICK.to_owned(),
        FinishAsk::Confirm(Finish::Merge) => format!("merge #{number} into {base}?"),
        FinishAsk::Confirm(Finish::Squash) => format!("squash #{number} into {base}?"),
        FinishAsk::Confirm(Finish::Rebase) => format!("rebase #{number} onto {base}?"),
        FinishAsk::Confirm(Finish::Close) => format!("close #{number} without merging?"),
    };

    format!(" {question} enter confirms · esc cancels ")
}

pub(super) fn draw_finish_ask(frame: &mut Frame, area: Rect, text: &str, number: u32) {
    let width = (text.width() as u16 + 2).min(area.width);
    let popup = centered(area, width, 3.min(area.height));
    let inner = draw_popup(frame, popup, &format!("finish #{number}"));

    frame.render_widget(Line::raw(text.to_owned()), inner);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pick_asks_before_it_goes() {
        let picked = finish_key(FinishAsk::Pick, KeyCode::Char('s'));

        assert_eq!(picked, FinishStep::Ask(FinishAsk::Confirm(Finish::Squash)));
        assert_eq!(
            finish_key(FinishAsk::Confirm(Finish::Squash), KeyCode::Enter),
            FinishStep::Go(Finish::Squash)
        );
        assert_eq!(
            finish_key(FinishAsk::Confirm(Finish::Squash), KeyCode::Char('y')),
            FinishStep::Cancel
        );
        assert_eq!(
            finish_key(FinishAsk::Pick, KeyCode::Esc),
            FinishStep::Cancel
        );
        assert_eq!(
            finish_key(FinishAsk::Pick, KeyCode::Enter),
            FinishStep::Cancel
        );
        assert_eq!(
            finish_question(FinishAsk::Confirm(Finish::Close), 12, "main"),
            " close #12 without merging? enter confirms · esc cancels "
        );
        assert_eq!(
            finish_question(FinishAsk::Confirm(Finish::Rebase), 12, "main"),
            " rebase #12 onto main? enter confirms · esc cancels "
        );
    }

    #[test]
    fn a_finished_merge_reports_or_fails() {
        let (sender, receiver) = std::sync::mpsc::channel();
        let mut running = Some(Finishing {
            doing: "squashing",
            done: "squashed and merged",
            failed: "squash failed",
            receiver,
        });

        assert!(sync_finishing(&mut running).is_none());

        sender
            .send(Err(io::Error::other("GraphQL: not mergeable")))
            .expect("send");

        assert_eq!(
            sync_finishing(&mut running),
            Some(Err(Synced::Failed {
                title: "squash failed".to_owned(),
                text: "GraphQL: not mergeable".to_owned(),
            }))
        );
        assert!(running.is_none());
    }
}
