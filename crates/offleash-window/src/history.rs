/// Where the reader has been, as in a browser.
#[derive(Debug)]
pub struct History<T> {
    back: Vec<T>,
    forward: Vec<T>,
}

impl<T> Default for History<T> {
    fn default() -> Self {
        Self {
            back: Vec::new(),
            forward: Vec::new(),
        }
    }
}

impl<T> History<T> {
    /// Remembers the place the reader leaves for a new one.
    pub fn leave(&mut self, place: T) {
        self.back.push(place);
        self.forward.clear();
    }

    pub fn go_back(&mut self, current: T) -> Option<T> {
        let place = self.back.pop()?;
        self.forward.push(current);
        Some(place)
    }

    pub fn go_forward(&mut self, current: T) -> Option<T> {
        let place = self.forward.pop()?;
        self.back.push(current);
        Some(place)
    }

    pub fn steps_back(&self) -> usize {
        self.back.len()
    }

    pub fn has_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn has_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn goes_back_and_forward_until_a_new_jump() {
        let mut history = History::default();
        assert_eq!(history.go_back("a"), None);
        history.leave("a");
        history.leave("b");

        assert_eq!(history.go_back("c"), Some("b"));
        assert_eq!(history.go_back("b"), Some("a"));
        assert_eq!(history.go_forward("a"), Some("b"));

        history.leave("b");
        assert!(!history.has_forward());
        assert_eq!(history.go_back("d"), Some("b"));
    }
}
