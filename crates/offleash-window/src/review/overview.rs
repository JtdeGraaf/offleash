//! The start page of a review.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    Anchor, AnyElement, App, Context, Div, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    relative, rems,
};
use offleash_core::groups::GroupKind;
use rust_i18n::t;

use crate::comments::CommentsOnEverything;
use crate::grid::{line_color, show_grid};
use crate::menus::{menu_item, show_more};
use crate::notes::ReviewNotes;
use crate::review::groups::EasyToMiss;
use crate::review::linked_text::show_linked_text;
use crate::review::live::LiveChanges;
use crate::review::loaded::{LoadedEvent, LoadedReview};
use crate::review::outline::{outline_grid, show_outline};
use crate::review::previews::Thumbnail;
use crate::review::summary::show_what_it_is_about;
use crate::reviewed_mark::{Mark, show_reviewed_mark};
use crate::sections::{WIDEST_REMS, show_section};
use crate::side_panel::{LINE_HEIGHT, ListedGroup, show_counts};

impl LoadedReview {
    pub(super) fn show_start(&self, live: &LiveChanges, cx: &Context<Self>) -> AnyElement {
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
                .child(show_grid().children(of_kind(|kind| kind == GroupKind::Settings)))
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
            (!rows.is_empty()).then(|| {
                let grid = show_grid().children(rows);
                show_section(title, cx).child(grid)
            })
        };
        let section_of_code = |title: String, rows: Vec<AnyElement>, kind: GroupKind| {
            (!rows.is_empty()).then(|| {
                let heading =
                    lists_declarations(live, kind).then(|| outline_grid().show_heading(cx));
                let grid = show_grid().children(heading).children(rows);
                show_section(title, cx).child(grid)
            })
        };
        let arranged_title = t!("overview.arranged").to_string();
        let arranged = section_of_code(arranged_title, arranged, GroupKind::Arranged);
        let code = section_of_code(code_title.to_string(), code, GroupKind::Code);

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
                    .child(self.show_progress(live, cx))
                    .children(self.show_questions(cx))
                    .children(show_what_it_is_about(live, cx))
                    .children(ReviewNotes::show_check(&self.notes, cx))
                    .children(arranged)
                    .children(code)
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
        let pictures = (!pictures.is_empty()).then(|| {
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .pl_8()
                .py_2()
                .children(pictures)
        });
        let content = div()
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

    /// What this is, how much of it is reviewed, and the buttons to go on.
    fn show_progress(&self, live: &LiveChanges, cx: &Context<Self>) -> Div {
        let (progress, color) = self.text_of_progress(live, cx);
        let title = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_base()
            .font_weight(FontWeight::SEMIBOLD)
            .child(self.title(live, cx));
        let top = div().flex().items_center().gap_2().child(title);
        let steps = self.show_steps(live, cx);
        let steps = (!steps.is_empty()).then(|| {
            let row = div().flex().flex_wrap().items_center().gap_2().pt_3();
            row.children(steps)
        });
        div()
            .flex()
            .flex_col()
            .child(top.child(self.show_rest(live, cx)))
            .child(div().mt_1().text_color(color).child(progress))
            .children(steps)
            .child(CommentsOnEverything(self.comments.clone()))
    }

    /// The repository when there are more, because each has an overview of its own.
    fn title(&self, live: &LiveChanges, cx: &App) -> SharedString {
        let repository = self.side_panel.read(cx).name_of(&live.listed);
        let title = || self.pull_request_page.read(cx).title(cx);
        let branch = || live.source.branch.clone().map(SharedString::from);
        let title = repository.or_else(title).or_else(branch);
        // A commit that is checked out has no name.
        title.unwrap_or_else(|| t!("panel.overview").to_string().into())
    }

    fn text_of_progress(&self, live: &LiveChanges, cx: &App) -> (String, Hsla) {
        let groups = || live.listed_groups.iter();
        let reviewed: usize = groups().map(ListedGroup::reviewed).sum();
        let count: usize = groups().map(ListedGroup::count).sum();
        let generated = groups().map(|group| group.files.len()).sum::<usize>() - count;
        if count > 0 && reviewed == count {
            return (t!("overview.finished").to_string(), cx.theme().success);
        }
        let mut text = t!("overview.progress", reviewed = reviewed, count = count).to_string();
        if generated > 0 {
            text += &t!("overview.generated", count = generated);
        }
        (text, cx.theme().muted_foreground)
    }

    /// Only the first one stands out.
    fn show_steps(&self, live: &LiveChanges, cx: &Context<Self>) -> Vec<AnyElement> {
        let groups = || live.listed_groups.iter();
        let is_untouched = groups().all(|group| group.reviewed() == 0);
        let is_finished = groups().all(|group| group.reviewed() == group.count());
        let is_all_done = self.is_all_reviewed(cx);
        let send = self.show_send(cx).filter(|_| is_all_done);
        let since_comments = self.show_since_comments_choice(cx);
        let since_comments = since_comments.filter(|_| send.is_none());
        let has_more = self.side_panel.read(cx).has_files_to_review();
        let start = has_more.then(|| {
            let start = show_start_button(is_untouched);
            start.on_click(cx.listener(|review, _, _, cx| review.continue_reviewing(cx)))
        });
        let next = self.show_next_in_stack(cx).filter(|_| is_finished);
        let next_review = is_all_done.then(|| {
            Button::new("next-review")
                .small()
                .label(t!("overview.next_review").to_string())
                .tooltip(t!("overview.next_review_key").to_string())
                .on_click(cx.listener(|_, _, _, cx| cx.emit(LoadedEvent::NextReviewWanted)))
        });
        // Before it leads to another review.
        let answers = self.show_answers(cx).filter(|_| is_finished);
        let steps = [send, since_comments, start, answers, next, next_review];
        let steps = steps.into_iter().flatten().enumerate();
        let steps = steps.map(|(place, step)| {
            let step = if place == 0 {
                step.primary()
            } else {
                step.outline()
            };
            step.into_any_element()
        });
        let waiting = self.show_waiting(cx).filter(|_| is_finished);
        let tell = self.show_way_to_tell_agent(live, cx);
        let programs = Some(&self.desktop_programs).filter(|programs| programs.read(cx).has_any());
        let programs = programs.cloned();
        steps
            .chain(waiting.map(IntoElement::into_any_element))
            .chain(tell.map(IntoElement::into_any_element))
            .chain(
                self.show_way_to_pages(cx)
                    .map(IntoElement::into_any_element),
            )
            .chain(self.show_way_to_looks(cx))
            .chain(programs.map(IntoElement::into_any_element))
            .collect()
    }

    /// Null for the last one.
    fn show_next_in_stack(&self, cx: &Context<Self>) -> Option<Button> {
        let name = self.next_in_stack.clone()?;
        let label = t!("overview.next_in_stack", name = name).to_string();
        let button = Button::new("next-in-stack").small();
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

    /// What is not needed for every review.
    fn show_rest(&self, live: &LiveChanges, cx: &Context<Self>) -> impl IntoElement + use<> {
        let review = cx.entity();
        let can_ask = self.text_to_ask_for_summary(live, cx);
        let groups = live.has_arranged_groups().then(|| {
            if live.shows_own_groups {
                t!("overview.show_arranged")
            } else {
                t!("overview.show_own")
            }
        });
        let more = show_more("more for review");
        more.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let comment = menu_item(t!("overview.comment"), &review, |review, window, cx| {
                review.comment_on_everything(window, cx);
            });
            let ask = can_ask.as_ref().map(|text| {
                menu_item(text, &review, |review, _, cx| {
                    review.ask_for_summary(cx);
                })
            });
            let groups = groups
                .as_ref()
                .map(|text| menu_item(text, &review, |review, _, cx| review.toggle_own_groups(cx)));
            let rest = ask.into_iter().chain(groups);
            rest.fold(menu.item(comment), |menu, item| menu.item(item))
        })
    }

    /// Null while something is left, or when no agent works on it.
    fn show_way_to_tell_agent(&self, live: &LiveChanges, cx: &Context<Self>) -> Option<Button> {
        let groups = || live.listed_groups.iter();
        let is_finished = groups().all(|group| group.reviewed() == group.count());
        let can_tell = is_finished && groups().next().is_some() && self.is_live();
        let comments = self.comments.read(cx);
        let has_question = comments.counts().needs_user > 0;
        let can_tell = can_tell && !has_question && comments.pull_request().is_none();
        can_tell.then(|| {
            Button::new("tell-agent-finished")
                .outline()
                .small()
                .label(t!("overview.tell_agent").to_string())
                .on_click(cx.listener(|review, _, window, cx| {
                    review.comments.update(cx, |comments, cx| {
                        let text = t!("overview.reviewed_everything").to_string();
                        comments.start_with_text(None, text, window, cx);
                    });
                }))
        })
    }

    /// Null without answers to read.
    fn show_answers(&self, cx: &Context<Self>) -> Option<Button> {
        let count = self.comments.read(cx).counts().answered;
        let text = t!("overview.answers", count = count).to_string();
        (count > 0).then(|| show_way_to_comments("answers", text, cx))
    }

    /// Null when no comment is with an agent.
    fn show_waiting(&self, cx: &Context<Self>) -> Option<Button> {
        let count = self.comments.read(cx).counts().waiting;
        let text = t!("overview.waiting", count = count).to_string();
        (count > 0).then(|| show_way_to_comments("comments with agent", text, cx).outline())
    }

    pub(super) fn list_comments(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shows_files = Some(true);
        self.side_panel
            .update(cx, |panel, cx| panel.choose_comments(window, cx));
        cx.notify();
    }
}

fn show_way_to_comments(id: &'static str, text: String, cx: &Context<LoadedReview>) -> Button {
    Button::new(id)
        .small()
        .label(text)
        .on_click(cx.listener(|review, _, window, cx| {
            review.list_comments(window, cx);
        }))
}

pub(super) fn show_start_button(is_first: bool) -> Button {
    let label = if is_first {
        t!("overview.start")
    } else {
        t!("overview.continue")
    };
    Button::new("start-review").small().label(label.to_string())
}

/// Whether a group of this kind shows what changed in its files.
fn lists_declarations(live: &LiveChanges, kind: GroupKind) -> bool {
    let groups = live.listed_groups.iter().zip(&live.groups);
    let mut shown = groups.filter(|(listed, _)| listed.kind == kind && !listed.is_reviewed());
    shown.any(|(_, group)| {
        let mut declarations = group.paths.iter().filter_map(|path| live.outline.get(path));
        declarations.any(|found| !found.is_empty())
    })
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
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(line_color(cx))
        .child(div().pt_1().ml(rems(-0.2)).child(mark))
        .child(texts)
        .into_any_element()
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
        .children((group.count() == 0).then(|| {
            let text = t!("overview.generated_files", count = group.files.len());
            small(text.to_string())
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
