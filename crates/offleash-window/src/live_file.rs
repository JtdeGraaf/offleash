//! A file that the user tries in both versions, such as a scene of a game. The programs run out of sight. This shows their
//! pictures, and passes on what the user does to both.

mod input;
mod view;

use std::future::Future;
use std::mem::take;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{
    App, AppContext as _, Bounds, Context, Entity, EventEmitter, FocusHandle, Image, ImageFormat,
    Pixels, RenderImage, ScrollHandle, SharedString, SvgRenderer, Task, Window, px,
};
use offleash_core::changes::FileChange;
use offleash_core::comments::Side;
use offleash_core::live_programs::{Input, Step};
use offleash_core::look::Source;
use offleash_core::rendering::RenderingError;
use offleash_core::rendering::UsedVersions;
use offleash_core::rendering::find_renderer;
use offleash_core::rendering::live::{LiveAnswer, LiveFile, LiveMoment, Logs, steps_to_open};
use offleash_core::running::RunningError;
use offleash_core::running::progress::{Sides, Working};
use offleash_core::spot::Spot;
use offleash_core::trust::Trust;
use rust_i18n::t;

use crate::background::{BackgroundStore, run_in_background};
use crate::error_text::ErrorText as _;
use crate::following::Following;
use crate::live_file::input::Held;
use crate::other_programs::{OtherPrograms, OtherProgramsEvent};
use crate::side_by_side::is_larger_below;
use crate::used_versions::tell_versions;

pub use crate::live_file::input::bind_keys;

/// Both versions stand still while nobody looks, such as when another tab is open.
const MOST_STEPS_UNSEEN: usize = 20;
/// How long to wait before looking whether they have to go on.
const TIME_BETWEEN_LOOKS: Duration = Duration::from_millis(50);
const TIME_BETWEEN_LOGS: Duration = Duration::from_millis(500);

/// The user doesn't want to try it any more.
pub struct Closed;

impl EventEmitter<Closed> for LiveFileView {}

/// The user wants to write about something, with how the comment starts.
type OnComment = dyn Fn(String, &mut Window, &mut App);

pub struct LiveFileView {
    source: Source,
    programs: Entity<OtherPrograms>,
    change: FileChange,
    state: State,
    before: ShownVersion,
    now: ShownVersion,
    /// Null while it is not open. No copy or program stays behind, because this finishes also when Offleash quits.
    file: BackgroundStore<Option<LiveFile>>,
    focus: FocusHandle,
    wants_focus: bool,
    /// Since it opened.
    has_code_changed: bool,
    is_paused: bool,
    /// Null for both. The other one still goes on, so they stay the same.
    only: Option<Side>,
    /// Where both are drawn.
    place: Bounds<Pixels>,
    /// The next click is to choose what a comment is about.
    is_picking: bool,
    /// What the user clicked on then, until the program tells what is there.
    picked: Picked,
    wants_comment: Option<String>,
    on_comment: Box<OnComment>,
    /// What the user did since the last step.
    inputs: Vec<Input>,
    held: Held,
    /// Where the mouse is, and in which version.
    pointer: Option<(Side, Spot)>,
    steps_unseen: usize,
    /// Null while the logs are not shown.
    reading_logs: Option<Task<()>>,
}

enum State {
    Opening {
        working: Working,
        following: Entity<Following>,
        _task: Task<()>,
    },
    Question(Trust),
    Problem(SharedString),
    Open {
        logs: Logs,
        _stepping: Task<()>,
    },
}

#[derive(Default)]
struct ShownVersion {
    /// Null for a version without the file, and until the first one.
    picture: Option<Arc<RenderImage>>,
    why_stopped: Option<SharedString>,
    /// Null when there is nothing to tell about the version of the program.
    made_with: Option<String>,
    /// Null when it is not shown.
    log: Option<SharedString>,
    log_scroll: ScrollHandle,
    /// Where it was drawn last.
    bounds: Bounds<Pixels>,
}

/// The file itself stays with the work in the background.
enum OpenAnswer {
    Opened(Box<UsedVersions>, Logs),
    NeedsTrust(Trust),
    NoRenderer,
}

/// A moment that is ready to draw.
struct Seen {
    picture: Option<Arc<RenderImage>>,
    pointed_at: Option<String>,
}

type Picked = Option<(Side, Spot)>;

type SeenMoment = Option<Result<Seen, RenderingError>>;

impl LiveFileView {
    pub fn new(
        source: Source,
        programs: Entity<OtherPrograms>,
        change: FileChange,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.subscribe(&programs, |view, _, event, cx| {
            if matches!(event, OtherProgramsEvent::Allowed)
                && matches!(view.state, State::Question(_))
            {
                view.open(cx);
            }
        })
        .detach();
        cx.on_release(|view, cx| {
            drop(view.stop());
            view.forget_pictures(cx);
        })
        .detach();
        cx.on_app_quit(|view, _| view.stop()).detach();
        let mut view = Self {
            source,
            programs,
            change,
            // Until it opens, right below.
            state: State::Problem(SharedString::default()),
            before: ShownVersion::default(),
            now: ShownVersion::default(),
            file: BackgroundStore::new(None, cx),
            focus: cx.focus_handle(),
            wants_focus: false,
            has_code_changed: false,
            is_paused: false,
            only: None,
            place: Bounds::default(),
            is_picking: false,
            picked: None,
            wants_comment: None,
            on_comment: Box::new(|_, _, _| {}),
            inputs: Vec::new(),
            held: Held::default(),
            pointer: None,
            steps_unseen: 0,
            reading_logs: None,
        };
        view.open(cx);
        view
    }

    pub fn path(&self) -> SharedString {
        self.change.path.clone().into()
    }

    pub fn set_on_comment(&mut self, on_comment: impl Fn(String, &mut Window, &mut App) + 'static) {
        self.on_comment = Box::new(on_comment);
    }

    pub fn tell_code_changed(&mut self, cx: &mut Context<Self>) {
        self.has_code_changed = true;
        cx.notify();
    }

    /// The copies are deleted before Offleash is gone.
    fn stop(&self) -> impl Future<Output = ()> + use<> {
        if let State::Opening { working, .. } = &self.state {
            working.cancel();
        }
        self.file.run(|file| *file = None)
    }

    fn forget_pictures(&mut self, cx: &mut App) {
        for version in [&mut self.before, &mut self.now] {
            if let Some(picture) = version.picture.take() {
                cx.drop_image(picture, None);
            }
        }
    }

    /// With the code as it is now.
    fn open(&mut self, cx: &mut Context<Self>) {
        let settings = self.programs.read(cx).settings.clone();
        let found = find_renderer(&self.change.path, &settings);
        let Some((renderer, live)) = found.and_then(|(_, own)| Some((own, own.live.as_ref()?)))
        else {
            return cx.emit(Closed);
        };
        if let State::Opening { working, .. } = &self.state {
            working.cancel();
        }
        self.forget_pictures(cx);
        (self.before, self.now) = Default::default();
        self.inputs.clear();
        self.has_code_changed = false;
        (self.is_paused, self.is_picking, self.picked) = (false, false, None);

        let working = Working::default();
        let steps = steps_to_open(renderer);
        let steps = Sides {
            before: steps.clone(),
            now: steps,
        };
        let (looked_at, lines) = (working.clone(), live.shown_log_lines);
        let look = move || looked_at.look(lines, str::to_owned);
        let following = cx.new(|cx| Following::new(working.clone(), steps, look, cx));

        let allowed = self.programs.read(cx).allowed;
        let (source, change) = (self.source.clone(), self.change.clone());
        let followed = working.clone();
        let opening = self.file.run(move |file| {
            let (code, data_folder) = (source.compared(), &source.data_folder);
            // Only what changed is built again.
            let kept = file.take().map(LiveFile::close);
            let answer = LiveFile::open(
                code,
                data_folder,
                &change,
                &settings,
                allowed,
                kept,
                &followed,
            )?;
            Ok(match answer {
                LiveAnswer::Opened(opened) => {
                    let shown = (opened.used_versions(), opened.logs());
                    *file = Some(*opened);
                    OpenAnswer::Opened(Box::new(shown.0), shown.1)
                }
                LiveAnswer::NeedsTrust(trust) => OpenAnswer::NeedsTrust(trust),
                LiveAnswer::NoRenderer => OpenAnswer::NoRenderer,
            })
        });
        let task = cx.spawn(async move |view, cx| {
            let answer = opening.await;
            // It can be closed by now.
            let _ = view.update(cx, |view, cx| view.take_over_answer(answer, cx));
        });
        self.state = State::Opening {
            working,
            following,
            _task: task,
        };
        cx.notify();
    }

    fn take_over_answer(
        &mut self,
        answer: Result<OpenAnswer, RenderingError>,
        cx: &mut Context<Self>,
    ) {
        cx.notify();
        self.state = match answer {
            Ok(OpenAnswer::Opened(versions, logs)) => {
                self.wants_focus = true;
                let Sides { before, now } = tell_versions(&versions);
                (self.before.made_with, self.now.made_with) = (before, now);
                State::Open {
                    logs,
                    _stepping: Self::keep_stepping(cx),
                }
            }
            Ok(OpenAnswer::NeedsTrust(trust)) => State::Question(trust),
            Ok(OpenAnswer::NoRenderer) | Err(RenderingError::Running(RunningError::Cancelled)) => {
                return cx.emit(Closed);
            }
            Err(error) => State::Problem(error.text().into()),
        };
        if self.reading_logs.is_some() {
            self.show_logs(true, cx);
        }
    }

    fn keep_stepping(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |view, cx| {
            loop {
                let Ok(waiting) = view.update(cx, |view, _| view.wait_for_next_step()) else {
                    return;
                };
                let Some(waiting) = waiting else {
                    cx.background_executor().timer(TIME_BETWEEN_LOOKS).await;
                    continue;
                };
                waiting.await;
                let stepping = view.update(cx, |view, _| view.take_step());
                let Ok(Some((picked, stepping))) = stepping else {
                    continue;
                };
                let Sides { before, now } = stepping.await;
                // Reading a picture takes about as long as making it, so both are read at the same time.
                let svg_renderer = cx.update(|cx| cx.svg_renderer());
                let read = |moment: LiveMoment| {
                    let svg_renderer = svg_renderer.clone();
                    run_in_background(cx, move || read_moment(moment, svg_renderer))
                };
                let (before, now) = (read(before), read(now));
                let seen = Sides {
                    before: before.await,
                    now: now.await,
                };
                let goes_on = view.update(cx, |view, cx| view.take_over(seen, picked, cx));
                if !goes_on.unwrap_or_default() {
                    return;
                }
            }
        })
    }

    /// Null while both versions stand still.
    fn wait_for_next_step(&self) -> Option<impl Future<Output = ()> + use<>> {
        let stands_still = self.is_paused || self.steps_unseen > MOST_STEPS_UNSEEN;
        let State::Open { .. } = &self.state else {
            return None;
        };
        (!stands_still || self.picked.is_some()).then(|| {
            self.file.run(|file| {
                if let Some(file) = file {
                    file.wait_for_next_step();
                }
            })
        })
    }

    /// With what the user picked, which the answer is about. Null when it is not open any more.
    fn take_step(&mut self) -> Option<(Picked, impl Future<Output = Sides<LiveMoment>> + use<>)> {
        let State::Open { .. } = &self.state else {
            return None;
        };
        self.steps_unseen += 1;
        let step = Step {
            inputs: take(&mut self.inputs),
            point_at: self.picked.map(|(_, spot)| spot),
        };
        let stepping = self.file.run(move |file| {
            let moments = file.as_mut().map(|file| file.step(&step));
            moments.unwrap_or_default()
        });
        Some((self.picked.take(), stepping))
    }

    /// False when no version goes on.
    fn take_over(
        &mut self,
        seen: Sides<SeenMoment>,
        picked: Picked,
        cx: &mut Context<Self>,
    ) -> bool {
        cx.notify();
        let mut goes_on = false;
        for (side, seen) in [(Side::Old, seen.before), (Side::New, seen.now)] {
            let version = self.version_mut(side);
            match seen {
                Some(Ok(seen)) => {
                    goes_on = true;
                    if let Some(earlier) = version.show(seen.picture) {
                        cx.drop_image(earlier, None);
                    }
                    if picked.is_some_and(|(picked, _)| picked == side) {
                        self.wants_comment = Some(start_of_comment(side, seen.pointed_at));
                    }
                }
                Some(Err(error)) => {
                    version.why_stopped = Some(error.text().into());
                    if picked.is_some_and(|(picked, _)| picked == side) {
                        self.wants_comment = Some(start_of_comment(side, None));
                    }
                    // They tell more than the last line.
                    self.show_logs(true, cx);
                }
                None => {}
            }
        }
        goes_on
    }

    fn version(&self, side: Side) -> &ShownVersion {
        match side {
            Side::Old => &self.before,
            Side::New => &self.now,
        }
    }

    fn version_mut(&mut self, side: Side) -> &mut ShownVersion {
        match side {
            Side::Old => &mut self.before,
            Side::New => &mut self.now,
        }
    }

    fn show_only(&mut self, only: Option<Side>, cx: &mut Context<Self>) {
        self.only = only;
        self.wants_focus = true;
        // It can be in the one that is not drawn any more.
        self.pointer = None;
        self.let_go();
        cx.notify();
    }

    /// Whether the pictures are larger with one above the other.
    fn is_stacked(&self) -> bool {
        let mut pictures = [&self.before, &self.now].into_iter();
        let picture = pictures.find_map(|version| version.picture.as_ref());
        // A log needs the height too.
        let has_room = self.only.is_none() && self.reading_logs.is_none();
        has_room && picture.is_some_and(|picture| is_larger_below(self.place.size, picture.size(0)))
    }

    fn pause(&mut self, is_paused: bool, cx: &mut Context<Self>) {
        // Else a key could stay down until the user presses it again.
        self.let_go();
        self.is_paused = is_paused;
        self.is_picking = false;
        self.wants_focus = true;
        cx.notify();
    }

    /// Both versions stand still, so what the user writes about stays on screen.
    fn pick(&mut self, is_picking: bool, cx: &mut Context<Self>) {
        self.pause(true, cx);
        self.is_picking = is_picking;
    }

    fn show_logs(&mut self, are_shown: bool, cx: &mut Context<Self>) {
        cx.notify();
        let State::Open { logs, .. } = &self.state else {
            return;
        };
        if !are_shown {
            self.reading_logs = None;
            (self.before.log, self.now.log) = (None, None);
            return;
        }
        let logs = logs.clone();
        self.reading_logs = Some(cx.spawn(async move |view, cx| {
            loop {
                let logs = logs.clone();
                let Sides { before, now } = run_in_background(cx, move || logs.read()).await;
                let shown = view.update(cx, |view, cx| {
                    let is_new = view.before.take_over_log(before) | view.now.take_over_log(now);
                    if is_new {
                        cx.notify();
                    }
                });
                if shown.is_err() {
                    return;
                }
                cx.background_executor().timer(TIME_BETWEEN_LOGS).await;
            }
        }));
    }
}

impl ShownVersion {
    /// Gives back the one before it, which stays in memory until it is let go of.
    fn show(&mut self, picture: Option<Arc<RenderImage>>) -> Option<Arc<RenderImage>> {
        // Without a new one, the last one stays.
        self.picture.replace(picture?)
    }

    /// False when nothing was said since the last time.
    fn take_over_log(&mut self, log: Option<String>) -> bool {
        let log = log.map(SharedString::from);
        if self.log == log {
            return false;
        }
        // Who scrolled up to read something stays there.
        let left_below = self.log_scroll.max_offset().y + self.log_scroll.offset().y;
        if self.log.is_none() || left_below < px(1.) {
            self.log_scroll.scroll_to_bottom();
        }
        self.log = log;
        true
    }
}

fn read_moment(moment: LiveMoment, svg_renderer: SvgRenderer) -> SeenMoment {
    Some(moment?.map(|moment| {
        let picture = Image::from_bytes(ImageFormat::Jpeg, moment.picture);
        Seen {
            picture: picture.to_image_data(svg_renderer).ok(),
            pointed_at: moment.pointed_at,
        }
    }))
}

/// Which version, and what the program calls the thing. The user can still change it.
fn start_of_comment(side: Side, thing: Option<String>) -> String {
    let version = match side {
        Side::Old => t!("preview.before"),
        Side::New => t!("preview.now"),
    };
    match thing {
        Some(thing) => format!("{version}, {thing}: "),
        None => format!("{version}: "),
    }
}
