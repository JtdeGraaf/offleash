//! Setups that an agent filled in. Nothing of them is saved or runs until the user says so.

use std::path::Path;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{Context, Div, Entity, ParentElement as _, Styled as _, Window, div, rems};
use offleash_core::command_line::write_command;
use offleash_core::page_requests::PageRequests;
use offleash_core::settings::{DeployedApp, WebApp};
use offleash_core::web_apps::setup::{WrittenApp, check, with_own_values};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::following::Following;
use crate::menus::{menu_item, show_more};
use crate::web_pages::app_list::form::AppForm;
use crate::web_pages::app_list::{
    AfterSaving, Proposed, Test, TestEnded, ToSave, WebAppList, name_of, place_of,
};
use crate::web_pages::using::agents::TestEnd;

const LABEL_WIDTH_REMS: f32 = 13.;

pub(super) fn forget_proposal(data_folder: &Path, proposal: &WebApp) {
    // The user sees it again then, which does no harm.
    let _ = PageRequests::open(data_folder).and_then(|one| one.forget_proposal(proposal));
}

/// Everything that is saved after a yes, in full. A field shows only a part of a long line. `own` is what it replaces.
fn what_is_saved(proposal: &WebApp, own: Option<&WebApp>) -> Vec<(String, String)> {
    let rows = rows_of(proposal);
    let own_rows = own.map(rows_of).unwrap_or_default().into_iter();
    // Taking something away is a change too.
    let gone = own_rows.filter(|(name, _)| rows.iter().all(|(known, _)| known != name));
    let gone = gone.map(|(name, now)| {
        let text = t!("web_apps.proposed_nothing", now = now).to_string();
        (name, text)
    });
    let gone: Vec<_> = gone.collect();
    // Values that the user has stay.
    let gone = gone
        .into_iter()
        .filter(|(name, _)| *name != t!("web_apps.environment"));
    rows.iter().cloned().chain(gone).collect()
}

fn rows_of(app: &WebApp) -> Vec<(String, String)> {
    // Without `..`, so something new in a setup can't be left out here.
    let WebApp {
        repository: _,
        folder,
        install,
        install_when_changed,
        build,
        build_when_changed,
        built_folders,
        start,
        environment,
        address,
        pages,
        deployed:
            DeployedApp {
                before,
                now,
                before_name,
                now_name,
                commit_page,
            },
        // An agent can't choose it.
        browser: _,
    } = app;
    let rows = [
        (t!("web_apps.deployed_before"), before.clone()),
        (t!("web_apps.before_name"), before_name.clone()),
        (t!("web_apps.deployed_now"), now.clone()),
        (t!("web_apps.now_name"), now_name.clone()),
        (t!("web_apps.commit_page"), commit_page.clone()),
        (t!("web_apps.install"), write_command(install)),
        (t!("web_apps.install_when"), install_when_changed.join(", ")),
        (t!("web_apps.build"), write_command(build)),
        (t!("web_apps.build_when"), build_when_changed.join(", ")),
        (t!("web_apps.built_folders"), built_folders.join(", ")),
        (t!("web_apps.start"), write_command(start)),
        (t!("web_apps.address"), address.clone()),
        (t!("web_apps.folder"), folder.clone()),
        (t!("web_apps.pages"), pages.join(", ")),
    ];
    let rows = rows.map(|(name, text)| (name.to_string(), text));
    let values = environment.iter().map(|(name, value)| {
        let text = format!("{name}={value}");
        (t!("web_apps.environment").to_string(), text)
    });
    let all = rows.into_iter().chain(values);
    all.filter(|(_, text)| !text.is_empty()).collect()
}

impl WebAppList {
    /// An agent can have added something.
    pub fn read_again(&self, cx: &mut Context<Self>) {
        self.change_settings(|_| Ok(()), cx);
    }

    /// Shows the user how it goes, just as when they do it themselves.
    pub(in crate::web_pages) fn test_when_read(&mut self, folder: String, cx: &mut Context<Self>) {
        self.wants_test = Some(folder);
        self.read_again(cx);
    }

    pub(super) fn start_wanted_test(&mut self, cx: &mut Context<Self>) {
        let Some(folder) = self.wants_test.take() else {
            return;
        };
        let app = self.apps().find(|app| app.folder == folder).cloned();
        let Some(app) = app else {
            cx.emit(TestEnded);
            return;
        };
        let is_busy = matches!(self.tests.get(&place_of(&app)), Some(Test::Busy(..)));
        if !is_busy {
            self.test(app, cx);
        }
    }

    /// Null when nothing was tested. How it ended is null while it is busy.
    pub(in crate::web_pages) fn last_test(
        &self,
    ) -> Option<(Option<Entity<Following>>, Option<TestEnd>)> {
        Some(match self.tests.get(self.last_tested.as_ref()?)? {
            Test::Busy(_, following) => (Some(following.clone()), None),
            Test::Question(..) => (None, Some(TestEnd::NeedsYes)),
            Test::Works(problem) => (None, Some(TestEnd::Works(problem.clone()))),
            Test::Failed(reason, following) => {
                let failed = TestEnd::Failed(reason.to_string());
                (Some(following.clone()), Some(failed))
            }
        })
    }

    fn proposals(&self) -> &[Proposed] {
        self.read.as_ref().map_or(&[], |read| &read.proposals)
    }

    /// Null when the proposal is for a new app.
    fn own_app_of(&self, proposal: &WebApp) -> Option<&WebApp> {
        let mut proposals = self.proposals().iter();
        proposals.find(|one| one.app == *proposal)?.own.as_ref()
    }

    /// Exactly as the user sees it.
    fn save_proposal(&self, proposal: WebApp, after: AfterSaving, cx: &mut Context<Self>) {
        let own = self.own_app_of(&proposal);
        let app = with_own_values(proposal.clone(), own);
        let to_save = ToSave {
            replaced: own.map(place_of),
            proposal: Some(proposal),
            is_from_form: false,
            after,
        };
        self.save(move || check(&app).map(|()| app), to_save, cx);
    }

    fn edit_proposal(&mut self, proposal: WebApp, window: &mut Window, cx: &mut Context<Self>) {
        if !self.may_open_form(cx) {
            return;
        }
        let own = self.own_app_of(&proposal).cloned();
        let written = WrittenApp::from(&with_own_values(proposal.clone(), own.as_ref()));
        let form = AppForm::new(written, own.as_ref(), Some(proposal), window, cx);
        self.form = Some(form);
        cx.notify();
    }

    fn decline(&mut self, proposal: WebApp, cx: &mut Context<Self>) {
        if let Some(read) = &mut self.read {
            read.proposals.retain(|one| one.app != proposal);
        }
        let is_open = |form: &AppForm| form.proposal.as_ref() == Some(&proposal);
        if self.form.as_ref().is_some_and(is_open) {
            self.form = None;
        }
        let data_folder = self.data_folder.clone();
        run_in_background(cx, move || forget_proposal(&data_folder, &proposal)).detach();
        cx.notify();
    }

    pub(super) fn show_proposals(&self, cx: &Context<Self>) -> Vec<Div> {
        // One that the user changes is in the form.
        let form = self.form.as_ref();
        let edited = form.and_then(|form| form.proposal.as_ref());
        let shown = self.proposals().iter().enumerate();
        shown
            .filter(|(_, proposal)| Some(&proposal.app) != edited)
            .map(|(number, proposal)| self.show_proposal(number, proposal, cx))
            .collect()
    }

    fn show_proposal(&self, number: usize, proposed: &Proposed, cx: &Context<Self>) -> Div {
        let Proposed { app: proposal, own } = proposed;
        let theme = cx.theme();
        let quiet = theme.muted_foreground;
        let rows = what_is_saved(proposal, own.as_ref())
            .into_iter()
            .map(|(name, text)| {
                let name = div().w(rems(LABEL_WIDTH_REMS)).flex_none().child(name);
                let text = div().flex_1().min_w_0().whitespace_normal().child(text);
                let text = text.font_family(theme.mono_font_family.clone());
                div()
                    .flex()
                    .gap_3()
                    .child(name.text_color(quiet))
                    .child(text)
            });
        let changes = own.as_ref().map(|_| {
            let text = div().text_color(theme.warning).whitespace_normal();
            text.child(t!("web_apps.proposed_changes").to_string())
        });
        let (tested, declined) = (proposal.clone(), proposal.clone());
        let and_test = Button::new(("save and test proposal", number))
            .primary()
            .small()
            .label(t!("web_apps.save_and_test").to_string())
            .on_click(cx.listener(move |list, _, _, cx| {
                list.save_proposal(tested.clone(), AfterSaving::Test, cx);
            }));
        let decline = Button::new(("decline proposal", number))
            .ghost()
            .small()
            .label(t!("web_apps.decline_proposal").to_string())
            .on_click(cx.listener(move |list, _, _, cx| list.decline(declined.clone(), cx)));
        let (list, other) = (cx.entity(), proposal.clone());
        let more = show_more(("more for proposal", number)).dropdown_menu(move |menu, _, _| {
            let (saved, edited) = (other.clone(), other.clone());
            let only_save = menu_item(t!("web_apps.save"), &list, move |list, _, cx| {
                list.save_proposal(saved.clone(), AfterSaving::Nothing, cx);
            });
            let edit = menu_item(
                t!("web_apps.edit_proposal"),
                &list,
                move |list, window, cx| {
                    list.edit_proposal(edited.clone(), window, cx);
                },
            );
            menu.item(only_save).item(edit)
        });
        let title = t!("web_apps.proposed", name = name_of(proposal)).to_string();
        let ways_out = div().flex().gap_2().child(and_test).child(decline);
        let ways_out = ways_out.child(more);
        let hint = div().whitespace_normal().text_color(quiet);
        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.primary)
            .child(title)
            .child(hint.child(t!("web_apps.proposed_hint").to_string()))
            .children(changes)
            .children(rows)
            .child(ways_out)
    }
}
