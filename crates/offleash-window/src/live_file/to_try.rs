//! What the user can try in both versions, and how each of them is opened.

use offleash_core::changes::FileChange;
use offleash_core::look::Source;
use offleash_core::rendering::desktop::{self, DesktopProgram, open_program};
use offleash_core::rendering::live::{Copies, LiveAnswer, LiveFile, steps_to_open};
use offleash_core::rendering::{RenderingError, find_renderer};
use offleash_core::running::progress::{Step, Working};
use offleash_core::settings::RenderingSettings;
use offleash_core::settings::SmallestWindow;
use offleash_core::trust::Trust;

#[derive(Clone)]
pub enum ToTry {
    /// Such as a scene of a game.
    File(FileChange),
    /// A program of the repository.
    Program(DesktopProgram),
}

impl ToTry {
    /// With how many lines of the log to show in the meantime. Null for a file that no program can open.
    pub(super) fn steps(&self, settings: &RenderingSettings) -> Option<(Vec<Step>, usize)> {
        match self {
            Self::File(change) => {
                let (_, renderer) = find_renderer(&change.path, settings)?;
                let live = renderer.live.as_ref()?;
                Some((steps_to_open(renderer), live.shown_log_lines))
            }
            Self::Program(program) => {
                let steps = desktop::steps_to_open(program);
                Some((steps, settings.desktop.shown_log_lines))
            }
        }
    }

    /// Null for what decides itself how large it is.
    pub(super) fn smallest_window(&self, settings: &RenderingSettings) -> Option<SmallestWindow> {
        match self {
            Self::File(_) => None,
            Self::Program(_) => Some(settings.desktop.smallest_window),
        }
    }

    pub(super) fn open(
        &self,
        source: &Source,
        settings: &RenderingSettings,
        allowed: Option<Trust>,
        kept: Option<Copies>,
        working: &Working,
    ) -> Result<LiveAnswer, RenderingError> {
        let (code, data) = (source.compared(), &source.data_folder);
        match self {
            Self::File(change) => {
                LiveFile::open(code, data, change, settings, allowed, kept, working)
            }
            Self::Program(program) => {
                open_program(code, data, program, settings, allowed, kept, working)
            }
        }
    }
}
