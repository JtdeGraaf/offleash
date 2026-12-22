use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffAnnotation, DiffFile, DiffLinePosition, DiffState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, SharedString, Styled as _, Subscription, Window,
    div,
};
use rust_i18n::t;

const DRAFT_ID: &str = "draft";
const SAVED_ID: &str = "comment";

/// The comments on a review. They are gone when the window closes; storing them comes later.
#[derive(Default)]
pub struct Comments {
    saved: Vec<Comment>,
    draft: Option<Draft>,
}

struct Comment {
    line: CommentedLine,
    text: SharedString,
}

struct CommentedLine {
    position: DiffLinePosition,
    code: SharedString,
    /// The line was edited away, so the comment moves to the top of the file.
    is_lost: bool,
}

struct Draft {
    line: CommentedLine,
    input: Entity<InputState>,
    _enter: Subscription,
}

impl Comments {
    /// Shows the comments between the lines, with a button on each line to add one.
    pub fn show_in(
        comments: &Entity<Self>,
        diff: Diff,
        state: &Entity<DiffState>,
        cx: &App,
    ) -> Diff {
        let state = state.clone();
        let started = comments.clone();
        let shown = comments.clone();
        diff.annotations(comments.read(cx).places())
            .on_add_annotation(move |range, window, cx| {
                let position =
                    DiffLinePosition::new(range.path().clone(), range.end_side(), range.end());
                let line = CommentedLine::at(position, state.read(cx).files());
                started.update(cx, |comments, cx| comments.start(line, window, cx));
            })
            .render_annotation(move |annotation, _, cx| {
                shown.update(cx, |comments, cx| comments.show(annotation.id(), cx))
            })
    }

    fn places(&self) -> Vec<DiffAnnotation> {
        let saved = self
            .saved
            .iter()
            .enumerate()
            .map(|(number, comment)| comment.line.annotation((SAVED_ID, number).into()));
        let draft = self
            .draft
            .iter()
            .map(|draft| draft.line.annotation(DRAFT_ID.into()));
        saved.chain(draft).collect()
    }

    /// Keeps comments with their code after edits above it.
    pub fn follow_code(&mut self, files: &[DiffFile]) {
        let drafts = self.draft.iter_mut().map(|draft| &mut draft.line);
        let saved = self.saved.iter_mut().map(|comment| &mut comment.line);
        for line in saved.chain(drafts) {
            line.follow_code(files);
        }
    }

    fn start(&mut self, line: CommentedLine, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = &mut self.draft {
            // Text that was already typed moves along to the new line.
            draft.line = line;
            draft.input.update(cx, |input, cx| input.focus(window, cx));
            cx.notify();
            return;
        }

        let input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t!("comment.placeholder").to_string())
        });
        input.update(cx, |input, cx| input.focus(window, cx));
        let enter = cx.subscribe(&input, |comments, _, event, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                comments.save(cx);
            }
        });
        self.draft = Some(Draft {
            line,
            input,
            _enter: enter,
        });
        cx.notify();
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let Some(draft) = self.draft.take() else {
            return;
        };
        let text = draft.input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            self.draft = Some(draft);
            return;
        }

        self.saved.push(Comment {
            line: draft.line,
            text: text.into(),
        });
        cx.notify();
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.draft = None;
        cx.notify();
    }

    fn show(&self, id: &ElementId, cx: &Context<Self>) -> AnyElement {
        let content = match (id, &self.draft) {
            (ElementId::NamedInteger(_, number), _) => {
                let comment = &self.saved[*number as usize];
                div().child(comment.text.clone()).into_any_element()
            }
            (_, Some(draft)) => self.show_draft(draft, cx),
            (_, None) => return div().into_any_element(),
        };
        div()
            .mx_4()
            .my_2()
            .p_3()
            .rounded(cx.theme().radius_lg)
            .bg(cx.theme().muted)
            .font_family(cx.theme().font_family.clone())
            .text_size(cx.theme().font_size)
            .child(content)
            .into_any_element()
    }

    fn show_draft(&self, draft: &Draft, cx: &Context<Self>) -> AnyElement {
        let save = Button::new("save-comment")
            .primary()
            .small()
            .label(t!("comment.save").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.save(cx)));
        let cancel = Button::new("cancel-comment")
            .ghost()
            .small()
            .label(t!("comment.cancel").to_string())
            .on_click(cx.listener(|comments, _, _, cx| comments.cancel(cx)));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .on_key_down(cx.listener(|comments, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    comments.cancel(cx);
                }
            }))
            .child(Input::new(&draft.input))
            .child(div().flex().gap_2().child(save).child(cancel))
            .into_any_element()
    }
}

impl CommentedLine {
    fn at(position: DiffLinePosition, files: &[DiffFile]) -> Self {
        let code = files
            .iter()
            .filter(|file| file.path() == position.path())
            .flat_map(DiffFile::source_lines)
            .find(|(line, _)| *line == position)
            .map(|(_, code)| code.clone())
            .unwrap_or_default();
        Self {
            position,
            code,
            is_lost: false,
        }
    }

    fn follow_code(&mut self, files: &[DiffFile]) {
        let nearest = files
            .iter()
            .filter(|file| file.path() == self.position.path())
            .flat_map(DiffFile::source_lines)
            .filter(|(line, code)| line.side() == self.position.side() && **code == self.code)
            .map(|(line, _)| line)
            .min_by_key(|line| line.line().abs_diff(self.position.line()));
        self.is_lost = nearest.is_none();
        if let Some(position) = nearest {
            self.position = position;
        }
    }

    fn annotation(&self, id: ElementId) -> DiffAnnotation {
        if self.is_lost {
            DiffAnnotation::file(id, self.position.path().clone())
        } else {
            DiffAnnotation::line(id, self.position.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::diff::DiffSide;

    use super::*;

    #[test]
    fn a_comment_moves_along_with_its_line() {
        let mut line = commented("@@ -1,2 +1,3 @@\n one\n+same\n+same\n", 3);

        line.follow_code(&files("@@ -1,2 +1,5 @@\n one\n+new\n+same\n+same\n+same\n"));
        assert_eq!((line.position.line(), line.is_lost), (3, false));

        line.follow_code(&files("@@ -1,2 +1,4 @@\n+a\n+b\n+c\n+same\n one\n"));
        assert_eq!((line.position.line(), line.is_lost), (4, false));
    }

    #[test]
    fn a_comment_goes_to_the_file_while_its_line_is_gone() {
        let mut line = commented("@@ -1 +1,2 @@\n one\n+two\n", 2);

        line.follow_code(&files("@@ -1 +1,2 @@\n one\n+three\n"));
        assert_eq!(line.annotation("id".into()).position(), None);

        line.follow_code(&files("@@ -1 +1,2 @@\n one\n+two\n"));
        assert_eq!(line.annotation("id".into()).position(), Some(&position(2)));
    }

    fn commented(hunk: &str, line: usize) -> CommentedLine {
        CommentedLine::at(position(line), &files(hunk))
    }

    fn position(line: usize) -> DiffLinePosition {
        DiffLinePosition::new("a.txt", DiffSide::Modified, line)
    }

    fn files(hunk: &str) -> Vec<DiffFile> {
        // The counts in the test hunks don't matter here, so they are worked out.
        let body = hunk.split_once('\n').unwrap().1;
        let old = body.lines().filter(|line| !line.starts_with('+')).count();
        let new = body.lines().filter(|line| !line.starts_with('-')).count();
        DiffFile::parse(&format!(
            "--- a/a.txt\n+++ b/a.txt\n@@ -1,{old} +1,{new} @@\n{body}"
        ))
        .unwrap()
    }
}
