mod changed_files;
mod comments;
mod listed;
mod rows;

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, Theme};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, Global, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, ScrollStrategy, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle, Window,
    div, relative, rems, transparent_black, uniform_list,
};
use offleash_core::comments::{Comment, CommentCounts};
use offleash_core::files::TreeRow;
use offleash_core::groups::GroupPlace;
use offleash_core::settings::{ColorBy, FileListSettings};
use rust_i18n::t;

use crate::jump::Step;
use crate::reviewed_mark::show_reviewed_mark;
use crate::side_panel::changed_files::{
    COLOR_BEHIND_SHOWN_ROW, ChangeList, ShownChange, show_colored,
};
use crate::side_panel::comments::{show_comment, show_discussion};
use crate::side_panel::rows::{ChangeRow, FileRow, GroupRow, ListedNow, Listing, file_rows};

pub use crate::side_panel::listed::{
    ListedChange, ListedGroup, ListedPage, ListedReview, PanelEvent,
};

const INDENT_REMS: f32 = 0.75;
/// For text in a button, whose own line height cuts off letters such as g.
pub const LINE_HEIGHT: f32 = 1.4;
/// How much lower the text of a row is than the middle, so what is beside it is too.
const DROP_REMS: f32 = 0.125;

/// The list beside a review. Reviews that are together, such as the backend and the frontend of one ticket, share one.
pub struct SidePanel {
    reviews: Vec<InList>,
    /// What was in the list after the last change.
    listing: Rc<Listing>,
    marked_last: MarkedLast,
    /// How many times the user marked a whole group here.
    clicks: usize,
    view: View,
    /// The last group it scrolled to.
    shown_group: Option<GroupPlace>,
    group_scroll: UniformListScrollHandle,
    /// Made on the first draw, because it needs the window.
    search: Option<Entity<InputState>>,
}

/// What Ctrl+Z takes back: how many files of which reviews.
#[derive(Default)]
struct MarkedLast {
    /// Null when it was no click on a group in this list.
    click: Option<usize>,
    files: Vec<(Entity<ListedReview>, usize)>,
}

/// How the files look is the same in every list.
struct FileList(FileListSettings);

impl Global for FileList {}

struct InList {
    /// Of the repository. Only shown when there are more.
    name: SharedString,
    listed: Entity<ListedReview>,
    /// Of all files.
    open_folders: HashSet<String>,
    /// Of the changed files. Those are open until the user closes them.
    closed_folders: HashSet<String>,
    _following: Subscription,
}

/// A group to go to, in this review or in another one of the list.
pub struct GroupInList {
    pub listed: Entity<ListedReview>,
    pub group: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Review,
    Changes,
    AllFiles,
    Comments,
}

const VIEWS: [View; 4] = [View::Review, View::Changes, View::AllFiles, View::Comments];

/// Hands what the user does to the review it is about.
fn tell<Happened: ?Sized>(
    listed: &Entity<ListedReview>,
    event: impl Fn() -> PanelEvent + 'static,
) -> impl Fn(&Happened, &mut Window, &mut App) + 'static {
    let listed = listed.clone();
    move |_, _, cx| listed.update(cx, |_, cx| cx.emit(event()))
}

impl SidePanel {
    /// For one review.
    pub fn open(listed: Entity<ListedReview>, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| Self::new(listed, cx))
    }

    pub fn set_file_list(file_list: FileListSettings, cx: &mut App) {
        cx.set_global(FileList(file_list));
    }

    fn new(listed: Entity<ListedReview>, cx: &mut Context<Self>) -> Self {
        cx.observe_global::<FileList>(|_, cx| cx.notify()).detach();
        let mut panel = Self {
            reviews: Vec::new(),
            listing: Rc::new(Listing::new(Vec::new())),
            marked_last: MarkedLast::default(),
            clicks: 0,
            view: View::Review,
            shown_group: None,
            group_scroll: UniformListScrollHandle::new(),
            search: None,
        };
        panel.show_reviews(&[(SharedString::default(), listed)], cx);
        panel
    }

    fn file_list(cx: &App) -> FileListSettings {
        cx.global::<FileList>().0
    }

    fn has_more_reviews(&self) -> bool {
        self.reviews.len() > 1
    }

    /// With the names of their repositories. What the user opened in one that stays is still open.
    pub fn show_reviews(
        &mut self,
        reviews: &[(SharedString, Entity<ListedReview>)],
        cx: &mut Context<Self>,
    ) {
        let now = self.reviews.iter().map(|one| (&one.name, &one.listed));
        if now.eq(reviews.iter().map(|(name, listed)| (name, listed))) {
            return;
        }
        let mut before = std::mem::take(&mut self.reviews);
        for (name, listed) in reviews {
            let known = before.iter().position(|one| one.listed == *listed);
            let mut in_list = match known {
                Some(known) => before.swap_remove(known),
                None => InList {
                    name: SharedString::default(),
                    listed: listed.clone(),
                    open_folders: HashSet::new(),
                    closed_folders: HashSet::new(),
                    _following: cx.observe(listed, |panel, _, cx| {
                        panel.listing = Rc::new(panel.read_listing(cx));
                        panel.scroll_to_shown_group(cx);
                        cx.notify();
                    }),
                },
            };
            in_list.name = name.clone();
            self.reviews.push(in_list);
        }
        let reviews = &self.reviews;
        let is_there = |listed: &Entity<_>| reviews.iter().any(|one| one.listed == *listed);
        self.marked_last
            .files
            .retain(|(listed, _)| is_there(listed));
        self.listing = Rc::new(self.read_listing(cx));
        self.list_files(cx);
        cx.notify();
    }

    fn list_files(&self, cx: &mut Context<Self>) {
        let lists_files = self.view == View::AllFiles;
        for one in &self.reviews {
            one.listed
                .update(cx, |listed, cx| listed.list_files(lists_files, cx));
        }
    }

    /// Also with what the reviews only just changed.
    fn read_listing(&self, cx: &App) -> Listing {
        let reviews = self.reviews.iter().map(|one| {
            let listed = one.listed.read(cx);
            ListedNow {
                name: one.name.clone(),
                is_on_screen: listed.is_on_screen,
                groups: listed.groups.clone(),
                page: listed.page,
                has_pages: listed.has_pages,
                changes: listed.changes.clone(),
                closed_folders: one.closed_folders.clone(),
            }
        });
        Listing::new(reviews.collect())
    }

    fn place_of(&self, listed: &Entity<ListedReview>, group: usize) -> Option<GroupPlace> {
        let review = self.number_of(listed)?;
        Some(GroupPlace { review, group })
    }

    fn number_of(&self, listed: &Entity<ListedReview>) -> Option<usize> {
        self.reviews.iter().position(|one| one.listed == *listed)
    }

    fn as_target(&self, place: GroupPlace) -> GroupInList {
        GroupInList {
            listed: self.reviews[place.review].listed.clone(),
            group: place.group,
        }
    }

    /// Null after the last one. Without a group it is the first of this review.
    pub fn next_group(
        &self,
        listed: &Entity<ListedReview>,
        group: Option<usize>,
        cx: &App,
    ) -> Option<GroupInList> {
        let review = self.number_of(listed)?;
        let next = self.read_listing(cx).next_after(review, group)?;
        Some(self.as_target(next))
    }

    /// Null before the first one.
    pub fn previous_group(
        &self,
        listed: &Entity<ListedReview>,
        group: usize,
        cx: &App,
    ) -> Option<GroupInList> {
        let place = self.place_of(listed, group)?;
        let previous = self.read_listing(cx).previous_before(place)?;
        Some(self.as_target(previous))
    }

    /// Goes on from `group`, or else after the last one that is reviewed. Null when nothing is left.
    pub fn next_to_review(
        &self,
        listed: &Entity<ListedReview>,
        group: Option<usize>,
        cx: &App,
    ) -> Option<GroupInList> {
        let place = group.and_then(|group| self.place_of(listed, group));
        let next = self.read_listing(cx).next_to_review(place)?;
        Some(self.as_target(next))
    }

    /// The number of a group in the order to read them, and how many there are. Null for one without an order.
    pub fn position_of(
        &self,
        listed: &Entity<ListedReview>,
        group: usize,
    ) -> Option<(usize, usize)> {
        self.listing.position_of(self.place_of(listed, group)?)
    }

    pub fn is_last_group(&self, listed: &Entity<ListedReview>, group: usize) -> bool {
        let review = self.number_of(listed);
        review.is_none_or(|review| self.listing.next_after(review, Some(group)).is_none())
    }

    /// The closest group in this direction with a change to stop at.
    pub fn group_to_step_to(
        &self,
        listed: &Entity<ListedReview>,
        group: Option<usize>,
        step: Step,
        cx: &App,
    ) -> Option<GroupInList> {
        let review = self.number_of(listed)?;
        let to = self.read_listing(cx).to_step_to(review, group, step)?;
        Some(self.as_target(to))
    }

    /// The name of the repository. Null for a review on its own.
    pub fn name_of(&self, listed: &Entity<ListedReview>) -> Option<SharedString> {
        let name = || Some(self.reviews[self.number_of(listed)?].name.clone());
        self.has_more_reviews().then(name)?
    }

    pub fn has_files_to_review(&self) -> bool {
        self.listing.has_files_to_review()
    }

    pub fn on_screen(&self, cx: &App) -> Option<Entity<ListedReview>> {
        let mut reviews = self.reviews.iter().map(|one| &one.listed);
        reviews.find(|listed| listed.read(cx).is_on_screen).cloned()
    }

    /// Null when the marks were taken away.
    pub fn remember_marked(
        &mut self,
        listed: Entity<ListedReview>,
        count: Option<usize>,
        click: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if click.is_none() || self.marked_last.click != click {
            self.marked_last.files.clear();
        }
        self.marked_last.click = click;
        let marked = count.map(|count| (listed, count));
        self.marked_last.files.extend(marked);
        cx.notify();
    }

    /// How many files were marked last, in all reviews.
    pub fn count_marked_last(&self) -> usize {
        self.marked_last.files.iter().map(|(_, count)| count).sum()
    }

    pub fn undo_marked(&mut self, cx: &mut Context<Self>) {
        let marked = std::mem::take(&mut self.marked_last.files);
        for (number, (listed, _)) in marked.iter().enumerate() {
            let shows_files = number == 0;
            listed.update(cx, |_, cx| cx.emit(PanelEvent::UndoWanted { shows_files }));
        }
        cx.notify();
    }

    fn with_comments_to_send<'a>(
        &'a self,
        cx: &'a App,
    ) -> impl Iterator<Item = (&'a InList, usize)> {
        let own = self.reviews.iter();
        let own = own.filter(|one| !one.listed.read(cx).is_someone_elses);
        own.map(|one| (one, CommentCounts::of(&one.listed.read(cx).comments).held))
            .filter(|(_, held)| *held > 0)
    }

    /// How many comments wait to be sent, for each repository. Not those on a pull request of someone else.
    pub fn count_held(&self, cx: &App) -> Vec<(SharedString, usize)> {
        let held = self.with_comments_to_send(cx);
        held.map(|(one, count)| (one.name.clone(), count)).collect()
    }

    /// Each to the agent of its own review.
    pub fn send_held(&self, cx: &mut Context<Self>) {
        let reviews = self.with_comments_to_send(cx);
        let reviews: Vec<_> = reviews.map(|(one, _)| one.listed.clone()).collect();
        for listed in reviews {
            listed.update(cx, |_, cx| cx.emit(PanelEvent::SendWanted));
        }
    }

    fn scroll_to_shown_group(&mut self, cx: &Context<Self>) {
        let listing = self.listing.clone();
        let shown = listing.shown_group();
        if self.shown_group == shown {
            return;
        }
        self.shown_group = shown;
        let Some(shown) = shown else {
            return;
        };
        let search = self.search.as_ref();
        let search = search.map_or(String::new(), |search| search.read(cx).value().to_string());
        let rows = listing.group_rows(search.trim(), Self::file_list(cx).folders);
        let is_shown = |row: &GroupRow| match row {
            GroupRow::Part(place) => *place == shown,
            GroupRow::Group(group) => listing.groups[*group].as_slice() == [shown],
            _ => false,
        };
        if let Some(row) = rows.iter().position(is_shown) {
            self.group_scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        }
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
        self.list_files(cx);
        cx.notify();
    }

    fn toggle_folder(&mut self, review: usize, path: &str, cx: &mut Context<Self>) {
        toggle(&mut self.reviews[review].open_folders, path);
        cx.notify();
    }

    fn toggle_changed_folder(&mut self, review: usize, path: &str, cx: &mut Context<Self>) {
        toggle(&mut self.reviews[review].closed_folders, path);
        self.listing = Rc::new(self.read_listing(cx));
        cx.notify();
    }

    /// The review saves it for the next time.
    fn change_list(&mut self, file_list: FileListSettings, cx: &mut Context<Self>) {
        Self::set_file_list(file_list, cx);
        self.reviews[0].listed.update(cx, |_, cx| {
            cx.emit(PanelEvent::ListChanged(file_list));
        });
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

    /// The same file can be in two repositories, so then each row says which one it is of.
    fn in_review(&self, review: usize, row: AnyElement) -> AnyElement {
        if !self.has_more_reviews() {
            return row;
        }
        let place = div().id(("review", review)).w_full();
        place.child(row).into_any_element()
    }

    fn show_group_list(
        &self,
        listing: Rc<Listing>,
        search: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = listing.group_rows(search, Self::file_list(cx).folders);
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        uniform_list(
            "groups",
            rows.len(),
            cx.processor(move |panel, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .filter_map(|row| panel.show_group_row(row, &listing, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.group_scroll)
        .size_full()
        .into_any_element()
    }

    /// Null for a row from before the last edit.
    fn show_group_row(
        &self,
        row: &GroupRow,
        listing: &Listing,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let page_row = |review: usize, page, id, text: String, event| {
            let now = &listing.reviews[review];
            let is_shown = now.is_on_screen && now.page == page;
            let name = listing
                .has_more_reviews()
                .then(|| self.show_name(review, cx));
            let row = show_page_row(id, text, name, &self.reviews[review].listed, event);
            let color = self.color_of_repository(review, cx);
            let row = show_marked(is_shown, color, cx).child(row);
            let row = row.into_any_element();
            self.in_review(review, row)
        };
        match row {
            GroupRow::Overview(review) => {
                let text = t!("panel.overview").to_string();
                let event = || PanelEvent::OverviewChosen;
                let page = ListedPage::Overview;
                Some(page_row(*review, page, "overview-row", text, event))
            }
            GroupRow::WebPages(review) => {
                let text = t!("panel.pages").to_string();
                let event = || PanelEvent::PagesChosen;
                let page = ListedPage::WebPages;
                Some(page_row(*review, page, "pages-row", text, event))
            }
            GroupRow::Group(group) => self.show_group(*group, listing, cx),
            GroupRow::Part(place) => {
                let row = self.show_part(*place, listing, cx);
                Some(self.in_review(place.review, row))
            }
            GroupRow::Folder(folder) => {
                Some(self.in_review(folder.review, self.show_folder(folder, cx)))
            }
            GroupRow::File { place, file, depth } => {
                let shown = ShownChange {
                    change: listing.group_at(*place)?.files.get(*file)?,
                    review: place.review,
                    depth: *depth,
                    list: ChangeList::Group,
                };
                Some(self.in_review(place.review, self.show_change(&shown, listing, cx)))
            }
        }
    }

    /// What one repository has in a group.
    fn show_part(&self, place: GroupPlace, listing: &Listing, cx: &Context<Self>) -> AnyElement {
        let is_shown = listing.shown_group() == Some(place);
        let review = place.review;
        let group = place.group;
        let name = listing.reviews[review].name.clone();
        let text = div()
            .flex()
            .w_full()
            .items_center()
            .gap_2()
            .line_height(relative(LINE_HEIGHT))
            .child(name.clone());
        let row = Button::new(("part", group))
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .accessibility_label(name)
            .child(text)
            .on_click(tell(&self.reviews[review].listed, move || {
                PanelEvent::GroupChosen(group)
            }));
        show_marked(is_shown, self.color_of_repository(review, cx), cx)
            .children(show_depth(1, cx))
            .child(row)
            .into_any_element()
    }

    /// Null when nothing of it is left.
    fn show_group(
        &self,
        number: usize,
        listing: &Listing,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let places = &listing.groups[number];
        let group = listing.group_at(*places.first()?)?;
        let quiet = cx.theme().muted_foreground;
        let is_reviewed = listing.is_reviewed(number);
        let title_color = if is_reviewed {
            quiet
        } else {
            cx.theme().foreground
        };
        let small = |text: String| div().flex_none().text_color(quiet).child(text);
        let changed_again = listing
            .has_changed_since(number)
            .then(|| show_changed_again(cx));
        let place = div().flex().flex_1().gap_2().min_w_0().overflow_hidden();
        let place = if listing.has_more_reviews() {
            place.children(places.iter().map(|place| {
                let color = self.color_of_repository(place.review, cx);
                // The row has the colour already when it is of one repository.
                let color = color.filter(|_| places.len() > 1);
                let name = self.show_name(place.review, cx);
                show_colored(color).w_auto().flex_none().px_1().child(name)
            }))
        } else {
            // Names such as `bar` or `loaded` say little without it.
            let folder = last_folder_of(&group.folder);
            place.child(div().min_w_0().truncate().text_color(quiet).child(folder))
        };
        let count = listing.count(number);
        let files = places.iter().filter_map(|place| listing.group_at(*place));
        let files: usize = files.map(|part| part.files.len()).sum();
        let text = div()
            .flex()
            .w_full()
            .gap_2()
            .line_height(relative(LINE_HEIGHT))
            .children(
                listing
                    .number_of(number)
                    .map(|number| small(number.to_string())),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_color(title_color)
                    .child(group.title.clone()),
            )
            .child(place)
            .children(changed_again)
            .child(small(match count {
                0 => files.to_string(),
                count => format!("{}/{count}", listing.reviewed(number)),
            }));
        let first = self.as_target(listing.first_to_read(number)?);
        let group_number = first.group;
        let row = Button::new(("group", number))
            .ghost()
            .small()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .accessibility_label(group.title.clone())
            .tooltip(group.title.clone())
            .child(text)
            .on_click(tell(&first.listed, move || {
                PanelEvent::GroupChosen(group_number)
            }));
        // With more parts, the row of the part stands out.
        let is_shown = listing
            .shown_group()
            .is_some_and(|shown| places.as_slice() == [shown]);
        let color = match places.as_slice() {
            [only] => self.color_of_repository(only.review, cx),
            _ => None,
        };
        let row = show_marked(is_shown, color, cx)
            .items_center()
            .pl_1()
            .child(self.show_mark_of_group(number, listing, cx))
            .child(row);
        Some(row.into_any_element())
    }

    /// For what every repository has in the group.
    fn show_mark_of_group(&self, number: usize, listing: &Listing, cx: &Context<Self>) -> Button {
        let is_reviewed = listing.is_reviewed(number);
        let places = listing.groups[number].iter().copied();
        let to_toggle = places.filter(|place| {
            let part = listing.group_at(*place);
            part.is_some_and(|part| part.is_reviewed() == is_reviewed)
        });
        let to_toggle: Vec<GroupInList> = to_toggle.map(|place| self.as_target(place)).collect();
        show_reviewed_mark(("group reviewed", number), is_reviewed, cx)
            .relative()
            .top(rems(DROP_REMS))
            .on_click(cx.listener(move |panel, _, _, cx| {
                panel.clicks += 1;
                for GroupInList { listed, group } in &to_toggle {
                    let event = PanelEvent::GroupReviewToggled(*group, panel.clicks);
                    listed.update(cx, |_, cx| cx.emit(event));
                }
            }))
    }

    fn show_name(&self, review: usize, cx: &Context<Self>) -> Div {
        div()
            .flex_none()
            .text_color(cx.theme().muted_foreground)
            .child(self.reviews[review].name.clone())
    }

    /// The name of a repository above what is in it.
    fn show_repository(&self, review: usize, cx: &Context<Self>) -> AnyElement {
        let name = self.show_name(review, cx);
        show_colored(self.color_of_repository(review, cx))
            .px_2()
            .child(name)
            .into_any_element()
    }

    fn show_comment_list(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let mut shown = Vec::new();
        for (review, one) in self.reviews.iter().enumerate() {
            let cards = show_comments_of(&one.listed, search, cx);
            if cards.is_empty() {
                continue;
            }
            if self.has_more_reviews() {
                shown.push(self.show_repository(review, cx));
            }
            let cards = cards.into_iter();
            shown.extend(cards.map(|card| self.in_review(review, card)));
        }
        if shown.is_empty() {
            return show_quiet_text(t!("panel.no_comments").to_string(), cx);
        }
        div()
            .id("comments")
            .flex()
            .flex_col()
            .gap_2()
            .size_full()
            .p_1()
            .overflow_y_scroll()
            .children(shown)
            .into_any_element()
    }

    fn show_change_list(
        &self,
        listing: Rc<Listing>,
        search: &str,
        cx: &Context<Self>,
    ) -> AnyElement {
        let rows = listing.change_rows(search, Self::file_list(cx).folders);
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        uniform_list(
            "changes",
            rows.len(),
            cx.processor(move |panel, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| panel.show_change_row(row, &listing, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .into_any_element()
    }

    fn show_change_row(
        &self,
        row: &ChangeRow,
        listing: &Listing,
        cx: &Context<Self>,
    ) -> AnyElement {
        match row {
            ChangeRow::Repository(review) => self.show_repository(*review, cx),
            ChangeRow::GeneratedHeading => show_quiet_text(t!("panel.generated").to_string(), cx),
            ChangeRow::Folder(folder) => {
                self.in_review(folder.review, self.show_folder(folder, cx))
            }
            ChangeRow::Change {
                review,
                change,
                depth,
            } => {
                let shown = ShownChange {
                    change: &listing.reviews[*review].changes[*change],
                    review: *review,
                    depth: *depth,
                    list: ChangeList::AllChanges,
                };
                self.in_review(*review, self.show_change(&shown, listing, cx))
            }
        }
    }

    fn show_all_files(&self, search: &str, cx: &Context<Self>) -> AnyElement {
        let repositories = self.reviews.iter();
        let repositories = repositories.map(|one| {
            let files = one.listed.read(cx).files.as_ref();
            (files, &one.open_folders)
        });
        let rows = file_rows(&repositories.collect::<Vec<_>>(), search);
        if rows.is_empty() {
            return show_nothing_found(cx);
        }
        let changed = self.reviews.iter().map(|one| {
            let changes = one.listed.read(cx).changes.iter();
            changes.map(|change| change.path.clone()).collect()
        });
        let changed: Vec<HashSet<SharedString>> = changed.collect();
        uniform_list(
            "files",
            rows.len(),
            cx.processor(move |panel, range: Range<usize>, _, cx| {
                rows[range]
                    .iter()
                    .map(|row| match row {
                        FileRow::Repository(review) => panel.show_repository(*review, cx),
                        FileRow::File(review, row) => {
                            let is_changed = changed[*review].contains(row.path.as_str());
                            let file = panel.show_file(*review, row, is_changed, cx);
                            panel.in_review(*review, file)
                        }
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .size_full()
        .into_any_element()
    }

    fn show_file(
        &self,
        review: usize,
        row: &TreeRow,
        is_changed: bool,
        cx: &Context<Self>,
    ) -> AnyElement {
        let path = SharedString::from(row.path.clone());
        let color = if is_changed {
            cx.theme().link
        } else {
            cx.theme().foreground
        };
        let text = div()
            .flex()
            .w_full()
            .items_center()
            .gap_1()
            .text_color(color)
            .child(show_arrow(row.is_open))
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
                    panel.toggle_folder(review, &chosen_path, cx);
                    return;
                }
                let event = PanelEvent::FileChosen(chosen_path.clone());
                panel.reviews[review]
                    .listed
                    .update(cx, |_, cx| cx.emit(event));
            }));
        show_colored(self.color_of_repository(review, cx))
            .children(show_depth(row.depth, cx))
            .child(button)
            .into_any_element()
    }

    /// How the files look.
    fn show_options(&self, cx: &Context<Self>) -> impl IntoElement + use<> {
        let (now, panel) = (Self::file_list(cx), cx.weak_entity());
        let mut colors = vec![
            (ColorBy::Nothing, t!("panel.color_nothing").to_string()),
            (ColorBy::Change, t!("panel.color_change").to_string()),
            (ColorBy::FileType, t!("panel.color_type").to_string()),
        ];
        // It says nothing about one repository.
        if self.has_more_reviews() || now.color_by == ColorBy::Repository {
            let text = t!("panel.color_repository").to_string();
            colors.push((ColorBy::Repository, text));
        }
        Button::new("list options")
            .ghost()
            .small()
            .icon(IconName::Settings2)
            .tooltip(t!("panel.options").to_string())
            .accessibility_label(t!("panel.options").to_string())
            .dropdown_menu(move |menu, _, _| {
                let item = |text: String, is_chosen: bool, list: FileListSettings| {
                    let panel = panel.clone();
                    let item = PopupMenuItem::new(text).checked(is_chosen);
                    item.on_click(move |_, _, cx| {
                        // The review can be closed by now.
                        let _ = panel.update(cx, |panel, cx| panel.change_list(list, cx));
                    })
                };
                let folders = FileListSettings {
                    folders: !now.folders,
                    ..now
                };
                let menu = menu
                    .item(item(t!("panel.folders").to_string(), now.folders, folders))
                    .separator()
                    .label(t!("panel.color_by").to_string());
                colors.iter().fold(menu, |menu, (color_by, text)| {
                    let color_by = *color_by;
                    let list = FileListSettings { color_by, ..now };
                    menu.item(item(text.clone(), now.color_by == color_by, list))
                })
            })
    }

    fn show_views(&self, listing: &Listing, cx: &Context<Self>) -> TabBar {
        let changes = listing
            .reviews
            .iter()
            .flat_map(|review| review.changes.iter());
        let to_review: Vec<&ListedChange> = changes.filter(|change| !change.is_generated).collect();
        let reviewed = to_review.iter().filter(|change| change.is_reviewed());
        let changes = t!(
            "panel.changes",
            reviewed = reviewed.count(),
            count = to_review.len()
        );
        let groups = 0..listing.groups.len();
        let groups: Vec<usize> = groups.filter(|&group| listing.count(group) > 0).collect();
        let reviewed = groups.iter().filter(|&&group| listing.is_reviewed(group));
        let review = t!(
            "panel.review",
            reviewed = reviewed.count(),
            count = groups.len()
        );
        let comments = self.reviews.iter();
        let comments = comments.flat_map(|one| &one.listed.read(cx).comments);
        let comments = match CommentCounts::of(comments) {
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
        let shown = VIEWS.iter().position(|view| *view == self.view);
        TabBar::new("views")
            .small()
            .selected_index(shown.unwrap_or(0))
            .child(Tab::new().label(review.to_string()))
            .child(Tab::new().label(changes.to_string()))
            .child(Tab::new().label(t!("panel.all_files").to_string()))
            .child(Tab::new().label(comments.to_string()))
            .on_click(cx.listener(|panel, index: &usize, window, cx| {
                panel.choose_view(VIEWS[*index], window, cx);
            }))
    }
}

impl Render for SidePanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = self.search_input(window, cx);
        let searched = search.read(cx).value().trim().to_owned();
        let listing = self.listing.clone();
        let tabs = self.show_views(&listing, cx);
        let list = match self.view {
            View::Review => self.show_group_list(listing, &searched, cx),
            View::Changes => self.show_change_list(listing, &searched, cx),
            View::AllFiles => self.show_all_files(&searched, cx),
            View::Comments => self.show_comment_list(&searched, cx),
        };
        let lists_changes = matches!(self.view, View::Review | View::Changes);
        let options = lists_changes.then(|| self.show_options(cx));
        let search = Input::new(&search).small().cleanable(true);
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(cx.theme().sidebar)
            .child(tabs)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .p_2()
                    .child(div().flex_1().min_w_0().child(search))
                    .children(options),
            )
            .child(div().flex_1().min_h_0().px_1().pb_1().child(list))
    }
}

/// The latest first, and what the user closed last.
fn show_comments_of(
    review: &Entity<ListedReview>,
    search: &str,
    cx: &Context<SidePanel>,
) -> Vec<AnyElement> {
    let listed = review.read(cx);
    let search = search.to_lowercase();
    let is_found = |text: &str| text.to_lowercase().contains(&search);
    let comments = listed.comments.iter().rev().filter(|comment| {
        let earlier = comment.earlier.iter();
        let earlier = earlier.flat_map(|exchange| [&exchange.text, &exchange.answer]);
        let texts = [&comment.text].into_iter().chain(&comment.answer);
        let mut texts = texts.chain(earlier).map(String::as_str);
        comment.about.path().is_some_and(is_found) || texts.any(is_found)
    });
    let (closed, open): (Vec<&Comment>, Vec<&Comment>) =
        comments.partition(|comment| comment.is_closed);
    // Resolved ones last.
    let (resolved, discussed): (Vec<_>, Vec<_>) = listed
        .discussions
        .iter()
        .enumerate()
        .filter(|(_, shown)| {
            let messages = shown.discussion.messages.iter();
            messages
                .flat_map(|message| [message.author.as_str(), &message.text])
                .chain(shown.path())
                .any(is_found)
        })
        .partition(|(_, shown)| shown.discussion.is_resolved);
    let discussed: Vec<_> = discussed.into_iter().chain(resolved).collect();
    let branch = listed.branch.as_deref();
    let show = |comment: &Comment| show_comment(review, comment, branch, listed.session, cx);
    let heading = |text: String, is_needed: bool| is_needed.then(|| show_quiet_text(text, cx));
    let closed_heading = heading(t!("panel.closed_comments").to_string(), !closed.is_empty());
    let on_pull_request = t!("discussion.on_pull_request").to_string();
    let discussions_heading = heading(on_pull_request, !discussed.is_empty());
    let discussed = discussed.into_iter();
    open.into_iter()
        .map(show)
        .chain(discussions_heading)
        .chain(discussed.map(|(number, shown)| show_discussion(review, number, shown, cx)))
        .chain(closed_heading)
        .chain(closed.into_iter().map(show))
        .collect()
}

fn toggle(folders: &mut HashSet<String>, path: &str) {
    if !folders.remove(path) {
        folders.insert(path.to_owned());
    }
}

/// Of a page that is no group. `repository` is null when there is only one.
fn show_page_row(
    id: &'static str,
    text: String,
    repository: Option<Div>,
    listed: &Entity<ListedReview>,
    event: fn() -> PanelEvent,
) -> Button {
    let shown = div().flex().w_full().gap_2().child(text.clone());
    Button::new(id)
        .ghost()
        .small()
        .w_full()
        .accessibility_label(text)
        .child(shown.children(repository))
        .on_click(tell(listed, event))
}

/// An arrow for a folder, or the room of one for a file.
fn show_arrow(is_open: Option<bool>) -> Div {
    let arrow = is_open.map(|is_open| {
        let name = if is_open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        Icon::new(name).xsmall()
    });
    div()
        .relative()
        .top(rems(DROP_REMS))
        .w_4()
        .flex_none()
        .children(arrow)
}

/// A row that stands out when its page is on screen. `color` is null when the colours don't tell anything about it.
fn show_marked(is_shown: bool, color: Option<Hsla>, cx: &Context<SidePanel>) -> Div {
    let theme = cx.theme();
    let row = show_colored(color).border_l_2();
    if !is_shown {
        return row.border_color(transparent_black());
    }
    let background = color.map_or(theme.accent, |color| color.opacity(COLOR_BEHIND_SHOWN_ROW));
    row.border_color(theme.list_active_border).bg(background)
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

/// One vertical line for each level above a row, so rows of the same level are easy to tell apart.
fn show_depth(depth: usize, cx: &Context<SidePanel>) -> impl Iterator<Item = Div> + use<> {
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

fn show_nothing_found(cx: &Context<SidePanel>) -> AnyElement {
    show_quiet_text(t!("panel.not_found").to_string(), cx)
}

fn show_quiet_text(text: String, cx: &Context<SidePanel>) -> AnyElement {
    div()
        .px_2()
        .child(Label::new(text).text_color(cx.theme().muted_foreground))
        .into_any_element()
}
