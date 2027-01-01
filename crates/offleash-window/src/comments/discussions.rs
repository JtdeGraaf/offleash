//! What was said on the pull request before. It stays out of the way: a mark beside the line, until the reader opens it.

use std::time::SystemTime;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{DiffAnnotation, DiffFile, DiffLinePosition};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{App, Div, ElementId, Hsla, ParentElement as _, SharedString, Styled as _, div};
use offleash_core::discussions::{Discussion, Message};
use rust_i18n::t;

use crate::comments::line::ShownAbout;
use crate::time::text_for_age;

/// How much of a message the mark shows under the pointer.
const LETTERS_IN_MARK: usize = 200;
/// The words have to stand out, and not the frame.
const FRAME_OPACITY: f32 = 0.45;

#[derive(Clone)]
pub struct ShownDiscussion {
    pub discussion: Discussion,
    about: ShownAbout,
    pub is_open: bool,
}

/// The discussions that start at one line.
pub struct DiscussionMark {
    pub position: DiffLinePosition,
    pub text: SharedString,
    pub links: Vec<String>,
}

impl ShownDiscussion {
    pub(super) fn new(discussion: Discussion, files: &[DiffFile]) -> Self {
        let mut about = ShownAbout::from(&discussion.about);
        about.find_again(files);
        Self {
            discussion,
            about,
            is_open: false,
        }
    }

    /// The newest from the pull request, but as open and at the same line as it was on screen.
    pub(super) fn update(shown: &[Self], discussion: Discussion, files: &[DiffFile]) -> Self {
        let link = discussion.link();
        let Some(before) = shown.iter().find(|one| one.discussion.link() == link) else {
            return Self::new(discussion, files);
        };
        let about = if before.discussion.about == discussion.about {
            before.about.clone()
        } else {
            Self::new(discussion.clone(), files).about
        };
        Self {
            discussion,
            about,
            is_open: before.is_open,
        }
    }

    pub(super) fn follow_code(&mut self, before: &[DiffFile], now: &[DiffFile]) {
        self.about.follow_code(before, now);
    }

    /// Null when it is about the pull request as a whole.
    pub fn path(&self) -> Option<&str> {
        self.discussion.about.path()
    }

    /// Null when its line is not among the changes.
    pub fn position(&self) -> Option<&DiffLinePosition> {
        self.about.line()?.shown_position()
    }

    /// Where it opens between the code. Null when it is about the pull request as a whole.
    pub(super) fn annotation(
        &self,
        id: ElementId,
        place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
    ) -> Option<DiffAnnotation> {
        self.about.annotation(id, place_on_page)
    }

    /// The first message on one line.
    pub fn start(&self) -> String {
        let words = self.discussion.messages[0].text.split_whitespace();
        words.collect::<Vec<_>>().join(" ")
    }

    fn text_in_mark(&self) -> String {
        let text = self.start();
        let start: String = text.chars().take(LETTERS_IN_MARK).collect();
        let end = if start.len() < text.len() { "…" } else { "" };
        format!("{}: {start}{end}", self.discussion.messages[0].author)
    }
}

/// One mark for each line. Resolved discussions only have one while they are open.
pub(super) fn find_marks(
    discussions: &[ShownDiscussion],
    place_on_page: impl Fn(&DiffLinePosition) -> Option<DiffLinePosition>,
) -> Vec<DiscussionMark> {
    let mut marks: Vec<DiscussionMark> = Vec::new();
    let marked = discussions
        .iter()
        .filter(|one| one.is_open || !one.discussion.is_resolved);
    for one in marked {
        let Some(position) = one.position().and_then(&place_on_page) else {
            continue;
        };
        let link = one.discussion.link().to_owned();
        match marks.iter_mut().find(|mark| mark.position == position) {
            Some(mark) => {
                mark.text = format!("{}\n{}", mark.text, one.text_in_mark()).into();
                mark.links.push(link);
            }
            None => marks.push(DiscussionMark {
                position,
                text: one.text_in_mark().into(),
                links: vec![link],
            }),
        }
    }
    marks
}

/// The whole discussion, between the code.
pub(super) fn show_discussion(
    shown: &ShownDiscussion,
    number: usize,
    close: impl Fn(&mut App) + 'static,
    cx: &App,
) -> Div {
    let discussion = &shown.discussion;
    let mut state = Vec::new();
    if shown.position().is_none() {
        state.push(t!("discussion.no_line").to_string());
    }
    if discussion.is_resolved {
        state.push(t!("discussion.resolved").to_string());
    }
    let link = discussion.link().to_owned();
    let open = Button::new(("open-discussion-link", number))
        .ghost()
        .small()
        .label(t!("comment.open_link").to_string())
        .on_click(move |_, _, cx| cx.open_url(&link));
    let close = Button::new(("close-discussion", number))
        .ghost()
        .small()
        .label(t!("discussion.close").to_string())
        .on_click(move |_, _, cx| close(cx));
    let quiet = cx.theme().muted_foreground;
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(show_source(
            t!("discussion.on_pull_request").to_string(),
            cx,
        ))
        .children(show_messages(discussion, cx))
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(quiet)
                        .child(state.join(" · ")),
                )
                .child(open)
                .child(close),
        )
}

/// Everything from the pull request has this color, so nobody takes it for a comment of the user.
pub fn color_of_pull_request(cx: &App) -> Hsla {
    cx.theme().link
}

/// The frame of what others said. It is not filled, as the user's own comments are.
pub fn frame_discussion(card: Div, cx: &App) -> Div {
    let color = color_of_pull_request(cx).opacity(FRAME_OPACITY);
    card.border_1().border_color(color)
}

fn show_source(text: String, cx: &App) -> Div {
    let icon = Icon::from(IconName::MessageSquareText).small();
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .text_color(color_of_pull_request(cx))
        .child(icon)
        .child(text)
}

pub fn show_messages(discussion: &Discussion, cx: &App) -> Vec<Div> {
    let messages = discussion.messages.iter();
    messages
        .map(|message| show_author(message, cx).child(div().w_full().child(message.text.clone())))
        .collect()
}

/// Who wrote a message and when, with room for its text below.
pub fn show_author(message: &Message, cx: &App) -> Div {
    let age = text_for_age(Some(message.written_at), SystemTime::now());
    div().flex().flex_col().child(
        div()
            .text_color(cx.theme().muted_foreground)
            .child(format!("{} · {age}", message.author)),
    )
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::diff::DiffSide;
    use offleash_core::comments::{About, CommentPlace, Side};

    use super::*;

    #[test]
    fn a_line_has_one_mark_for_all_its_open_discussions() {
        let files = files();
        let shown = [
            on_line(2, "https://a/1", false),
            on_line(2, "https://a/2", false),
            on_line(1, "https://a/3", true),
            ShownDiscussion::new(discussion(About::Everything, "https://a/4", false), &files),
            ShownDiscussion::new(
                discussion(About::File("a.txt".to_owned()), "https://a/5", false),
                &files,
            ),
        ];

        let marks = find_marks(&shown, |line| Some(line.clone()));

        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0].position, position(2));
        assert_eq!(marks[0].text, "kim: Why this?\nkim: Why this?");
        assert_eq!(marks[0].links, ["https://a/1", "https://a/2"]);
    }

    #[test]
    fn a_resolved_one_has_a_mark_while_it_is_open() {
        let mut shown = on_line(1, "https://a/1", true);
        shown.is_open = true;

        let marks = find_marks(&[shown], |line| Some(line.clone()));

        assert_eq!(marks[0].position, position(1));
    }

    #[test]
    fn an_update_keeps_a_discussion_open_and_adds_the_replies() {
        let mut shown = on_line(2, "https://a/1", false);
        shown.is_open = true;
        let mut newest = shown.discussion.clone();
        newest.messages.push(message("https://a/2"));

        let updated = ShownDiscussion::update(&[shown], newest, &[]);

        assert!(updated.is_open);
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
