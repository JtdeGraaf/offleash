//! The start page of a review.

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, relative, rems,
};
use offleash_core::groups::GroupKind;
use rust_i18n::t;

use crate::comments::CommentsOnEverything;
use crate::notes::ReviewNotes;
use crate::review::groups::EasyToMiss;
use crate::review::linked_text::show_linked_text;
use crate::review::live::LiveChanges;
use crate::review::loaded::{LoadedEvent, LoadedReview};
use crate::review::outline::show_outline;
use crate::review::previews::Thumbnail;
use crate::review::summary::show_what_it_is_about;
use crate::reviewed_mark::{Mark, show_reviewed_mark};
use crate::sections::{WIDEST_REMS, show_section};
use crate::side_panel::{LINE_HEIGHT, ListedGroup, show_counts};

impl LoadedReview {
    pub(super) fn show_start(&self, live: &LiveChanges, cx: &Context<Self>) -> AnyElement {
        let has_pull_request = self.pull_request.read(cx).has_something_to_show();
        let pull_request = has_pull_request.then(|| self.pull_request.clone());
        let groups = || live.listed_groups.iter().enumerate();
        let of_kind = |is_wanted: fn(GroupKind) -> bool| {
            groups()
                .filter(move |(_, group)| is_wanted(group.kind))
                .map(|(number, group)| self.show_group_to_read(number, group, live, cx))
                .collect::<Vec<_>>()
        };
        let files = |is_setting: bool| {
            live.easy_to_miss
                .iter()
                .filter(move |change| change.is_setting == is_setting)
                .map(|change| show_easy_to_miss(change, cx))
        };
        let easy_to_miss = (!live.easy_to_miss.is_empty()).then(|| {
            show_section(t!("overview.easy_to_miss").to_string(), cx)
                .children(files(false))
                .children(of_kind(|kind| kind == GroupKind::Settings))
                .children(files(true))
        });
        let arranged = of_kind(|kind| kind == GroupKind::Arranged);
        let code = of_kind(|kind| kind == GroupKind::Code);
        let code_title = if arranged.is_empty() {
            t!("overview.code")
        } else {
            t!("overview.other_code")
        };
        let rest = of_kind(|kind| {
            !matches!(
                kind,
                GroupKind::Code | GroupKind::Settings | GroupKind::Arranged
            )
        });
        let section = |title: String, rows: Vec<AnyElement>| {
            (!rows.is_empty()).then(|| show_section(title, cx).children(rows))
        };

        let whose_work = self.show_whose_work(cx);
        let has_top = pull_request.is_some() || whose_work.is_some();
        let top = has_top.then(|| {
            let top = div().flex().flex_col().gap_3();
            top.children(pull_request).children(whose_work)
        });
        div()
            .id("overview")
            .size_full()
            .overflow_y_scroll()
            .text_sm()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_6()
                    .w_full()
                    .max_w(rems(WIDEST_REMS))
                    .p_4()
                    .children(top)
                    .child(self.show_progress(live, cx))
                    .children(show_what_it_is_about(live, cx))
                    .children(self.show_questions(cx))
                    .children(ReviewNotes::show_check(&self.notes, cx))
                    .children(section(t!("overview.arranged").to_string(), arranged))
                    .children(section(code_title.to_string(), code))
                    .children(easy_to_miss)
                    .children(section(t!("overview.rest").to_string(), rest)),
            )
            .into_any_element()
    }

    /// A group with what to read first in it. One that is reviewed needs no more attention.
    fn show_group_to_read(
        &self,
        number: usize,
        group: &ListedGroup,
        live: &LiveChanges,
        cx: &Context<Self>,
    ) -> AnyElement {
        let row = show_group(number, group, self.position_of(number, cx), cx);
        if group.is_reviewed() {
            return row;
        }
        let paths = &live.groups[number].paths;
        let pictures = paths.iter().filter(|path| live.has_picture(path));
        let pictures: Vec<Thumbnail> = pictures
            .take(live.settings.pictures_on_overview)
            .map(|path| Thumbnail {
                review: cx.entity(),
                path: path.clone(),
            })
            .collect();
        let pictures = (!pictures.is_empty())
            .then(|| div().flex().flex_wrap().gap_2().pb_2().children(pictures));
        let content = div()
            .pl_6()
            .w_full()
            .children(show_outline(live, paths, cx))
            .children(pictures);
        div().w_full().child(row).child(content).into_any_element()
    }

    /// The same number as in the list. Null for a group without an order.
    fn position_of(&self, number: usize, cx: &App) -> Option<usize> {
        let panel = self.side_panel.read(cx);
        let position = panel.position_of(&self.live.listed, number);
        position.map(|(number, _)| number)
    }

    /// What agents want to know from the user. Null when there is nothing.
    fn show_questions(&self, cx: &Context<Self>) -> Option<Div> {
        let questions = self.comments.read(cx).questions().map(|comment| {
            let id = comment.id;
            let answer = comment.answer.clone().unwrap_or_default();
            let path = comment.about.path().unwrap_or_default();
            let file = path.rsplit('/').next().unwrap_or(path);
            Button::new(("question", id as usize))
                .ghost()
                .small()
                .w_full()
                .overflow_hidden()
                .accessibility_label(answer.clone())
                .child(
                    div()
                        .flex()
                        .w_full()
                        .gap_2()
                        .child(div().flex_1().min_w_0().truncate().child(answer))
                        .child(
                            div()
                                .flex_none()
                                .text_color(cx.theme().muted_foreground)
                                .child(file.to_owned()),
                        ),
                )
                .on_click(cx.listener(move |review, _, _, cx| review.show_comment(id, cx)))
        });
        let questions: Vec<Button> = questions.collect();
        let has_any = !questions.is_empty();
        has_any.then(|| show_section(t!("overview.questions").to_string(), cx).children(questions))
    }

    /// Null without code of a web app.
    fn show_way_to_pages(&self, cx: &Context<Self>) -> Option<Button> {
        let button = Button::new("see pages").outline().small();
        let button = button
            .label(t!("overview.see_pages").to_string())
            .on_click(cx.listener(|review, _, _, cx| review.show_web_pages(cx)));
        self.pages.read(cx).is_useful(cx).then_some(button)
    }

    /// To the files that another program can show, such as a scene. Null without any.
    fn show_way_to_looks(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let rendered = self.rendered.read(cx);
        let paths = self.live.changes.files().iter().map(|change| &change.path);
        let paths = paths.filter(|path| rendered.can_show(path, cx));
        let paths: Vec<String> = paths.cloned().collect();
        let button = Button::new("see looks").outline().small();
        let button = button.label(t!("overview.see_looks").to_string());
        match &*paths {
            [] => None,
            [only] => {
                let path = only.clone();
                let show =
                    cx.listener(move |review, _, _, cx| review.show_file_in_group(&path, cx));
                Some(button.on_click(show).into_any_element())
            }
            _ => {
                let review = cx.weak_entity();
                let menu = button
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, _, _| {
                        let menu = menu.scrollable(true);
                        paths.iter().fold(menu, |menu, path| {
                            let (review, chosen) = (review.clone(), path.clone());
                            let item = PopupMenuItem::new(path.clone());
                            menu.item(item.on_click(move |_, _, cx| {
                                // The review can be closed by now.
                                let _ = review.update(cx, |review, cx| {
                                    review.show_file_in_group(&chosen, cx);
                                });
                            }))
                        })
                    });
                Some(menu.into_any_element())
            }
        }
    }

    /// How much is reviewed, with the buttons to go on.
    fn show_progress(&self, live: &LiveChanges, cx: &Context<Self>) -> Div {
        let groups = || live.listed_groups.iter();
        let reviewed: usize = groups().map(ListedGroup::reviewed).sum();
        let count: usize = groups().map(ListedGroup::count).sum();
        let generated = groups().map(|group| group.files.len()).sum::<usize>() - count;
        let is_finished = count > 0 && reviewed == count;
        let is_all_done = self.is_all_reviewed(cx);
        // Only the next step stands out.
        let send = self.show_send(cx).filter(|_| is_all_done);
        let send = send.map(|send| send.primary());
        let since_comments = self
            .show_since_comments_choice(cx)
            .filter(|_| send.is_none());
        let since_comments = since_comments.map(|since| since.primary());
        let has_step = send.is_some() || since_comments.is_some();
        let variant = if has_step {
            ButtonVariant::Secondary
        } else {
            ButtonVariant::Primary
        };
        let start = Button::new("start-review")
            .with_variant(variant)
            .small()
            .label(if reviewed == 0 {
                t!("overview.start").to_string()
            } else {
                t!("overview.continue").to_string()
            })
            .on_click(cx.listener(|review, _, _, cx| review.continue_reviewing(cx)));
        let panel = self.side_panel.read(cx);
        let repository = panel.name_of(&live.listed);
        // In this review, or in one that is together with it.
        let has_more = panel.has_files_to_review();
        let next = self
            .show_next_in_stack(variant, cx)
            .filter(|_| reviewed == count);
        let next_review = is_all_done.then(|| {
            Button::new("next-review")
                .outline()
                .small()
                .label(t!("overview.next_review").to_string())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(LoadedEvent::NextReviewWanted)))
        });
        let mut progress = match repository {
            _ if is_all_done => t!("overview.finished"),
            Some(name) if is_finished => t!("overview.finished_one", name = name),
            repository => show_count_in(repository, reviewed, count).into(),
        }
        .to_string();
        let color = if is_all_done {
            cx.theme().success
        } else {
            cx.theme().muted_foreground
        };
        if generated > 0 && !is_finished {
            progress += &t!("overview.generated", count = generated);
        }
        let left = is_finished.then(|| self.show_what_is_left(cx)).flatten();
        let progress = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x_3()
            .gap_y_1()
            .children(send)
            .children(since_comments)
            .children(has_more.then_some(start))
            .children(self.show_way_to_pages(cx))
            .children(self.show_way_to_looks(cx))
            .child(div().text_color(color).child(progress))
            .children(next)
            .children(next_review)
            .children(show_choice_of_groups(live, cx))
            .children(self.show_ways_to_talk(live, cx));
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(progress)
            .children(left)
            .child(CommentsOnEverything(self.comments.clone()))
    }

    /// Null for the last one.
    fn show_next_in_stack(&self, variant: ButtonVariant, cx: &Context<Self>) -> Option<Button> {
        let name = self.next_in_stack.clone()?;
        let label = t!("overview.next_in_stack", name = name).to_string();
        let button = Button::new("next-in-stack").with_variant(variant).small();
        Some(
            button
                .label(label)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(LoadedEvent::BranchChosen(Some(name.clone()), None));
                })),
        )
    }

    /// In this review, and in those that are together with it.
    pub(super) fn is_all_reviewed(&self, cx: &App) -> bool {
        let groups = || self.live.listed_groups.iter();
        let has_files = groups().any(|group| group.count() > 0);
        let is_reviewed = groups().all(|group| group.reviewed() == group.count());
        has_files && is_reviewed && !self.side_panel.read(cx).has_files_to_review()
    }

    /// Null for the user's own work.
    fn show_whose_work(&self, cx: &Context<Self>) -> Option<Div> {
        let comments = self.comments.read(cx);
        let link = comments.pull_request()?.clone();
        let open = Button::new("others-pull-request")
            .link()
            .small()
            .label(t!("pull_request.open_in_browser").to_string())
            .on_click(move |_, _, cx| cx.open_url(&link));
        let text = if comments.has_tried_to_end_pull_request() {
            t!("pull_request.really_own")
        } else {
            t!("pull_request.own")
        };
        let end = Button::new("end-pull-request")
            .link()
            .small()
            .label(text.to_string())
            .on_click(cx.listener(|review, _, _, cx| {
                review.comments.update(cx, |comments, cx| {
                    comments.end_pull_request_review(cx);
                });
            }));
        let quiet = cx.theme().muted_foreground;
        let whose = t!("pull_request.of_someone_else").to_string();
        let row = div().flex().flex_wrap().items_center().gap_x_3();
        Some(
            row.child(div().text_color(quiet).child(whose))
                .child(open)
                .child(end),
        )
    }

    /// To read and write what is said about the changes as a whole.
    fn show_ways_to_talk(&self, live: &LiveChanges, cx: &Context<Self>) -> Vec<Button> {
        let repository = self.side_panel.read(cx).name_of(&live.listed);
        let discussions = self.comments.read(cx).discussions().len();
        let discussions = (discussions > 0).then(|| {
            Button::new("list-discussions")
                .link()
                .small()
                .label(t!("overview.discussions", count = discussions).to_string())
                .on_click(cx.listener(|review, _, window, cx| review.list_comments(window, cx)))
        });
        let comment = Button::new("comment-on-everything")
            .link()
            .small()
            .label(match &repository {
                Some(name) => t!("overview.comment_in", name = name).to_string(),
                None => t!("overview.comment").to_string(),
            })
            .on_click(cx.listener(|review, _, window, cx| {
                review.comment_on_everything(window, cx);
            }));
        let ask = self.show_ask_for_summary(live, cx);
        let groups = || live.listed_groups.iter();
        let is_finished = groups().all(|group| group.reviewed() == group.count());
        let can_tell = is_finished && groups().next().is_some() && self.is_live();
        let comments = self.comments.read(cx);
        let has_question = comments.counts().needs_user > 0;
        let can_tell = can_tell && !has_question && comments.pull_request().is_none();
        let tell = can_tell.then(|| {
            Button::new("tell-agent-finished")
                .link()
                .small()
                .label(match &repository {
                    Some(name) => t!("overview.tell_agent_of", name = name).to_string(),
                    None => t!("overview.tell_agent").to_string(),
                })
                .on_click(cx.listener(|review, _, window, cx| {
                    review.comments.update(cx, |comments, cx| {
                        let text = t!("overview.reviewed_everything").to_string();
                        comments.start_with_text(None, text, window, cx);
                    });
                }))
        });
        discussions
            .into_iter()
            .chain(tell)
            .chain([comment])
            .chain(ask)
            .collect()
    }

    /// The comments that still need something. Null when there are none.
    fn show_what_is_left(&self, cx: &Context<Self>) -> Option<Div> {
        let counts = self.comments.read(cx).counts();
        let left = [
            (
                counts.answered,
                t!("overview.answers", count = counts.answered),
            ),
            (
                counts.waiting,
                t!("overview.waiting", count = counts.waiting),
            ),
        ];
        let buttons = left
            .into_iter()
            .enumerate()
            .filter(|(_, (count, _))| *count > 0);
        let buttons: Vec<Button> = buttons
            .map(|(number, (_, text))| {
                Button::new(("comments-left", number))
                    .outline()
                    .small()
                    .label(text.to_string())
                    .on_click(cx.listener(|review, _, window, cx| {
                        review.list_comments(window, cx);
                    }))
            })
            .collect();
        (!buttons.is_empty()).then(|| div().flex().gap_2().children(buttons))
    }

    pub(super) fn list_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shows_files = Some(true);
        self.side_panel
            .update(cx, |panel, cx| panel.choose_comments(window, cx));
        cx.notify();
    }
}

fn show_group(
    number: usize,
    group: &ListedGroup,
    position: Option<usize>,
    cx: &Context<LoadedReview>,
) -> AnyElement {
    let quiet = cx.theme().muted_foreground;
    let mark = Mark::of_files(group.is_reviewed(), group.reviewed());
    // Beside the button of the group and not in it, because the names in the note are links.
    let note = group.note.as_ref().map(|note| {
        let id = format!("note on overview {number}");
        div()
            .w_full()
            .px_2()
            .pb_1()
            .line_height(relative(LINE_HEIGHT))
            .text_color(quiet)
            .child(show_linked_text(id.into(), note, cx))
    });
    let mark = show_reviewed_mark(("group reviewed", number), mark, cx).on_click(
        cx.listener(move |review, _, _, cx| review.toggle_group_reviewed(number, None, cx)),
    );
    let row = Button::new(("group", number))
        .ghost()
        .w_full()
        .h_auto()
        .py_1()
        .overflow_hidden()
        .accessibility_label(group.title.clone())
        .child(show_group_title(group, position, cx))
        .on_click(cx.listener(move |review, _, _, cx| review.show_group(number, cx)));
    let texts = div().flex_1().min_w_0().child(row).children(note);
    div()
        .flex()
        .w_full()
        .items_start()
        .child(div().pt_1().child(mark))
        .child(texts)
        .into_any_element()
}

/// Between the groups of the agent and those of Offleash. Null when an agent made none.
fn show_choice_of_groups(live: &LiveChanges, cx: &Context<LoadedReview>) -> Option<Button> {
    live.has_arranged_groups().then(|| {
        let text = if live.shows_own_groups {
            t!("overview.show_arranged")
        } else {
            t!("overview.show_own")
        };
        Button::new("toggle-own-groups")
            .link()
            .small()
            .label(text.to_string())
            .on_click(cx.listener(|review, _, _, cx| review.toggle_own_groups(cx)))
    })
}

/// `repository` is null when there is only one.
fn show_count_in(repository: Option<SharedString>, reviewed: usize, count: usize) -> String {
    match repository {
        Some(name) => t!(
            "overview.progress_in",
            reviewed = reviewed,
            count = count,
            name = name
        ),
        None => t!("overview.progress", reviewed = reviewed, count = count),
    }
    .to_string()
}

/// The number, name, folder and size of a group, on one line.
/// `position` is null for a group without an order.
fn show_group_title(
    group: &ListedGroup,
    position: Option<usize>,
    cx: &Context<LoadedReview>,
) -> Div {
    let quiet = cx.theme().muted_foreground;
    let title_color = if group.is_reviewed() {
        quiet
    } else {
        cx.theme().foreground
    };
    let small = |text: String| div().flex_none().text_color(quiet).child(text);
    let changed_again = group.has_changed_since().then(|| {
        div()
            .flex_none()
            .text_color(cx.theme().warning)
            .child(t!("panel.changed_since").to_string())
    });
    div()
        .flex()
        .w_full()
        .gap_2()
        .children(position.map(|number| small(number.to_string())))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(title_color)
                .child(group.title.clone()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(quiet)
                .child(group.folder.clone()),
        )
        .children(changed_again)
        .child(small(match group.count() {
            0 => t!("overview.generated_files", count = group.files.len()).to_string(),
            count => t!("overview.files", reviewed = group.reviewed(), count = count).to_string(),
        }))
        .children(show_counts(group.added(), group.removed(), cx.theme()))
}

fn show_easy_to_miss(change: &EasyToMiss, cx: &Context<LoadedReview>) -> impl IntoElement {
    let path = change.path.clone();
    let open = Button::new(SharedString::from(format!("easy to miss {path}")))
        .link()
        .small()
        .label(path.clone())
        .on_click(cx.listener(move |review, _, _, cx| review.show_file_in_group(&path, cx)));
    let lines = change.lines.iter().map(|line| {
        let color = if line.starts_with('+') {
            cx.theme().success
        } else {
            cx.theme().danger
        };
        div()
            .w_full()
            .truncate()
            .text_color(color)
            .child(line.clone())
    });
    let has_lines = !change.lines.is_empty();
    let no_lines = (!has_lines).then(|| {
        div()
            .text_color(cx.theme().muted_foreground)
            .child(t!("overview.no_lines").to_string())
    });
    let hidden = (change.hidden_lines > 0).then(|| {
        div()
            .text_color(cx.theme().muted_foreground)
            .child(match change.hidden_lines {
                1 => t!("overview.hidden_line").to_string(),
                count => t!("overview.hidden_lines", count = count).to_string(),
            })
    });
    div()
        .flex()
        .flex_col()
        .w_full()
        .pl_6()
        .pt_1()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(open)
                .children(no_lines),
        )
        .children(has_lines.then(|| {
            div()
                .flex()
                .flex_col()
                .w_full()
                .px_3()
                .py_2()
                .rounded(cx.theme().radius)
                .bg(cx.theme().muted)
                .font_family(cx.theme().mono_font_family.clone())
                .children(lines)
                .children(hidden)
        }))
}
