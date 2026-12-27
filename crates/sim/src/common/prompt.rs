use std::io::{self, BufRead, ErrorKind, Write};

pub fn print(text: &str) -> io::Result<()> {
    let mut stdout = io::stdout();

    stdout.write_all(text.as_bytes())?;
    stdout.flush()
}

pub fn print_result(text: &str) -> io::Result<()> {
    match print(text) {
        Err(err) if err.kind() == ErrorKind::BrokenPipe => Ok(()),
        printed => printed,
    }
}

pub fn ask(question: &str) -> io::Result<String> {
    print(question)?;

    let mut answer = String::new();

    if io::stdin().lock().read_line(&mut answer)? == 0 {
        print("\n")?;
        return Err(io::Error::other("no answer, stopped"));
    }

    Ok(answer.trim().to_owned())
}

pub fn agrees(question: &str) -> io::Result<bool> {
    let answer = ask(question)?.to_lowercase();

    Ok(["y", "yes"].contains(&answer.as_str()))
}

pub fn index_in(answer: &str, count: usize) -> io::Result<Option<usize>> {
    assert!(count > 0);

    if answer.is_empty() {
        return Ok(Some(0));
    }

    let Ok(number) = answer.parse::<usize>() else {
        return Ok(None);
    };

    if (1..=count).contains(&number) {
        Ok(Some(number - 1))
    } else {
        Err(io::Error::other(format!("{number} is not in the list")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_a_number_a_name_or_empty() {
        assert_eq!(index_in("", 2).unwrap(), Some(0));
        assert_eq!(index_in("2", 2).unwrap(), Some(1));
        assert_eq!(index_in("iPhone 16", 2).unwrap(), None);

        for wrong in ["0", "3"] {
            assert!(index_in(wrong, 2).is_err());
        }
    }
}
