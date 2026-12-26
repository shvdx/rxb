use std::borrow::Cow;

const SMALL_LETTERS_MAX: usize = 6;
const EMOJI_NAME_MAX: usize = 64;

const RAISED: [&str; 2] = [
    "0123456789+-=()abcdefghijklmnoprstuvwxyzABDEGHIJKLMNOPRTUVW",
    "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾ᵃᵇᶜᵈᵉᶠᵍʰⁱʲᵏˡᵐⁿᵒᵖʳˢᵗᵘᵛʷˣʸᶻᴬᴮᴰᴱᴳᴴᴵᴶᴷᴸᴹᴺᴼᴾᴿᵀᵁⱽᵂ",
];
const LOWERED: [&str; 2] = [
    "0123456789+-=()aehijklmnoprstuvx",
    "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎ₐₑₕᵢⱼₖₗₘₙₒₚᵣₛₜᵤᵥₓ",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    Raised,
    Lowered,
}

impl Script {
    pub fn of(tag: &str) -> Option<Script> {
        match tag {
            "sup" => Some(Script::Raised),
            "sub" => Some(Script::Lowered),
            _ => None,
        }
    }

    pub fn write(self, text: &str) -> Option<String> {
        let [plain, small] = match self {
            Script::Raised => RAISED,
            Script::Lowered => LOWERED,
        };

        if text.is_empty() || text.chars().count() > SMALL_LETTERS_MAX {
            return None;
        }

        text.chars()
            .map(|letter| {
                let at = plain.chars().position(|known| known == letter)?;
                small.chars().nth(at)
            })
            .collect()
    }
}

pub fn with_emoji(text: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut rest = text;

    while let Some(start) = rest.find(':') {
        let (before, named) = rest.split_at(start);
        let is_inside_word = before.ends_with(char::is_alphanumeric);

        match emoji_at(named).filter(|_| !is_inside_word) {
            Some((emoji, size)) => {
                out.push_str(before);
                out.push_str(emoji);
                rest = &named[size..];
            }
            None => {
                out.push_str(&rest[..=start]);
                rest = &named[1..];
            }
        }
    }

    if out.is_empty() {
        return Cow::Borrowed(text);
    }

    out.push_str(rest);

    Cow::Owned(out)
}

fn emoji_at(text: &str) -> Option<(&'static str, usize)> {
    let is_in_name = |byte: &u8| byte.is_ascii_alphanumeric() || b"_+-".contains(byte);

    let named = text.as_bytes().get(1..)?;
    let size = named
        .iter()
        .take(EMOJI_NAME_MAX)
        .take_while(|byte| is_in_name(byte))
        .count();

    if named.get(size) != Some(&b':') {
        return None;
    }

    let emoji = emojis::get_by_shortcode(&text[1..=size])?;

    Some((emoji.as_str(), size + 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_raised_or_lowered_if_all_of_it_can_be() {
        assert_eq!(Script::Raised.write("n+1").as_deref(), Some("ⁿ⁺¹"));
        assert_eq!(Script::Raised.write("TM").as_deref(), Some("ᵀᴹ"));
        assert_eq!(Script::Lowered.write("2").as_deref(), Some("₂"));

        assert_eq!(Script::Raised.write("[1]"), None);
        assert_eq!(Script::Lowered.write("b"), None);
        assert_eq!(Script::Raised.write("longer than that"), None);

        for [plain, small] in [RAISED, LOWERED] {
            assert_eq!(plain.chars().count(), small.chars().count());
            assert_eq!(text::text_cols(small), plain.len());
        }
    }

    #[test]
    fn only_known_names_become_emoji() {
        assert_eq!(with_emoji(":rocket: go :+1::tada:"), "🚀 go 👍🎉");
        assert_eq!(with_emoji("12:30:45 a:b: ::"), "12:30:45 a:b: ::");
        assert_eq!(with_emoji("x:rocket: :nope: :é:"), "x:rocket: :nope: :é:");
        assert_eq!(with_emoji("https://a.b:80/"), "https://a.b:80/");
        assert!(matches!(with_emoji("none"), Cow::Borrowed(_)));

        let many = ":".repeat(100_000);
        assert_eq!(with_emoji(&many), many);
    }
}
