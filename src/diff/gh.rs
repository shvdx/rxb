use std::{
    io::{self, ErrorKind},
    ops::Range,
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use serde_json::Value;

const PRS_MAX: u32 = 200;
const PR_FIELDS: &str = "number,title,author,state,isDraft,headRefName,updatedAt,statusCheckRollup";
const STAMP_LEN: usize = "2026-01-01T00:00:00Z".len();

#[derive(Debug)]
pub(super) struct Pr {
    pub(super) number: u32,
    pub(super) title: String,
    pub(super) author: String,
    pub(super) state: PrState,
    pub(super) is_draft: bool,
    pub(super) branch: String,
    pub(super) age: String,
    pub(super) checks: Checks,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PrState {
    Open,
    Merged,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Checks {
    None,
    Passed,
    Pending,
    Failed,
}

pub(super) fn load(root: &'static Path) -> Receiver<io::Result<Vec<Pr>>> {
    let (sender, receiver) = mpsc::channel();

    thread::spawn(move || _ = sender.send(prs(root)));

    receiver
}

fn prs(root: &Path) -> io::Result<Vec<Pr>> {
    let limit = PRS_MAX.to_string();
    let args = [
        "pr", "list", "--state", "all", "--limit", &limit, "--json", PR_FIELDS,
    ];
    let json = gh(root, &args)?;

    parse_prs(&json, now_seconds())
}

fn gh(root: &Path, args: &[&str]) -> io::Result<String> {
    let out = Command::new("gh")
        .args(args)
        .current_dir(root)
        .env("GH_PAGER", "cat")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .stdin(Stdio::null())
        .output()
        .map_err(|err| match err.kind() {
            ErrorKind::NotFound => io::Error::new(ErrorKind::NotFound, "gh not found"),
            _ => err,
        })?;

    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }

    let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
    let message = if stderr.is_empty() {
        format!("gh: {}", out.status)
    } else {
        stderr
    };

    Err(io::Error::other(message))
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

fn parse_prs(json: &str, now: u64) -> io::Result<Vec<Pr>> {
    let value: Value = serde_json::from_str(json).map_err(io::Error::other)?;
    let Some(items) = value.as_array() else {
        return Err(io::Error::other("gh: expected a list of pull requests"));
    };

    let prs = items
        .iter()
        .map(|item| parse_pr(item, now))
        .collect::<io::Result<Vec<Pr>>>()?;

    assert_eq!(prs.len(), items.len());
    prs.iter().for_each(|pr| assert!(pr.number > 0));

    Ok(prs)
}

fn parse_pr(item: &Value, now: u64) -> io::Result<Pr> {
    let number = item
        .get("number")
        .and_then(Value::as_u64)
        .and_then(|number| u32::try_from(number).ok())
        .filter(|&number| number > 0)
        .ok_or_else(|| missing("number"))?;

    let state = match text(item, "state")? {
        "OPEN" => PrState::Open,
        "MERGED" => PrState::Merged,
        "CLOSED" => PrState::Closed,
        other => return Err(io::Error::other(format!("gh: unknown state {other}"))),
    };

    let updated = text(item, "updatedAt")?;
    let updated = epoch_seconds(updated).ok_or_else(|| missing("updatedAt"))?;
    let rollup = item.get("statusCheckRollup").and_then(Value::as_array);

    Ok(Pr {
        number,
        title: text(item, "title")?.to_owned(),
        author: text(item.get("author").unwrap_or(&Value::Null), "login")?.to_owned(),
        state,
        is_draft: item
            .get("isDraft")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        branch: text(item, "headRefName")?.to_owned(),
        age: age_text(now.saturating_sub(updated)),
        checks: rollup.map_or(Checks::None, |rollup| checks_of(rollup)),
    })
}

fn text<'a>(item: &'a Value, key: &str) -> io::Result<&'a str> {
    item.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| missing(key))
}

fn missing(key: &str) -> io::Error {
    io::Error::other(format!("gh: missing {key}"))
}

fn checks_of(rollup: &[Value]) -> Checks {
    rollup.iter().map(check_of).max().unwrap_or(Checks::None)
}

fn check_of(check: &Value) -> Checks {
    let field = |key: &str| check.get(key).and_then(Value::as_str).unwrap_or_default();

    if field("__typename") == "StatusContext" {
        return match field("state") {
            "SUCCESS" => Checks::Passed,
            "PENDING" | "EXPECTED" => Checks::Pending,
            _ => Checks::Failed,
        };
    }

    if field("status") != "COMPLETED" {
        return Checks::Pending;
    }

    match field("conclusion") {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => Checks::Passed,
        _ => Checks::Failed,
    }
}

fn epoch_seconds(stamp: &str) -> Option<u64> {
    let bytes = stamp.as_bytes();
    if bytes.len() != STAMP_LEN || bytes[10] != b'T' || bytes[19] != b'Z' {
        return None;
    }

    let number = |range: Range<usize>| stamp.get(range)?.parse::<u64>().ok();
    let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
    let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);

    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }

    let days = days_since_epoch(year, month, day);

    Some(((days * 24 + hour) * 60 + minute) * 60 + second)
}

fn days_since_epoch(year: u64, month: u64, day: u64) -> u64 {
    assert!(year >= 1970);
    assert!((1..=12).contains(&month));

    let year = if month <= 2 { year - 1 } else { year };
    let era = year / 400;
    let year_of_era = year - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

fn age_text(seconds: u64) -> String {
    if seconds < 90 {
        return ago(seconds, "second");
    }

    let minutes = (seconds + 30) / 60;
    if minutes < 90 {
        return ago(minutes, "minute");
    }

    let hours = (minutes + 30) / 60;
    if hours < 36 {
        return ago(hours, "hour");
    }

    let days = (hours + 12) / 24;
    if days < 14 {
        return ago(days, "day");
    }
    if days < 70 {
        return ago((days + 3) / 7, "week");
    }
    if days < 365 {
        return ago((days + 15) / 30, "month");
    }

    ago((days + 183) / 365, "year")
}

fn ago(count: u64, unit: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };

    format!("{count} {unit}{plural} ago")
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_797_787_381;

    const LIST: &str = r#"[
        {"number": 12, "title": "rxb: diff: prs", "author": {"login": "shvdx"},
         "state": "OPEN", "isDraft": true, "headRefName": "diff/prs",
         "updatedAt": "2026-12-20T15:23:01Z",
         "statusCheckRollup": [
            {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SUCCESS"},
            {"__typename": "CheckRun", "status": "IN_PROGRESS", "conclusion": ""}
         ]},
        {"number": 11, "title": "rxb: diff: look", "author": {"login": "shvdx"},
         "state": "MERGED", "isDraft": false, "headRefName": "diff/look",
         "updatedAt": "2026-12-20T17:23:01Z",
         "statusCheckRollup": [
            {"__typename": "CheckRun", "status": "COMPLETED", "conclusion": "SKIPPED"},
            {"__typename": "StatusContext", "state": "SUCCESS"}
         ]},
        {"number": 3, "title": "old", "author": {"login": "someone"},
         "state": "CLOSED", "isDraft": false, "headRefName": "old",
         "updatedAt": "2024-02-29T00:00:00Z",
         "statusCheckRollup": [
            {"__typename": "StatusContext", "state": "ERROR"},
            {"__typename": "CheckRun", "status": "QUEUED", "conclusion": ""}
         ]},
        {"number": 1, "title": "bare", "author": {"login": "app/bot"},
         "state": "OPEN", "isDraft": false, "headRefName": "bare",
         "updatedAt": "2026-12-20T17:22:00Z", "statusCheckRollup": []}
    ]"#;

    #[test]
    fn pull_requests_parse_from_gh_json() {
        let prs = parse_prs(LIST, NOW).unwrap();
        let numbers: Vec<u32> = prs.iter().map(|pr| pr.number).collect();

        assert_eq!(numbers, [12, 11, 3, 1]);
        assert_eq!(prs[0].state, PrState::Open);
        assert!(prs[0].is_draft);
        assert_eq!(prs[0].branch, "diff/prs");
        assert_eq!(prs[0].age, "2 hours ago");
        assert_eq!(prs[1].state, PrState::Merged);
        assert_eq!(prs[1].age, "0 seconds ago");
        assert_eq!(prs[2].state, PrState::Closed);
        assert_eq!(prs[2].author, "someone");
        assert_eq!(prs[3].author, "app/bot");
        assert_eq!(prs[3].age, "61 seconds ago");
    }

    #[test]
    fn the_worst_check_wins() {
        let prs = parse_prs(LIST, NOW).unwrap();
        let checks: Vec<Checks> = prs.iter().map(|pr| pr.checks).collect();

        let expected = [
            Checks::Pending,
            Checks::Passed,
            Checks::Failed,
            Checks::None,
        ];

        assert_eq!(checks, expected);
    }

    #[test]
    fn broken_gh_output_is_an_error() {
        assert!(parse_prs("not json", NOW).is_err());
        assert!(parse_prs(r#"{"number": 1}"#, NOW).is_err());
        assert!(parse_prs(r#"[{"number": 1}]"#, NOW).is_err());
        assert!(parse_prs(&LIST.replace("MERGED", "LOST"), NOW).is_err());
        assert!(parse_prs(&LIST.replace("\"number\": 12", "\"number\": 0"), NOW).is_err());
        assert_eq!(parse_prs("[]", NOW).unwrap().len(), 0);
    }

    #[test]
    fn timestamps_convert_to_epoch_seconds() {
        assert_eq!(epoch_seconds("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(epoch_seconds("2024-02-29T00:00:00Z"), Some(1_709_164_800));
        assert_eq!(epoch_seconds("2026-12-20T17:23:01Z"), Some(NOW));
        assert_eq!(epoch_seconds("2026-12-20 17:23:01Z"), None);
        assert_eq!(epoch_seconds("2026-13-20T17:23:01Z"), None);
        assert_eq!(epoch_seconds("1969-12-31T23:59:59Z"), None);
        assert_eq!(epoch_seconds("2026-12-20T17:23:01+05:30"), None);
    }

    #[test]
    fn ages_read_like_git_relative_dates() {
        let minute = 60;
        let hour = 60 * minute;
        let day = 24 * hour;
        let cases = [
            (0, "0 seconds ago"),
            (1, "1 second ago"),
            (89, "89 seconds ago"),
            (90, "2 minutes ago"),
            (89 * minute, "89 minutes ago"),
            (90 * minute, "2 hours ago"),
            (35 * hour, "35 hours ago"),
            (36 * hour, "2 days ago"),
            (13 * day, "13 days ago"),
            (14 * day, "2 weeks ago"),
            (69 * day, "10 weeks ago"),
            (70 * day, "2 months ago"),
            (75 * day, "3 months ago"),
            (364 * day, "12 months ago"),
            (365 * day, "1 year ago"),
            (1000 * day, "3 years ago"),
        ];

        for (seconds, text) in cases {
            assert_eq!(age_text(seconds), text, "{seconds}s");
        }
    }
}
