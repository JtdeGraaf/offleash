use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, AppContext as _, Context, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window, div, relative,
};
use offleash_core::git::{GitError, find_worktree_root};
use offleash_core::inbox::{Entry, Ticket, Worktree, group_by_ticket, read_worktrees};
use offleash_core::settings::{Settings, SettingsError, SettingsFile};
use rust_i18n::t;

use crate::time::text_for_age;

/// All worktrees of the known repositories, grouped by ticket.
pub struct Inbox {
    found: Option<Result<Found, SharedString>>,
    shows_older: bool,
    /// Why the last chosen folder was not added.
    notice: Option<SharedString>,
    reading: Option<Task<()>>,
}

pub struct WorktreeOpened(pub Worktree);

impl EventEmitter<WorktreeOpened> for Inbox {}

struct Found {
    settings: Settings,
    entries: Vec<Entry>,
    /// Repositories that could not be read, with the reason.
    problems: Vec<SharedString>,
}

impl Inbox {
    pub fn new() -> Self {
        Self {
            found: None,
            shows_older: false,
            notice: None,
            reading: None,
        }
    }

    pub fn pause(&mut self) {
        self.reading = None;
    }

    pub fn keep_reading(&mut self, cx: &mut Context<Self>) {
        self.reading = Some(cx.spawn(async move |inbox, cx| {
            loop {
                let found = cx.background_spawn(async { find_worktrees() }).await;
                // After a mistake in the settings there is nothing to repeat.
                let wait = found
                    .as_ref()
                    .ok()
                    .map(|found| Duration::from_secs(found.settings.inbox_refresh_seconds));
                let shown = inbox.update(cx, |inbox, cx| {
                    inbox.found = Some(found.map_err(|error| error.to_string().into()));
                    cx.notify();
                });
                let (Ok(()), Some(wait)) = (shown, wait) else {
                    return;
                };
                cx.background_executor().timer(wait).await;
            }
        }));
    }

    fn add_repository(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(t!("inbox.choose_repository").to_string().into()),
        });
        cx.spawn(async move |inbox, cx| {
            let Ok(Ok(Some(folders))) = chosen.await else {
                return;
            };
            let added = cx
                .background_spawn(async move { save_repositories(&folders) })
                .await;
            // The inbox is gone when the window closed in the meantime.
            let _ = inbox.update(cx, |inbox, cx| {
                inbox.notice = added.err();
                inbox.keep_reading(cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn show_found(&self, found: &Found, cx: &Context<Self>) -> AnyElement {
        let now = SystemTime::now();
        let days = found.settings.active_days;
        let (active, older): (Vec<&Entry>, Vec<&Entry>) = found
            .entries
            .iter()
            .partition(|entry| entry.worktrees.iter().any(|one| one.is_active(now, days)));
        let older_count = older.len();
        let shown_older = if self.shows_older { older } else { Vec::new() };

        let problems = found
            .problems
            .iter()
            .map(|problem| Label::new(problem.clone()).text_color(cx.theme().danger));
        let entries = active
            .into_iter()
            .chain(shown_older)
            .map(|entry| self.show_entry(entry, now, cx));
        let list = div()
            .id("worktrees")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px_4()
            .pb_4()
            .overflow_y_scroll()
            .children(problems)
            .children(entries);
        if older_count == 0 {
            return list.into_any_element();
        }

        let label = if self.shows_older {
            t!("inbox.hide_older")
        } else {
            t!("inbox.show_older", count = older_count)
        };
        let toggle = Button::new("older")
            .ghost()
            .small()
            .label(label.to_string())
            .on_click(cx.listener(|inbox, _, _, cx| {
                inbox.shows_older = !inbox.shows_older;
                cx.notify();
            }));
        list.child(div().flex().pt_2().child(toggle))
            .into_any_element()
    }

    fn show_entry(&self, entry: &Entry, now: SystemTime, cx: &Context<Self>) -> AnyElement {
        let ticket = match &entry.ticket {
            Some(Ticket::Key(key)) => key.clone(),
            Some(Ticket::Issue { number, .. }) => format!("#{number}"),
            None => String::new(),
        };
        let rows = entry
            .worktrees
            .iter()
            .map(|worktree| show_worktree(worktree, now, cx));
        div()
            .flex()
            .flex_none()
            .py_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .child(div().w_24().flex_none().pt_1().child(Label::new(ticket)))
            .child(div().flex().flex_col().flex_1().min_w_0().children(rows))
            .into_any_element()
    }
}

impl Render for Inbox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let add = Button::new("add-repository")
            .small()
            .icon(IconName::Plus)
            .label(t!("inbox.add_repository").to_string())
            .on_click(cx.listener(|inbox, _, _, cx| inbox.add_repository(cx)));
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px_4()
            .py_2()
            .bg(cx.theme().sidebar)
            .child(Label::new(t!("inbox.title").to_string()))
            .child(add);
        let body = match &self.found {
            None => show_message(t!("inbox.loading").to_string(), None, cx),
            Some(Err(problem)) => show_message(problem.to_string(), None, cx),
            Some(Ok(found)) if found.entries.is_empty() && found.problems.is_empty() => {
                let hint = t!("inbox.empty_hint").to_string();
                show_message(t!("inbox.empty").to_string(), Some(hint), cx)
            }
            Some(Ok(found)) => self.show_found(found, cx),
        };
        let notice = self.notice.iter().map(|notice| {
            let text = Label::new(notice.clone()).text_color(cx.theme().danger);
            div().flex_none().px_4().py_2().child(text)
        });
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(bar)
            .children(notice)
            .child(body)
    }
}

fn show_worktree(worktree: &Worktree, now: SystemTime, cx: &Context<Inbox>) -> AnyElement {
    let opened = worktree.clone();
    let quiet = cx.theme().muted_foreground;
    let row = div()
        .flex()
        .w_full()
        .gap_4()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(worktree_name(worktree)),
        )
        .child(
            div()
                .w(relative(0.2))
                .truncate()
                .text_color(quiet)
                .child(worktree.repository.clone()),
        )
        .child(
            div()
                .w_24()
                .flex_none()
                .text_color(quiet)
                .child(text_for_age(worktree.last_change, now)),
        );
    Button::new(SharedString::from(worktree.path.display().to_string()))
        .ghost()
        .small()
        .w_full()
        .accessibility_label(worktree_name(worktree))
        .child(row)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(WorktreeOpened(opened.clone()))))
        .into_any_element()
}

/// The branch, or the folder when a commit is checked out.
pub fn worktree_name(worktree: &Worktree) -> SharedString {
    let folder = || worktree.path.file_name().map(|name| name.to_string_lossy());
    match &worktree.branch {
        Some(branch) => branch.clone().into(),
        None => folder().unwrap_or_default().into_owned().into(),
    }
}

fn show_message(text: String, hint: Option<String>, cx: &Context<Inbox>) -> AnyElement {
    let quiet = cx.theme().muted_foreground;
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_1()
        .child(Label::new(text))
        .children(hint.map(|hint| Label::new(hint).text_color(quiet)))
        .into_any_element()
}

fn find_worktrees() -> Result<Found, SettingsError> {
    let settings = SettingsFile::find()?.read()?;
    let mut worktrees = Vec::new();
    let mut problems = Vec::new();
    for repository in &settings.repositories {
        match read_worktrees(repository, &settings) {
            Ok(found) => worktrees.extend(found),
            Err(error) => problems.push(not_read(repository, &error)),
        }
    }
    // Two chosen folders can be worktrees of the same repository.
    let mut known = HashSet::new();
    worktrees.retain(|worktree| known.insert(worktree.path.clone()));
    Ok(Found {
        settings,
        entries: group_by_ticket(worktrees),
        problems,
    })
}

fn save_repositories(folders: &[PathBuf]) -> Result<(), SharedString> {
    let as_text = |error: SettingsError| SharedString::from(error.to_string());
    let file = SettingsFile::find().map_err(as_text)?;
    for folder in folders {
        let root = find_worktree_root(folder).map_err(|error| not_read(folder, &error))?;
        file.add_repository(&root).map_err(as_text)?;
    }
    Ok(())
}

fn not_read(repository: &Path, reason: &GitError) -> SharedString {
    let path = repository.display();
    let text = t!("inbox.repository_not_read", path = path, reason = reason);
    text.to_string().into()
}
