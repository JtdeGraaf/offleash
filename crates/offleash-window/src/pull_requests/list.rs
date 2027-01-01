//! The open pull requests of all repositories in the inbox. A click opens one for review.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _};
use gpui_kit::{
    AnyElement, AsyncApp, Context, Div, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Task,
    WeakEntity, div, relative,
};
use offleash_core::inbox::Worktree;
use offleash_core::pull_requests::{
    BranchPullRequest, CommentCount, Group, ListedPullRequest, PullRequest, PullRequestError,
    PullRequests, ReadyToReview, read_pull_requests, set_up_pull_request,
};
use offleash_core::settings::{Settings, SettingsFile};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::pull_requests::{about_text, pull_request_color, status_text};
use crate::sections::show_section;
use crate::time::text_for_age;

pub struct PullRequestList {
    data_folder: Arc<Path>,
    /// In the order of the settings.
    repositories: Vec<ReadRepository>,
    shows_others: bool,
    /// The one whose code is on its way.
    opening: Option<(SharedString, Task<()>)>,
    /// Why the last one could not be opened.
    notice: Option<SharedString>,
    reading: Option<Task<()>>,
    /// When the last round was done.
    asked_at: Option<Instant>,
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
            notice: None,
            reading: None,
            asked_at: None,
        }
    }

    /// A pull request that is being opened goes on.
    pub fn pause(&mut self) {
        self.reading = None;
    }

    pub fn keep_reading(&mut self, cx: &mut Context<Self>) {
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

    /// The one that matters most for a branch in this repository.
    pub fn of_branch(&self, repository: &Path, branch: &str) -> Option<&BranchPullRequest> {
        let mut repositories = self.repositories.iter();
        let found = repositories.find(|known| known.folder == repository)?;
        match &found.state {
            State::Read(read) => read.by_branch.get(branch),
            State::NotRead | State::NoHost => None,
        }
    }

    pub fn count_to_review(&self) -> usize {
        let open = self.repositories.iter().flat_map(ReadRepository::open);
        open.filter(|one| one.group == Group::NeedsMyReview).count()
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

    fn open(&mut self, repository: PathBuf, pull_request: PullRequest, cx: &mut Context<Self>) {
        if self.opening.is_some() {
            return;
        }
        self.notice = None;
        cx.notify();
        let link = pull_request.link.clone();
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
                        cx.emit(PullRequestReady { worktree, base });
                    }
                    Err(reason) => {
                        let text = t!("pull_requests.not_opened", reason = reason);
                        list.notice = Some(text.to_string().into());
                    }
                }
            });
        });
        self.opening = Some((link.into(), opening));
    }

    /// `search` is in small letters. Every word has to be in it.
    pub fn show(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let is_found = |repository: &ReadRepository, one: &PullRequest| {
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
        };
        let in_group = |group: Group| -> Vec<(&ReadRepository, &PullRequest)> {
            let mut found = Vec::new();
            for repository in &self.repositories {
                let listed = repository.open().iter().filter(|one| one.group == group);
                let listed = listed.map(|one| (repository, &one.pull_request));
                found.extend(listed.filter(|(repository, one)| is_found(repository, one)));
            }
            found.sort_by_key(|(_, one)| std::cmp::Reverse(one.updated_at));
            found
        };
        let show_group = |title: String, group: Group| {
            let found = in_group(group);
            let rows = found
                .into_iter()
                .map(|(repository, one)| self.show_row(repository, one, cx));
            let rows: Vec<Div> = rows.collect();
            (!rows.is_empty()).then(|| show_section(title, cx).pt_3().children(rows))
        };
        let others = in_group(Group::Other).len();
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
        div()
            .id("pull-requests")
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px_4()
            .pb_4()
            .overflow_y_scroll()
            .children(told)
            .children(self.show_what_is_missing(search, cx))
            .children(show_group(
                t!("pull_requests.needs_review").to_string(),
                Group::NeedsMyReview,
            ))
            .children(show_group(
                t!("pull_requests.mine").to_string(),
                Group::Mine,
            ))
            .children(
                shows_others
                    .then(|| show_group(t!("pull_requests.others").to_string(), Group::Other))
                    .flatten(),
            )
            .children((others > 0 && search.is_empty()).then(|| self.show_toggle(others, cx)))
            .into_any_element()
    }

    /// Null when there is something to show, or a problem that says why there isn't.
    fn show_what_is_missing(&self, search: &str, cx: &Context<Self>) -> Option<Div> {
        let mut repositories = self.repositories.iter();
        let has_open = repositories.any(|one| !one.open().is_empty());
        let is = |wanted: fn(&State) -> bool| {
            let mut repositories = self.repositories.iter();
            repositories.any(|one| wanted(&one.state) && one.problem.is_none())
        };
        let text = if has_open {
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
        div().flex().pt_2().child(toggle)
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
        let first = div()
            .flex()
            .w_full()
            .gap_4()
            .child(div().flex_1().min_w_0().truncate().child(one.title.clone()))
            .child(
                div()
                    .flex_none()
                    .text_color(quiet)
                    .children(count_text(one)),
            )
            .child(
                div()
                    .w_40()
                    .flex_none()
                    .truncate()
                    .text_color(color)
                    .child(state),
            );
        let about = format!(
            "{} #{} · {}",
            repository.name(),
            one.number,
            about_text(&one.author, &one.branch, &one.target)
        );
        let age = text_for_age(Some(one.updated_at), SystemTime::now());
        let second = div()
            .flex()
            .w_full()
            .gap_4()
            .text_color(quiet)
            .child(div().flex_1().min_w_0().truncate().child(about))
            .child(div().w_40().flex_none().child(age));
        let chosen = (repository.folder.clone(), one.clone());
        let open = Button::new(SharedString::from(format!("review {}", one.link)))
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .h_auto()
            .py_1p5()
            .accessibility_label(one.title.clone())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    // A button has lines without room for a tail, such as the one of a g.
                    .line_height(relative(1.3))
                    .child(first)
                    .child(second),
            )
            .on_click(cx.listener(move |list, _, _, cx| {
                let (repository, pull_request) = chosen.clone();
                list.open(repository, pull_request, cx);
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_1()
            .child(open)
            .child(show_link(one))
    }
}

/// To the page on the website.
fn show_link(one: &PullRequest) -> Button {
    let link = one.link.clone();
    let website = t!("pull_request.open_in_browser").to_string();
    Button::new(SharedString::from(format!("website {}", one.link)))
        .ghost()
        .small()
        .icon(IconName::ExternalLink)
        .tooltip(website.clone())
        .accessibility_label(website)
        .on_click(move |_, _, cx| cx.open_url(&link))
}

/// Approvals and comments. Null when there are none.
fn count_text(one: &PullRequest) -> Option<String> {
    let approvals = one.approved_by.len();
    let approvals = (approvals > 0).then(|| t!("pull_requests.approvals", count = approvals));
    let comments = match one.comments {
        CommentCount::Open(0) | CommentCount::All(0) => None,
        CommentCount::Open(count) => Some(t!("pull_requests.open_comments", count = count)),
        CommentCount::All(count) => Some(t!("pull_requests.comments", count = count)),
    };
    let counts: Vec<String> = [approvals, comments]
        .into_iter()
        .flatten()
        .map(|text| text.to_string())
        .collect();
    (!counts.is_empty()).then(|| counts.join(" · "))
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
        self.pause();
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
