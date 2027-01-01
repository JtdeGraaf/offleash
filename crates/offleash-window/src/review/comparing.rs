//! Chooses which branch to review, and which one to compare it with.

use gpui_kit::component::searchable_list::{SearchableListItem, SearchableVec};
use gpui_kit::component::select::{Select, SelectEvent, SelectGroup, SelectState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div,
    rems,
};
use offleash_core::branches::{BranchPlace, Branches, find_branch};
use offleash_core::look::LookError;
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;
use rust_i18n::t;

use crate::background::run_in_background;
use crate::branch_name::show_branch_name;
use crate::error_text::ErrorText as _;
use crate::review::{Opened, Review, ShownPlace};

/// Of the longest name that is shown whole.
const PICKER_WIDTH_REMS: f32 = 20.;
/// Of a letter on average, and of the arrow beside the name with room for a short name of wide letters, such as main.
const LETTER_REMS: f32 = 0.5;
const ARROW_REMS: f32 = 2.75;
const LIST_WIDTH_REMS: f32 = 26.;

type BranchList = SearchableVec<SelectGroup<BranchName>>;

/// A branch to choose. Leaves out the middle of its name when there is no room for all of it.
#[derive(Clone)]
struct BranchName(SharedString);

impl SearchableListItem for BranchName {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.0.clone()
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(show_branch_name(&self.0).into_any_element())
    }

    fn value(&self) -> &SharedString {
        &self.0
    }
}

pub(super) struct Pickers {
    branch: Entity<SelectState<BranchList>>,
    base: Entity<SelectState<BranchList>>,
}

/// Which of the two lists.
enum Picked {
    /// With the name of the worktree, when it is on no branch.
    Branch(Option<SharedString>),
    Base,
}

/// Another branch to review, or another one to compare with.
pub struct ComparisonChosen(pub Opened);

impl Review {
    pub(super) fn read_branches(&self, cx: &Context<Self>) {
        let settings = SettingsFile::in_folder(&self.data_folder);
        let (folder, version) = (self.about.folder.clone(), self.about.version.clone());
        let own = self.about.branch.clone();
        cx.spawn(async move |review, cx| {
            let branches = run_in_background(cx, move || {
                let settings = settings.read()?;
                let own = own.as_deref();
                Ok::<_, LookError>(Branches::read(&folder, &version, own, &settings)?)
            })
            .await;
            let _ = review.update(cx, |review, cx| {
                match branches {
                    Ok(branches) => review.branches = Some(branches),
                    Err(error) => {
                        let text = t!("review.branches_not_read", reason = error.text());
                        review.notice = Some(text.to_string().into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The lists need a window, which there isn't yet when the review opens.
    pub(super) fn make_pickers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(branches) = self.branches.take() else {
            return;
        };
        let names = |names: &[String]| -> Vec<SharedString> {
            names.iter().map(SharedString::from).collect()
        };
        let group = |title: String, names: Vec<SharedString>| {
            let names: Vec<BranchName> = names.into_iter().map(BranchName).collect();
            (!names.is_empty()).then(|| SelectGroup::new(title).items(names))
        };
        // The highest comes first.
        self.next_in_stack = branches.above.last().cloned();
        if let Some(loaded) = self.loaded() {
            let next = self.next_in_stack.clone();
            loaded.update(cx, |loaded, _| loaded.next_in_stack = next);
        }
        let others = names(&branches.others);
        let below = names(&branches.below);
        let mut stack = names(&branches.above);
        stack.extend(self.about.branch.iter().map(SharedString::from));
        let name = self.about.name.clone();
        let is_known = |known: &[SharedString]| known.contains(&name);
        // Such as the folder of a pull request, which is not a branch to go to.
        let is_own = self.about.branch.is_none()
            && !is_known(&stack)
            && !is_known(&below)
            && !is_known(&others);
        let own = is_own.then(|| name.clone());
        stack.extend(own.clone());
        stack.extend(below.iter().cloned());
        let in_stack = t!("review.stack").to_string();
        let other = t!("review.other_branches").to_string();

        let mut bases = below;
        let base = SharedString::from(&self.about.base);
        if !bases.contains(&base) && !others.contains(&base) {
            // Such as a commit another program asked for.
            bases.insert(0, base);
        }
        let to_review = [
            group(in_stack.clone(), stack),
            group(other.clone(), others.clone()),
        ];
        let to_compare = [group(in_stack, bases), group(other, others)];
        self.pickers = Some(Pickers {
            branch: self.make_picker(to_review, Picked::Branch(own), window, cx),
            base: self.make_picker(to_compare, Picked::Base, window, cx),
        });
    }

    fn make_picker(
        &self,
        groups: [Option<SelectGroup<BranchName>>; 2],
        picked: Picked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<BranchList>> {
        let groups: Vec<_> = groups.into_iter().flatten().collect();
        let list = SearchableVec::new(groups);
        let picker = cx.new(|cx| SelectState::new(list, None, window, cx).searchable(true));
        self.show_picked(&picker, &picked, window, cx);
        cx.subscribe_in(
            &picker,
            window,
            move |review, picker, event: &SelectEvent<BranchList>, window, cx| {
                let SelectEvent::Confirm(Some(name)) = event else {
                    return;
                };
                if review.is_writing(cx) {
                    review.show_picked(picker, &picked, window, cx);
                    review.ask_to_save(cx);
                    return;
                }
                match &picked {
                    Picked::Branch(Some(own)) if own == name => {}
                    Picked::Branch(_) => review.choose_branch(Some(name.to_string()), None, cx),
                    Picked::Base => review.choose_base(name, cx),
                }
            },
        )
        .detach();
        picker
    }

    fn show_picked(
        &self,
        picker: &Entity<SelectState<BranchList>>,
        picked: &Picked,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let branch = || self.about.branch.as_ref().map(SharedString::from);
        let shown = match picked {
            Picked::Branch(own) => own.clone().or_else(branch),
            Picked::Base => Some(SharedString::from(&self.about.base)),
        };
        if let Some(name) = shown {
            picker.update(cx, |picker, cx| {
                picker.set_selected_value(&name, window, cx);
            });
        }
    }

    fn choose_base(&self, base: &SharedString, cx: &mut Context<Self>) {
        if self.about.base != base.as_ref() {
            cx.emit(ComparisonChosen(Opened {
                base: base.to_string(),
                place: None,
                ..self.about.clone()
            }));
        }
    }

    /// Without a name it is the code in the worktree itself.
    pub(super) fn choose_branch(
        &mut self,
        name: Option<String>,
        place: Option<ShownPlace>,
        cx: &mut Context<Self>,
    ) {
        // One in git is read again, because it doesn't show new commits by itself.
        if name.is_some() && name == self.about.branch && self.about.version == Version::Worktree {
            return;
        }
        let settings = SettingsFile::in_folder(&self.data_folder);
        let folder = self.about.folder.clone();
        let opened = self.about.clone();
        self.choosing = Some(cx.spawn(async move |review, cx| {
            let found = run_in_background(cx, move || {
                let settings = settings.read()?;
                let place = find_branch(&folder, name.as_deref(), &settings)?;
                Ok::<_, LookError>((place, name))
            })
            .await;
            let _ = review.update(cx, |review, cx| match found {
                Ok((BranchPlace::Worktree(worktree), _)) => {
                    cx.emit(ComparisonChosen(Opened {
                        place,
                        ..Opened::from(&worktree)
                    }));
                }
                Ok((BranchPlace::Git { version, base }, name)) => {
                    cx.emit(ComparisonChosen(Opened {
                        name: name.clone().unwrap_or_default().into(),
                        branch: name,
                        version,
                        base,
                        place,
                        ..opened
                    }));
                }
                Err(error) => {
                    review.notice = Some(error.text().into());
                    // The lists would keep the name that was chosen, and a branch that is gone.
                    review.read_branches(cx);
                    cx.notify();
                }
            });
        }));
    }

    pub(super) fn show_comparison(&self, has_room: bool, cx: &Context<Self>) -> impl IntoElement {
        let quiet = cx.theme().muted_foreground;
        let bar = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_1()
            // Without enough room the branches need it more. The tab has the repository too.
            .children(has_room.then(|| {
                div()
                    .flex_none()
                    .text_color(quiet)
                    .child(format!("{} /", self.about.repository))
            }));
        let compared_with = t!("review.compared_with").to_string();
        let hint = compared_with.clone();
        let arrow = div()
            .id("compared-with")
            .flex_none()
            .text_color(quiet)
            .tooltip(move |window, cx| Tooltip::new(hint.clone()).build(window, cx))
            .child("←");
        let Some(pickers) = &self.pickers else {
            return bar
                .child(div().truncate().child(self.about.name.clone()))
                .child(arrow)
                .child(div().truncate().child(self.about.base.clone()));
        };
        let picker = |state: &Entity<SelectState<BranchList>>, name: &str, label: String| {
            let width = name.chars().count() as f32 * LETTER_REMS + ARROW_REMS;
            let select = Select::new(state)
                .small()
                .appearance(false)
                .menu_width(rems(LIST_WIDTH_REMS))
                .placeholder(self.about.name.clone())
                .search_placeholder(t!("review.search_branches").to_string())
                .accessibility_label(label);
            div()
                .w(rems(width.min(PICKER_WIDTH_REMS)))
                .min_w_0()
                .child(select)
        };
        let branch = t!("review.branch").to_string();
        bar.child(picker(&pickers.branch, &self.about.name, branch))
            .child(arrow)
            .child(picker(&pickers.base, &self.about.base, compared_with))
    }
}
