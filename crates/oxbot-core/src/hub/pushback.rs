//! A person pushing back on a bot's answer: "that's wrong", "you didn't
//! help", or the same question asked again. Spotted here, plainly (no
//! model), so the bot is told to set aside what it found before and look
//! again, and the Router moves that turn up to a stronger model (it looks
//! for [`MARK`]).

/// Starts the line the bot gets; the Router knows a pushback turn by it.
pub const MARK: &str = "[oxbot] Pushback:";

/// What the bot is told.
#[must_use]
pub fn line() -> String {
    format!(
        "{MARK} they're saying your last answer was wrong or didn't help. Set aside what you found and concluded \
         before, as if you hadn't: read their question again, look again at anything they sent (a photo: read it \
         afresh, word by word), open pages again rather than trust what you saw. Don't repeat or defend the earlier \
         answer. If you still can't, say plainly what's stopping you and ask one clear question."
    )
}

/// Phrases that say an answer missed (lower case; checked as words).
const PHRASES: &[&str] = &[
    "that's wrong", "thats wrong", "that is wrong", "it's wrong", "its wrong", "wrong answer", "not right",
    "not correct", "incorrect", "that's not it", "thats not it", "not what i asked", "not what i meant",
    "didn't help", "didnt help", "did not help", "doesn't help", "not helpful", "no help", "you didn't",
    "you did not", "you didnt", "didn't understand", "didnt understand", "did not understand", "you misread",
    "read it again", "look again", "check again", "try again", "still wrong", "still not", "still doesn't",
    "still didn't", "i already said", "i already told", "i told you", "i asked you",
    "doesn't work", "does not work", "not working", "that's not true", "made that up", "makes no sense",
    "nonsense", "you're wrong", "youre wrong", "you are wrong", "not what i wrote", "that's not what",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| w.len() > 2)
        .map(str::to_owned)
        .collect()
}

/// Whether `text` pushes back on the answer before it. `before` is the
/// same chat's previous message from a person: asked again, near word for
/// word, counts too.
#[must_use]
pub fn is_pushback(text: &str, before: Option<&str>) -> bool {
    let lower = format!(" {} ", text.to_lowercase().replace('’', "'"));
    if PHRASES.iter().any(|p| {
        lower.match_indices(p).any(|(at, _)| {
            let prev = lower[..at].chars().next_back().unwrap_or(' ');
            let next = lower[at + p.len()..].chars().next().unwrap_or(' ');
            !prev.is_alphanumeric() && !next.is_alphanumeric()
        })
    }) {
        return true;
    }
    // "No." / "Wrong." alone.
    let bare = text.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    if matches!(bare.as_str(), "no" | "nope" | "wrong" | "no that's wrong" | "not really") {
        return true;
    }
    let Some(before) = before else { return false };
    let (now, then) = (words(text), words(before));
    if now.len() < 3 || then.len() < 3 {
        return false;
    }
    let shared = now.iter().filter(|w| then.contains(w)).count();
    shared * 10 >= now.len().max(then.len()) * 8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushback_is_spotted() {
        assert!(is_pushback("That's wrong, he wrote 3/4 not 3/5", None));
        assert!(is_pushback("You didn’t help at all", None));
        assert!(is_pushback("No.", None));
        assert!(is_pushback("Can you check the fractions on page 12?", Some("can you check the fractions on page 12")));
        assert!(!is_pushback("Great, thanks! Now plan dinner", Some("check the fractions on page 12")));
        assert!(!is_pushback("I said hello to grandma today", None));
        assert!(!is_pushback("Is this correct? 1/2 + 1/4 = 3/4", None));
        assert!(!is_pushback("Notwithstanding the weather, plan a trip", None));
        assert!(line().starts_with(MARK));
    }
}
