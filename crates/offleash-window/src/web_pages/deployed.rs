//! Versions that run somewhere already: what they are called, which commit they run, and the way to run the code instead.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    App, Context, Div, Entity, ParentElement as _, SharedString, Styled as _, Task, Window, div,
    rems,
};
use offleash_core::comments::Side;
use offleash_core::look::Source;
use offleash_core::running::progress::Sides;
use offleash_core::settings::WebApp;
use offleash_core::web_apps::deployed::{DeployedCommit, find_deployed_commit};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::web_pages::WebPages;
use crate::web_pages::live_page::ShownPage;
use crate::web_pages::pictures::{PageWork, Shown};
use crate::web_pages::using::{OpenPages, UsedPages};

const SIDES: [Side; 2] = [Side::Old, Side::New];
/// As high as its button, so both pages start at the same height.
const STATE_HEIGHT_REMS: f32 = 1.5;

/// In short, for above a picture.
pub(super) fn title_of(app: &WebApp, side: Side) -> String {
    let side_name = match side {
        Side::Old => t!("preview.before"),
        Side::New => t!("preview.now"),
    };
    match (app.deployed_name(side), app.deployed_at(side)) {
        (Some(name), _) => format!("{side_name} · {name}"),
        (None, Some(_)) => t!("pages.deployed_title", side = side_name).to_string(),
        (None, None) => side_name.into_owned(),
    }
}

/// In a sentence.
fn name_in_text(app: &WebApp, side: Side) -> String {
    let name = app.deployed_name(side).map(ToOwned::to_owned);
    name.unwrap_or_else(|| t!("pages.the_deployed_version").into_owned())
}

/// With its address.
pub(super) fn whole_title_of(app: &WebApp, side: Side) -> String {
    let title = title_of(app, side);
    match app.deployed_at(side) {
        Some(address) => format!("{title}, {address}"),
        None => title,
    }
}

fn is_as_expected(commit: &DeployedCommit) -> bool {
    matches!(
        commit,
        DeployedCommit::Known {
            newer: 0,
            missing: 0,
            ..
        }
    )
}

fn count_commits(count: usize) -> String {
    match count {
        1 => t!("pages.one_commit").to_string(),
        count => t!("pages.commits", count = count).to_string(),
    }
}

/// How far it is from the version that Offleash would run itself.
fn tell_commit(commit: &DeployedCommit, side: Side) -> String {
    let expected = match side {
        Side::Old => t!("pages.branch_start"),
        Side::New => t!("pages.last_commit"),
    };
    let short = |commit: &str| commit.chars().take(7).collect::<String>();
    match commit {
        DeployedCommit::Unknown => t!("pages.commit_unknown"),
        DeployedCommit::NotHere(commit) => t!("pages.commit_not_here", commit = short(commit)),
        DeployedCommit::Known { newer, missing, .. } => match (newer, missing) {
            (0, 0) => t!("pages.commit_same", expected = expected),
            (newer, 0) => {
                let newer = count_commits(*newer);
                t!("pages.commit_newer", newer = newer, expected = expected)
            }
            (0, missing) => {
                let missing = count_commits(*missing);
                t!("pages.commit_older", missing = missing, expected = expected)
            }
            (newer, missing) => t!(
                "pages.commit_apart",
                newer = count_commits(*newer),
                missing = count_commits(*missing),
                expected = expected
            ),
        },
    }
    .to_string()
}

fn show_commit(commit: &DeployedCommit, side: Side, cx: &App) -> Div {
    let is_quiet = is_as_expected(commit) || *commit == DeployedCommit::Unknown;
    let color = if is_quiet {
        cx.theme().muted_foreground
    } else {
        cx.theme().warning
    };
    div().text_color(color).child(tell_commit(commit, side))
}

/// Asks the app itself, as the user who is signed in there. Null for a version that Offleash started.
pub(super) fn read_commit(
    page: &Entity<ShownPage>,
    app: &WebApp,
    side: Side,
    source: &Source,
    cx: &App,
) -> Option<Task<DeployedCommit>> {
    app.deployed_at(side)?;
    let commit_page = &app.deployed.commit_page;
    if commit_page.is_empty() {
        return Some(Task::ready(DeployedCommit::Unknown));
    }
    let address = app.address_of(side, commit_page);
    let (reader, source) = (page.read(cx).reader.clone(), source.clone());
    Some(run_in_background(cx, move || {
        let said = reader.read(&address);
        let found = said.map(|said| find_deployed_commit(source.compared(), side, &said));
        // The page is worth seeing without it.
        found.and_then(Result::ok).unwrap_or_default()
    }))
}

/// The app with the versions started by Offleash that the user wants to see exactly.
pub(super) fn with_chosen_code(app: &WebApp, runs_code: &Sides<bool>) -> WebApp {
    let chosen = [(Side::Old, runs_code.before), (Side::New, runs_code.now)];
    let chosen = chosen.into_iter().filter(|(_, runs_code)| *runs_code);
    // The setup can have lost its commands in the meantime.
    let chosen = chosen.filter(|_| app.can_run_code());
    chosen.fold(app.clone(), |app, (side, _)| app.with_code_of(side))
}

impl WebPages {
    /// As it runs in this review. Null without an app.
    pub(super) fn chosen_app(&self) -> Option<WebApp> {
        let app = self.app.as_ref()?;
        Some(with_chosen_code(app, &self.runs_code))
    }

    /// Runs the exact version from the code, or goes back to the deployed one.
    fn choose_code(
        &mut self,
        side: Side,
        runs_code: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match side {
            Side::Old => self.runs_code.before = runs_code,
            Side::New => self.runs_code.now = runs_code,
        }
        if let Some(UsedPages::Open(open)) = &self.used {
            return self.use_page(open.page().to_owned(), window, cx);
        }
        match self.shown {
            Shown::Nothing => {}
            Shown::Question(_) => self.shown = Shown::Nothing,
            Shown::Pages { .. } | Shown::Problem(_) => self.work_on_pages(PageWork::Pictures, cx),
        }
        cx.notify();
    }

    /// Null when the setup has only one way to show this version.
    fn show_way_to_code(&self, side: Side, cx: &Context<Self>) -> Option<Button> {
        let saved = self.app.as_ref()?;
        saved.deployed_at(side).filter(|_| saved.can_run_code())?;
        let runs_code = match side {
            Side::Old => self.runs_code.before,
            Side::New => self.runs_code.now,
        };
        let text = if runs_code {
            t!("pages.use_deployed", version = name_in_text(saved, side))
        } else {
            t!("pages.run_code")
        };
        let button = Button::new(SharedString::from(format!("run code {side:?}")));
        let button = button.link().xsmall().label(text.to_string());
        Some(button.on_click(cx.listener(move |pages, _, window, cx| {
            pages.choose_code(side, !runs_code, window, cx);
        })))
    }

    /// One line for each version that runs somewhere already, above the list of pages.
    pub(super) fn show_deployed(&self, app: &WebApp, cx: &Context<Self>) -> Vec<Div> {
        let Some(saved) = &self.app else {
            return Vec::new();
        };
        let deployed = SIDES
            .iter()
            .filter(|side| saved.deployed_at(**side).is_some());
        let rows = deployed.map(|side| {
            let side = *side;
            let row = div().flex().flex_wrap().items_center().gap_x_3().gap_y_1();
            let row = row.child(whole_title_of(app, side));
            if app.deployed_at(side).is_none() {
                let from_code = div().text_color(cx.theme().muted_foreground);
                let from_code = from_code.child(t!("pages.from_your_code").to_string());
                return row
                    .child(from_code)
                    .children(self.show_way_to_code(side, cx));
            }
            let commit = match &self.shown {
                Shown::Pages { commits, .. } => match side {
                    Side::Old => commits.before.as_ref(),
                    Side::New => commits.now.as_ref(),
                },
                Shown::Nothing | Shown::Question(_) | Shown::Problem(_) => None,
            };
            let sign_in = Button::new(SharedString::from(format!("sign in to {side:?}")));
            let sign_in = sign_in
                .link()
                .xsmall()
                .label(t!("pages.sign_in").to_string());
            let sign_in = sign_in.on_click(cx.listener(move |pages, _, _, cx| {
                pages.work_on_pages(PageWork::SignIn(side), cx);
            }));
            row.children(commit.map(|commit| show_commit(commit, side, cx)))
                .children(self.show_way_to_code(side, cx))
                .child(sign_in)
        });
        rows.collect()
    }

    /// Below the title of a page that the user uses. Null when no version of the setup is deployed.
    pub(super) fn show_deployed_state(
        &self,
        open: &OpenPages,
        side: Side,
        cx: &Context<Self>,
    ) -> Option<Div> {
        self.app.as_ref().filter(|app| app.has_deployed())?;
        let commit = open.commit_of(side).map(|commit| {
            let commit = show_commit(commit, side, cx);
            commit.min_w_0().truncate()
        });
        let state = div().flex().flex_none().items_center().gap_2();
        let state = state.h(rems(STATE_HEIGHT_REMS)).children(commit);
        Some(state.children(self.show_way_to_code(side, cx)))
    }

    /// After a page was loaded, because someone can have deployed another version in the meantime.
    pub(super) fn look_up_commit(&self, page: &Entity<ShownPage>, cx: &mut Context<Self>) {
        let Some(UsedPages::Open(open)) = &self.used else {
            return;
        };
        let Some(side) = open.side_of(page) else {
            return;
        };
        let Some(reading) = read_commit(page, &open.app, side, &self.source, cx) else {
            return;
        };
        let page = page.clone();
        cx.spawn(async move |pages, cx| {
            let commit = reading.await;
            // The user can have closed the page by now, or opened it again.
            let _ = pages.update(cx, |pages, cx| {
                if let Some(UsedPages::Open(open)) = &mut pages.used
                    && open.side_of(&page) == Some(side)
                {
                    match side {
                        Side::Old => open.commits.before = Some(commit),
                        Side::New => open.commits.now = Some(commit),
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Null unless what the user does in one version counts in a deployed one too.
    pub(super) fn warn_about_same(&self, open: &OpenPages, cx: &App) -> Option<Div> {
        let counts_there = open.does_same && open.shows_both() && open.app.has_deployed();
        counts_there.then(|| {
            let deployed = SIDES
                .iter()
                .filter(|side| open.app.deployed_at(**side).is_some());
            let mut names: Vec<_> = deployed
                .map(|side| name_in_text(&open.app, *side))
                .collect();
            names.dedup();
            let names = names.join(t!("pages.and").as_ref());
            let warning = div().whitespace_normal().text_color(cx.theme().warning);
            warning.child(t!("pages.same_in_deployed", versions = names).to_string())
        })
    }

    /// Null unless an agent wants to click or type in a version that is deployed.
    pub(super) fn ask_for_agent(&self, cx: &Context<Self>) -> Option<Div> {
        let wanted = &self.agents.wants_to_use;
        if wanted.is_empty() {
            return None;
        }
        let app = self.app.as_ref()?;
        let wanted = wanted.iter().map(|address| {
            let mut sides = SIDES.into_iter();
            let side = sides.find(|side| app.deployed_at(*side) == Some(address));
            let name = side.and_then(|side| app.deployed_name(side));
            name.map_or_else(|| address.clone(), |name| format!("{name} ({address})"))
        });
        let wanted = wanted.collect::<Vec<_>>().join(t!("pages.and").as_ref());
        let text = t!("pages.agent_wants_to_use", versions = wanted);
        let yes = Button::new("let agent use deployed").outline().small();
        let yes = yes
            .label(t!("pages.let_agent_use").to_string())
            .on_click(cx.listener(|pages, _, _, cx| pages.answer_agent(true, cx)));
        let no = Button::new("keep agent from deployed").ghost().small();
        let no = no
            .label(t!("rendering.no").to_string())
            .on_click(cx.listener(|pages, _, _, cx| pages.answer_agent(false, cx)));
        let question = div().flex().flex_col().flex_none().gap_2().p_3();
        let question = question.border_1().border_color(cx.theme().border);
        let question = question.rounded(cx.theme().radius);
        let question = question.child(div().whitespace_normal().child(text.to_string()));
        Some(question.child(div().flex().gap_2().child(yes).child(no)))
    }

    fn answer_agent(&mut self, is_yes: bool, cx: &mut Context<Self>) {
        let wanted = std::mem::take(&mut self.agents.wants_to_use);
        if is_yes {
            self.agents.may_use.extend(wanted);
        }
        cx.notify();
    }

    /// Asks the user when an agent may not click and type there yet. True when it may.
    pub(super) fn may_agent_use(&mut self, sides: &[Side], cx: &mut Context<Self>) -> bool {
        let Some(UsedPages::Open(open)) = &self.used else {
            return true;
        };
        let deployed = sides.iter().filter_map(|side| open.app.deployed_at(*side));
        let known = &self.agents.may_use;
        let asked = deployed.filter(|address| known.iter().all(|one| one != address));
        let mut asked: Vec<String> = asked.map(ToOwned::to_owned).collect();
        asked.dedup();
        let may_use = asked.is_empty();
        if !may_use {
            self.agents.wants_to_use = asked;
            cx.notify();
        }
        may_use
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deployed_version_is_called_what_the_user_calls_it() {
        let app = |name: &str| -> WebApp {
            serde_json::from_value(serde_json::json!({
                "repository": "C:/shop", "folder": "", "install": [], "installWhenChanged": [], "start": [],
                "environment": {}, "address": "", "pages": ["/"],
                "deployed": { "before": "https://test.shop", "beforeName": name },
            }))
            .unwrap()
        };
        let (named, unnamed) = (app("Test"), app(""));
        assert_eq!(title_of(&named, Side::Old), "Before · Test");
        assert_eq!(
            whole_title_of(&named, Side::Old),
            "Before · Test, https://test.shop"
        );
        assert_eq!(title_of(&unnamed, Side::Old), "Before · Deployed version");
        assert_eq!(title_of(&named, Side::New), "Now");
        assert_eq!(name_in_text(&named, Side::Old), "Test");
        assert_eq!(name_in_text(&unnamed, Side::Old), "the deployed version");
    }

    #[test]
    fn a_deployed_version_tells_how_far_it_is() {
        let known = |newer, missing| DeployedCommit::Known {
            commit: "0123456789".to_owned(),
            newer,
            missing,
        };
        let told = [
            (DeployedCommit::Unknown, "Its version is not known"),
            (
                DeployedCommit::NotHere("0123456789".to_owned()),
                "Runs commit 0123456, which is not in this repository yet",
            ),
            (known(0, 0), "The same as where your branch started"),
            (
                known(12, 0),
                "12 commits newer than where your branch started",
            ),
            (known(0, 1), "1 commit older than where your branch started"),
            (
                known(2, 1),
                "2 commits newer than where your branch started, but misses 1 commit",
            ),
        ];
        for (commit, text) in told {
            assert_eq!(tell_commit(&commit, Side::Old), text);
        }
        let now = tell_commit(&known(0, 3), Side::New);
        assert_eq!(now, "3 commits older than your last commit");
    }
}
