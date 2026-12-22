use std::{env, io};

use rusqlite::Connection;

use crate::{db::State, find_task};

const AGENT_MARKS: [&str; 2] = ["AI_AGENT", "CLAUDECODE"];
const AUTHOR_LENGTH_MAX: usize = 32;

pub fn author_from(by: Option<String>) -> io::Result<String> {
    checked_author(by, &login_name(), is_agent())
}

fn checked_author(by: Option<String>, me: &str, is_agent: bool) -> io::Result<String> {
    match by {
        None if is_agent => Err(io::Error::other(
            "an agent has to say who it is, with --by <NAME>",
        )),
        Some(name) if is_agent && name == me => Err(io::Error::other(format!(
            "{me} is the user, an agent needs its own name in --by"
        ))),
        Some(name) => Ok(name),
        None => Ok(me.to_owned()),
    }
}

fn is_agent() -> bool {
    AGENT_MARKS
        .iter()
        .any(|name| env::var_os(name).is_some_and(|mark| !mark.is_empty()))
}

pub fn login_name() -> String {
    let names = ["USER", "USERNAME"].into_iter();
    let found = names
        .filter_map(|name| env::var(name).ok())
        .find_map(|name| {
            let short: String = name.chars().take(AUTHOR_LENGTH_MAX).collect();
            valid_name(&short).ok()
        });

    found.unwrap_or_else(|| "me".to_owned())
}

pub fn valid_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let length = name.chars().count();

    if name.is_empty() {
        return Err("the name is empty".to_owned());
    }

    if name.contains(char::is_control) {
        return Err("the name can't have line breaks or control characters".to_owned());
    }

    if length > AUTHOR_LENGTH_MAX {
        return Err(format!(
            "at most {AUTHOR_LENGTH_MAX} characters, this has {length}"
        ));
    }

    Ok(name.to_owned())
}

pub fn check_mover(
    conn: &Connection,
    id: &str,
    state: State,
    author: &str,
    me: &str,
) -> io::Result<()> {
    if author == me {
        return Ok(());
    }

    if others_may_move(find_task(conn, id)?.state, state) {
        return Ok(());
    }

    Err(io::Error::other(format!(
        "{author} can only move a task to review, or from backlog to todo, the rest is up to {me}"
    )))
}

fn others_may_move(current: State, target: State) -> bool {
    match target {
        State::Review => true,
        State::Todo => matches!(current, State::Backlog | State::Todo),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use clap::ValueEnum;

    use super::*;
    use crate::{move_task, tests::conn_with};

    #[test]
    fn agents_need_a_name_of_their_own() {
        let author =
            |by: Option<&str>, is_agent| checked_author(by.map(str::to_owned), "me", is_agent).ok();

        assert_eq!(author(None, false).as_deref(), Some("me"));
        assert_eq!(author(Some("me"), false).as_deref(), Some("me"));
        assert_eq!(author(Some("claude"), false).as_deref(), Some("claude"));

        assert_eq!(author(None, true), None);
        assert_eq!(author(Some("me"), true), None);
        assert_eq!(author(Some("claude"), true).as_deref(), Some("claude"));
    }

    #[test]
    fn others_can_only_queue_a_task_or_hand_it_over() {
        let conn = conn_with(&["a"]);

        for current in State::value_variants() {
            move_task(&conn, "APP-1", *current, "me").unwrap();

            for target in State::value_variants() {
                let is_allowed =
                    |author| check_mover(&conn, "APP-1", *target, author, "me").is_ok();
                let expected = match target {
                    State::Review => true,
                    State::Todo => [State::Backlog, State::Todo].contains(current),
                    _ => false,
                };

                assert!(is_allowed("me"));
                assert_eq!(is_allowed("claude"), expected);
            }
        }
    }

    #[test]
    fn names_have_a_limit_in_characters() {
        assert_eq!(
            valid_name(" claude (rxb-tm) ").as_deref(),
            Ok("claude (rxb-tm)")
        );
        assert!(valid_name(&"é".repeat(32)).is_ok());
        assert_eq!(
            valid_name(&"é".repeat(33)).unwrap_err(),
            "at most 32 characters, this has 33"
        );
        assert!(valid_name("  ").is_err());
        assert!(valid_name("a\nb").is_err());
    }
}
