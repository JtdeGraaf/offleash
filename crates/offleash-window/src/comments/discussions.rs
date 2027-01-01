//! What was said on the pull request before. It has a page of its own, so nobody takes it for a comment of the user.

use std::time::SystemTime;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::diff::{DiffFile, DiffLinePosition};
use gpui_kit::{App, Div, FontWeight, ParentElement as _, SharedString, Styled as _, div};
use offleash_core::discussions::{Discussion, Message};
use rust_i18n::t;

use crate::comments::line::ShownAbout;
use crate::pull_requests::show_written;
use crate::time::text_for_age;

/// Around the line it is about, on the page of the pull request.
const LINES_AROUND: usize = 2;

#[derive(Clone)]
pub struct ShownDiscussion {
    pub discussion: Discussion,
    about: ShownAbout,
    code: Vec<CodeLine>,
}

/// With its number, and whether it is what was talked about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLine {
    pub number: usize,
    pub text: SharedString,
    pub is_meant: bool,
}

impl ShownDiscussion {
    pub(super) fn new(discussion: Discussion, files: &[DiffFile]) -> Self {
        let mut about = ShownAbout::from(&discussion.about);
        about.find_again(files);
        let code = find_code(&about, files);
        Self {
            discussion,
            about,
            code,
        }
    }

    /// The newest from the pull request, but at the same line as it was on screen.
    pub(super) fn update(shown: &[Self], discussion: Discussion, files: &[DiffFile]) -> Self {
        let link = discussion.link();
        let before = shown
            .iter()
            .find(|one| one.discussion.link() == link && one.discussion.about == discussion.about);
        match before {
            Some(before) => Self {
                discussion,
                about: before.about.clone(),
                code: before.code.clone(),
            },
            None => Self::new(discussion, files),
        }
    }

    pub(super) fn follow_code(&mut self, before: &[DiffFile], now: &[DiffFile]) {
        self.about.follow_code(before, now);
        self.code = find_code(&self.about, now);
    }

    /// Empty when its line is not among the changes.
    pub fn code(&self) -> &[CodeLine] {
        &self.code
    }

    /// Null when it is about the pull request as a whole.
    pub fn path(&self) -> Option<&str> {
        self.discussion.about.path()
    }

    /// Null when its line is not among the changes.
    pub fn position(&self) -> Option<&DiffLinePosition> {
        self.about.line()?.shown_position()
    }

    /// The file and line. Null when it is about the pull request as a whole.
    pub fn place_text(&self) -> Option<String> {
        let path = self.path()?;
        let file = path.rsplit('/').next().unwrap_or(path);
        Some(match self.position() {
            Some(position) => format!("{file}:{}", position.line()),
            None => file.to_owned(),
        })
    }

    /// What the reader has to know before answering. Empty when there is nothing.
    pub fn state_text(&self) -> String {
        let mut state = Vec::new();
        if self.path().is_some() && self.position().is_none() {
            state.push(t!("conversation.no_line").to_string());
        }
        if self.discussion.is_resolved {
            state.push(t!("conversation.resolved").to_string());
        }
        state.join(" · ")
    }
}

fn find_code(about: &ShownAbout, files: &[DiffFile]) -> Vec<CodeLine> {
    let Some(line) = about.line() else {
        return Vec::new();
    };
    let Some(position) = line.shown_position() else {
        return Vec::new();
    };
    let meant = line.first_line()..=position.line();
    let shown = meant.start().saturating_sub(LINES_AROUND)..=meant.end() + LINES_AROUND;
    let lines = line.lines_in(files).into_iter();
    let lines = lines.filter(|(number, _)| shown.contains(number));
    let lines = lines.map(|(number, text)| CodeLine {
        number,
        text,
        is_meant: meant.contains(&number),
    });
    lines.collect()
}

/// `lines` is null for all of it.
pub fn show_message(message: &Message, lines: Option<usize>, cx: &App) -> Div {
    let id = format!("message {}", message.link);
    let text = show_written(id, &message.text, cx);
    let text = match lines {
        Some(lines) => text.max_lines(lines),
        None => text,
    };
    show_author(message, cx).child(div().w_full().child(text))
}

/// Who wrote a message and when, with room for its text below.
fn show_author(message: &Message, cx: &App) -> Div {
    let age = text_for_age(Some(message.written_at), SystemTime::now());
    let age = div().text_color(cx.theme().muted_foreground).child(age);
    let who = div().flex().items_center().gap_2();
    div()
        .flex()
        .flex_col()
        .gap_0p5()
        .child(who.child(show_name(message)).child(age))
}

fn show_name(message: &Message) -> Div {
    div()
        .font_weight(FontWeight::MEDIUM)
        .child(message.author.clone())
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::diff::DiffSide;
    use offleash_core::comments::{About, CommentPlace, Side};

    use super::*;

    #[test]
    fn it_says_where_it_is_and_when_its_line_is_gone() {
        let shown = on_line(2, "https://a/1", false);
        assert_eq!(shown.place_text().as_deref(), Some("a.txt:2"));
        assert_eq!(shown.state_text(), "");
        let code = shown.code().iter();
        let code: Vec<_> = code.map(|line| (line.number, line.is_meant)).collect();
        assert_eq!(code, [(1, false), (2, true)]);

        let file = About::File("src/b.txt".to_owned());
        let file = ShownDiscussion::new(discussion(file, "https://a/2", false), &files());
        assert_eq!(file.place_text().as_deref(), Some("b.txt"));
        assert_eq!(file.state_text(), t!("conversation.no_line"));
        assert!(file.code().is_empty());
    }

    #[test]
    fn an_update_adds_the_replies() {
        let shown = on_line(2, "https://a/1", false);
        let mut newest = shown.discussion.clone();
        newest.messages.push(message("https://a/2"));

        let updated = ShownDiscussion::update(&[shown], newest, &[]);

        assert_eq!(updated.discussion.messages.len(), 2);
        assert_eq!(updated.position(), Some(&position(2)));
    }

    fn on_line(line: usize, link: &str, is_resolved: bool) -> ShownDiscussion {
        let place = CommentPlace {
            path: "a.txt".to_owned(),
            side: Side::New,
            line,
            lines_above: 0,
            code: ["one", "two"][line - 1].to_owned(),
        };
        ShownDiscussion::new(discussion(About::Lines(place), link, is_resolved), &files())
    }

    fn discussion(about: About, link: &str, is_resolved: bool) -> Discussion {
        Discussion {
            about,
            is_resolved,
            messages: vec![message(link)],
        }
    }

    fn message(link: &str) -> Message {
        Message {
            author: "kim".to_owned(),
            text: "Why\nthis?".to_owned(),
            link: link.to_owned(),
            written_at: SystemTime::UNIX_EPOCH,
        }
    }

    fn position(line: usize) -> DiffLinePosition {
        DiffLinePosition::new("a.txt", DiffSide::Modified, line)
    }

    fn files() -> Vec<DiffFile> {
        DiffFile::parse("--- /dev/null\n+++ b/a.txt\n@@ -0,0 +1,2 @@\n+one\n+two\n").unwrap()
    }
}
