pub fn header_path(names: &str) -> String {
    if names.ends_with('"')
        && let Some(at) = names.rfind(" \"b/")
    {
        let new = unquote(&names[at + 1..]);

        return new.strip_prefix("b/").unwrap_or(&new).to_owned();
    }

    if let Some(path) = same_path(names) {
        return path.to_owned();
    }

    names
        .rsplit_once(" b/")
        .map_or(names, |(_, new)| new)
        .to_owned()
}

fn same_path(names: &str) -> Option<&str> {
    let len = names.len().checked_sub("a/ b/".len())? / 2;
    let new = names.get(names.len() - len..)?;

    (names == format!("a/{new} b/{new}")).then_some(new)
}

pub fn unquote(name: &str) -> String {
    let Some(inner) = name
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return name.to_owned();
    };

    let mut out = Vec::with_capacity(inner.len());
    let mut bytes = inner.bytes();

    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }

        let Some(code) = bytes.next() else {
            break;
        };

        out.push(match code {
            b'a' => 0x07,
            b'b' => 0x08,
            b't' => b'\t',
            b'n' => b'\n',
            b'v' => 0x0b,
            b'f' => 0x0c,
            b'r' => b'\r',
            b'0'..=b'7' => bytes.by_ref().take(2).fold(code - b'0', |sum, digit| {
                sum.wrapping_mul(8).wrapping_add(digit.wrapping_sub(b'0'))
            }),
            _ => code,
        });
    }

    String::from_utf8_lossy(&out).into_owned()
}

pub fn quoted(name: &str) -> String {
    let is_special = |c: char| c.is_ascii_control() || c == '"' || c == '\\';

    if !name.contains(is_special) {
        return name.to_owned();
    }

    let mut out = String::from('"');

    for c in name.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            _ if c.is_ascii_control() => out.push_str(&format!("\\{:03o}", u32::from(c))),
            _ => out.push(c),
        }
    }

    out.push('"');

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_paths_survive_quotes_and_folders_ending_in_b() {
        for (names, path) in [
            ("a/x.rs b/x.rs", "x.rs"),
            ("a/plan b/c.txt b/plan b/c.txt", "plan b/c.txt"),
            ("a/é b b/é b", "é b"),
            (r#""a/caf\303\251.txt" "b/caf\303\251.txt""#, "café.txt"),
            (r#""a/t\tq\"\\" "b/t\tq\"\\""#, "t\tq\"\\"),
            (r#"a/plain "b/\303\251""#, "é"),
            (r#""a/\303\251" b/plain"#, "plain"),
            ("a/old b/new", "new"),
            ("a/ b/", ""),
            ("é", "é"),
        ] {
            assert_eq!(header_path(names), path, "{names}");
        }
    }

    #[test]
    fn unquoting_undoes_quoting() {
        for name in ["a b.txt", "é\t.txt", "q\"x\\y", "\u{1}\r\n\u{7f}"] {
            assert_eq!(unquote(&quoted(name)), name);
        }

        assert_eq!(quoted("é b.txt"), "é b.txt");
        assert_eq!(quoted("a\tb"), r#""a\011b""#);
        assert_eq!(unquote("\"\\"), "\"\\");
        assert_eq!(unquote(r#""\9\777""#), "9\u{fffd}");
    }
}
