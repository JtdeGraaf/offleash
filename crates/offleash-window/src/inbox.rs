use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _, DropdownButton};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, AppContext as _, AsyncApp, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, PathPromptOptions, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window, div, relative, rems,
};
use offleash_core::comments::{CommentCounts, CommentStore, WaitsForUser, WorktreeKey};
use offleash_core::git::{GitError, find_worktree_root};
use offleash_core::inbox::{
    Entry, Ticket, Worktree, group_by_ticket, read_worktrees, without_doubles,
};
use offleash_core::pull_requests::{PullRequest, PullRequestsByBranch, read_pull_requests};
use offleash_core::reviewed::{Progress, ProgressByBranch, read_progress};
use offleash_core::sessions::{LinkedSession, Sessions};
use offleash_core::settings::{Settings, SettingsError, SettingsFile};
use offleash_core::updates::{current_version, fill_in_problem_link};
use rust_i18n::t;

use crate::background::{TIME_UNTIL_RETRY, run_in_background};
use crate::error_text::ErrorText as _;
use crate::pull_request::{pull_request_color, pull_request_text};
use crate::session::{show_status, status_hint};
use crate::time::text_for_age;

const SEARCH_WIDTH_REMS: f32 = 26.;
/// Without this much, the branch needs the room of what the tabs and the ticket tell too.
const ALL_COLUMNS_FROM_REMS: f32 = 60.;

/// All worktrees of the known repositories, grouped by ticket.
pub struct Inbox {
    data_folder: Arc<Path>,
    found: Option<Result<Found, SharedString>>,
    shows_older: bool,
    /// Why the last chosen folder was not added.
    notice: Option<SharedString>,
    reading: Option<Task<()>>,
    /// By the folder of the repository.
    pull_requests: HashMap<PathBuf, ReadPullRequests>,
    reading_pull_requests: Option<Task<()>>,
    /// Made on the first draw, because it needs the window.
    search: Option<Entity<InputState>>,
}

pub struct WorktreeOpened(pub Worktree);

impl EventEmitter<WorktreeOpened> for Inbox {}

struct Found {
    settings: Settings,
    /// By folder, as they were the last time. Null for one that is still being read.
    repositories: Vec<(PathBuf, Option<Result<ReadRepository, SharedString>>)>,
    entries: Vec<Entry>,
}

#[derive(Clone)]
struct ReadRepository {
    worktrees: Vec<Worktree>,
    reviews: HashMap<PathBuf, ReviewSoFar>,
}

/// What GitHub said the last time.
#[derive(Default)]
struct ReadPullRequests {
    by_branch: PullRequestsByBranch,
    /// Why there is nothing newer.
    problem: Option<SharedString>,
}

/// What the user did with a worktree.
#[derive(Clone)]
struct ReviewSoFar {
    /// The AI session that opened it.
    session: Option<LinkedSession>,
    /// It is someone else's pull request.
    is_someone_elses: bool,
    comments: CommentCounts,
    /// With when it was on screen. Null for one that never was.
    progress: Option<(Progress, SystemTime)>,
}

/// The reviews of all worktrees, as they are saved.
#[derive(Default)]
struct SavedReviews {
    comments: HashMap<WorktreeKey, CommentCounts>,
    others_pull_requests: HashSet<WorktreeKey>,
    progress: ProgressByBranch,
    sessions: HashMap<WorktreeKey, LinkedSession>,
}

impl SavedReviews {
    fn of(&self, worktree: &Worktree) -> Option<ReviewSoFar> {
        let key = WorktreeKey::find(&worktree.path)?;
        let comments = self.comments.get(&key).copied().unwrap_or_default();
        let branch = worktree.branch.clone().unwrap_or_default();
        Some(ReviewSoFar {
            session: self.sessions.get(&key).cloned(),
            is_someone_elses: self.others_pull_requests.contains(&key),
            comments,
            progress: self.progress.get(&(key, branch)).copied(),
        })
    }
}

impl Found {
    fn take_over(&mut self, folder: &Path, read: Result<ReadRepository, SharedString>) {
        for (known, last_read) in &mut self.repositories {
            if known == folder {
                *last_read = Some(read.clone());
            }
        }
        self.group();
    }

    fn group(&mut self) {
        let worktrees = self.read_repositories();
        let worktrees = worktrees.flat_map(|read| read.worktrees.clone()).collect();
        let mut entries = group_by_ticket(without_doubles(worktrees));
        // The latest change stays first among those that wait as much.
        entries.sort_by_key(|entry| self.waits_for_user(entry));
        self.entries = entries;
    }

    fn read_repositories(&self) -> impl Iterator<Item = &ReadRepository> {
        let read = self.repositories.iter();
        read.filter_map(|(_, read)| read.as_ref()?.as_ref().ok())
    }

    /// Repositories that could not be read, with the reason.
    fn problems(&self) -> impl Iterator<Item = &SharedString> {
        let read = self.repositories.iter();
        read.filter_map(|(_, read)| read.as_ref()?.as_ref().err())
    }

    fn unread(&self) -> impl Iterator<Item = &Path> {
        let unread = self.repositories.iter().filter(|(_, read)| read.is_none());
        unread.map(|(folder, _)| folder.as_path())
    }

    fn review_of(&self, worktree: &Worktree) -> Option<&ReviewSoFar> {
        self.read_repositories()
            .find_map(|read| read.reviews.get(&worktree.path))
    }

    fn waits_for_user(&self, entry: &Entry) -> WaitsForUser {
        let reviews = entry.worktrees.iter().filter_map(|one| self.review_of(one));
        let waits = reviews.map(|review| review.comments.waits_for_user());
        waits.min().unwrap_or(WaitsForUser::No)
    }

    fn repository_of(&self, worktree: &Worktree) -> Option<&Path> {
        self.repositories.iter().find_map(|(folder, read)| {
            let read = read.as_ref()?.as_ref().ok()?;
            let is_here = read.worktrees.iter().any(|one| one.path == worktree.path);
            is_here.then_some(folder.as_path())
        })
    }

    /// Work with open comments isn't done, however old it is.
    fn is_active(&self, entry: &Entry, now: SystemTime) -> bool {
        let days = self.settings.active_days;
        entry.worktrees.iter().any(|one| {
            let review = self.review_of(one);
            let has_comments =
                review.is_some_and(|review| review.comments != CommentCounts::default());
            one.is_active(now, days) || has_comments
        })
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.problems().next().is_none()
    }
}

impl Inbox {
    pub fn new(data_folder: Arc<Path>) -> Self {
        Self {
            data_folder,
            found: None,
            shows_older: false,
            notice: None,
            reading: None,
            pull_requests: HashMap::new(),
            reading_pull_requests: None,
            search: None,
        }
    }

    pub fn pause(&mut self) {
        self.reading = None;
        self.reading_pull_requests = None;
    }

    fn keep_reading_pull_requests(&mut self, cx: &mut Context<Self>) {
        let data_folder = self.data_folder.clone();
        self.reading_pull_requests = Some(cx.spawn(async move |inbox, cx| {
            loop {
                let file = SettingsFile::in_folder(&data_folder);
                let read = run_in_background(cx, move || file.read());
                // Reading the worktrees tells about a mistake in the settings.
                let Ok(settings) = read.await else {
                    return;
                };
                let readings: Vec<Task<()>> = settings
                    .repositories
                    .iter()
                    .map(|folder| read_pull_requests_aside(inbox.clone(), folder, cx))
                    .collect();
                for reading in readings {
                    reading.await;
                }
                let pause = Duration::from_secs(settings.pull_request_refresh_seconds);
                cx.background_executor().timer(pause).await;
            }
        }));
    }

    fn pull_request_of(&self, worktree: &Worktree, found: &Found) -> Option<&PullRequest> {
        let read = self.pull_requests.get(found.repository_of(worktree)?)?;
        read.by_branch.get(worktree.branch.as_ref()?)
    }

    pub fn keep_reading(&mut self, cx: &mut Context<Self>) {
        self.keep_reading_pull_requests(cx);
        let data_folder = self.data_folder.clone();
        self.reading = Some(cx.spawn(async move |inbox, cx| {
            loop {
                let data_folder = data_folder.clone();
                let read = run_in_background(cx, move || read_settings_and_reviews(&data_folder));
                let (settings, reviews) = match read.await {
                    Ok(read) => read,
                    // Until the mistake is out of the settings.
                    Err(error) => {
                        let shown = inbox.update(cx, |inbox, cx| {
                            inbox.found = Some(Err(error.text().into()));
                            cx.notify();
                        });
                        if shown.is_err() {
                            return;
                        }
                        cx.background_executor().timer(TIME_UNTIL_RETRY).await;
                        continue;
                    }
                };
                let wait = Duration::from_secs(settings.inbox_refresh_seconds);
                let (settings_now, reviews) = (settings.clone(), Arc::new(reviews));
                let shown = inbox.update(cx, |inbox, cx| {
                    inbox.start_round(settings_now);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                // Each one shows when it is read, so a slow one holds up nothing but itself.
                let readings: Vec<Task<()>> = settings
                    .repositories
                    .iter()
                    .map(|folder| read_aside(inbox.clone(), folder, &settings, &reviews, cx))
                    .collect();
                for reading in readings {
                    reading.await;
                }
                cx.background_executor().timer(wait).await;
            }
        }));
    }

    /// What was read before stays on screen until it is read again.
    fn start_round(&mut self, settings: Settings) {
        let mut before = match self.found.take() {
            Some(Ok(found)) => found.repositories,
            _ => Vec::new(),
        };
        let repositories = settings.repositories.iter().map(|folder| {
            let known = before.iter_mut().find(|(known, _)| known == folder);
            (folder.clone(), known.and_then(|(_, read)| read.take()))
        });
        let repositories = repositories.collect();
        let mut found = Found {
            settings,
            repositories,
            entries: Vec::new(),
        };
        found.group();
        self.found = Some(Ok(found));
    }

    fn add_repository(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some(t!("inbox.choose_repository").to_string().into()),
        });
        let file = SettingsFile::in_folder(&self.data_folder);
        cx.spawn(async move |inbox, cx| {
            let added = match chosen.await {
                Ok(Ok(Some(folders))) => {
                    run_in_background(cx, move || save_repositories(&file, &folders)).await
                }
                // Such as a Linux desktop without a window to choose files.
                Ok(Err(reason)) => {
                    let text = t!("inbox.no_folder_window", reason = reason).to_string();
                    Err(text.into())
                }
                Ok(Ok(None)) | Err(_) => return,
            };
            // The inbox is gone when the window closed in the meantime.
            let _ = inbox.update(cx, |inbox, cx| {
                inbox.notice = added.err();
                inbox.keep_reading(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Only takes it out of the inbox. Its files, comments and open tabs stay.
    fn remove_repository(&mut self, repository: PathBuf, cx: &mut Context<Self>) {
        let file = SettingsFile::in_folder(&self.data_folder);
        cx.spawn(async move |inbox, cx| {
            let removing = run_in_background(cx, move || file.remove_repository(&repository));
            let removed = removing.await;
            let _ = inbox.update(cx, |inbox, cx| {
                inbox.notice = removed.err().map(|error| error.text().into());
                inbox.keep_reading(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Adding is the button, and removing is in the menu beside it.
    fn show_repository_buttons(&self, cx: &Context<Self>) -> AnyElement {
        let add = Button::new("add-repository")
            .small()
            .icon(IconName::Plus)
            .label(t!("inbox.add_repository").to_string())
            .on_click(cx.listener(|inbox, _, _, cx| inbox.add_repository(cx)));
        let repositories: Vec<PathBuf> = match &self.found {
            Some(Ok(found)) => found.settings.repositories.clone(),
            _ => Vec::new(),
        };
        if repositories.is_empty() {
            return add.into_any_element();
        }
        let inbox = cx.weak_entity();
        DropdownButton::new("repositories")
            .button(add)
            .menu_accessibility_label(t!("inbox.remove_repository").to_string())
            .dropdown_menu(move |menu, _, _| {
                repositories.iter().fold(menu, |menu, repository| {
                    let text = t!("inbox.remove", path = repository.display()).to_string();
                    let (inbox, repository) = (inbox.clone(), repository.clone());
                    menu.item(PopupMenuItem::new(text).on_click(move |_, _, cx| {
                        let repository = repository.clone();
                        // The inbox is gone when the window closed in the meantime.
                        let _ = inbox.update(cx, |inbox, cx| {
                            inbox.remove_repository(repository, cx);
                        });
                    }))
                })
            })
            .into_any_element()
    }

    fn show_version(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let version = t!("inbox.version", version = current_version()).to_string();
        let link = match &self.found {
            Some(Ok(found)) => Some(fill_in_problem_link(&found.settings.problem_link)),
            _ => None,
        };
        let tell = link.map(|link| {
            Button::new("tell-about-problem")
                .ghost()
                .xsmall()
                .label(t!("inbox.tell_about_problem").to_string())
                .on_click(move |_, _, cx| cx.open_url(&link))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .px_4()
            .py_1()
            .border_t_1()
            .border_color(cx.theme().border)
            .text_color(cx.theme().muted_foreground)
            .child(version)
            .children(tell)
    }

    fn search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(search) = &self.search {
            return search.clone();
        }
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("inbox.search").to_string()));
        cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.search = Some(search.clone());
        search
    }

    fn show_found(&self, found: &Found, has_room: bool, cx: &Context<Self>) -> AnyElement {
        let now = SystemTime::now();
        let search = self.search.as_ref();
        let search = search.map_or(String::new(), |search| {
            search.read(cx).value().trim().to_lowercase()
        });
        let is_nothing_found =
            !search.is_empty() && !found.entries.iter().any(|entry| is_found(entry, &search));
        let (active, older): (Vec<&Entry>, Vec<&Entry>) = found
            .entries
            .iter()
            .filter(|entry| is_found(entry, &search))
            // Nobody searches for something to be told that it is old.
            .partition(|entry| !search.is_empty() || found.is_active(entry, now));
        let older_count = older.len();
        let shown_older = if self.shows_older { older } else { Vec::new() };

        let problems = found
            .problems()
            .map(|problem| Label::new(problem.clone()).text_color(cx.theme().danger));
        let unread = found.unread().map(|folder| {
            let text = t!("inbox.reading", path = folder.display()).to_string();
            Label::new(text).text_color(cx.theme().muted_foreground)
        });
        let entries = active
            .into_iter()
            .chain(shown_older)
            .map(|entry| self.show_entry(entry, found, now, has_room, cx));
        let github_problems = found.repositories.iter().filter_map(|(folder, _)| {
            let problem = self.pull_requests.get(folder)?.problem.clone()?;
            Some(Label::new(problem).text_color(cx.theme().muted_foreground))
        });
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
            .children(github_problems)
            .children(unread)
            .children(entries)
            .children(is_nothing_found.then(|| {
                Label::new(t!("inbox.not_found").to_string())
                    .text_color(cx.theme().muted_foreground)
            }));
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

    fn show_entry(
        &self,
        entry: &Entry,
        found: &Found,
        now: SystemTime,
        has_room: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let ticket = ticket_text(entry);
        let rows = entry.worktrees.iter().map(|worktree| {
            let pull_request = self.pull_request_of(worktree, found);
            show_worktree(
                worktree,
                found.review_of(worktree),
                pull_request,
                now,
                has_room,
                cx,
            )
        });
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let repositories = self.show_repository_buttons(cx);
        let search = self.search_input(window, cx);
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .px_4()
            .py_2()
            .bg(cx.theme().sidebar)
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .max_w(rems(SEARCH_WIDTH_REMS))
                    .child(Input::new(&search).small().cleanable(true)),
            )
            .child(repositories);
        let has_room = window.viewport_size().width
            >= rems(ALL_COLUMNS_FROM_REMS).to_pixels(window.rem_size());
        let body = match &self.found {
            None => show_message(t!("inbox.loading").to_string(), None, cx),
            Some(Err(problem)) => show_message(problem.to_string(), None, cx),
            Some(Ok(found)) if found.is_empty() && found.unread().next().is_some() => {
                show_message(t!("inbox.loading").to_string(), None, cx)
            }
            Some(Ok(found)) if found.is_empty() => {
                let hint = t!("inbox.empty_hint").to_string();
                show_message(t!("inbox.empty").to_string(), Some(hint), cx)
            }
            Some(Ok(found)) => self.show_found(found, has_room, cx),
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
            .child(self.show_version(cx))
    }
}

/// Every word has to be in the ticket, the branch or the repository of one of its worktrees.
fn is_found(entry: &Entry, search: &str) -> bool {
    let ticket = ticket_text(entry);
    entry.worktrees.iter().any(|worktree| {
        let name = worktree_name(worktree);
        let text = format!("{ticket} {name} {}", worktree.repository).to_lowercase();
        search.split_whitespace().all(|word| text.contains(word))
    })
}

fn ticket_text(entry: &Entry) -> String {
    match &entry.ticket {
        Some(Ticket::Key(key)) => key.clone(),
        Some(Ticket::Issue { number, .. }) => format!("#{number}"),
        None => String::new(),
    }
}

fn show_worktree(
    worktree: &Worktree,
    review: Option<&ReviewSoFar>,
    pull_request: Option<&PullRequest>,
    now: SystemTime,
    has_room: bool,
    cx: &Context<Inbox>,
) -> AnyElement {
    let opened = worktree.clone();
    let session = review.and_then(|review| review.session.as_ref());
    let status_button = session.filter(|_| has_room).and_then(|session| {
        let opened = session.clone();
        let open = cx.listener(move |inbox, _, _, cx| {
            if let Some(Ok(found)) = &inbox.found {
                cx.open_url(&opened.link(&found.settings.session_link));
            }
        });
        let id = SharedString::from(format!("session {}", worktree.path.display()));
        let is_someone_elses = review.is_some_and(|review| review.is_someone_elses);
        let hint = status_hint(session.status, is_someone_elses);
        Some(show_status(id, session.status?, &hint, cx, open))
    });
    let quiet = cx.theme().muted_foreground;
    let row = div()
        .flex()
        .w_full()
        .gap_4()
        .child(
            div()
                .flex()
                .flex_1()
                .min_w_0()
                .gap_3()
                .child(div().min_w_0().truncate().child(worktree_name(worktree)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(quiet)
                        .children(session.and_then(|session| session.name.clone())),
                )
                .children(status_button),
        )
        .children(review.and_then(|review| show_comment_counts(review.comments, cx)))
        .child(
            div()
                .w(relative(0.13))
                .truncate()
                .children(pull_request.map(|pull_request| {
                    div()
                        .text_color(pull_request_color(pull_request.status, cx))
                        .child(pull_request_text(pull_request))
                })),
        )
        .child(
            div().w_32().flex_none().text_color(quiet).child(
                review
                    .and_then(|review| text_for_progress(review, worktree))
                    .unwrap_or_default(),
            ),
        )
        .children(has_room.then(|| {
            div()
                .w(relative(0.13))
                .truncate()
                .text_color(quiet)
                .child(worktree.repository.clone())
        }))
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

/// What the user can do something about comes first.
fn show_comment_counts(counts: CommentCounts, cx: &Context<Inbox>) -> Option<impl IntoElement> {
    let (text, color) = if counts.needs_user > 0 {
        let text = t!("inbox.needs_user", count = counts.needs_user);
        (text, cx.theme().warning)
    } else if counts.answered > 0 {
        let text = t!("inbox.answered", count = counts.answered);
        (text, cx.theme().success)
    } else if counts.held > 0 {
        let text = t!("inbox.held", count = counts.held);
        (text, cx.theme().foreground)
    } else if counts.waiting > 0 {
        let text = t!("inbox.waiting", count = counts.waiting);
        (text, cx.theme().muted_foreground)
    } else {
        return None;
    };
    Some(div().flex_none().text_color(color).child(text.to_string()))
}

/// Null for a worktree without changes, or one that was never on screen.
fn text_for_progress(review: &ReviewSoFar, worktree: &Worktree) -> Option<SharedString> {
    let (Progress { reviewed, files }, seen_at) = review.progress?;
    if files == 0 {
        return None;
    }
    // It is saved in whole seconds.
    let seen_until = seen_at + Duration::from_secs(1);
    let text = if worktree
        .last_change
        .is_some_and(|change| change > seen_until)
    {
        t!("inbox.changed")
    } else if reviewed == files {
        t!("inbox.reviewed")
    } else {
        t!("inbox.progress", reviewed = reviewed, count = files)
    };
    Some(text.to_string().into())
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

fn read_settings_and_reviews(
    data_folder: &Path,
) -> Result<(Settings, SavedReviews), SettingsError> {
    let settings = SettingsFile::in_folder(data_folder).read()?;
    // What can't be read is told about when the worktree is opened.
    let comments = CommentStore::open(data_folder).ok();
    let comments = comments.as_ref();
    let reviews = SavedReviews {
        comments: comments
            .and_then(|store| store.count_by_worktree().ok())
            .unwrap_or_default(),
        others_pull_requests: comments
            .and_then(|store| store.read_pull_request_reviews().ok())
            .unwrap_or_default(),
        progress: read_progress(data_folder).unwrap_or_default(),
        sessions: Sessions::open(data_folder)
            .and_then(|sessions| sessions.by_worktree())
            .unwrap_or_default(),
    };
    Ok((settings, reviews))
}

fn read_aside(
    inbox: WeakEntity<Inbox>,
    folder: &Path,
    settings: &Settings,
    reviews: &Arc<SavedReviews>,
    cx: &AsyncApp,
) -> Task<()> {
    let (folder, settings, reviews) = (folder.to_owned(), settings.clone(), reviews.clone());
    cx.spawn(async move |cx| {
        let repository = folder.clone();
        let read = run_in_background(cx, move || {
            read_repository(&repository, &settings, &reviews)
        })
        .await
        .map_err(|error| not_read(&folder, &error));
        // The inbox is gone when the window closed in the meantime.
        let _ = inbox.update(cx, |inbox, cx| {
            if let Some(Ok(found)) = &mut inbox.found {
                found.take_over(&folder, read);
                cx.notify();
            }
        });
    })
}

fn read_pull_requests_aside(inbox: WeakEntity<Inbox>, folder: &Path, cx: &AsyncApp) -> Task<()> {
    let folder = folder.to_owned();
    cx.spawn(async move |cx| {
        let repository = folder.clone();
        let read = run_in_background(cx, move || read_pull_requests(&repository)).await;
        // The inbox is gone when the window closed in the meantime.
        let _ = inbox.update(cx, |inbox, cx| {
            let known = inbox.pull_requests.entry(folder.clone()).or_default();
            match read {
                Ok(by_branch) => {
                    *known = ReadPullRequests {
                        by_branch,
                        problem: None,
                    }
                }
                // What GitHub said before stays on screen.
                Err(error) => {
                    let text = t!(
                        "inbox.pull_requests_not_read",
                        path = folder.display(),
                        reason = error.text()
                    );
                    known.problem = Some(text.to_string().into());
                }
            }
            cx.notify();
        });
    })
}

fn read_repository(
    folder: &Path,
    settings: &Settings,
    saved: &SavedReviews,
) -> Result<ReadRepository, GitError> {
    let worktrees = read_worktrees(folder, settings)?;
    let reviews = worktrees
        .iter()
        .filter_map(|worktree| Some((worktree.path.clone(), saved.of(worktree)?)))
        .collect();
    Ok(ReadRepository { worktrees, reviews })
}

fn save_repositories(file: &SettingsFile, folders: &[PathBuf]) -> Result<(), SharedString> {
    let as_text = |error: SettingsError| SharedString::from(error.text());
    for folder in folders {
        let root = find_worktree_root(folder).map_err(|error| not_read(folder, &error))?;
        file.add_repository(&root).map_err(as_text)?;
    }
    Ok(())
}

fn not_read(repository: &Path, reason: &GitError) -> SharedString {
    let path = repository.display();
    let text = t!(
        "inbox.repository_not_read",
        path = path,
        reason = reason.text()
    );
    text.to_string().into()
}
