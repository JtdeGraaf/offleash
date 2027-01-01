//! A command as the user writes it, and the words that start the program.

/// Words with a space in them have quotes around them. A backslash is only a part of a path.
/// Null when a quote is not closed.
pub fn read_command(text: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for letter in text.chars() {
        match (letter, quote) {
            (_, Some(open)) if letter == open => quote = None,
            ('"' | '\'', None) => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            (_, None) if letter.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(letter),
        }
    }
    if quote.is_some() {
        return None;
    }
    words.extend(word);
    Some(words)
}

pub fn write_command(words: &[String]) -> String {
    let write = |word: &String| {
        let is_special = |letter: char| letter.is_whitespace() || matches!(letter, '\'' | '"');
        let needs_quotes = word.is_empty() || word.contains(is_special);
        match (needs_quotes, word.contains('"')) {
            (false, _) => word.clone(),
            // A single quote can't be between single quotes, so it gets double ones.
            (true, true) => format!("'{}'", word.replace('\'', r#"'"'"'"#)),
            (true, false) => format!("\"{word}\""),
        }
    };
    words.iter().map(write).collect::<Vec<_>>().join(" ")
}
