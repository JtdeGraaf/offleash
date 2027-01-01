mod rows;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    Anchor, AnyElement, App, AppContext as _, AsyncApp, Context, Div, Entity, EventEmitter,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, WeakEntity, Window, div, px,
    rems,
};
use offleash_core::change_size::ChangeSizes;
use offleash_core::comments::{CommentCounts, WaitsForUser};
use offleash_core::git::{GitError, find_worktree_root};
use offleash_core::inbox::{
    Entry, Ticket, Worktree, group_by_ticket, read_worktrees, without_doubles,
};
use offleash_core::next_step::{NextStep, Standing};
use offleash_core::pull_requests::{BranchPullRequest, PullRequest};
use offleash_core::saved_reviews::{ReviewSoFar, SavedReviews};
use offleash_core::settings::{Settings, SettingsError, SettingsFile};
use rust_i18n::t;

use crate::background::{TIME_UNTIL_RETRY, run_in_background};
use crate::error_text::ErrorText as _;
use crate::grid::show_grid;
use crate::inbox::rows::work_grid;
use crate::menus::{menu_item, show_more};
use crate::pull_requests::{PullRequestList, PullRequestReady};

const SEARCH_WIDTH_REMS: f32 = 26.;
const BAR_REMS: f32 = 2.;

/// All worktrees of the known repositories, grouped by ticket.
pub struct Inbox {
    data_folder: Arc<Path>,
    found: Option<Result<Found, SharedString>>,
    shows_older: bool,
    /// Why the last chosen folder was not added.
    notice: Option<SharedString>,
    reading: Option<Task<()>>,
    pull_requests: Entity<PullRequestList>,
    /// Instead of the worktrees.
    shows_pull_requests: bool,
    /// Made on the first draw, because it needs the window.
    search: Option<Entity<InputState>>,
}

pub struct WorktreeOpened(pub Worktree);

/// All work on one ticket, to review together.
pub struct TicketOpened(pub Vec<Worktree>);

/// The code of a pull request, to review.
pub struct PullRequestOpened(pub PullRequestReady);

impl EventEmitter<WorktreeOpened> for Inbox {}
impl EventEmitter<TicketOpened> for Inbox {}
impl EventEmitter<PullRequestOpened> for Inbox {}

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
    sizes: ChangeSizes,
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
        entries.sort_by_key(|entry| (self.next_step(entry), self.waits_for_user(entry)));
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

    fn standing_of(&self, worktree: &Worktree) -> Standing {
        let mut read = self.read_repositories();
        let size = read.find_map(|read| read.sizes.of(worktree));
        let is_old = !worktree.is_active(SystemTime::now(), self.settings.active_days);
        let unknown = Standing {
            size,
            is_old,
            ..Standing::default()
        };
        self.review_of(worktree)
            .map_or(unknown, |review| review.standing(size, is_old))
    }

    /// Of the worktree that needs the user most.
    fn next_step(&self, entry: &Entry) -> NextStep {
        let worktrees = entry.worktrees.iter();
        let steps = worktrees.map(|one| self.standing_of(one).next_step(one));
        steps.min().unwrap_or(NextStep::Nothing)
    }

    fn sizes_in(&self, folder: &Path) -> ChangeSizes {
        let mut repositories = self.repositories.iter();
        let read = repositories.find(|(known, _)| known == folder);
        let read = read.and_then(|(_, read)| read.as_ref()?.as_ref().ok());
        read.map(|read| read.sizes.clone()).unwrap_or_default()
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
    pub fn new(data_folder: Arc<Path>, cx: &mut Context<Self>) -> Self {
        let pull_requests = cx.new(|_| PullRequestList::new(data_folder.clone()));
        cx.observe(&pull_requests, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&pull_requests, |_, _, ready: &PullRequestReady, cx| {
            cx.emit(PullRequestOpened(ready.clone()));
        })
        .detach();
        Self {
            data_folder,
            found: None,
            shows_older: false,
            notice: None,
            reading: None,
            pull_requests,
            shows_pull_requests: false,
            search: None,
        }
    }

    pub fn pause(&mut self, cx: &mut Context<Self>) {
        self.reading = None;
        self.pull_requests.update(cx, |list, _| list.pause());
    }

    fn pull_request_of(
        &self,
        worktree: &Worktree,
        found: &Found,
        cx: &App,
    ) -> Option<BranchPullRequest> {
        let of_branch = || {
            let repository = found.repository_of(worktree)?;
            let branch = worktree.branch.as_ref()?;
            let list = self.pull_requests.read(cx);
            list.of_branch(repository, branch).cloned()
        };
        let opened = self.opened_pull_request(worktree, found, cx);
        opened.map(PullRequest::as_of_branch).or_else(of_branch)
    }

    /// The one that Offleash made this worktree for. Null for any other worktree.
    fn opened_pull_request<'a>(
        &self,
        worktree: &Worktree,
        found: &Found,
        cx: &'a App,
    ) -> Option<&'a PullRequest> {
        let link = found.review_of(worktree)?.pull_request.as_ref()?;
        self.pull_requests.read(cx).of_link(link)
    }

    /// Every word has to be in the ticket, or in the name or the repository of one of its worktrees.
    fn is_found(&self, entry: &Entry, search: &str, found: &Found, cx: &App) -> bool {
        let ticket = ticket_text(entry);
        entry.worktrees.iter().any(|worktree| {
            let name = worktree_name(worktree);
            let opened = self.opened_pull_request(worktree, found, cx);
            let title = opened.map_or("", |one| one.title.as_str());
            let text = format!("{ticket} {name} {title} {}", worktree.repository).to_lowercase();
            search.split_whitespace().all(|word| text.contains(word))
        })
    }

    pub fn keep_reading(&mut self, cx: &mut Context<Self>) {
        self.pull_requests
            .update(cx, |list, cx| list.keep_reading(cx));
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
    fn show_repository_buttons(&self, cx: &Context<Self>) -> Div {
        let text = t!("inbox.add_repository").to_string();
        let add = Button::new("add-repository")
            .ghost()
            .small()
            .icon(IconName::Plus)
            .tooltip(text.clone())
            .accessibility_label(text)
            .on_click(cx.listener(|inbox, _, _, cx| inbox.add_repository(cx)));
        let buttons = div().flex().flex_none().ml_auto().child(add);
        let repositories: Vec<PathBuf> = match &self.found {
            Some(Ok(found)) => found.settings.repositories.clone(),
            _ => Vec::new(),
        };
        if repositories.is_empty() {
            return buttons;
        }
        let inbox = cx.entity();
        let more = show_more("repositories");
        let more = more.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            repositories.iter().fold(menu, |menu, repository| {
                let name = short_name(repository, &repositories);
                let repository = repository.clone();
                let text = t!("inbox.remove", name = name);
                menu.item(menu_item(text, &inbox, move |inbox, _, cx| {
                    inbox.remove_repository(repository.clone(), cx);
                }))
            })
        });
        buttons.child(more)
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

    /// In small letters.
    fn searched(&self, cx: &App) -> String {
        let search = self.search.as_ref();
        search.map_or(String::new(), |search| {
            search.read(cx).value().trim().to_lowercase()
        })
    }

    fn show_choice_of_list(&self, cx: &Context<Self>) -> TabBar {
        let to_review = self.pull_requests.read(cx).count_to_review();
        let pull_requests = if to_review > 0 {
            t!("inbox.pull_requests_to_review", count = to_review)
        } else {
            t!("inbox.pull_requests")
        };
        TabBar::new("lists")
            .underline()
            .small()
            .selected_index(usize::from(self.shows_pull_requests))
            .child(Tab::new().label(t!("inbox.worktrees").to_string()))
            .child(Tab::new().label(pull_requests.to_string()))
            .on_click(cx.listener(|inbox, index: &usize, _, cx| {
                inbox.shows_pull_requests = *index == 1;
                cx.notify();
            }))
    }

    fn show_pull_requests(&self, cx: &mut Context<Self>) -> AnyElement {
        let search = self.searched(cx);
        self.pull_requests
            .update(cx, |list, cx| list.show(&search, cx))
    }

    fn show_found(&self, found: &Found, cx: &Context<Self>) -> AnyElement {
        let now = SystemTime::now();
        let search = self.searched(cx);
        let is_found = |entry: &Entry| self.is_found(entry, &search, found, cx);
        let is_nothing_found = !search.is_empty() && !found.entries.iter().any(&is_found);
        let (active, older): (Vec<&Entry>, Vec<&Entry>) = found
            .entries
            .iter()
            .filter(|entry| is_found(entry))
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
        let has_rows = !active.is_empty() || !shown_older.is_empty();
        let steps = self.show_steps(&active, found, cx);
        let shown_older = shown_older
            .into_iter()
            .map(|entry| self.show_entry(entry, found, cx));
        let not_asked = self.pull_requests.read(cx).problems(false).into_iter();
        let not_asked =
            not_asked.map(|text| Label::new(text).text_color(cx.theme().muted_foreground));
        let nothing_found = is_nothing_found.then(|| {
            let text = Label::new(t!("inbox.not_found").to_string());
            text.text_color(cx.theme().muted_foreground)
        });
        let told = problems.chain(not_asked).chain(unread).chain(nothing_found);
        let told: Vec<Label> = told.collect();
        let told = (!told.is_empty()).then(|| {
            let all = div().flex().flex_col().gap_1().pt_3();
            all.children(told)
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
            .children(told)
            .children(steps);
        if older_count == 0 {
            return show_below_heading(has_rows, list, cx);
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
        let older = show_grid().children(shown_older);
        let list = list.child(div().flex().pt_2().ml(rems(-0.5)).child(toggle));
        show_below_heading(has_rows, list.child(older), cx)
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
            .px_4()
            .h(rems(BAR_REMS))
            .border_b_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .gap_6()
            // Its line is the one below the bar.
            .child(
                div()
                    .self_end()
                    .mb(px(-1.))
                    .child(self.show_choice_of_list(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .max_w(rems(SEARCH_WIDTH_REMS))
                    .child(Input::new(&search).small().cleanable(true)),
            )
            .child(repositories);
        let body = match &self.found {
            None => show_message(t!("inbox.loading").to_string()),
            Some(Err(problem)) => show_message(problem.to_string()),
            Some(Ok(_)) if self.shows_pull_requests && self.pull_requests.read(cx).is_empty() => {
                show_empty(cx)
            }
            Some(Ok(_)) if self.shows_pull_requests => self.show_pull_requests(cx),
            Some(Ok(found)) if found.is_empty() && found.unread().next().is_some() => {
                show_message(t!("inbox.loading").to_string())
            }
            Some(Ok(found)) if found.is_empty() => show_empty(cx),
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
            .text_sm()
            .child(bar)
            .children(notice)
            .child(body)
    }
}

impl Inbox {
    pub fn pull_requests(&self) -> &Entity<PullRequestList> {
        &self.pull_requests
    }

    pub fn choose_pull_requests(&mut self, cx: &mut Context<Self>) {
        self.shows_pull_requests = true;
        cx.notify();
    }
}

fn ticket_text(entry: &Entry) -> String {
    entry.ticket.as_ref().map(Ticket::text).unwrap_or_default()
}

/// The branch, or the folder when a commit is checked out.
pub fn worktree_name(worktree: &Worktree) -> SharedString {
    let folder = || worktree.path.file_name().map(|name| name.to_string_lossy());
    match &worktree.branch {
        Some(branch) => branch.clone().into(),
        None => folder().unwrap_or_default().into_owned().into(),
    }
}

/// The names of the columns stay in sight.
fn show_below_heading(has_rows: bool, list: impl IntoElement, cx: &Context<Inbox>) -> AnyElement {
    let heading = has_rows.then(|| show_grid().child(work_grid().show_heading(cx)));
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(div().flex_none().px_4().children(heading))
        .child(list)
        .into_any_element()
}

/// The folder, or the whole path when another one has the same name.
fn short_name(repository: &Path, all: &[PathBuf]) -> String {
    let same = all
        .iter()
        .filter(|one| one.file_name() == repository.file_name());
    match repository.file_name() {
        Some(name) if same.count() == 1 => name.to_string_lossy().into_owned(),
        _ => repository.display().to_string(),
    }
}

/// Adding a repository is all that there is to do.
fn show_empty(cx: &Context<Inbox>) -> AnyElement {
    let hint = Label::new(t!("inbox.empty_hint").to_string());
    let add = Button::new("add-first-repository")
        .primary()
        .small()
        .label(t!("inbox.add_repository").to_string())
        .on_click(cx.listener(|inbox, _, _, cx| inbox.add_repository(cx)));
    show_in_the_middle()
        .child(Label::new(t!("inbox.empty").to_string()))
        .child(hint.text_color(cx.theme().muted_foreground))
        .child(div().pt_2().child(add))
        .into_any_element()
}

fn show_message(text: String) -> AnyElement {
    show_in_the_middle()
        .child(Label::new(text))
        .into_any_element()
}

fn show_in_the_middle() -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_1()
}

fn read_settings_and_reviews(
    data_folder: &Path,
) -> Result<(Settings, SavedReviews), SettingsError> {
    let settings = SettingsFile::in_folder(data_folder).read()?;
    Ok((settings, SavedReviews::read(data_folder)))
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
        let before = inbox.read_with(cx, |inbox, _| match &inbox.found {
            Some(Ok(found)) => found.sizes_in(&folder),
            _ => ChangeSizes::default(),
        });
        // The inbox is gone when the window closed in the meantime.
        let Ok(before) = before else {
            return;
        };
        let repository = folder.clone();
        let read = run_in_background(cx, move || {
            read_repository(&repository, &settings, &reviews, &before)
        })
        .await
        .map_err(|error| not_read(&folder, &error));
        let _ = inbox.update(cx, |inbox, cx| {
            if let Some(Ok(found)) = &mut inbox.found {
                found.take_over(&folder, read);
                cx.notify();
            }
        });
    })
}

fn read_repository(
    folder: &Path,
    settings: &Settings,
    saved: &SavedReviews,
    sizes: &ChangeSizes,
) -> Result<ReadRepository, GitError> {
    let worktrees = read_worktrees(folder, settings)?;
    let now = SystemTime::now();
    let is_active = |worktree: &&Worktree| worktree.is_active(now, settings.active_days);
    let active: Vec<&Worktree> = worktrees.iter().filter(is_active).collect();
    let sizes = ChangeSizes::read(&active, sizes, settings);
    let reviews = worktrees
        .iter()
        .filter_map(|worktree| Some((worktree.path.clone(), saved.of(worktree)?)))
        .collect();
    Ok(ReadRepository {
        worktrees,
        reviews,
        sizes,
    })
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
