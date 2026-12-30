use super::*;

use std::sync::mpsc::Receiver;

use crate::gh::{self, Checks, Run, RunSteps};

const STEP_INDENT: &str = "      ";

pub struct Checklist {
    at: CheckRow,
    open: Vec<bool>,
    steps: Vec<Option<StepsLoad>>,
}

enum StepsLoad {
    Loading(Receiver<io::Result<RunSteps>>),
    Ready(RunSteps),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CheckRow {
    Workflow(usize),
    Run(usize),
    Step(usize, usize),
    Note(usize),
    Gap,
}

impl Checklist {
    pub fn new(runs: usize) -> Checklist {
        Checklist {
            at: CheckRow::Run(0),
            open: vec![false; runs],
            steps: iter::repeat_with(|| None).take(runs).collect(),
        }
    }

    pub fn pick_line(&mut self, runs: &[Run], line: usize) -> Option<bool> {
        let row = *check_rows(self, runs).get(line)?;

        if !matches!(row, CheckRow::Run(_) | CheckRow::Step(..)) {
            return None;
        }

        let was_picked = self.at == row;

        self.at = row;

        Some(was_picked)
    }

    pub fn is_loading(&self) -> bool {
        self.steps
            .iter()
            .any(|steps| matches!(steps, Some(StepsLoad::Loading(_))))
    }
}

pub fn sync_checklist(list: &mut Checklist) {
    for slot in &mut list.steps {
        let Some(StepsLoad::Loading(receiver)) = slot else {
            continue;
        };

        let Some(loaded) = gh::answer(receiver) else {
            continue;
        };

        *slot = Some(match loaded {
            Ok(steps) => StepsLoad::Ready(steps),
            Err(err) => StepsLoad::Failed(gh_failure(&err)),
        });
    }
}

pub fn checklist_lines(list: &Checklist, runs: &[Run]) -> (Vec<Line<'static>>, usize) {
    let rows = check_rows(list, runs);
    let select = Style::new().bg(palette::tints().select);
    let run_cols = runs
        .iter()
        .map(|run| text_cols(&run.name))
        .max()
        .unwrap_or(0);
    let step_cols = list
        .steps
        .iter()
        .filter_map(|steps| match steps {
            Some(StepsLoad::Ready(job)) => job.steps.iter().map(|step| text_cols(&step.name)).max(),
            _ => None,
        })
        .max()
        .unwrap_or(0);

    let lines = rows
        .iter()
        .map(|&row| {
            let line = row_line(list, runs, row, (run_cols, step_cols));

            if row == list.at {
                line.style(select)
            } else {
                line
            }
        })
        .collect();
    let cursor = rows.iter().position(|&row| row == list.at).unwrap_or(0);

    (lines, cursor)
}

fn check_rows(list: &Checklist, runs: &[Run]) -> Vec<CheckRow> {
    let mut workflows: Vec<&str> = Vec::new();

    for run in runs {
        if !workflows.contains(&run.workflow.as_str()) {
            workflows.push(&run.workflow);
        }
    }

    let mut rows = Vec::new();

    for workflow in workflows {
        let first = runs
            .iter()
            .position(|run| run.workflow == workflow)
            .expect("workflow listed from the runs");

        rows.push(CheckRow::Workflow(first));

        for (r, _) in runs
            .iter()
            .enumerate()
            .filter(|(_, run)| run.workflow == workflow)
        {
            rows.push(CheckRow::Run(r));

            if !list.open[r] {
                continue;
            }

            match &list.steps[r] {
                Some(StepsLoad::Ready(job)) if !job.steps.is_empty() => {
                    rows.extend((0..job.steps.len()).map(|k| CheckRow::Step(r, k)));
                }
                _ => rows.push(CheckRow::Note(r)),
            }
        }

        rows.push(CheckRow::Gap);
    }

    rows
}

fn row_line(list: &Checklist, runs: &[Run], row: CheckRow, cols: (usize, usize)) -> Line<'static> {
    let muted = palette::muted();

    match row {
        CheckRow::Workflow(r) => {
            let workflow = runs[r].workflow.as_str();
            let title = if workflow.is_empty() {
                "status"
            } else {
                workflow
            };

            Line::from(Span::styled(
                title.to_owned(),
                Style::new().add_modifier(Modifier::BOLD),
            ))
        }
        CheckRow::Run(r) => {
            let run = &runs[r];
            let fold = match (run.job, list.open[r]) {
                (None, _) => " ",
                (Some(_), false) => "▸",
                (Some(_), true) => "▾",
            };
            let name = padded(&run.name, cols.0);

            Line::from(vec![
                Span::raw("  "),
                Span::styled(fold, muted),
                Span::raw(" "),
                check_span(run.checks),
                Span::raw(format!(" {name}  ")),
                Span::styled(time_text(run.seconds, run.checks), muted),
            ])
        }
        CheckRow::Step(r, k) => {
            let Some(StepsLoad::Ready(job)) = &list.steps[r] else {
                unreachable!("step rows come from loaded steps");
            };
            let step = &job.steps[k];
            let name = padded(&step.name, cols.1);

            Line::from(vec![
                Span::raw(STEP_INDENT),
                check_span(step.checks),
                Span::styled(format!(" {:>2}", step.number), muted),
                Span::raw(format!(" {name}  ")),
                Span::styled(time_text(step.seconds, step.checks), muted),
            ])
        }
        CheckRow::Note(r) => {
            let note = match &list.steps[r] {
                Some(StepsLoad::Loading(_)) => "loading steps…",
                Some(StepsLoad::Failed(error)) => error.as_str(),
                Some(StepsLoad::Ready(_)) => "no steps",
                None => "",
            };

            Line::from(Span::styled(format!("{STEP_INDENT}{note}"), muted))
        }
        CheckRow::Gap => Line::raw(""),
    }
}

fn time_text(seconds: Option<u64>, checks: Checks) -> String {
    match (seconds, checks) {
        (Some(seconds), _) => duration_text(seconds),
        (None, Checks::Pending) => "running".to_owned(),
        (None, _) => String::new(),
    }
}

fn duration_text(seconds: u64) -> String {
    let (hours, minutes) = (seconds / 3600, seconds / 60 % 60);

    match (hours, minutes) {
        (0, 0) => format!("{seconds}s"),
        (0, _) => format!("{minutes}m {:02}s", seconds % 60),
        _ => format!("{hours}h {minutes:02}m"),
    }
}

pub fn checklist_key(list: &mut Checklist, runs: &[Run], code: KeyCode) -> PullFlow {
    let picks: Vec<CheckRow> = check_rows(list, runs)
        .into_iter()
        .filter(|row| matches!(row, CheckRow::Run(_) | CheckRow::Step(..)))
        .collect();
    let at = picks.iter().position(|&row| row == list.at).unwrap_or(0);

    match code {
        KeyCode::Esc => PullFlow::Close,
        KeyCode::Enter => enter_check(list, runs),
        _ => {
            if let Some(at) = moved(at, picks.len(), code) {
                list.at = picks[at];
            }

            PullFlow::Done
        }
    }
}

fn enter_check(list: &mut Checklist, runs: &[Run]) -> PullFlow {
    match list.at {
        CheckRow::Run(r) if r < runs.len() => match runs[r].job {
            Some(job) => {
                toggle_steps(list, r, job);
                PullFlow::Done
            }
            None if runs[r].url.is_empty() => PullFlow::Done,
            None => PullFlow::Open(runs[r].url.clone()),
        },
        CheckRow::Step(r, k) => match &list.steps[r] {
            Some(StepsLoad::Ready(job)) => {
                PullFlow::Open(format!("{}#step:{}:1", job.url, job.steps[k].number))
            }
            _ => PullFlow::Done,
        },
        _ => PullFlow::Done,
    }
}

fn toggle_steps(list: &mut Checklist, r: usize, job: u64) {
    list.open[r] = !list.open[r];

    let needs_load = matches!(list.steps[r], None | Some(StepsLoad::Failed(_)));

    if list.open[r] && needs_load {
        list.steps[r] = Some(StepsLoad::Loading(gh::load_steps(diff::root(), job)));
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn run(workflow: &str, name: &str, checks: Checks, job: Option<u64>) -> Run {
        Run {
            workflow: workflow.to_owned(),
            name: name.to_owned(),
            url: format!("https://ci.example/{name}"),
            job,

            checks,
            seconds: job.map(|_| 33),
        }
    }

    fn runs() -> Vec<Run> {
        vec![
            run("ci", "check (ubuntu)", Checks::Passed, Some(7)),
            run("", "deploy", Checks::Failed, None),
            run("ci", "check (macos)", Checks::Pending, Some(8)),
        ]
    }

    fn steps(url: &str) -> RunSteps {
        RunSteps {
            url: url.to_owned(),
            steps: vec![
                gh::Step {
                    number: 1,
                    name: "Set up job".to_owned(),
                    checks: Checks::Passed,
                    seconds: Some(2),
                },
                gh::Step {
                    number: 4,
                    name: "test".to_owned(),
                    checks: Checks::Failed,
                    seconds: Some(65),
                },
            ],
        }
    }

    fn text(list: &Checklist, runs: &[Run]) -> Vec<String> {
        checklist_lines(list, runs)
            .0
            .iter()
            .map(Line::to_string)
            .collect()
    }

    #[test]
    fn runs_group_by_workflow_with_a_fold_mark_for_jobs() {
        let runs = runs();
        let list = Checklist::new(runs.len());

        assert_eq!(
            text(&list, &runs),
            [
                "ci",
                "  ▸ ✓ check (ubuntu)  33s",
                "  ▸ ◌ check (macos)   33s",
                "",
                "status",
                "    ✗ deploy          ",
                "",
            ]
        );
    }

    #[test]
    fn wide_job_names_keep_the_times_in_one_column() {
        let runs = [
            run("ci", "テスト", Checks::Passed, Some(7)),
            run("ci", "check", Checks::Passed, Some(8)),
        ];

        assert_eq!(
            text(&Checklist::new(runs.len()), &runs)[1..3],
            ["  ▸ ✓ テスト  33s", "  ▸ ✓ check   33s"]
        );
    }

    #[test]
    fn an_open_job_lists_its_steps_and_enter_opens_one() {
        let runs = runs();
        let mut list = Checklist::new(runs.len());

        list.open[0] = true;
        list.steps[0] = Some(StepsLoad::Ready(steps("https://github.com/o/r/job/7")));

        assert_eq!(text(&list, &runs)[2], "      ✓  1 Set up job  2s");
        assert_eq!(text(&list, &runs)[3], "      ✗  4 test        1m 05s");

        assert_eq!(
            checklist_key(&mut list, &runs, KeyCode::Char('j')),
            PullFlow::Done
        );
        assert_eq!(
            checklist_key(&mut list, &runs, KeyCode::Char('j')),
            PullFlow::Done
        );
        assert_eq!(
            checklist_key(&mut list, &runs, KeyCode::Enter),
            PullFlow::Open("https://github.com/o/r/job/7#step:4:1".to_owned())
        );
        assert_eq!(checklist_lines(&list, &runs).1, 3);

        assert_eq!(
            checklist_key(&mut list, &runs, KeyCode::Char('G')),
            PullFlow::Done
        );
        assert_eq!(list.at, CheckRow::Run(1));
        assert_eq!(
            checklist_key(&mut list, &runs, KeyCode::Enter),
            PullFlow::Open("https://ci.example/deploy".to_owned())
        );
        assert_eq!(
            checklist_key(&mut list, &runs, KeyCode::Esc),
            PullFlow::Close
        );
    }

    #[test]
    fn a_job_still_loading_or_failed_shows_a_note() {
        let runs = runs();
        let mut list = Checklist::new(runs.len());

        list.open[2] = true;
        list.steps[2] = Some(StepsLoad::Failed("HTTP 404".to_owned()));

        assert_eq!(text(&list, &runs)[3], "      HTTP 404");
        assert!(!list.is_loading());

        let (sender, receiver) = mpsc::channel();

        list.steps[2] = Some(StepsLoad::Loading(receiver));

        assert_eq!(text(&list, &runs)[3], "      loading steps…");
        assert!(list.is_loading());

        sender
            .send(Ok(steps("https://github.com/o/r/job/8")))
            .expect("send");
        sync_checklist(&mut list);

        assert_eq!(text(&list, &runs)[3], "      ✓  1 Set up job  2s");
        assert!(!list.is_loading());
    }

    #[test]
    fn durations_read_in_the_largest_units() {
        assert_eq!(duration_text(33), "33s");
        assert_eq!(duration_text(65), "1m 05s");
        assert_eq!(duration_text(3725), "1h 02m");
    }
}
