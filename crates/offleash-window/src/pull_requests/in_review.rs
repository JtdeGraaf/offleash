//! The pull request that a review is about: its description, whether it goes on somewhere else, and the comments of
//! others. Those are saved, and `comments.rs` shows them beside the code.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, IconName, Sizable as _};
use gpui_kit::{
    App, Context, Div, Entity, FontWeight, IntoElement, ParentElement as _, Render, RenderOnce,
    SharedString, Styled as _, Task, Window, div, rems,
};
use offleash_core::pull_requests::{
    Code, PullRequestStatus, ReviewedPullRequest, get_newest_commits, read_reviewed,
};
use offleash_core::settings::{Settings, SettingsError, SettingsFile};
use rust_i18n::t;

use crate::background::{TIME_UNTIL_RETRY, run_in_background};
use crate::error_text::ErrorText as _;
use crate::pull_requests::{
    about_text, pull_request_color, pull_request_text, show_written, status_text,
};
use crate::sections::show_section;

/// Of a long description, until the reader wants all of it.
const FIRST_LINES: usize = 8;

pub struct PullRequestInReview {
    data_folder: Arc<Path>,
    code: Code,
    read: Option<ReviewedPullRequest>,
    /// Why there is nothing newer.
    problem: Option<SharedString>,
    /// Since the review opened, and until the user looked at them.
    new_messages: usize,
    shows_all: bool,
    is_catching_up: bool,
    /// Why the newest commits could not be fetched.
    not_caught_up: Option<SharedString>,
    asked_at: Option<Instant>,
    reading: Option<Task<()>>,
}

/// What the author wrote about it, below the first step on its page.
#[derive(IntoElement)]
pub struct PullRequestDescription(pub Entity<PullRequestInReview>);

impl RenderOnce for PullRequestDescription {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let description = self.0.update(cx, |shown, cx| shown.show_description(cx));
        div().w_full().children(description)
    }
}

/// For the top of its own page.
impl Render for PullRequestInReview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = self.problem_to_show().map(|reason| {
            let text = t!("pull_request.not_read", reason = reason).to_string();
            div().text_color(cx.theme().muted_foreground).child(text)
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap_1()
            .children(self.read.as_ref().map(|read| self.show(read, cx)))
            .children(problem)
    }
}

impl PullRequestInReview {
    pub fn new(data_folder: Arc<Path>, code: Code) -> Self {
        Self {
            data_folder,
            code,
            read: None,
            problem: None,
            new_messages: 0,
            shows_all: false,
            is_catching_up: false,
            not_caught_up: None,
            asked_at: None,
            reading: None,
        }
    }

    /// The host is only asked while someone looks at the review.
    pub fn set_on_screen(&mut self, is_on_screen: bool, cx: &mut Context<Self>) {
        if !is_on_screen {
            self.reading = None;
        } else if self.reading.is_none() {
            self.keep_reading(cx);
        }
    }

    fn keep_reading(&mut self, cx: &mut Context<Self>) {
        let data_folder = self.data_folder.clone();
        self.reading = Some(cx.spawn(async move |shown, cx| {
            loop {
                let file = SettingsFile::in_folder(&data_folder);
                let settings: Result<Settings, SettingsError> =
                    run_in_background(cx, move || file.read()).await;
                // The review itself tells about a mistake in the settings.
                let Ok(settings) = settings else {
                    cx.background_executor().timer(TIME_UNTIL_RETRY).await;
                    continue;
                };
                let pause = Duration::from_secs(settings.pull_request_refresh_seconds);
                let Ok(asked_at) = shown.read_with(cx, |shown, _| shown.asked_at) else {
                    return;
                };
                let left = asked_at.map(|asked| pause.saturating_sub(asked.elapsed()));
                if let Some(left) = left.filter(|left| !left.is_zero()) {
                    cx.background_executor().timer(left).await;
                }
                let asked = shown.update(cx, |shown, _| {
                    let has_read_before = shown.asked_at.is_some() && shown.problem.is_none();
                    (shown.code.clone(), has_read_before)
                });
                let Ok((code, has_read_before)) = asked else {
                    return;
                };
                let folder = data_folder.clone();
                let read = run_in_background(cx, move || {
                    read_reviewed(&code, has_read_before, &folder, &settings)
                });
                let read = read.await;
                let told = shown.update(cx, |shown, cx| {
                    shown.asked_at = Some(Instant::now());
                    shown.problem = None;
                    match read {
                        Ok(read) => {
                            shown.new_messages += read.as_ref().map_or(0, |one| one.new_messages);
                            shown.read = read;
                        }
                        // What the host said before stays on screen.
                        Err(error) => shown.problem = Some(error.text().into()),
                    }
                    cx.notify();
                });
                if told.is_err() {
                    return;
                }
            }
        }));
    }

    /// Only in a worktree that was made for this pull request.
    fn catch_up(&mut self, cx: &mut Context<Self>) {
        let Some(read) = self.read.as_ref().filter(|_| !self.is_catching_up) else {
            return;
        };
        self.is_catching_up = true;
        self.not_caught_up = None;
        cx.notify();
        let (folder, pull_request) = (self.code.folder.clone(), read.pull_request.clone());
        let data_folder = self.data_folder.clone();
        let getting = run_in_background(cx, move || {
            let settings = SettingsFile::in_folder(&data_folder).read();
            let settings = settings.map_err(|error| error.text())?;
            get_newest_commits(&folder, &pull_request, &settings).map_err(|error| error.text())
        });
        cx.spawn(async move |shown, cx| {
            let got = getting.await;
            // The review can be closed by now.
            let _ = shown.update(cx, |shown, cx| {
                shown.is_catching_up = false;
                match got {
                    Ok(()) => {
                        if let Some(read) = &mut shown.read {
                            read.has_newer_commits = false;
                        }
                        shown.asked_at = None;
                        if shown.reading.is_some() {
                            shown.keep_reading(cx);
                        }
                    }
                    Err(reason) => shown.not_caught_up = Some(reason.into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// For the bar above the review. Null without a pull request.
    pub fn show_state(&self, cx: &App) -> Option<Button> {
        let one = self.read.as_ref()?.pull_request.as_of_branch();
        let color = pull_request_color(one.status, cx);
        let text = pull_request_text(&one);
        let label = div().text_color(color).child(text.clone());
        let button = Button::new("pull-request").ghost().small().flex_none();
        Some(button.accessibility_label(text).child(label))
    }

    /// Null until the host answered.
    pub fn title(&self) -> Option<SharedString> {
        let read = self.read.as_ref()?;
        Some(read.pull_request.title.clone().into())
    }

    /// Null until the host answers.
    pub fn link(&self) -> Option<&str> {
        let read = self.read.as_ref()?;
        Some(&read.pull_request.link)
    }

    /// Since the user last looked.
    pub fn new_messages(&self) -> usize {
        self.new_messages
    }

    pub fn see_messages(&mut self, cx: &mut Context<Self>) {
        self.new_messages = 0;
        cx.notify();
    }

    /// The host has not answered yet.
    pub fn is_being_read(&self) -> bool {
        self.asked_at.is_none() && self.read.is_none()
    }

    /// Getting them is on the page of the pull request, so the code never changes under the reader.
    pub fn has_newer_commits(&self) -> bool {
        self.read
            .as_ref()
            .is_some_and(|read| read.has_newer_commits)
    }

    pub fn has_something_to_show(&self) -> bool {
        self.read.is_some() || self.problem_to_show().is_some()
    }

    /// For a branch it is only told in the list of pull requests: there may be none.
    fn problem_to_show(&self) -> Option<&SharedString> {
        let is_about_one = self.read.is_some() || self.code.branch.is_none();
        self.problem.as_ref().filter(|_| is_about_one)
    }

    fn show(&self, read: &ReviewedPullRequest, cx: &Context<Self>) -> Div {
        let one = &read.pull_request;
        let status = one.status();
        // Then it says by whom.
        let is_told_with_names = match status {
            PullRequestStatus::Approved => !one.approved_by.is_empty(),
            PullRequestStatus::ChangesRequested => !one.changes_wanted_by.is_empty(),
            _ => false,
        };
        let state = (!is_told_with_names).then(|| {
            let color = pull_request_color(status, cx);
            div().text_color(color).child(status_text(status))
        });
        let about = about_text(&one.author, &one.branch, &one.target);
        let about = format!("#{} · {about}", one.number);
        let about = div().text_color(cx.theme().muted_foreground).child(about);
        let status = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .children(state)
            .children(show_failed_checks(read))
            .children(show_people(read, cx));
        let name = div()
            .w_full()
            .text_base()
            .font_weight(FontWeight::SEMIBOLD)
            .child(one.title.clone());
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(name)
            .child(about)
            .child(status)
            .children(self.show_what_is_new(read, cx))
    }

    fn show_what_is_new(&self, read: &ReviewedPullRequest, cx: &Context<Self>) -> Option<Div> {
        let warning = cx.theme().warning;
        let commits = read.has_newer_commits.then(|| {
            let text = t!("pull_request.newer_commits").to_string();
            let get = read.can_catch_up.then(|| {
                let label = if self.is_catching_up {
                    t!("pull_request.catching_up")
                } else {
                    t!("pull_request.catch_up")
                };
                Button::new("catch-up")
                    .outline()
                    .small()
                    .disabled(self.is_catching_up)
                    .label(label.to_string())
                    .on_click(cx.listener(|shown, _, _, cx| shown.catch_up(cx)))
            });
            let text = div().text_color(warning).child(text);
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(text)
                .children(get)
        });
        let reason = self.not_caught_up.clone();
        let reason = reason.map(|reason| div().text_color(cx.theme().danger).child(reason));
        let has_any = commits.is_some() || reason.is_some();
        has_any.then(|| {
            let news = div().flex().flex_wrap().items_center().gap_x_4().gap_y_1();
            let news = news.children(commits);
            div().flex().flex_col().gap_1().child(news).children(reason)
        })
    }

    pub fn has_description(&self) -> bool {
        let read = self.read.as_ref();
        read.is_some_and(|read| !read.description.is_empty())
    }

    fn show_description(&self, cx: &Context<Self>) -> Option<Div> {
        let read = self.read.as_ref().filter(|_| self.has_description())?;
        let text = show_written("pull-request-description", &read.description, cx);
        let is_long = read.description.lines().count() > FIRST_LINES;
        let text = if is_long && !self.shows_all {
            text.max_lines(FIRST_LINES)
        } else {
            text
        };
        let toggle = is_long.then(|| {
            let label = if self.shows_all {
                t!("pull_request.show_less")
            } else {
                t!("pull_request.show_all")
            };
            Button::new("whole-description")
                .ghost()
                .small()
                .ml(rems(-0.5))
                .label(label.to_string())
                .on_click(cx.listener(|shown, _, _, cx| {
                    shown.shows_all = !shown.shows_all;
                    cx.notify();
                }))
        });
        let toggle = toggle.map(|toggle| div().flex().child(toggle));
        let section = show_section(t!("pull_request.description").to_string(), cx);
        Some(
            section
                .child(div().w_full().pt_1().child(text))
                .children(toggle),
        )
    }
}

pub fn show_way_to_website(link: String) -> Button {
    let text = t!("pull_request.open_in_browser").to_string();
    Button::new("pull-request-website")
        .ghost()
        .small()
        .icon(IconName::ExternalLink)
        .tooltip(text.clone())
        .accessibility_label(text)
        .on_click(move |_, _, cx| cx.open_url(&link))
}

/// Who approved it, and who wants something else.
fn show_people<T>(read: &ReviewedPullRequest, cx: &Context<T>) -> Vec<Div> {
    let one = &read.pull_request;
    let approved = (!one.approved_by.is_empty()).then(|| {
        let names = one.approved_by.join(", ");
        let text = t!("pull_request.approved_by", names = names).to_string();
        div().text_color(cx.theme().success).child(text)
    });
    let refused = (!one.changes_wanted_by.is_empty()).then(|| {
        let names = one.changes_wanted_by.join(", ");
        let text = t!("pull_request.changes_wanted_by", names = names).to_string();
        div().text_color(cx.theme().danger).child(text)
    });
    approved.into_iter().chain(refused).collect()
}

/// Each opens what the check says, when there is a page for it.
fn show_failed_checks(read: &ReviewedPullRequest) -> Vec<Button> {
    let checks = read.failed_checks.iter().enumerate();
    let checks = checks.filter_map(|(number, check)| {
        let link = check.link.clone()?;
        let is_page = link.starts_with("https://") && !check.name.is_empty();
        is_page.then(|| {
            Button::new(("failed-check", number))
                .link()
                .small()
                .label(check.name.clone())
                .on_click(move |_, _, cx| cx.open_url(&link))
        })
    });
    checks.collect()
}

#[cfg(test)]
impl PullRequestInReview {
    /// As if the host answered this.
    pub fn show_read(&mut self, read: ReviewedPullRequest, cx: &mut Context<Self>) {
        self.reading = None;
        self.new_messages += read.new_messages;
        self.read = Some(read);
        cx.notify();
    }
}
