//! Offleash itself on this PC: its program, and its place in the start menu.

use std::path::{Path, PathBuf};
use std::{env, fs, io};

use crate::platform::{START_MENU_ENTRY, START_MENU_FOLDER, write_start_menu_entry};
use crate::screen_thread::expect_slow_work_allowed;

const CARGO_FOLDER: &str = ".cargo/bin";

#[derive(Debug, Clone)]
pub struct Installation {
    pub program: PathBuf,
    /// Where Offleash installs itself.
    pub folder: PathBuf,
    /// The folder with a file for each program in the start menu.
    pub start_menu: PathBuf,
    /// Where Claude Code finds the skill of Offleash.
    pub skill: PathBuf,
}

impl Installation {
    /// Null when this PC doesn't tell where these are.
    pub fn find() -> Option<Self> {
        let home = dirs::home_dir()?;
        Some(Self {
            program: env::current_exe().ok()?,
            folder: home.join(".offleash"),
            start_menu: dirs::data_dir()?.join(START_MENU_FOLDER),
            skill: home.join(".claude/skills/offleash-pr"),
        })
    }

    /// Whether it only runs from where it was unpacked. One that Cargo installed stays there.
    pub fn needs_install(&self) -> bool {
        expect_slow_work_allowed();
        let Some(here) = self.program.parent() else {
            return true;
        };
        let real = |folder: &Path| folder.canonicalize().ok();
        !here.ends_with(CARGO_FOLDER) && real(here) != real(&self.folder)
    }

    pub fn is_in_start_menu(&self) -> bool {
        expect_slow_work_allowed();
        self.start_menu_entry().exists()
    }

    pub fn add_to_start_menu(&self) -> io::Result<()> {
        expect_slow_work_allowed();
        fs::create_dir_all(&self.start_menu)?;
        write_start_menu_entry(&self.program, &self.start_menu_entry())
    }

    fn start_menu_entry(&self) -> PathBuf {
        self.start_menu.join(Path::new(START_MENU_ENTRY))
    }
}
