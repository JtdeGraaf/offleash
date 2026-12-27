//! Which keys a page can get, and how browsers call them.

/// One that types nothing, or a letter together with Ctrl or Alt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Key {
    /// Such as `enter`, `left` or `a`.
    pub name: String,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Key {
    pub fn new(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            shift: false,
            ctrl: false,
            alt: false,
        }
    }

    /// Whether a page can get this key.
    pub fn is_known(&self) -> bool {
        self.in_browser().is_some()
    }

    /// The name and the number that browsers use.
    pub(super) fn in_browser(&self) -> Option<(String, u32)> {
        let (name, code) = match self.name.as_str() {
            "backspace" => ("Backspace", 8),
            "tab" => ("Tab", 9),
            "enter" => ("Enter", 13),
            "escape" => ("Escape", 27),
            "pageup" => ("PageUp", 33),
            "pagedown" => ("PageDown", 34),
            "end" => ("End", 35),
            "home" => ("Home", 36),
            "left" => ("ArrowLeft", 37),
            "up" => ("ArrowUp", 38),
            "right" => ("ArrowRight", 39),
            "down" => ("ArrowDown", 40),
            "delete" => ("Delete", 46),
            letter => {
                let code = letter.bytes().next().filter(|_| letter.len() == 1)?;
                let is_shortcut = self.ctrl != self.alt && code.is_ascii_alphanumeric();
                return is_shortcut.then(|| (letter.to_owned(), code.to_ascii_uppercase().into()));
            }
        };
        Some((name.to_owned(), code))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_is_only_a_key_together_with_ctrl_or_alt() {
        let with = |ctrl, alt| Key {
            ctrl,
            alt,
            ..Key::new("a")
        };

        assert_eq!(with(true, false).in_browser(), Some(("a".to_owned(), 65)));
        assert!(!with(false, false).is_known());
        // Both together is how some keyboards type a sign such as €.
        assert!(!with(true, true).is_known());
        assert!(Key::new("left").is_known());
        assert!(!Key::new("f5").is_known());
    }
}
