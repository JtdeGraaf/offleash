//! What is new on a page since an agent read it last, so it doesn't get the same text again and again.

use similar::{ChangeTag, TextDiff};

use crate::web_apps::looking::Read;

/// Above and below a change, to see where it is.
const LINES_AROUND: usize = 1;

/// What an agent got of a page.
#[derive(Debug, Clone, PartialEq)]
pub struct ToldText {
    /// Where the page was.
    pub address: String,
    /// Null for the page itself.
    pub within: Option<String>,
    pub lists_elements: bool,
    pub read: Read,
}

/// The text of a page, for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageText {
    /// What lies over the page, without the page behind it.
    InFront(String),
    All(String),
    /// Lines that are new or gone, with a line around them.
    Changes(String),
    NothingChanged,
    /// The page does not have the part that the agent asked for.
    NoSuchPart(String),
}

impl ToldText {
    /// `last` is null when the agent wants all of it.
    pub fn since(&self, last: Option<&Self>) -> PageText {
        let text = &self.read.text;
        if self.read.is_missing {
            let within = self.within.clone().unwrap_or_else(|| "body".to_owned());
            return PageText::NoSuchPart(within);
        }
        let same_part = last.filter(|last| {
            last.address == self.address
                && last.within == self.within
                && last.lists_elements == self.lists_elements
                && last.read.hides_page == self.read.hides_page
                && !last.read.is_missing
        });
        if same_part.is_some_and(|last| last.read.text == *text) {
            return PageText::NothingChanged;
        }
        if self.read.hides_page {
            return PageText::InFront(text.clone());
        }
        let changes = same_part.map(|last| changes_between(&last.read.text, text));
        match changes.filter(|changes| changes.len() < text.len()) {
            Some(changes) => PageText::Changes(changes),
            None => PageText::All(text.clone()),
        }
    }
}

fn changes_between(before: &str, now: &str) -> String {
    let lines = TextDiff::from_lines(before, now);
    let groups = lines.grouped_ops(LINES_AROUND);
    let groups = groups.iter().map(|group| {
        let changes = group.iter().flat_map(|part| lines.iter_changes(part));
        let shown = changes.map(|change| {
            let mark = match change.tag() {
                ChangeTag::Insert => "+",
                ChangeTag::Delete => "-",
                ChangeTag::Equal => " ",
            };
            format!("{mark} {}", change.value().trim_end())
        });
        shown.collect::<Vec<_>>().join("\n")
    });
    groups.collect::<Vec<_>>().join("\n…\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(text: &str) -> ToldText {
        ToldText {
            address: "/cart".to_owned(),
            within: None,
            lists_elements: false,
            read: Read {
                text: text.to_owned(),
                ..Read::default()
            },
        }
    }

    const PAGE: &str = "Shop\nMenu\nCart\nShoes 10\nHat 5\nTotal 15\nTerms\nContact\nJobs\nPress";

    #[test]
    fn an_agent_only_reads_what_changed() {
        let last = told(PAGE);
        let now = told(&PAGE.replace("Total 15", "Total 20"));

        let changes = ["  Hat 5", "- Total 15", "+ Total 20", "  Terms"].join("\n");
        assert_eq!(now.since(Some(&last)), PageText::Changes(changes));
        assert_eq!(now.since(Some(&now)), PageText::NothingChanged);
        assert_eq!(now.since(None), PageText::All(now.read.text.clone()));
    }

    #[test]
    fn another_page_or_part_is_read_as_a_whole() {
        let last = told(PAGE);
        let elsewhere = ToldText {
            address: "/".to_owned(),
            ..told(PAGE)
        };
        let part = ToldText {
            within: Some("#cart".to_owned()),
            ..told("Shoes 10")
        };

        assert_eq!(elsewhere.since(Some(&last)), PageText::All(PAGE.to_owned()));
        assert_eq!(
            part.since(Some(&last)),
            PageText::All("Shoes 10".to_owned())
        );
    }

    #[test]
    fn a_dialog_is_read_as_a_whole_after_every_change() {
        let dialog = |text: &str| {
            let mut told = told(text);
            told.read.hides_page = true;
            told
        };
        let text = "Rows\nOne\nTwo\nThree\nFour\nFive\n[button] Save";
        let now = dialog(&format!("{text} (disabled)"));

        let all = now.since(Some(&dialog(text)));

        assert_eq!(all, PageText::InFront(now.read.text.clone()));
        assert_eq!(now.since(Some(&now)), PageText::NothingChanged);
    }
}
