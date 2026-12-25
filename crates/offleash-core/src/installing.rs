//! Installs the program that runs now, wherever it was unpacked, with what Claude needs to connect to it.

use std::path::Path;
use std::{fs, io};

use serde_json::{Value, json};

use crate::installation::Installation;
use crate::platform::file_names;
use crate::updates::{PROGRAM, own_hooks, replace_program, skill::SKILL};

const GUIDE: &str = include_str!("../../../docs/install.md");
const GUIDE_FILE: &str = "INSTALL.md";
const HOOKS_FILE: &str = "hooks.json";
const SKILL_FOLDER: &str = "skills/offleash-pr";
const UNFINISHED: &str = "offleash-new";

/// Gives back the installation in its own folder. The program that runs now stays where it is.
pub fn install_here(current: &Installation) -> io::Result<Installation> {
    let folder = &current.folder;
    fs::create_dir_all(folder)?;
    let unfinished = folder.join(UNFINISHED);
    fs::copy(&current.program, &unfinished)?;
    let program = folder.join(&file_names(PROGRAM)[0]);
    if program.exists() {
        replace_program(&program, &unfinished)?;
    } else {
        fs::rename(&unfinished, &program)?;
    }
    write_guide(folder)?;
    let installed = Installation {
        program,
        ..current.clone()
    };
    installed.add_to_start_menu()?;
    Ok(installed)
}

/// After an update, what Claude reads has to be about the new version too.
pub fn refresh_guide(installation: &Installation) -> io::Result<()> {
    let known = fs::read_to_string(installation.folder.join(GUIDE_FILE));
    if installation.needs_install() || known.is_ok_and(|known| known == GUIDE) {
        return Ok(());
    }
    write_guide(&installation.folder)
}

fn write_guide(folder: &Path) -> io::Result<()> {
    let hooks: Value = own_hooks()?;
    let hooks = serde_json::to_string_pretty(&json!({ "hooks": hooks }))?;
    fs::write(folder.join(HOOKS_FILE), hooks)?;
    let skill = folder.join(SKILL_FOLDER);
    fs::create_dir_all(&skill)?;
    SKILL.extract(&skill)?;
    // The last one, because it tells whether the others are there.
    fs::write(folder.join(GUIDE_FILE), GUIDE)
}

#[cfg(test)]
mod tests {
    use tempfile::TempDir;

    use super::*;

    fn unpacked(home: &Path) -> Installation {
        let downloads = home.join("downloads");
        fs::create_dir(&downloads).unwrap();
        let program = downloads.join("offleash");
        fs::write(&program, "new").unwrap();
        Installation {
            program,
            folder: home.join("own"),
            start_menu: home.join("menu"),
            skill: home.join("skill"),
        }
    }

    #[test]
    fn the_program_gets_its_own_folder_and_a_place_in_the_start_menu() {
        let home = TempDir::new().unwrap();
        let unpacked = unpacked(home.path());
        assert!(unpacked.needs_install());

        let installed = install_here(&unpacked).unwrap();

        assert!(!installed.needs_install());
        assert!(installed.is_in_start_menu());
        assert_eq!(fs::read_to_string(&installed.program).unwrap(), "new");
        assert!(unpacked.program.exists());
        let folder = &installed.folder;
        assert!(folder.join(SKILL_FOLDER).join("SKILL.md").exists());
        let hooks = fs::read_to_string(folder.join(HOOKS_FILE)).unwrap();
        assert!(hooks.contains(".offleash/offleash"), "{hooks}");
        assert!(!hooks.contains(".cargo"), "{hooks}");
    }

    #[test]
    fn an_older_version_there_is_replaced() {
        let home = TempDir::new().unwrap();
        let unpacked = unpacked(home.path());
        let installed = install_here(&unpacked).unwrap();
        fs::write(&installed.program, "old").unwrap();

        install_here(&unpacked).unwrap();

        assert_eq!(fs::read_to_string(&installed.program).unwrap(), "new");
    }

    #[test]
    fn the_guide_is_refreshed_only_for_an_installed_program() {
        let home = TempDir::new().unwrap();
        let unpacked = unpacked(home.path());
        refresh_guide(&unpacked).unwrap();
        assert!(!unpacked.folder.exists());

        let installed = install_here(&unpacked).unwrap();
        let guide = installed.folder.join(GUIDE_FILE);
        fs::write(&guide, "of an older version").unwrap();
        refresh_guide(&installed).unwrap();

        assert_eq!(fs::read_to_string(guide).unwrap(), GUIDE);
    }
}
