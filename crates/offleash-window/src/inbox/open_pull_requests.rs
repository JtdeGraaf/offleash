//! The open pull requests of each repository, below its worktrees.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, AsyncApp, Context, IntoElement, ParentElement as _, SharedString, Styled as _,
    Task, WeakEntity, div, relative,
};
use offleash_core::branches::{BranchPlace, find_pull_request};
use offleash_core::look::LookError;
use offleash_core::pull_requests::{
    OpenPullRequest, PullRequest, PullRequestError, PullRequests, read_pull_requests,
};
use offleash_core::settings::SettingsFile;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::error_text::ErrorText as _;
use crate::inbox::{Found, Inbox};
use crate::pull_request::{pull_request_color, pull_request_text};

/// What a host said the last time.
#[derive(Default)]
pub(super) struct ReadPullRequests {
    pub found: PullRequests,
    /// Why there is nothing newer.
    pub problem: Option<SharedString>,
}

/// A pull request without a worktree of its own.
pub struct PullRequestOpened {
    /// The folder of the repository.
    pub folder: PathBuf,
    pub branch: String,
    pub place: BranchPlace,
}

/// The ones to list for a repository. Those with a worktree are told about there.
struct Listed<'a> {
    folder: &'a Path,
    stacks: Vec<Vec<&'a OpenPullRequest>>,
}

impl Listed<'_> {
    fn count(&self) -> usize {
        self.stacks.iter().map(Vec::len).sum()
    }
}

impl Inbox {
    pub(super) fn keep_reading_pull_requests(&mut self, cx: &mut Context<Self>) {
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
                    .map(|folder| read_aside(inbox.clone(), folder, cx))
                    .collect();
                for reading in readings {
                    reading.await;
                }
                let pause = Duration::from_secs(settings.pull_request_refresh_seconds);
                cx.background_executor().timer(pause).await;
            }
        }));
    }

    pub fn take_over_pull_requests(
        &mut self,
        folder: PathBuf,
        read: Result<PullRequests, PullRequestError>,
        cx: &mut Context<Self>,
    ) {
        let path = folder.display().to_string();
        let known = self.pull_requests.entry(folder).or_default();
        match read {
            Ok(found) => {
                *known = ReadPullRequests {
                    found,
                    problem: None,
                }
            }
            // What was read before stays on screen.
            Err(error) => {
                let text = t!(
                    "inbox.pull_requests_not_read",
                    path = path,
                    reason = error.text()
                );
                known.problem = Some(text.to_string().into());
            }
        }
        cx.notify();
    }

    fn list_pull_requests<'a>(&'a self, found: &'a Found, search: &str) -> Vec<Listed<'a>> {
        // The same repository can be added from two folders.
        let mut listed_urls: HashSet<&str> = HashSet::new();
        let mut all = Vec::new();
        for (folder, read) in &found.repositories {
            // Until its worktrees are read, some would be listed twice.
            let (Some(Ok(read)), Some(known)) = (read, self.pull_requests.get(folder)) else {
                continue;
            };
            let has_worktree = |one: &PullRequest| {
                let mut worktrees = read.worktrees.iter();
                !one.is_from_fork
                    && worktrees.any(|worktree| worktree.branch.as_ref() == Some(&one.branch))
            };
            let repository = folder_name(folder);
            let mut stacks = Vec::new();
            for stack in &known.found.open {
                let mut stack: Vec<&OpenPullRequest> = stack
                    .iter()
                    .filter(|one| !has_worktree(&one.pull_request))
                    .filter(|one| is_found(&one.pull_request, &repository, search))
                    .collect();
                stack.retain(|one| listed_urls.insert(&one.pull_request.url));
                if !stack.is_empty() {
                    stacks.push(stack);
                }
            }
            if !stacks.is_empty() {
                all.push(Listed { folder, stacks });
            }
        }
        all
    }

    /// Empty when nothing is found.
    pub(super) fn show_pull_requests(
        &self,
        found: &Found,
        search: &str,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        self.list_pull_requests(found, search)
            .iter()
            .map(|listed| {
                let most = found.settings.pull_requests_in_inbox;
                self.show_repository(listed, most, !search.is_empty(), cx)
            })
            .collect()
    }

    fn show_repository(
        &self,
        listed: &Listed,
        most: usize,
        is_searching: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let count = listed.count();
        let is_unfolded = self.unfolded.contains(listed.folder);
        // A stack is never cut in two.
        let mut shown = 0;
        let stacks = listed.stacks.iter().take_while(|stack| {
            let has_room = is_searching || is_unfolded || shown < most;
            shown += if has_room { stack.len() } else { 0 };
            has_room
        });
        let stacks: Vec<AnyElement> = stacks
            .map(|stack| show_stack(listed.folder, stack, cx))
            .collect();
        let hidden = count - shown;
        let label = if hidden > 0 {
            Some(t!("inbox.show_more_pull_requests", count = hidden))
        } else {
            (is_unfolded && count > most).then(|| t!("inbox.show_fewer_pull_requests"))
        };
        let toggle = label.map(|label| {
            let folder = listed.folder.to_owned();
            let id = SharedString::from(format!("fold {}", folder.display()));
            let toggle = Button::new(id)
                .ghost()
                .small()
                .label(label.to_string())
                .on_click(cx.listener(move |inbox, _, _, cx| {
                    if !inbox.unfolded.remove(&folder) {
                        inbox.unfolded.insert(folder.clone());
                    }
                    cx.notify();
                }));
            div().flex().pt_1().child(toggle)
        });
        let title = t!(
            "inbox.open_pull_requests",
            repository = folder_name(listed.folder),
            count = count
        );
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .pt_6()
            .child(
                div()
                    .pb_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .text_color(cx.theme().muted_foreground)
                    .child(title.to_string()),
            )
            .children(stacks)
            .children(toggle)
            .into_any_element()
    }

    fn open_pull_request(
        &mut self,
        folder: PathBuf,
        pull_request: PullRequest,
        cx: &mut Context<Self>,
    ) {
        self.notice = None;
        cx.notify();
        // Its branch is in another repository, so there is nothing here to compare.
        if pull_request.is_from_fork {
            cx.open_url(&pull_request.url);
            return;
        }
        let settings = SettingsFile::in_folder(&self.data_folder);
        // Another click takes the place of this one.
        self.opening = Some(cx.spawn(async move |inbox, cx| {
            let (root, wanted) = (folder.clone(), pull_request.clone());
            let place = run_in_background(cx, move || {
                let settings = settings.read()?;
                Ok::<_, LookError>(find_pull_request(&root, &wanted, &settings)?)
            })
            .await;
            // The inbox is gone when the window closed in the meantime.
            let _ = inbox.update(cx, |inbox, cx| {
                let notice = match place {
                    Ok(Some(place)) => {
                        let branch = pull_request.branch;
                        cx.emit(PullRequestOpened {
                            folder,
                            branch,
                            place,
                        });
                        return;
                    }
                    Ok(None) => t!(
                        "inbox.pull_request_not_fetched",
                        number = pull_request.number,
                        path = folder.display()
                    )
                    .to_string(),
                    Err(error) => error.text(),
                };
                inbox.notice = Some(notice.into());
                cx.notify();
            });
        }));
    }
}

fn show_stack(folder: &Path, stack: &[&OpenPullRequest], cx: &Context<Inbox>) -> AnyElement {
    let label = (stack.len() > 1).then(|| t!("inbox.stack").to_string());
    div()
        .flex()
        .flex_none()
        .py_1()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .w_24()
                .flex_none()
                .pt_1()
                .text_color(cx.theme().muted_foreground)
                .children(label),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .children(stack.iter().map(|one| show_row(folder, one, cx))),
        )
        .into_any_element()
}

fn show_row(folder: &Path, one: &OpenPullRequest, cx: &Context<Inbox>) -> impl IntoElement {
    let pull_request = &one.pull_request;
    let quiet = cx.theme().muted_foreground;
    let hint = if pull_request.is_from_fork {
        t!("inbox.from_fork").to_string()
    } else if one.is_fetched {
        String::new()
    } else {
        t!("inbox.fetch_first").to_string()
    };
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
                .child(div().min_w_0().truncate().child(pull_request.title.clone()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(quiet)
                        .child(pull_request.branch.clone()),
                ),
        )
        .child(div().flex_none().text_color(quiet).child(hint))
        .child(
            div()
                .w(relative(0.2))
                .truncate()
                .text_color(pull_request_color(pull_request.status, cx))
                .child(pull_request_text(pull_request)),
        );
    let (folder, opened) = (folder.to_owned(), pull_request.clone());
    Button::new(SharedString::from(format!(
        "pull request {}",
        pull_request.url
    )))
    .ghost()
    .small()
    .w_full()
    .accessibility_label(pull_request.title.clone())
    .child(row)
    .on_click(cx.listener(move |inbox, _, _, cx| {
        inbox.open_pull_request(folder.clone(), opened.clone(), cx);
    }))
}

/// Every word has to be in its number, title, branch or repository.
fn is_found(pull_request: &PullRequest, repository: &str, search: &str) -> bool {
    let PullRequest {
        number,
        title,
        branch,
        ..
    } = pull_request;
    let text = format!("#{number} {title} {branch} {repository}").to_lowercase();
    search.split_whitespace().all(|word| text.contains(word))
}

fn folder_name(folder: &Path) -> String {
    let name = folder.file_name().unwrap_or(folder.as_os_str());
    name.to_string_lossy().into_owned()
}

fn read_aside(inbox: WeakEntity<Inbox>, folder: &Path, cx: &AsyncApp) -> Task<()> {
    let folder = folder.to_owned();
    cx.spawn(async move |cx| {
        let repository = folder.clone();
        let read = run_in_background(cx, move || read_pull_requests(&repository)).await;
        // The inbox is gone when the window closed in the meantime.
        let _ = inbox.update(cx, |inbox, cx| {
            inbox.take_over_pull_requests(folder, read, cx);
        });
    })
}
