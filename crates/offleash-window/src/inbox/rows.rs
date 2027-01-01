//! The rows of the inbox, under the step that comes next for the user.

use std::time::SystemTime;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div,
    relative,
};
use offleash_core::inbox::{Entry, Worktree};
use offleash_core::next_step::{NextStep, Standing};
use offleash_core::pull_requests::BranchPullRequest;
use offleash_core::saved_reviews::ReviewSoFar;
use rust_i18n::t;

use crate::inbox::{Found, Inbox, TicketOpened, WorktreeOpened, ticket_text, worktree_name};
use crate::pull_requests::{pull_request_color, pull_request_text};
use crate::sections::show_section;
use crate::session::{show_status, status_hint};
use crate::side_panel::show_counts;
use crate::time::text_for_age;

/// Everything one row tells.
struct Row<'a> {
    worktree: &'a Worktree,
    review: Option<&'a ReviewSoFar>,
    standing: Standing,
    pull_request: Option<&'a BranchPullRequest>,
}

impl Inbox {
    /// `entries` are in the order of their next step.
    pub(super) fn show_steps(
        &self,
        entries: &[&Entry],
        found: &Found,
        has_room: bool,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let steps = entries.chunk_by(|one, other| found.next_step(one) == found.next_step(other));
        let sections = steps.map(|entries| {
            let title = title_of(found.next_step(entries[0]));
            let rows = entries
                .iter()
                .map(|entry| self.show_entry(entry, found, has_room, cx));
            show_section(title, cx).pt_3().children(rows)
        });
        sections.collect()
    }

    pub(super) fn show_entry(
        &self,
        entry: &Entry,
        found: &Found,
        has_room: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = entry.worktrees.iter().map(|worktree| {
            let row = Row {
                worktree,
                review: found.review_of(worktree),
                standing: found.standing_of(worktree),
                pull_request: self.pull_request_of(worktree, found, cx),
            };
            show_row(&row, has_room, cx)
        });
        let ticket = div()
            .w_24()
            .flex_none()
            .pt_0p5()
            .text_sm()
            .child(ticket_text(entry))
            .children(show_way_to_open_all(entry, cx));
        div()
            .flex()
            .flex_none()
            .child(ticket)
            .child(div().flex().flex_col().flex_1().min_w_0().children(rows))
            .into_any_element()
    }
}

/// Null when everything is in one repository.
fn show_way_to_open_all(entry: &Entry, cx: &Context<Inbox>) -> Option<Div> {
    if !entry.has_more_repositories() {
        return None;
    }
    // Always in the same order, whatever changed last.
    let mut worktrees = entry.worktrees.clone();
    worktrees.sort_by(|one, other| {
        (&one.repository, &one.branch).cmp(&(&other.repository, &other.branch))
    });
    let id = SharedString::from(format!("together {}", ticket_text(entry)));
    let open = Button::new(id)
        .link()
        .xsmall()
        .label(t!("inbox.together").to_string())
        .tooltip(t!("inbox.together_hint").to_string())
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(TicketOpened(worktrees.clone()))));
    Some(div().flex().child(open))
}

fn title_of(step: NextStep) -> String {
    let title = match step {
        NextStep::NeedsYou => t!("inbox.step_needs_you"),
        NextStep::ReadyToReview => t!("inbox.step_ready"),
        NextStep::WithAgent => t!("inbox.step_with_agent"),
        NextStep::Nothing => t!("inbox.step_nothing"),
    };
    title.to_string()
}

fn show_row(row: &Row, has_room: bool, cx: &Context<Inbox>) -> AnyElement {
    let worktree = row.worktree;
    let quiet = cx.theme().muted_foreground;
    let pull_request = row.pull_request.map(|pull_request| {
        div()
            .text_color(pull_request_color(pull_request.status, cx))
            .child(pull_request_text(pull_request))
    });
    let repository = has_room.then(|| {
        div()
            .w(relative(0.1))
            .truncate()
            .text_color(quiet)
            .child(worktree.repository.clone())
    });
    let age = text_for_age(worktree.last_change, SystemTime::now());
    let columns = div()
        .flex()
        .w_full()
        .gap_4()
        .child(show_names(row, has_room, cx))
        .children(show_comment_counts(&row.standing, cx))
        .children(show_conflicts(worktree, cx))
        .child(div().w(relative(0.13)).truncate().children(pull_request))
        .child(show_size(row, cx))
        .children(repository)
        .child(div().w_24().flex_none().text_color(quiet).child(age));
    let opened = worktree.clone();
    Button::new(SharedString::from(worktree.path.display().to_string()))
        .ghost()
        .small()
        .w_full()
        .accessibility_label(worktree_name(worktree))
        .child(columns)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(WorktreeOpened(opened.clone()))))
        .into_any_element()
}

/// What the work is about first: the name of the session, or else the branch with its last commit.
fn show_names(row: &Row, has_room: bool, cx: &Context<Inbox>) -> Div {
    let branch = worktree_name(row.worktree);
    let session = row.review.and_then(|review| review.session.as_ref());
    let (name, about) = match session.and_then(|session| session.name.clone()) {
        Some(name) => (name.into(), Some(branch)),
        None => (branch, row.worktree.last_commit.clone().map(Into::into)),
    };
    let status = session.filter(|_| has_room).and_then(|session| {
        let opened = session.clone();
        let open = cx.listener(move |inbox, _, _, cx| {
            if let Some(Ok(found)) = &inbox.found {
                cx.open_url(&opened.link(&found.settings.session_link));
            }
        });
        let id = SharedString::from(format!("session {}", row.worktree.path.display()));
        let is_someone_elses = row.review.is_some_and(|review| review.is_someone_elses);
        let hint = status_hint(session.status, is_someone_elses);
        Some(show_status(id, session.status?, &hint, cx, open))
    });
    let about = div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_color(cx.theme().muted_foreground)
        .children(about);
    div()
        .flex()
        .flex_1()
        .min_w_0()
        .gap_3()
        .child(div().min_w_0().truncate().child(name))
        .child(about)
        .children(status)
}

/// What the user can do something about comes first.
fn show_comment_counts(standing: &Standing, cx: &Context<Inbox>) -> Option<impl IntoElement> {
    let counts = standing.comments;
    let (text, color) = if counts.needs_user > 0 {
        let text = t!("inbox.needs_user", count = counts.needs_user);
        (text, cx.theme().warning)
    } else if counts.answered > 0 {
        let text = t!("inbox.answered", count = counts.answered);
        (text, cx.theme().success)
    } else if counts.held > 0 {
        let text = t!("inbox.held", count = counts.held);
        (text, cx.theme().foreground)
    } else if standing.has_to_wake_agent() {
        let text = t!("inbox.wake_agent", count = counts.waiting);
        (text, cx.theme().warning)
    } else if counts.waiting > 0 {
        let text = t!("inbox.waiting", count = counts.waiting);
        (text, cx.theme().muted_foreground)
    } else {
        return None;
    };
    Some(div().flex_none().text_color(color).child(text.to_string()))
}

/// Null when git could merge everything.
fn show_conflicts(worktree: &Worktree, cx: &Context<Inbox>) -> Option<Div> {
    let count = worktree.conflicts();
    let text = t!("inbox.conflicts", count = count).to_string();
    let conflicts = div().flex_none().text_color(cx.theme().warning).child(text);
    (count > 0).then_some(conflicts)
}

/// How much there is to read, and how much of it is reviewed.
fn show_size(row: &Row, cx: &Context<Inbox>) -> Div {
    let size = row.standing.size.unwrap_or_default();
    let files = text_for_progress(&row.standing, row.worktree).or_else(|| match size.files {
        0 => None,
        1 => Some(t!("inbox.one_file").to_string()),
        count => Some(t!("inbox.files", count = count).to_string()),
    });
    let has_files = files.is_some();
    let files = div()
        .w_32()
        .flex_none()
        .text_color(cx.theme().muted_foreground)
        .children(files);
    let lines = show_counts(size.added, size.removed, cx.theme()).filter(|_| has_files);
    let lines = div().w_32().flex_none().children(lines);
    div().flex().flex_none().gap_2().child(files).child(lines)
}

/// Null for a worktree without changes, or one that was never on screen.
fn text_for_progress(standing: &Standing, worktree: &Worktree) -> Option<String> {
    let (progress, _) = standing.progress?;
    let (reviewed, files) = (progress.reviewed, progress.files);
    if files == 0 || standing.size.is_some_and(|size| size.files == 0) {
        return None;
    }
    let text = if standing.has_changed_since(worktree) {
        t!("inbox.changed")
    } else if reviewed == files {
        t!("inbox.reviewed")
    } else {
        t!("inbox.progress", reviewed = reviewed, count = files)
    };
    Some(text.to_string())
}
