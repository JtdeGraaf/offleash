//! The programs of a repository that have a window of their own, such as Offleash itself. The user can try one in both
//! versions.

use gpui_kit::component::Sizable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, IntoElement, Render, SharedString, Task,
    Window, div,
};
use offleash_core::look::Source;
use offleash_core::rendering::desktop::{DesktopProgram, find_desktop_programs};
use rust_i18n::t;

use crate::background::run_in_background;
use crate::live_file::{LiveFileView, ToTry};
use crate::other_programs::OtherPrograms;

pub struct DesktopPrograms {
    source: Source,
    programs: Entity<OtherPrograms>,
    found: Vec<DesktopProgram>,
    _finding: Task<()>,
}

/// The user wants to try both versions of a program.
pub struct Started(pub Entity<LiveFileView>);

impl EventEmitter<Started> for DesktopPrograms {}

impl DesktopPrograms {
    pub fn new(source: Source, programs: Entity<OtherPrograms>, cx: &mut Context<Self>) -> Self {
        let mut shown = Self {
            source,
            programs,
            found: Vec::new(),
            _finding: Task::ready(()),
        };
        shown.look_again(cx);
        shown
    }

    /// A change can add a program.
    pub fn look_again(&mut self, cx: &mut Context<Self>) {
        let looked_in = self.source.clone();
        let settings = self.programs.read(cx).settings.desktop.clone();
        self._finding = cx.spawn(async move |view, cx| {
            let finding = run_in_background(cx, move || {
                find_desktop_programs(&looked_in.root, &looked_in.version, &settings)
            });
            // Without an answer there is no button, and everything else still works.
            let found = finding.await.unwrap_or_default();
            // The review can be closed by now.
            let _ = view.update(cx, |view, cx| {
                view.found = found;
                cx.notify();
            });
        });
    }

    fn start(&self, number: usize, cx: &mut Context<Self>) {
        let Some(program) = self.found.get(number) else {
            return;
        };
        let (source, programs) = (self.source.clone(), self.programs.clone());
        let to_try = ToTry::Program(program.clone());
        let view = cx.new(|cx| LiveFileView::new(source, programs, to_try, cx));
        cx.emit(Started(view));
    }

    pub fn has_any(&self) -> bool {
        !self.found.is_empty()
    }
}

/// The way to try them.
impl Render for DesktopPrograms {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let button = Button::new("try program").outline().small();
        match &*self.found {
            [] => div().into_any_element(),
            [only] => {
                let text = t!("desktop_programs.try", program = only.name).to_string();
                let button = button.label(text);
                let start = cx.listener(|view, _, _, cx| view.start(0, cx));
                button.on_click(start).into_any_element()
            }
            several => {
                let names = several.iter().map(|program| &program.name);
                let names: Vec<SharedString> = names.map(SharedString::from).collect();
                let view = cx.weak_entity();
                let menu = button
                    .label(t!("desktop_programs.try_one").to_string())
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, _, _| {
                        let names = names.iter().cloned().enumerate();
                        names.fold(menu.scrollable(true), |menu, (number, name)| {
                            let view = view.clone();
                            menu.item(PopupMenuItem::new(name).on_click(move |_, _, cx| {
                                // The review can be closed by now.
                                let _ = view.update(cx, |view, cx| view.start(number, cx));
                            }))
                        })
                    });
                menu.into_any_element()
            }
        }
    }
}
