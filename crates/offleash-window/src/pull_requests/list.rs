//! The open pull requests of all repositories in the inbox. A click opens one for review.

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, App, AsyncApp, Context, Div, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    WeakEntity, div, rems,
};
use offleash_core::inbox::Worktree;
use offleash_core::pull_requests::{
    BranchPullRequest, CommentCount, Group, ListedPullRequest, Mark, Marks, PullRequest,
    PullRequestError, PullRequestMarks, PullRequestStatus, PullRequests, ReadyToReview,
    read_pull_requests, set_up_pull_request,
};
use offleash_core::settings::{Settings, SettingsFile};
use rust_i18n::t;

use crate::background::{BackgroundStore, TIME_UNTIL_RETRY, run_in_background};
use crate::error_text::ErrorText as _;
use crate::grid::{Grid, Width, show_grid, show_grid_group, show_grid_row};
use crate::pull_requests::{about_text, pull_request_color, status_text};
use crate::time::text_for_age;

pub struct PullRequestList {
    data_folder: Arc<Path>,
    /// In the order of the settings.
    repositories: Vec<ReadRepository>,
    shows_others: bool,
    /// The one whose code is on its way.
    opening: Option<(SharedString, Task<()>)>,
    /// The links of those that could not be opened, so the next one is another.
    not_opened: HashSet<String>,
    /// Why the last one could not be opened.
    notice: Option<SharedString>,
    reading: Option<Task<()>>,
    /// When the last round was done.
    asked_at: Option<Instant>,
    /// What the user's agent says about them.
    marks: Marks,
    reading_marks: Option<Task<()>>,
}

/// Why a pull request is where it is in the list.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// The user's agent says so.
    Ready,
    Of(Group),
}

/// The code of a pull request is in a worktree.
#[derive(Clone)]
pub struct PullRequestReady {
    pub worktree: Worktree,
    /// What to compare with. Null when the worktree is compared with that already.
    pub base: Option<String>,
}

impl EventEmitter<PullRequestReady> for PullRequestList {}

struct ReadRepository {
    folder: PathBuf,
    state: State,
    /// Null when nothing is wrong.
    problem: Option<Problem>,
}

/// What the host said the last time.
enum State {
    NotRead,
    /// It is on no host that Offleash knows.
    NoHost,
    Read(PullRequests),
}

struct Problem {
    text: SharedString,
    /// The user never chose to have the program of this host.
    is_missing_program: bool,
}

impl ReadRepository {
    fn name(&self) -> String {
        let name = self.folder.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    }

    fn open(&self) -> &[ListedPullRequest] {
        match &self.state {
            State::Read(read) => &read.open,
            State::NotRead | State::NoHost => &[],
        }
    }

    fn take_over(&mut self, read: Result<Option<PullRequests>, PullRequestError>) {
        self.problem = None;
        match read {
            Ok(Some(read)) => self.state = State::Read(read),
            Ok(None) => self.state = State::NoHost,
            // What the host said before stays on screen.
            Err(error) => {
                self.problem = Some(Problem {
                    text: error.text().into(),
                    is_missing_program: matches!(error, PullRequestError::NoProgram(_)),
                });
            }
        }
    }
}

impl PullRequestList {
    pub fn new(data_folder: Arc<Path>) -> Self {
        Self {
            data_folder,
            repositories: Vec::new(),
            shows_others: false,
            opening: None,
            not_opened: HashSet::new(),
            notice: None,
            reading: None,
            asked_at: None,
            marks: Marks::new(),
            reading_marks: None,
        }
    }

    /// A pull request that is being opened goes on.
    pub fn pause(&mut self) {
        self.reading = None;
        self.reading_marks = None;
    }

    pub fn keep_reading(&mut self, cx: &mut Context<Self>) {
        self.reading_marks = Some(keep_reading_marks(self.data_folder.clone(), cx));
        let data_folder = self.data_folder.clone();
        self.reading = Some(cx.spawn(async move |list, cx| {
            loop {
                let file = SettingsFile::in_folder(&data_folder);
                // Reading the worktrees tells about a mistake in the settings.
                let Ok(settings) = run_in_background(cx, move || file.read()).await else {
                    return;
                };
                let started = list.update(cx, |list, cx| {
                    list.start_round(&settings);
                    cx.notify();
                    list.left_to_wait(&settings)
                });
                let Ok(left) = started else {
                    return;
                };
                if !left.is_zero() {
                    cx.background_executor().timer(left).await;
                    continue;
                }
                let folders = settings.repositories.iter();
                let readings: Vec<Task<()>> = folders
                    .map(|folder| read_aside(list.clone(), folder, &settings, cx))
                    .collect();
                for reading in readings {
                    reading.await;
                }
                let done = list.update(cx, |list, _| list.asked_at = Some(Instant::now()));
                if done.is_err() {
                    return;
                }
                let pause = Duration::from_secs(settings.pull_request_refresh_seconds);
                cx.background_executor().timer(pause).await;
            }
        }));
    }

    /// Going back and forth between the tabs doesn't ask the hosts every time.
    fn left_to_wait(&self, settings: &Settings) -> Duration {
        let mut repositories = self.repositories.iter();
        let has_new = repositories.any(|one| matches!(one.state, State::NotRead));
        let Some(asked) = self.asked_at.filter(|_| !has_new) else {
            return Duration::ZERO;
        };
        let pause = Duration::from_secs(settings.pull_request_refresh_seconds);
        pause.saturating_sub(asked.elapsed())
    }

    fn start_round(&mut self, settings: &Settings) {
        let mut before = std::mem::take(&mut self.repositories);
        let repositories = settings.repositories.iter().map(|folder| {
            let known = before.iter().position(|known| known.folder == *folder);
            known.map_or_else(
                || ReadRepository {
                    folder: folder.clone(),
                    state: State::NotRead,
                    problem: None,
                },
                |known| before.remove(known),
            )
        });
        self.repositories = repositories.collect();
    }

    /// Whether there is no repository to have any.
    pub fn is_empty(&self) -> bool {
        self.repositories.is_empty()
    }

    /// Null for one that is not open any more, or not read yet.
    pub fn of_link(&self, link: &str) -> Option<&PullRequest> {
        let open = self.repositories.iter().flat_map(ReadRepository::open);
        let mut open = open.map(|listed| &listed.pull_request);
        open.find(|one| one.link == link)
    }

    /// The one that matters most for a branch in this repository.
    pub fn of_branch(&self, repository: &Path, branch: &str) -> Option<&BranchPullRequest> {
        let mut repositories = self.repositories.iter();
        let found = repositories.find(|known| known.folder == repository)?;
        match &found.state {
            State::Read(read) => read.by_branch.get(branch),
            State::NotRead | State::NoHost => None,
        }
    }

    /// With an agent that marks them, only what it calls ready.
    pub fn count_to_review(&self) -> usize {
        self.to_review().count()
    }

    fn to_review(&self) -> impl Iterator<Item = (&Path, &PullRequest)> {
        let open = || self.repositories.iter().flat_map(ReadRepository::open);
        let has_marks = open().any(|one| self.mark_of(&one.pull_request).is_some());
        let counted = if has_marks {
            Part::Ready
        } else {
            Part::Of(Group::NeedsMyReview)
        };
        let repositories = self.repositories.iter();
        repositories.flat_map(move |repository| {
            let open = repository.open().iter();
            let open = open.filter(move |one| self.part_of(one) == counted);
            open.map(|one| (repository.folder.as_path(), &one.pull_request))
        })
    }

    /// For the user, as they are on screen, with the repository each one is in. Those that could not be opened are last.
    pub fn list_to_review(&self) -> Vec<(PathBuf, PullRequest)> {
        let to_review = self.to_review();
        let to_review = to_review.map(|(folder, one)| (folder.to_owned(), one.clone()));
        let mut to_review: Vec<_> = to_review.collect();
        to_review.sort_by_key(|(_, one)| {
            let could_open = !self.not_opened.contains(&one.link);
            Reverse((could_open, one.updated_at))
        });
        to_review
    }

    /// Null without one, and when it is about an older commit.
    fn mark_of(&self, pull_request: &PullRequest) -> Option<&Mark> {
        let mark = self.marks.get(&pull_request.link)?;
        mark.is_about(pull_request).then_some(mark)
    }

    fn part_of(&self, listed: &ListedPullRequest) -> Part {
        match self.mark_of(&listed.pull_request) {
            Some(mark) if mark.is_ready => Part::Ready,
            _ => Part::Of(listed.group),
        }
    }

    /// What the agent says about it, for below its title.
    fn text_of_mark(&self, pull_request: &PullRequest) -> Option<String> {
        let age = |mark: &Mark| text_for_age(Some(mark.marked_at), SystemTime::now());
        let text = match self.mark_of(pull_request) {
            None if self.marks.contains_key(&pull_request.link) => t!("pull_requests.look_again"),
            None => return None,
            Some(mark) if !mark.is_ready => {
                t!(
                    "pull_requests.not_ready",
                    reason = mark.reason,
                    age = age(mark)
                )
            }
            Some(mark) if mark.reason.is_empty() => return None,
            Some(mark) => {
                t!(
                    "pull_requests.ready_because",
                    reason = mark.reason,
                    age = age(mark)
                )
            }
        };
        Some(text.to_string())
    }

    /// Where it could not be read, by what is wrong. Without the program of a host, that is only told when `is_asked`.
    pub fn problems(&self, is_asked: bool) -> Vec<String> {
        let mut problems: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for repository in &self.repositories {
            let problem = repository.problem.as_ref();
            if let Some(problem) = problem.filter(|one| is_asked || !one.is_missing_program) {
                let names = problems.entry(&problem.text).or_default();
                names.push(repository.name());
            }
        }
        let problems = problems.into_iter().map(|(reason, names)| {
            let text = t!(
                "pull_requests.not_read",
                names = names.join(", "),
                reason = reason
            );
            text.to_string()
        });
        problems.collect()
    }

    pub fn open(&mut self, repository: PathBuf, pull_request: PullRequest, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        self.notice = None;
        cx.notify();
        let link = pull_request.link.clone();
        let shown_link = SharedString::from(link.clone());
        let name = format!("#{} {}", pull_request.number, pull_request.title);
        let data_folder = self.data_folder.clone();
        let setting_up = run_in_background(cx, move || {
            let settings = SettingsFile::in_folder(&data_folder).read();
            let settings = settings.map_err(|error| error.text())?;
            set_up_pull_request(&repository, &pull_request, &data_folder, &settings)
                .map_err(|error| error.text())
        });
        let opening = cx.spawn(async move |list, cx| {
            let ready = setting_up.await;
            // The list is gone when the window closed in the meantime.
            let _ = list.update(cx, |list, cx| {
                list.opening = None;
                cx.notify();
                match ready {
                    Ok(ReadyToReview { worktree, base }) => {
                        list.not_opened.remove(&link);
                        cx.emit(PullRequestReady { worktree, base });
                    }
                    Err(reason) => {
                        let text = t!("pull_requests.not_opened", name = name, reason = reason);
                        list.notice = Some(text.to_string().into());
                        list.not_opened.insert(link);
                    }
                }
            });
        });
        self.opening = Some((shown_link, opening));
    }

    /// The last changed first.
    fn find_in(&self, part: Part, search: &str) -> Vec<(&ReadRepository, &PullRequest)> {
        let mut found = Vec::new();
        for repository in &self.repositories {
            let listed = repository.open().iter();
            let listed = listed.filter(|one| self.part_of(one) == part);
            let listed = listed.map(|one| (repository, &one.pull_request));
            found.extend(listed.filter(|(repository, one)| has_words(repository, one, search)));
        }
        found.sort_by_key(|(_, one)| Reverse(one.updated_at));
        found
    }

    /// `search` is in small letters. Every word has to be in it.
    pub fn show(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let in_part = |part: Part| self.find_in(part, search);
        let show_part = |title: String, part: Part| {
            let found = in_part(part);
            let rows = found
                .into_iter()
                .map(|(repository, one)| self.show_row(repository, one, cx));
            let rows: Vec<Div> = rows.collect();
            (!rows.is_empty()).then(|| show_grid().child(show_grid_group(title, cx)).children(rows))
        };
        let others = in_part(Part::Of(Group::Other)).len();
        let parts = [Group::NeedsMyReview, Group::Mine].map(Part::Of);
        let mut not_others = parts.into_iter().chain([Part::Ready]);
        let has_rows = not_others.any(|part| !in_part(part).is_empty())
            || others > 0 && (self.shows_others || !search.is_empty());
        let parts = [Group::NeedsMyReview, Group::Mine, Group::Other].map(Part::Of);
        let mut parts = parts.into_iter().chain([Part::Ready]);
        let has_found = parts.any(|part| !in_part(part).is_empty());
        // Nobody searches for something to be told that it is hidden.
        let shows_others = self.shows_others || !search.is_empty();
        let quiet = cx.theme().muted_foreground;
        let problems = self.problems(true).into_iter();
        let problems = problems.map(|text| Label::new(text).text_color(quiet));
        let notice = self.notice.clone();
        let notice = notice.map(|text| Label::new(text).text_color(cx.theme().danger));
        let told: Vec<Label> = notice.into_iter().chain(problems).collect();
        let told = (!told.is_empty()).then(|| {
            let told = div().flex().flex_col().gap_1().children(told);
            told.pt_3()
        });
        let heading = has_rows.then(|| show_grid().child(pull_request_grid().show_heading(cx)));
        let list = div()
            .id("pull-requests")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px_4()
            .pb_4()
            .overflow_y_scroll()
            .children(told)
            .children(self.show_what_is_missing(search, has_found, cx))
            .children(show_part(
                t!("pull_requests.ready").to_string(),
                Part::Ready,
            ))
            .children(show_part(
                t!("pull_requests.needs_review").to_string(),
                Part::Of(Group::NeedsMyReview),
            ))
            .children(show_part(
                t!("pull_requests.mine").to_string(),
                Part::Of(Group::Mine),
            ))
            .children(
                shows_others
                    .then(|| {
                        show_part(
                            t!("pull_requests.others").to_string(),
                            Part::Of(Group::Other),
                        )
                    })
                    .flatten(),
            )
            .children((others > 0 && search.is_empty()).then(|| self.show_toggle(others, cx)));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(div().flex_none().px_4().children(heading))
            .child(list)
            .into_any_element()
    }

    /// Null when there is something to show, or a problem that says why there isn't.
    fn show_what_is_missing(
        &self,
        search: &str,
        has_found: bool,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let mut repositories = self.repositories.iter();
        let has_open = repositories.any(|one| !one.open().is_empty());
        let is = |wanted: fn(&State) -> bool| {
            let mut repositories = self.repositories.iter();
            repositories.any(|one| wanted(&one.state) && one.problem.is_none())
        };
        let reading = self.repositories.iter();
        let reading = reading
            .filter(|one| matches!(one.state, State::NotRead) && one.problem.is_none())
            .map(ReadRepository::name);
        let reading: Vec<String> = reading.collect();
        let text = if has_open && !reading.is_empty() {
            t!("pull_requests.still_reading", names = reading.join(", "))
        } else if has_open && !has_found {
            t!("pull_requests.not_found")
        } else if has_open {
            return None;
        } else if self.repositories.is_empty() {
            t!("inbox.empty_hint")
        } else if is(|state| matches!(state, State::NotRead)) {
            t!("pull_requests.loading")
        } else if is(|state| matches!(state, State::Read(_))) && search.is_empty() {
            t!("pull_requests.nothing_open")
        } else if is(|state| matches!(state, State::NoHost)) {
            t!("pull_requests.no_host")
        } else {
            return None;
        };
        let text = Label::new(text.to_string()).text_color(cx.theme().muted_foreground);
        Some(div().pt_3().child(text))
    }

    fn show_toggle(&self, others: usize, cx: &Context<Self>) -> Div {
        let label = if self.shows_others {
            t!("pull_requests.hide_others")
        } else {
            t!("pull_requests.show_others", count = others)
        };
        let toggle = Button::new("other-pull-requests")
            .ghost()
            .small()
            .label(label.to_string())
            .on_click(cx.listener(|list, _, _, cx| {
                list.shows_others = !list.shows_others;
                cx.notify();
            }));
        div().flex().pt_2().ml(rems(-0.5)).child(toggle)
    }

    /// The title with how far it is, and below it what tells it apart from others.
    fn show_row(&self, repository: &ReadRepository, one: &PullRequest, cx: &Context<Self>) -> Div {
        let quiet = cx.theme().muted_foreground;
        let mut opening = self.opening.iter();
        let is_opening = opening.any(|(link, _)| *link == one.link);
        let (state, color) = if is_opening {
            (t!("pull_requests.opening").to_string(), quiet)
        } else {
            (
                status_text(one.status()),
                pull_request_color(one.status(), cx),
            )
        };
        let about = format!(
            "{} #{} · {}",
            repository.name(),
            one.number,
            text_about(one)
        );
        let age = text_for_age(Some(one.updated_at), SystemTime::now());
        let mark = self.text_of_mark(one);
        let mark = mark.map(|text| div().w_full().truncate().text_color(quiet).child(text));
        let line = || div().truncate();
        let title = div()
            .child(line().child(one.title.clone()))
            .child(line().text_color(quiet).child(about))
            .children(mark);
        let counts = count_texts(one).into_iter().map(|text| line().child(text));
        let cells = [
            title,
            div().text_color(quiet).children(counts),
            line().text_color(color).child(state),
            line().text_color(quiet).child(age),
        ];
        let chosen = (repository.folder.clone(), one.clone());
        let id = SharedString::from(format!("review {}", one.link));
        let open = pull_request_grid()
            .show_button(id, cells, cx)
            .accessibility_label(one.title.clone())
            .tooltip(one.title.clone())
            .on_click(cx.listener(move |list, _, _, cx| {
                let (repository, pull_request) = chosen.clone();
                list.open(repository, pull_request, cx);
            }));
        show_with_link(open, one, cx)
    }
}

fn pull_request_grid() -> Grid {
    Grid::new([
        (t!("grid.pull_request").to_string(), Width::Share(1.)),
        (t!("grid.reviews").to_string(), Width::Rems(10.)),
        (t!("grid.state").to_string(), Width::Rems(11.)),
        (t!("grid.updated").to_string(), Width::Rems(7.)),
        // The link to the website.
        (String::new(), Width::Rems(2.75)),
    ])
}

/// Whether every word is in what tells it apart. `search` is in small letters.
fn has_words(repository: &ReadRepository, one: &PullRequest, search: &str) -> bool {
    let text = format!(
        "#{} {} {} {} {}",
        one.number,
        one.title,
        one.author,
        one.branch,
        repository.name()
    );
    let text = text.to_lowercase();
    search.split_whitespace().all(|word| text.contains(word))
}

/// Who wrote it, unless that is the user, and where it goes.
fn text_about(one: &PullRequest) -> String {
    if one.is_mine {
        return format!("{} → {}", one.branch, one.target);
    }
    about_text(&one.author, &one.branch, &one.target)
}

fn show_with_link(open: Button, one: &PullRequest, cx: &App) -> Div {
    let link = pull_request_grid().show_cells(4, [show_link(one, cx)], cx);
    show_grid_row(cx)
        .child(open)
        .child(link.w_auto().flex_none())
}

/// To the page on the website.
fn show_link(one: &PullRequest, cx: &App) -> Button {
    // The same icon on every row would ask for attention.
    let color = cx.theme().muted_foreground.opacity(0.6);
    let link = one.link.clone();
    let website = t!("pull_request.open_in_browser").to_string();
    Button::new(SharedString::from(format!("website {}", one.link)))
        .ghost()
        .small()
        .icon(Icon::new(IconName::ExternalLink).text_color(color))
        .tooltip(website.clone())
        .accessibility_label(website)
        .on_click(move |_, _, cx| cx.open_url(&link))
}

/// Approvals and comments.
fn count_texts(one: &PullRequest) -> Vec<String> {
    let approvals = one.approved_by.len();
    // The status says so already.
    let is_told = one.status() == PullRequestStatus::Approved && approvals == 1;
    let approvals = (approvals > 0 && !is_told).then(|| match approvals {
        1 => t!("pull_requests.approval"),
        count => t!("pull_requests.approvals", count = count),
    });
    let comments = match one.comments {
        CommentCount::Open(0) | CommentCount::All(0) => None,
        CommentCount::Open(1) => Some(t!("pull_requests.open_comment")),
        CommentCount::All(1) => Some(t!("pull_requests.comment")),
        CommentCount::Open(count) => Some(t!("pull_requests.open_comments", count = count)),
        CommentCount::All(count) => Some(t!("pull_requests.comments", count = count)),
    };
    let counts = [approvals, comments].into_iter().flatten();
    counts.map(|text| text.to_string()).collect()
}

/// An agent can mark them at any moment.
fn keep_reading_marks(data_folder: Arc<Path>, cx: &Context<PullRequestList>) -> Task<()> {
    cx.spawn(async move |list, cx| {
        loop {
            let folder = data_folder.clone();
            let opened = run_in_background(cx, move || {
                let settings = SettingsFile::in_folder(&folder).read().ok()?;
                let marks = PullRequestMarks::open(&folder).ok()?;
                Some((marks, settings.refresh_milliseconds))
            });
            // It is also not there while another process is busy with the database.
            let Some((marks, pause)) = opened.await else {
                cx.background_executor().timer(TIME_UNTIL_RETRY).await;
                continue;
            };
            let marks = cx.update(|cx| BackgroundStore::new(marks, cx));
            let mut known_version = None;
            loop {
                let read = marks.run(move |marks| {
                    let version = marks.version().ok()?;
                    let is_new = known_version != Some(version);
                    let read = if is_new {
                        Some(marks.read().ok()?)
                    } else {
                        None
                    };
                    Some((version, read))
                });
                // What it said before stays on screen, and it is tried again.
                if let Some((version, read)) = read.await {
                    known_version = Some(version);
                    let shown = list.update(cx, |list, cx| {
                        if let Some(read) = read {
                            list.marks = read;
                            cx.notify();
                        }
                    });
                    if shown.is_err() {
                        return;
                    }
                }
                let pause = Duration::from_millis(pause);
                cx.background_executor().timer(pause).await;
            }
        }
    })
}

fn read_aside(
    list: WeakEntity<PullRequestList>,
    folder: &Path,
    settings: &Settings,
    cx: &AsyncApp,
) -> Task<()> {
    let (folder, settings) = (folder.to_owned(), settings.clone());
    cx.spawn(async move |cx| {
        let known = list.read_with(cx, |list, _| {
            let mut repositories = list.repositories.iter();
            let known = repositories.find(|one| one.folder == folder);
            known.map(|one| one.open().to_vec()).unwrap_or_default()
        });
        // The list is gone when the window closed in the meantime.
        let Ok(known) = known else {
            return;
        };
        let repository = folder.clone();
        let read = run_in_background(cx, move || {
            read_pull_requests(&repository, &settings, &known)
        });
        let read = read.await;
        let _ = list.update(cx, |list, cx| {
            let mut repositories = list.repositories.iter_mut();
            if let Some(known) = repositories.find(|one| one.folder == folder) {
                known.take_over(read);
                cx.notify();
            }
        });
    })
}

#[cfg(test)]
impl PullRequestList {
    /// As if the host answered this.
    pub fn show_read(
        &mut self,
        folder: &Path,
        open: Vec<ListedPullRequest>,
        cx: &mut Context<Self>,
    ) {
        self.reading = None;
        self.repositories = vec![ReadRepository {
            folder: folder.to_owned(),
            state: State::Read(PullRequests {
                open,
                ..PullRequests::default()
            }),
            problem: None,
        }];
        cx.notify();
    }

    pub fn notice(&self) -> Option<&SharedString> {
        self.notice.as_ref()
    }

    pub fn show_problem(&mut self, error: PullRequestError, cx: &mut Context<Self>) {
        self.repositories[0].take_over(Err(error));
        cx.notify();
    }
}
