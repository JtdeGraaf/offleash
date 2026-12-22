//! The start page of a review.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div, relative, rems,
};
use offleash_core::groups::GroupKind;
use rust_i18n::t;

use crate::review::Review;
use crate::review::groups::SettingsChange;
use crate::review::live::LiveChanges;
use crate::side_panel::{LINE_HEIGHT, ListedGroup, show_counts};

/// Longer lines are hard to follow from the name to the counts.
const WIDEST_REMS: f32 = 60.;

impl Review {
    pub(super) fn show_start(&self, live: &LiveChanges, cx: &Context<Self>) -> AnyElement {
        let groups = || live.listed_groups.iter().enumerate();
        let of_kind = |is_wanted: fn(GroupKind) -> bool| {
            groups()
                .filter(move |(_, group)| is_wanted(group.kind))
                .map(|(number, group)| show_group(number, group, cx))
                .collect::<Vec<_>>()
        };
        let settings = groups()
            .find(|(_, group)| group.kind == GroupKind::Settings)
            .map(|(number, group)| {
                let files = live
                    .settings_changes
                    .iter()
                    .map(|change| show_settings_change(change, cx));
                show_section(t!("overview.settings").to_string(), cx)
                    .child(show_group(number, group, cx))
                    .children(files)
            });
        let code = of_kind(|kind| kind == GroupKind::Code);
        let rest = of_kind(|kind| !matches!(kind, GroupKind::Code | GroupKind::Settings));
        let section = |title: String, rows: Vec<AnyElement>| {
            (!rows.is_empty()).then(|| show_section(title, cx).children(rows))
        };

        let to_review = || {
            groups()
                .flat_map(|(_, group)| &group.files)
                .filter(|file| !file.is_generated)
        };
        let reviewed = to_review().filter(|file| file.is_reviewed()).count();
        let count = to_review().count();
        let start = Button::new("start-review")
            .primary()
            .small()
            .label(if reviewed == 0 {
                t!("overview.start").to_string()
            } else {
                t!("overview.continue").to_string()
            })
            .on_click(cx.listener(|review, _, _, cx| review.show_next_to_review(0, cx)));
        let progress = t!("overview.progress", reviewed = reviewed, count = count).to_string();
        let top = div()
            .flex()
            .items_center()
            .gap_3()
            .children((reviewed < count).then_some(start))
            .child(
                div()
                    .text_color(cx.theme().muted_foreground)
                    .child(progress),
            );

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
                    .child(top)
                    .children(settings)
                    .children(section(t!("overview.code").to_string(), code))
                    .children(section(t!("overview.rest").to_string(), rest)),
            )
            .into_any_element()
    }
}

fn show_section(title: String, cx: &Context<Review>) -> gpui_kit::Div {
    div().flex().flex_col().w_full().child(
        div()
            .pb_1()
            .mb_1()
            .border_b_1()
            .border_color(cx.theme().border)
            .text_color(cx.theme().muted_foreground)
            .child(title),
    )
}

fn show_group(number: usize, group: &ListedGroup, cx: &Context<Review>) -> AnyElement {
    let quiet = cx.theme().muted_foreground;
    let is_reviewed = group.is_reviewed();
    let title_color = if is_reviewed {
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
    let first_line = div()
        .flex()
        .w_full()
        .gap_2()
        .children(group.number.map(|number| small(number.to_string())))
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
        .child(small(
            t!(
                "overview.files",
                reviewed = group.reviewed(),
                count = group.files.len()
            )
            .to_string(),
        ))
        .child(show_counts(group.added(), group.removed(), cx.theme()));
    let uses = (!group.uses.is_empty()).then(|| {
        let uses: Vec<String> = group
            .uses
            .iter()
            .map(|(number, names)| t!("overview.use", names = names, number = number).to_string())
            .collect();
        let text = t!("overview.uses", uses = uses.join(" · ")).to_string();
        div().w_full().truncate().text_color(quiet).child(text)
    });
    let checkbox = Checkbox::new(("group reviewed", number))
        .small()
        .checked(is_reviewed)
        .accessibility_label(t!("review.reviewed").to_string())
        .on_change(cx.listener(move |review, _: &bool, _, cx| {
            review.toggle_group_reviewed(number, cx);
        }));
    let row = Button::new(("group", number))
        .ghost()
        .flex_1()
        .min_w_0()
        .h_auto()
        .py_1()
        .overflow_hidden()
        .accessibility_label(group.title.clone())
        .child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .line_height(relative(LINE_HEIGHT))
                .child(first_line)
                .children(uses),
        )
        .on_click(cx.listener(move |review, _, _, cx| review.show_group(number, cx)));
    div()
        .flex()
        .w_full()
        .items_center()
        .child(checkbox)
        .child(row)
        .into_any_element()
}

fn show_settings_change(change: &SettingsChange, cx: &Context<Review>) -> impl IntoElement {
    let path = change.path.clone();
    let open = Button::new(SharedString::from(format!("settings {path}")))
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
            .child(t!("overview.hidden_lines", count = change.hidden_lines).to_string())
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
