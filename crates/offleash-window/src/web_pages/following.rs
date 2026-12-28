//! Shows how far a web app is, while the user waits for it.

use std::time::Duration;

use gpui_kit::component::button::Button;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::{
    App, Context, Div, IntoElement, ParentElement as _, Render, Styled as _, Task, Window, div,
};
use offleash_core::running::progress::{Step, Working};
use offleash_core::settings::WebApp;
use offleash_core::web_apps::{Followed, Sides, look_at};
use rust_i18n::t;

use crate::background::run_in_background;

const TIME_BETWEEN_LOOKS: Duration = Duration::from_millis(300);

/// Of both versions, or of only the one that is worked on.
pub(super) struct Following {
    app: WebApp,
    working: Working,
    /// In order. What was done before is skipped.
    steps: Vec<Step>,
    most_lines: usize,
    seen: Sides<Option<Followed>>,
    is_busy: bool,
    _looking: Task<()>,
}

impl Following {
    /// `last` is what comes after starting the app.
    pub(super) fn new(
        working: Working,
        app: &WebApp,
        last: &[Step],
        most_lines: usize,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut steps = vec![Step::Copying];
        steps.extend((!app.install.is_empty()).then_some(Step::Installing));
        steps.extend((!app.build.is_empty()).then_some(Step::Building));
        steps.push(Step::Starting);
        steps.extend(last);
        let mut following = Self {
            app: app.clone(),
            working,
            steps,
            most_lines,
            seen: Sides {
                before: None,
                now: None,
            },
            is_busy: true,
            _looking: Task::ready(()),
        };
        following.keep_looking(cx);
        following
    }

    fn keep_looking(&mut self, cx: &mut Context<Self>) {
        self._looking = cx.spawn(async move |following, cx| {
            loop {
                let Ok(looking) = following.update(cx, |following, cx| following.look(cx)) else {
                    return;
                };
                let seen = looking.await;
                let is_busy = following.update(cx, |following, cx| {
                    following.seen = seen;
                    cx.notify();
                    following.is_busy
                });
                if !is_busy.unwrap_or_default() {
                    return;
                }
                cx.background_executor().timer(TIME_BETWEEN_LOOKS).await;
            }
        });
    }

    /// How far it is right now.
    pub(super) fn look(&self, cx: &App) -> Task<Sides<Option<Followed>>> {
        let (app, working) = (self.app.clone(), self.working.clone());
        let most_lines = self.most_lines;
        run_in_background(cx, move || look_at(&app, &working, most_lines))
    }

    /// The step that failed stays, with what was said last.
    pub(super) fn finish(&mut self, cx: &mut Context<Self>) {
        self.is_busy = false;
        self.keep_looking(cx);
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        self.working.cancel();
        cx.notify();
    }

    fn show_steps(&self, name: String, seen: &Followed, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let doing = &seen.doing;
        let at = self.steps.iter().position(|step| *step == doing.step);
        let steps = self.steps.iter().enumerate().map(|(number, step)| {
            let text = div().flex_none();
            if Some(number) != at {
                let is_done = at.is_some_and(|at| number < at);
                let mark = if is_done { "✓ " } else { "" };
                let text = text.text_color(theme.muted_foreground);
                return text.child(format!("{mark}{}", name_of(*step)));
            }
            let (color, mark) = if doing.has_failed {
                (theme.danger, "✗ ")
            } else {
                (theme.foreground, "")
            };
            let time = show_time(doing.time);
            let text = text.text_color(color);
            text.child(format!("{mark}{} {time}", name_of(*step)))
        });
        div()
            .flex()
            .flex_wrap()
            .gap_x_4()
            .child(div().w_16().flex_none().child(name))
            .children(steps)
    }
}

fn name_of(step: Step) -> String {
    match step {
        Step::Copying => t!("progress.copying"),
        Step::Installing => t!("progress.installing"),
        Step::Building => t!("progress.building"),
        Step::Starting => t!("progress.starting"),
        Step::SigningIn => t!("progress.signing_in"),
        Step::TakingPictures => t!("progress.taking_pictures"),
        Step::Opening => t!("progress.opening"),
    }
    .to_string()
}

fn show_time(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

impl Render for Following {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let Sides { before, now } = &self.seen;
        let rows = [
            (t!("progress.before"), before.as_ref()),
            (t!("progress.now"), now.as_ref()),
        ];
        let rows = rows.into_iter().filter_map(|(name, seen)| {
            seen.map(|seen| self.show_steps(name.to_string(), seen, cx))
        });
        let rows: Vec<Div> = rows.collect();
        let waits = (rows.is_empty() && self.is_busy).then(|| {
            let quiet = div().text_color(theme.muted_foreground);
            quiet.child(t!("progress.waiting").to_string())
        });
        // What went wrong goes before what the user changes, and that before the rest.
        let said = [before, now].into_iter().flatten();
        let said = said.filter(|seen| !seen.said.is_empty());
        let said = said.max_by_key(|seen| seen.doing.has_failed);
        let said = said.map(|seen| {
            div()
                .p_2()
                .rounded(theme.radius)
                .border_1()
                .border_color(theme.border)
                .bg(theme.sidebar)
                .font_family(theme.mono_font_family.clone())
                .text_xs()
                .overflow_hidden()
                .whitespace_normal()
                .child(seen.said.clone())
        });
        let is_cancelled = self.working.is_cancelled();
        let cancel = self.is_busy.then(|| {
            let text = if is_cancelled {
                t!("progress.stopping")
            } else {
                t!("progress.stop")
            };
            let button = Button::new("stop working").outline().small();
            let button = button.label(text.to_string()).disabled(is_cancelled);
            let button = button.on_click(cx.listener(|following, _, _, cx| following.cancel(cx)));
            div().flex().child(button)
        });
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap_2()
            .children(waits)
            .children(rows)
            .children(said)
            .children(cancel)
    }
}
