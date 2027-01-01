//! The rows of the inbox, under the step that comes next for the user.

use std::time::SystemTime;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, Context, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div,
};
use offleash_core::inbox::{Entry, Worktree};
use offleash_core::next_step::{NextStep, Standing};
use offleash_core::pull_requests::BranchPullRequest;
use offleash_core::saved_reviews::ReviewSoFar;
use rust_i18n::t;

use crate::branch_name::show_branch_name;
use crate::grid::{Grid, Width, show_grid, show_grid_group, show_grid_row};
use crate::inbox::{Found, Inbox, TicketOpened, WorktreeOpened, ticket_text, worktree_name};
use crate::pull_requests::{pull_request_color, pull_request_text};
use crate::session::{show_status, status_hint};
use crate::side_panel::show_counts;
use crate::time::text_for_age;

/// Everything one row tells.
struct Row<'a> {
    worktree: &'a Worktree,
    review: Option<&'a ReviewSoFar>,
    standing: Standing,
    pull_request: Option<BranchPullRequest>,
    /// Null for a worktree that Offleash didn't make for a pull request.
    title: Option<&'a str>,
}

/// The columns of the work.
pub(super) fn work_grid() -> Grid {
    Grid::new([
        (t!("grid.name").to_string(), Width::Share(1.)),
        (t!("grid.state").to_string(), Width::Rems(12.)),
        (t!("grid.changes").to_string(), Width::Rems(9.)),
        (t!("grid.pull_request").to_string(), Width::Rems(11.)),
        (t!("grid.last_change").to_string(), Width::Rems(7.)),
    ])
}

impl Inbox {
    /// `entries` are in the order of their next step.
    pub(super) fn show_steps(
        &self,
        entries: &[&Entry],
        found: &Found,
        cx: &Context<Self>,
    ) -> Vec<Div> {
        let steps = entries.chunk_by(|one, other| found.next_step(one) == found.next_step(other));
        let sections = steps.map(|entries| {
            let title = title_of(found.next_step(entries[0]));
            let rows = entries
                .iter()
                .map(|entry| self.show_entry(entry, found, cx));
            show_grid().child(show_grid_group(title, cx)).children(rows)
        });
        sections.collect()
    }

    pub(super) fn show_entry(
        &self,
        entry: &Entry,
        found: &Found,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ticket = ticket_text(entry);
        let heading = show_way_to_open_all(entry, cx);
        let has_heading = heading.is_some();
        let rows = entry.worktrees.iter().map(|worktree| {
            let row = Row {
                worktree,
                review: found.review_of(worktree),
                standing: found.standing_of(worktree),
                pull_request: self.pull_request_of(worktree, found, cx),
                title: self
                    .opened_pull_request(worktree, found, cx)
                    .map(|one| one.title.as_str()),
            };
            // The heading has it already.
            let ticket = Some(ticket.as_str()).filter(|text| !has_heading && !text.is_empty());
            show_row(&row, ticket, cx)
        });
        div()
            .flex()
            .flex_col()
            .flex_none()
            .children(heading)
            .children(rows)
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
        .ghost()
        .xsmall()
        .label(t!("inbox.together").to_string())
        .tooltip(t!("inbox.together_hint").to_string())
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(TicketOpened(worktrees.clone()))));
    let ticket = div().text_color(cx.theme().muted_foreground);
    let heading = show_grid_row(cx).items_center().gap_2().px_2().py_1();
    Some(heading.child(ticket.child(ticket_text(entry))).child(open))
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

/// What the work is with how far it is, and below it what tells it apart from others. `ticket` is null without one.
fn show_row(row: &Row, ticket: Option<&str>, cx: &Context<Inbox>) -> AnyElement {
    let worktree = row.worktree;
    let quiet = cx.theme().muted_foreground;
    let pull_request = row.pull_request.as_ref().map(|pull_request| {
        div()
            .text_color(pull_request_color(pull_request.status, cx))
            .child(pull_request_text(pull_request))
    });
    let (name, about) = names_of(row);
    let about = [
        Some(worktree.repository.clone()),
        ticket.map(str::to_owned),
        about,
    ];
    let about: Vec<String> = about.into_iter().flatten().collect();
    let label = name.clone();
    let name = if row.worktree.branch.as_deref() == Some(name.as_ref()) {
        show_branch_name(&name)
    } else {
        div().truncate().child(name)
    };
    let name = div()
        .child(name)
        .child(div().truncate().text_color(quiet).child(about.join(" · ")));
    let state = div()
        .flex()
        .flex_wrap()
        .gap_x_3()
        .children(show_comment_counts(&row.standing, cx))
        .children(show_conflicts(worktree, cx))
        .children(show_session(row, cx));
    let age = text_for_age(worktree.last_change, SystemTime::now());
    let cells = [
        name,
        state,
        show_size(row, cx),
        div().truncate().children(pull_request),
        div().truncate().text_color(quiet).child(age),
    ];
    let opened = worktree.clone();
    let id = SharedString::from(worktree.path.display().to_string());
    let open = work_grid()
        .show_button(id, cells, cx)
        .accessibility_label(label)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(WorktreeOpened(opened.clone()))));
    show_grid_row(cx).child(open).into_any_element()
}

/// What the work is about first: the pull request, the name of the session, or else the branch with its last commit.
fn names_of(row: &Row) -> (SharedString, Option<String>) {
    let branch = worktree_name(row.worktree);
    if let Some(title) = row.title {
        return (title.to_owned().into(), Some(branch.to_string()));
    }
    let session = row.review.and_then(|review| review.session.as_ref());
    match session.and_then(|session| session.name.clone()) {
        Some(name) => (name.into(), Some(branch.to_string())),
        None => (branch, row.worktree.last_commit.clone()),
    }
}

/// Null when no agent is known.
fn show_session(row: &Row, cx: &Context<Inbox>) -> Option<Button> {
    let session = row.review?.session.as_ref()?;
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
}

/// What the user can do something about comes first.
fn show_comment_counts(standing: &Standing, cx: &Context<Inbox>) -> Option<impl IntoElement> {
    let counts = standing.comments;
    let (text, color) = if counts.needs_user > 0 {
        let text = t!("inbox.needs_user", count = counts.needs_user);
        (text, cx.theme().warning)
    } else if counts.answered > 0 {
        let text = t!("inbox.answered", count = counts.answered);
        (text, cx.theme().foreground)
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
    let lines = show_counts(size.added, size.removed, cx.theme()).filter(|_| has_files);
    let files = files.map(|files| {
        div()
            .truncate()
            .text_color(cx.theme().muted_foreground)
            .child(files)
    });
    div().children(files).children(lines)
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
