use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, Theme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, UniformListScrollHandle, Window, div, relative,
    rems, transparent_black, uniform_list,
};
use offleash_core::comments::{Comment, CommentCounts};
use offleash_core::files::{TreeRow, search_files, show_tree};
use offleash_core::groups::GroupKind;
use offleash_core::named_places::LinkedText;
use offleash_core::reviewed::ReviewState;
use offleash_core::sessions::SessionStatus;
use offleash_core::version::Version;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::comments::{
    CommentChange, ShownDiscussion, show_author, show_comment_status, show_conversation,
    show_messages, text_for_page,
};

const INDENT_REMS: f32 = 0.75;
/// For text in a button, whose own line height cuts off letters such as g.
pub const LINE_HEIGHT: f32 = 1.4;
/// How many things can be done with a comment, to give each button its own number.
const CHANGES: usize = 2;
/// How much of a discussion the list shows.
const LINES_OF_DISCUSSION: usize = 3;

/// The groups to review, the changed files, and all files of the repository.
pub struct SidePanel {
    root: PathBuf,
    version: Version,
    /// Null when a commit is checked out.
    branch: Option<String>,
    view: View,
    /// In the order to review them.
    groups: Rc<[ListedGroup]>,
    page: ListedPage,
    /// Whether the review has code of a web app.
    has_pages: bool,
    group_scroll: UniformListScrollHandle,
    changes: Vec<ListedChange>,
    comments: Vec<Comment>,
    /// What others said on the pull request before.
    discussions: Vec<ShownDiscussion>,
    /// What the session that gets the comments does. Null when that is not known.
    session: Option<SessionStatus>,
    /// Empty until the reader asks for them.
    files: Vec<String>,
    open_folders: HashSet<String>,
    /// Made on the first draw, because it needs the window.
    search: Option<Entity<InputState>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Review,
    Changes,
    AllFiles,
    Comments,
}

const VIEWS: [View; 4] = [View::Review, View::Changes, View::AllFiles, View::Comments];

#[derive(Debug, Clone)]
pub struct ListedChange {
    pub path: SharedString,
    pub added: usize,
    pub removed: usize,
    pub state: ReviewState,
    pub is_generated: bool,
}

/// Files to read as one piece.
#[derive(Debug, Clone)]
pub struct ListedGroup {
    pub kind: GroupKind,
    /// Its place in the order to read them. Null when it has none, such as for documentation.
    pub number: Option<usize>,
    pub title: SharedString,
    pub folder: SharedString,
    /// What an AI tool wrote about it.
    pub note: Option<LinkedText>,
    pub files: Vec<ListedChange>,
}

/// What is on screen next to the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListedPage {
    Overview,
    WebPages,
    Group(usize),
    AllChanges,
    SinceComments,
}

impl ListedChange {
    pub fn is_reviewed(&self) -> bool {
        self.state == ReviewState::Reviewed
    }
}

impl ListedGroup {
    /// Nobody has to read generated files, so they don't count.
    fn to_review(&self) -> impl Iterator<Item = &ListedChange> {
        self.files.iter().filter(|file| !file.is_generated)
    }

    pub fn count(&self) -> usize {
        self.to_review().count()
    }

    pub fn reviewed(&self) -> usize {
        self.to_review().filter(|file| file.is_reviewed()).count()
    }

    pub fn is_reviewed(&self) -> bool {
        if self.count() > 0 {
            return self.reviewed() == self.count();
        }
        // Just after an edit a group can be empty for a moment.
        !self.files.is_empty() && self.files.iter().all(ListedChange::is_reviewed)
    }

    pub fn has_changed_since(&self) -> bool {
        let mut states = self.files.iter().map(|file| file.state);
        states.any(|state| state == ReviewState::ChangedSince)
    }

    pub fn added(&self) -> usize {
        self.files.iter().map(|file| file.added).sum()
    }

    pub fn removed(&self) -> usize {
        self.files.iter().map(|file| file.removed).sum()
    }
}

pub enum PanelEvent {
    CommentChosen(i64),
    CommentChanged(i64, CommentChange),
    /// The link of the discussion.
    DiscussionChosen(String),
    OverviewChosen,
    PagesChosen,
    GroupChosen(usize),
    GroupFileChosen(SharedString),
    GroupReviewToggled(usize),
    ChangeChosen(SharedString),
    FileChosen(SharedString),
    ReviewToggled(SharedString),
}

impl EventEmitter<PanelEvent> for SidePanel {}

/// One row in the review. Groups go by their place in the list.
#[derive(Debug, PartialEq, Eq)]
enum GroupRow {
    Overview,
    WebPages,
    Group(usize),
    File { group: usize, file: usize },
}

/// One line in the list of changes.
enum ChangeRow {
    GeneratedHeading,
    Change(ListedChange),
}

impl SidePanel {
    pub fn new(root: PathBuf, version: Version, branch: Option<String>) -> Self {
        Self {
            root,
            version,
            branch,
            view: View::Review,
            groups: Rc::new([]),
            page: ListedPage::Overview,
            has_pages: false,
            group_scroll: UniformListScrollHandle::new(),
            changes: Vec::new(),
            comments: Vec::new(),
            discussions: Vec::new(),
            session: None,
            files: Vec::new(),
            open_folders: HashSet::new(),
            search: None,
        }
    }

    pub fn show_changes(&mut self, changes: Vec<ListedChange>, cx: &mut Context<Self>) {
        self.changes = changes;
        if self.view == View::AllFiles {
            self.read_files(cx);
        }
        cx.notify();
    }

    pub fn show_pages(&mut self, has_pages: bool, cx: &mut Context<Self>) {
        if self.has_pages != has_pages {
            self.has_pages = has_pages;
            cx.notify();
        }
    }

    pub fn show_groups(
        &mut self,
        groups: Rc<[ListedGroup]>,
        page: ListedPage,
        cx: &mut Context<Self>,
    ) {
        self.groups = groups;
        let is_other_page = self.page != page;
        self.page = page;
        if is_other_page {
            self.scroll_to_shown_group(cx);
        }
        cx.notify();
    }

    fn scroll_to_shown_group(&self, cx: &Context<Self>) {
        let ListedPage::Group(shown) = self.page else {
            return;
        };
        let search = self.search.as_ref();
        let search = search.map_or(String::new(), |search| search.read(cx).value().to_string());
        let rows = self.list_rows(search.trim());
        let row = rows.iter().position(|row| *row == GroupRow::Group(shown));
        if let Some(row) = row {
            self.group_scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    pub fn show_comments(
        &mut self,
        comments: Vec<Comment>,
        session: Option<SessionStatus>,
        cx: &mut Context<Self>,
    ) {
        self.comments = comments;
        self.session = session;
        cx.notify();
    }

    pub fn show_discussions(&mut self, discussions: Vec<ShownDiscussion>, cx: &mut Context<Self>) {
        self.discussions = discussions;
        cx.notify();
    }

    pub fn choose_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_view(View::Comments, window, cx);
    }

    fn choose_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        if self.view == view {
            return;
        }
        self.view = view;
        // What was searched in one list would hide most of the other.
        let placeholder = match view {
            View::Comments => t!("panel.search_comments"),
            View::Review | View::Changes | View::AllFiles => t!("panel.search"),
        };
        if let Some(search) = &self.search {
            search.update(cx, |search, cx| {
                search.set_value("", window, cx);
                search.set_placeholder(placeholder.to_string(), window, cx);
            });
        }
        if view == View::AllFiles {
            self.read_files(cx);
        }
        cx.notify();
    }

    fn read_files(&self, cx: &Context<Self>) {
        let (root, version) = (self.root.clone(), self.version.clone());
        cx.spawn(async move |panel, cx| {
            let files = run_in_background(cx, move || version.list_files(&root)).await;
            // When git fails, such as for a deleted worktree, the last list stays.
            if let Ok(files) = files {
                let _ = panel.update(cx, |panel, cx| {
                    panel.files = files;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toggle_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.open_folders.remove(path) {
            self.open_folders.insert(path.to_owned());
        }
        cx.notify();
    }

    fn search_input(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        if let Some(search) = &self.search {
            return search.clone();
        }
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("panel.search").to_string()));
        cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        self.search = Some(search.clone());
        search
    }

    fn list_rows(&self, search: &str) -> Vec<GroupRow> {
        let mut rows = group_rows(&self.groups, self.page, search);
        if self.has_pages && rows.first() == Some(&GroupRow::Overview) {
            rows.insert(1, GroupRow::WebPages);
        }
        rows
    }

    fn show_group_list(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let rows = self.list_rows(search);
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        uniform_list(
            "groups",
            rows.len(),
            cx.processor(move |panel, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .filter_map(|row| panel.show_group_row(row, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.group_scroll)
        .size_full()
        .into_any_element()
    }

    /// Null for a row from before the last edit.
    fn show_group_row(&self, row: &GroupRow, cx: &Context<Self>) -> Option<AnyElement> {
        match *row {
            GroupRow::Overview => {
                let is_shown = self.page == ListedPage::Overview;
                let text = t!("panel.overview").to_string();
                let row = show_page_row("overview-row", text, || PanelEvent::OverviewChosen, cx);
                Some(show_marked(is_shown, cx).child(row).into_any_element())
            }
            GroupRow::WebPages => {
                let is_shown = self.page == ListedPage::WebPages;
                let text = t!("panel.pages").to_string();
                let row = show_page_row("pages-row", text, || PanelEvent::PagesChosen, cx);
                Some(show_marked(is_shown, cx).child(row).into_any_element())
            }
            GroupRow::Group(number) => {
                let is_shown = self.page == ListedPage::Group(number);
                Some(show_group(number, self.groups.get(number)?, is_shown, cx))
            }
            GroupRow::File { group, file } => {
                let file = self.groups.get(group)?.files.get(file)?;
                Some(show_change(file, ChangeList::Group, cx))
            }
        }
    }

    fn show_comment_list(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let search = search.to_lowercase();
        // The latest first, and what the user closed last.
        let (closed, open): (Vec<&Comment>, Vec<&Comment>) = self
            .comments
            .iter()
            .rev()
            .filter(|comment| {
                let earlier = comment.earlier.iter();
                let earlier = earlier.flat_map(|exchange| [&exchange.text, &exchange.answer]);
                let texts = [&comment.text].into_iter().chain(&comment.answer);
                let texts = texts.chain(earlier).map(String::as_str);
                comment
                    .about
                    .path()
                    .into_iter()
                    .chain(texts)
                    .any(|text| text.to_lowercase().contains(&search))
            })
            .partition(|comment| comment.is_closed);
        // Resolved ones last.
        let (resolved, discussed): (Vec<_>, Vec<_>) = self
            .discussions
            .iter()
            .enumerate()
            .filter(|(_, shown)| {
                let messages = shown.discussion.messages.iter();
                messages
                    .flat_map(|message| [message.author.as_str(), &message.text])
                    .chain(shown.path())
                    .any(|text| text.to_lowercase().contains(&search))
            })
            .partition(|(_, shown)| shown.discussion.is_resolved);
        let discussed: Vec<_> = discussed.into_iter().chain(resolved).collect();
        if open.is_empty() && closed.is_empty() && discussed.is_empty() {
            return show_quiet_text(t!("panel.no_comments").to_string(), cx);
        }
        let branch = self.branch.as_deref();
        let show = |comment: &Comment| show_comment(comment, branch, self.session, cx);
        let heading = (!closed.is_empty())
            .then(|| show_quiet_text(t!("panel.closed_comments").to_string(), cx));
        let discussions_heading = (!discussed.is_empty())
            .then(|| show_quiet_text(t!("discussion.on_pull_request").to_string(), cx));
        let discussed = discussed.into_iter();
        div()
            .id("comments")
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .p_1()
            .overflow_y_scroll()
            .children(open.into_iter().map(show))
            .children(discussions_heading)
            .children(discussed.map(|(number, shown)| show_discussion(number, shown, cx)))
            .children(heading)
            .children(closed.into_iter().map(show))
            .into_any_element()
    }

    fn show_change_list(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let rows = change_rows(&self.changes, search);
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        uniform_list(
            "changes",
            rows.len(),
            cx.processor(move |_, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| match row {
                        ChangeRow::GeneratedHeading => show_heading(cx),
                        ChangeRow::Change(change) => {
                            show_change(change, ChangeList::AllChanges, cx)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .into_any_element()
    }

    fn show_all_files(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let rows = if search.is_empty() {
            show_tree(&self.files, &self.open_folders)
        } else {
            search_files(&self.files, search)
        };
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        let changed: HashSet<SharedString> = self
            .changes
            .iter()
            .map(|change| change.path.clone())
            .collect();
        uniform_list(
            "files",
            rows.len(),
            cx.processor(move |_, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| show_file(row, changed.contains(row.path.as_str()), cx))
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .into_any_element()
    }
}

impl Render for SidePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = self.search_input(window, cx);
        let searched = search.read(cx).value().trim().to_owned();
        let to_review = || self.changes.iter().filter(|change| !change.is_generated);
        let reviewed = to_review().filter(|change| change.is_reviewed()).count();
        let changes = t!(
            "panel.changes",
            reviewed = reviewed,
            count = to_review().count()
        );
        let groups = || self.groups.iter().filter(|group| group.count() > 0);
        let review = t!(
            "panel.review",
            reviewed = groups().filter(|group| group.is_reviewed()).count(),
            count = groups().count()
        );
        let comments = match CommentCounts::of(&self.comments) {
            CommentCounts {
                needs_user: count @ 1..,
                ..
            } => t!("panel.comments_need_user", count = count),
            CommentCounts {
                answered: count @ 1..,
                ..
            } => t!("panel.comments_answered", count = count),
            counts => t!("panel.comments", count = counts.held + counts.waiting),
        };
        let tabs = TabBar::new("views")
            .small()
            .selected_index(
                VIEWS
                    .iter()
                    .position(|view| *view == self.view)
                    .unwrap_or(0),
            )
            .child(Tab::new().label(review.to_string()))
            .child(Tab::new().label(changes.to_string()))
            .child(Tab::new().label(t!("panel.all_files").to_string()))
            .child(Tab::new().label(comments.to_string()))
            .on_click(cx.listener(|panel, index: &usize, window, cx| {
                panel.choose_view(VIEWS[*index], window, cx);
            }));
        let list = match self.view {
            View::Review => self.show_group_list(&searched, cx),
            View::Changes => self.show_change_list(&searched, cx),
            View::AllFiles => self.show_all_files(&searched, cx),
            View::Comments => self.show_comment_list(&searched, cx),
        };
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().sidebar)
            .child(tabs)
            .child(
                div()
                    .flex_none()
                    .p_2()
                    .child(Input::new(&search).small().cleanable(true)),
            )
            .child(div().flex_1().min_h_0().px_1().pb_1().child(list))
    }
}

/// The files are listed under the group on screen, or under every group that has one the reader searches for.
fn group_rows(groups: &[ListedGroup], page: ListedPage, search: &str) -> Vec<GroupRow> {
    let search = search.to_lowercase();
    let is_found = |text: &str| {
        let text = text.to_lowercase();
        search.split_whitespace().all(|word| text.contains(word))
    };
    let is_searching = !search.is_empty();
    let mut rows = Vec::new();
    if !is_searching {
        rows.push(GroupRow::Overview);
    }
    for (group, listed) in groups.iter().enumerate() {
        let files: Vec<GroupRow> = listed
            .files
            .iter()
            .enumerate()
            .filter(|(_, file)| is_found(&file.path))
            .map(|(file, _)| GroupRow::File { group, file })
            .collect();
        let has_match = !files.is_empty() || is_found(&listed.title);
        if !is_searching || has_match {
            rows.push(GroupRow::Group(group));
        }
        if is_searching || page == ListedPage::Group(group) {
            rows.extend(files);
        }
    }
    rows
}

/// Of a page that is no group.
fn show_page_row(
    id: &'static str,
    text: String,
    event: fn() -> PanelEvent,
    cx: &Context<SidePanel>,
) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .w_full()
        .accessibility_label(text.clone())
        .child(div().w_full().child(text))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(event())))
}

/// A row that stands out when its page is on screen.
fn show_marked(is_shown: bool, cx: &Context<SidePanel>) -> Div {
    let theme = cx.theme();
    let (background, edge) = if is_shown {
        (theme.accent, theme.list_active_border)
    } else {
        (transparent_black(), transparent_black())
    };
    div()
        .flex()
        .w_full()
        .rounded(theme.radius)
        .border_l_2()
        .border_color(edge)
        .bg(background)
}

fn show_group(
    number: usize,
    group: &ListedGroup,
    is_shown: bool,
    cx: &Context<SidePanel>,
) -> AnyElement {
    let quiet = cx.theme().muted_foreground;
    let is_reviewed = group.is_reviewed();
    let title_color = if is_reviewed {
        quiet
    } else {
        cx.theme().foreground
    };
    let small = |text: String| div().flex_none().text_color(quiet).child(text);
    let changed_again = group.has_changed_since().then(|| show_changed_again(cx));
    let text = div()
        .flex()
        .w_full()
        .gap_2()
        .line_height(relative(LINE_HEIGHT))
        .children(group.number.map(|number| small(number.to_string())))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(title_color)
                .child(group.title.clone()),
        )
        // Names such as `bar` or `loaded` say little without it.
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(quiet)
                .child(last_folder_of(&group.folder)),
        )
        .children(changed_again)
        .child(small(match group.count() {
            0 => group.files.len().to_string(),
            count => format!("{}/{count}", group.reviewed()),
        }));
    let checkbox = Checkbox::new(("group reviewed", number))
        .small()
        .checked(is_reviewed)
        .accessibility_label(t!("review.reviewed").to_string())
        .on_change(cx.listener(move |_, _: &bool, _, cx| {
            cx.emit(PanelEvent::GroupReviewToggled(number));
        }));
    let row = Button::new(("group", number))
        .ghost()
        .small()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .accessibility_label(group.title.clone())
        .tooltip(group.title.clone())
        .child(text)
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PanelEvent::GroupChosen(number))));
    show_marked(is_shown, cx)
        .items_center()
        .pl_1()
        .child(checkbox)
        .child(row)
        .into_any_element()
}

fn last_folder_of(path: &str) -> SharedString {
    path.rsplit('/').next().unwrap_or(path).to_owned().into()
}

fn show_changed_again(cx: &Context<SidePanel>) -> impl IntoElement {
    div()
        .flex_none()
        .text_color(cx.theme().warning)
        .child(t!("panel.changed_since").to_string())
}

/// How many lines were added and removed. Null for a file without lines, such as a picture.
pub fn show_counts(added: usize, removed: usize, theme: &Theme) -> Option<Div> {
    if (added, removed) == (0, 0) {
        return None;
    }
    let count = |color, text| div().text_color(color).child(text);
    let counts = div()
        .flex()
        .flex_none()
        .gap_2()
        .child(count(theme.success, format!("+{added}")))
        .child(count(theme.danger, format!("−{removed}")));
    Some(counts)
}

/// `shown_branch` is null when a commit is checked out.
fn show_comment(
    comment: &Comment,
    shown_branch: Option<&str>,
    session: Option<SessionStatus>,
    cx: &Context<SidePanel>,
) -> AnyElement {
    let branch = comment.branch.clone();
    let other_branch = branch.filter(|branch| shown_branch != Some(branch));
    let id = comment.id;
    let number = id as usize;
    let quiet = cx.theme().muted_foreground;
    let path = comment.about.path();
    let file = path.map(|path| path.rsplit_once('/').map_or(path, |(_, file)| file));
    let label = match (file, comment.about.lines()) {
        (None, _) => {
            let page = comment.about.page().map(text_for_page);
            page.unwrap_or_else(|| t!("comment.on_everything").to_string())
        }
        (Some(file), None) => file.to_owned(),
        (Some(file), Some(place)) => place.text_with(file),
    };
    let place = Button::new(("comment place", number))
        .link()
        .small()
        .label(label)
        .when_some(path.map(str::to_owned), |button, path| button.tooltip(path))
        .on_click(cx.listener(move |_, _, _, cx| cx.emit(PanelEvent::CommentChosen(id))));
    let button = |change: CommentChange, text: String| {
        Button::new(("comment change", number * CHANGES + change as usize))
            .ghost()
            .small()
            .label(text)
            .on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(PanelEvent::CommentChanged(id, change));
            }))
    };
    let buttons = if comment.is_closed {
        vec![button(
            CommentChange::UndoClose,
            t!("comment.undo").to_string(),
        )]
    } else {
        vec![button(
            CommentChange::Close,
            t!("comment.close").to_string(),
        )]
    };
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_1()
        .p_2()
        .rounded(cx.theme().radius_lg)
        .bg(cx.theme().muted)
        .when(comment.is_closed, |card| card.text_color(quiet))
        .child(div().flex().child(place))
        .children(other_branch.map(|branch| {
            let text = t!("panel.in_branch", branch = branch).to_string();
            div().truncate().text_color(quiet).child(text)
        }))
        .children(show_conversation(comment, |_| None, cx))
        .child(
            div()
                .flex()
                .items_center()
                .child(show_comment_status(comment, session, cx))
                .children(buttons),
        )
        .into_any_element()
}

/// Only its start, because it opens at its code. One about the whole pull request opens here.
fn show_discussion(number: usize, shown: &ShownDiscussion, cx: &Context<SidePanel>) -> AnyElement {
    let discussion = &shown.discussion;
    let quiet = cx.theme().muted_foreground;
    let path = shown.path();
    let file = path.map(|path| path.rsplit_once('/').map_or(path, |(_, file)| file));
    let place = match (file, shown.position()) {
        (None, _) if shown.is_open => t!("discussion.close").to_string(),
        (None, _) => t!("discussion.open").to_string(),
        (Some(file), None) => file.to_owned(),
        (Some(file), Some(position)) => format!("{file}:{}", position.line()),
    };
    let link = discussion.link().to_owned();
    let place = Button::new(("discussion place", number))
        .link()
        .small()
        .label(place)
        .when_some(path.map(str::to_owned), |button, path| button.tooltip(path))
        .on_click(cx.listener(move |_, _, _, cx| {
            cx.emit(PanelEvent::DiscussionChosen(link.clone()));
        }));
    let content = if path.is_none() && shown.is_open {
        show_messages(discussion, cx)
    } else {
        let first = &discussion.messages[0];
        let start = div()
            .w_full()
            .line_clamp(LINES_OF_DISCUSSION)
            .text_ellipsis()
            .child(shown.start());
        vec![show_author(first, cx).child(start)]
    };
    let mut state = Vec::new();
    let replies = discussion.messages.len() - 1;
    if replies > 0 {
        state.push(t!("discussion.replies", count = replies).to_string());
    }
    if discussion.is_resolved {
        state.push(t!("discussion.resolved").to_string());
    }
    let state = (!state.is_empty()).then(|| div().text_color(quiet).child(state.join(" · ")));
    div()
        .flex()
        .flex_col()
        .flex_none()
        .gap_1()
        .p_2()
        .rounded(cx.theme().radius_lg)
        .border_1()
        .border_color(cx.theme().border)
        .when(discussion.is_resolved, |card| card.text_color(quiet))
        .child(div().flex().child(place))
        .children(content)
        .children(state)
        .into_any_element()
}

fn change_rows(changes: &[ListedChange], search: &str) -> Vec<ChangeRow> {
    let search = search.to_lowercase();
    let is_found = |change: &&ListedChange| {
        let path = change.path.to_lowercase();
        search.split_whitespace().all(|word| path.contains(word))
    };
    let mut rows = Vec::new();
    let mut has_heading = false;
    // Generated files are last already.
    for change in changes.iter().filter(is_found) {
        if change.is_generated && !has_heading {
            rows.push(ChangeRow::GeneratedHeading);
            has_heading = true;
        }
        rows.push(ChangeRow::Change(change.clone()));
    }
    rows
}

/// Where a changed file is listed, which decides where a click goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ChangeList {
    Group,
    AllChanges,
}

fn show_change(change: &ListedChange, list: ChangeList, cx: &Context<SidePanel>) -> AnyElement {
    let path = change.path.clone();
    let quiet = cx.theme().muted_foreground;
    let is_reviewed = change.is_reviewed();
    let name_color = if is_reviewed {
        quiet
    } else {
        cx.theme().foreground
    };
    let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
    let changed_again = (change.state == ReviewState::ChangedSince).then(|| show_changed_again(cx));
    let text = div()
        .flex()
        .w_full()
        .gap_2()
        .line_height(relative(LINE_HEIGHT))
        .child(
            div()
                .flex_none()
                .text_color(name_color)
                .child(name.to_owned()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(quiet)
                .child(folder.to_owned()),
        )
        .children(changed_again)
        .children(show_counts(change.added, change.removed, cx.theme()));

    let toggled_path = path.clone();
    let mark = Checkbox::new(SharedString::from(format!("reviewed {path}")))
        .small()
        .checked(is_reviewed)
        .accessibility_label(t!("review.reviewed").to_string())
        .on_change(cx.listener(move |_, _: &bool, _, cx| {
            cx.emit(PanelEvent::ReviewToggled(toggled_path.clone()));
        }));
    let depth = usize::from(list == ChangeList::Group);
    let chosen_path = path.clone();
    let row = Button::new(path.clone())
        .ghost()
        .small()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .accessibility_label(path)
        .child(text)
        .on_click(cx.listener(move |_, _, _, cx| {
            let path = chosen_path.clone();
            cx.emit(match list {
                ChangeList::Group => PanelEvent::GroupFileChosen(path),
                ChangeList::AllChanges => PanelEvent::ChangeChosen(path),
            });
        }));
    div()
        .flex()
        .w_full()
        .items_center()
        .pl_1()
        .children(show_depth(depth, cx))
        .child(mark)
        .child(row)
        .into_any_element()
}

fn show_file(row: &TreeRow, is_changed: bool, cx: &Context<SidePanel>) -> AnyElement {
    let path = SharedString::from(row.path.clone());
    let color = if is_changed {
        cx.theme().link
    } else {
        cx.theme().foreground
    };
    let arrow = row.is_open.map(|is_open| {
        let name = if is_open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        Icon::new(name).xsmall()
    });
    let text = div()
        .flex()
        .w_full()
        .items_center()
        .gap_1()
        .text_color(color)
        .child(div().w_4().flex_none().children(arrow))
        .child(div().flex_1().min_w_0().truncate().child(row.name.clone()));
    let is_folder = row.is_open.is_some();
    let chosen_path = path.clone();
    let button = Button::new(path.clone())
        .ghost()
        .small()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .accessibility_label(path)
        .child(text)
        .on_click(cx.listener(move |panel, _, _, cx| {
            if is_folder {
                panel.toggle_folder(&chosen_path, cx);
            } else {
                cx.emit(PanelEvent::FileChosen(chosen_path.clone()));
            }
        }));
    div()
        .flex()
        .w_full()
        .children(show_depth(row.depth, cx))
        .child(button)
        .into_any_element()
}

/// One vertical line for each level above a row, so rows of the same level are easy to tell apart.
fn show_depth(depth: usize, cx: &Context<SidePanel>) -> impl Iterator<Item = Div> {
    let color = cx.theme().input;
    (0..depth).map(move |_| {
        div()
            .flex_none()
            .w(rems(INDENT_REMS))
            .self_stretch()
            .ml(rems(INDENT_REMS / 2.))
            .border_l_1()
            .border_color(color)
    })
}

fn show_heading(cx: &Context<SidePanel>) -> AnyElement {
    show_quiet_text(t!("panel.generated").to_string(), cx)
}

fn show_nothing_found(cx: &Context<SidePanel>) -> AnyElement {
    show_quiet_text(t!("panel.not_found").to_string(), cx)
}

fn show_quiet_text(text: String, cx: &Context<SidePanel>) -> AnyElement {
    div()
        .px_2()
        .child(Label::new(text).text_color(cx.theme().muted_foreground))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_files_get_one_heading_and_only_when_found() {
        let changes = [
            listed("src/Page.java", false),
            listed("Cargo.lock", true),
            listed("web/yarn.lock", true),
        ];

        assert_eq!(
            shown(&changes, ""),
            ["src/Page.java", "-", "Cargo.lock", "web/yarn.lock"]
        );
        assert_eq!(shown(&changes, "PAGE src"), ["src/Page.java"]);
        assert_eq!(shown(&changes, "web"), ["-", "web/yarn.lock"]);
    }

    #[test]
    fn files_are_listed_under_the_open_group_or_where_a_search_finds_them() {
        let groups = [
            group("Page", &["src/Page.java", "src/PageTest.java"]),
            group("Store", &["src/Store.java"]),
        ];
        let file = |group, file| GroupRow::File { group, file };

        assert_eq!(
            group_rows(&groups, ListedPage::Overview, ""),
            [GroupRow::Overview, GroupRow::Group(0), GroupRow::Group(1)]
        );
        assert_eq!(
            group_rows(&groups, ListedPage::Group(1), ""),
            [
                GroupRow::Overview,
                GroupRow::Group(0),
                GroupRow::Group(1),
                file(1, 0)
            ]
        );
        assert_eq!(
            group_rows(&groups, ListedPage::Group(1), "pagetest"),
            [GroupRow::Group(0), file(0, 1)]
        );
        assert_eq!(group_rows(&groups, ListedPage::Overview, "nothing"), []);
    }

    #[test]
    fn a_group_is_reviewed_when_all_its_files_are() {
        let mut one = group("Page", &["a", "b"]);
        one.files[0].state = ReviewState::Reviewed;
        assert_eq!((one.reviewed(), one.is_reviewed()), (1, false));

        one.files[1].state = ReviewState::Reviewed;
        assert!(one.is_reviewed());
    }

    #[test]
    fn generated_files_do_not_count_unless_there_is_nothing_else() {
        let mut mixed = group("Page", &["a", "b"]);
        mixed.files[0].state = ReviewState::Reviewed;
        mixed.files[1].is_generated = true;
        assert_eq!((mixed.reviewed(), mixed.count()), (1, 1));
        assert!(mixed.is_reviewed());

        mixed.files.remove(0);
        assert_eq!((mixed.count(), mixed.is_reviewed()), (0, false));
        mixed.files[0].state = ReviewState::Reviewed;
        assert!(mixed.is_reviewed());
    }

    fn group(title: &'static str, paths: &[&'static str]) -> ListedGroup {
        ListedGroup {
            kind: GroupKind::Code,
            number: Some(1),
            title: title.into(),
            folder: "".into(),
            note: None,
            files: paths.iter().map(|path| listed(path, false)).collect(),
        }
    }

    fn shown(changes: &[ListedChange], search: &str) -> Vec<String> {
        change_rows(changes, search)
            .iter()
            .map(|row| match row {
                ChangeRow::GeneratedHeading => "-".to_owned(),
                ChangeRow::Change(change) => change.path.to_string(),
            })
            .collect()
    }

    fn listed(path: &'static str, is_generated: bool) -> ListedChange {
        ListedChange {
            path: path.into(),
            added: 1,
            removed: 0,
            state: ReviewState::ToReview,
            is_generated,
        }
    }
}
