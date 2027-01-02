//! Reads the source of both crates, and fails when it breaks a rule from `docs/architecture.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use regex::Regex;
use serde_json::Value;

const CORE: &str = "offleash-core";
const WINDOW: &str = "offleash-window";

/// The code of one file, without its tests.
struct Source {
    /// From the `src` folder, such as `review/live.rs`.
    path: String,
    code: String,
}

#[test]
fn modules_never_need_each_other_in_a_circle() {
    for krate in [CORE, WINDOW] {
        let uses = find_uses(&read_sources(krate));
        let circles: Vec<String> = uses
            .keys()
            .filter(|module| find_all_used(module, &uses).contains(*module))
            .cloned()
            .collect();

        assert_eq!(
            circles, [""; 0],
            "{krate}: move what both need to its own module"
        );
    }
}

#[test]
fn the_core_knows_no_window() {
    let dependencies = fs::read_to_string(crate_folder(CORE).join("Cargo.toml")).unwrap();

    assert!(!dependencies.contains("gpui"));
    assert_only_in(CORE, r"\bgpui", &[]);
}

/// The window only shows. Anything else it needs comes from the core.
#[test]
fn the_window_uses_no_other_libraries() {
    let manifest = fs::read_to_string(crate_folder(WINDOW).join("Cargo.toml")).unwrap();
    let after = manifest.split("\n[dependencies]\n").nth(1).unwrap();
    let dependencies = after.split("\n[").next().unwrap();
    let names = dependencies.lines().filter(|line| !line.is_empty());
    let names: Vec<&str> = names
        .map(|line| line.split(['.', ' ']).next().unwrap())
        .collect();

    assert_eq!(
        names,
        [
            "async-channel",
            "gpui-kit",
            "offleash-core",
            "rust-i18n",
            "semver",
            "serde",
            "serde_json",
            "similar",
            "thiserror",
        ]
    );
}

#[test]
fn only_one_module_opens_the_database() {
    assert_only_in(CORE, r"Connection::open", &["database.rs"]);
    assert_only_in(WINDOW, r"\brusqlite\b", &[]);
}

#[test]
fn only_one_module_starts_programs() {
    let platform = ["platform/linux.rs", "platform/windows.rs"];
    let allowed = [&platform[..], &["program.rs"]].concat();
    assert_only_in(CORE, r"Command::new", &allowed);
    assert_only_in(WINDOW, r"Command::new", &[]);
}

#[test]
fn only_one_module_knows_windows_from_linux() {
    let pattern = r"cfg!?\((not\()?(windows|unix|target_)|os::(windows|unix|linux)|\.(exe|cmd)\b";
    let platform = ["platform.rs", "platform/linux.rs", "platform/windows.rs"];
    assert_only_in(CORE, pattern, &platform);
    assert_only_in(WINDOW, pattern, &[]);
}

/// Tests pass their own folder in, so they never touch the user's data.
#[test]
fn only_the_start_of_the_program_looks_for_the_data_folder() {
    let pattern = r"find_data_folder|SettingsFile::find\b";
    assert_only_in(CORE, pattern, &["settings.rs"]);
    assert_only_in(WINDOW, pattern, &["command.rs", "main.rs"]);
}

/// `command.rs` runs without a window.
#[test]
fn the_window_reads_no_files_itself() {
    assert_only_in(WINDOW, r"\bfs::|\bthread::", &["command.rs"]);
}

#[test]
fn colours_are_in_the_themes() {
    assert_only_in(WINDOW, r"\brgba?\(|\bhsla\(|0x[0-9a-fA-F]", &[]);
}

#[test]
fn only_the_list_of_parsers_names_a_language() {
    let pattern =
        r#""(java|javascript|typescript|tsx|csharp|rust|sql)"|"\.(java|ts|tsx|js|cs|rs|sql)""#;
    assert_only_in(CORE, pattern, &["language.rs"]);
}

/// Both open the code of the user in other programs, but a change to one never has to think of the other.
#[test]
fn pictures_and_web_apps_do_not_know_each_other() {
    let mut found = Vec::new();
    for source in [CORE, WINDOW].into_iter().flat_map(read_sources) {
        if source.path.starts_with("rendering") {
            found.extend(find_lines(&source, r"\bweb_(apps|pages)\b"));
        }
        if source.path.starts_with("web_") {
            found.extend(find_lines(&source, r"\brendering::"));
        }
    }
    assert_eq!(found, [""; 0]);
}

/// Otherwise a game or a page never hears of a key that Offleash uses itself.
#[test]
fn every_key_goes_to_the_program_or_stays_on_purpose() {
    let read = |path| fs::read_to_string(crate_folder(WINDOW).join("src").join(path)).unwrap();
    let find = |pattern: &str, code: &str| -> BTreeSet<String> {
        let pattern = Regex::new(pattern).unwrap();
        let found = pattern.captures_iter(code);
        found.map(|found| found[1].to_owned()).collect()
    };
    let bound: BTreeSet<String> = ["review/view.rs", "shell.rs"]
        .into_iter()
        .flat_map(|path| find(r#"KeyBinding::new\("([^"]+)""#, &read(path)))
        .collect();
    assert!(bound.len() > 20);
    let tabs = ["ctrl-tab", "ctrl-shift-tab"];
    // A browser keeps these for itself too, or Offleash has something for pages with it.
    let of_browser = ["ctrl-w", "ctrl-shift-t", "ctrl-shift-f", "ctrl-shift-s"];
    let of_page = [&tabs[..], &of_browser].concat();
    for (path, list, kept) in [
        ("live_file/input.rs", "KEYS_FOR_THE_PROGRAM", &tabs[..]),
        ("web_pages/live_page.rs", "KEYS_FOR_THE_PAGE", &of_page),
    ] {
        let code = read(path);
        let keys = code.split(&format!("const {list}")).nth(1).unwrap();
        let keys = find(r#""([^"]+)""#, keys.split("];").next().unwrap());
        let missing = bound.difference(&keys).map(String::as_str);
        assert_eq!(
            missing.collect::<BTreeSet<_>>(),
            kept.iter().copied().collect(),
            "{path}"
        );
    }
}

/// Texts for pages would be wrong for a game, also when they are right today.
#[test]
fn live_files_have_texts_of_their_own() {
    for source in read_sources(WINDOW) {
        if source.path.starts_with("live_file") {
            assert_eq!(find_lines(&source, r#"t!\("(pages|web_apps)\."#), [""; 0]);
        }
    }
}

/// What a program is for is only known by who starts it.
#[test]
fn running_and_rendering_know_no_program_by_name() {
    for krate in [CORE, WINDOW] {
        for source in read_sources(krate) {
            if source.path.starts_with("running") {
                assert_eq!(find_lines(&source, r"(?i)browser|web_apps::"), [""; 0]);
            }
            if source.path.starts_with("rendering") || source.path.starts_with("live_file") {
                assert_eq!(find_lines(&source, r"(?i)godot|blender"), [""; 0]);
            }
        }
    }
}

/// The next host is a module and a line in a list, and the window never has to know.
#[test]
fn only_the_module_of_a_host_knows_its_name() {
    let names = r"(?i)\b(github|bitbucket|gitlab|gh|twg)\b";
    let hosts = [
        // Has the address in it that every file kept by Git LFS starts with.
        "previews/content.rs",
        "pull_requests.rs",
        "pull_requests/bitbucket.rs",
        "pull_requests/github.rs",
        // Where Offleash itself comes from.
        "updates.rs",
    ];
    assert_only_in(CORE, names, &hosts);
    assert_only_in(WINDOW, names, &[]);
    let texts = fs::read_to_string(crate_folder(WINDOW).join("locales/text.yml")).unwrap();
    let texts = Source {
        path: "locales/text.yml".to_owned(),
        code: texts,
    };
    let about_updates = "GitHub gave an answer Offleash doesn't understand";
    let found = find_lines(&texts, names).into_iter();
    let found: Vec<String> = found.filter(|line| !line.contains(about_updates)).collect();
    assert_eq!(found, [""; 0]);
}

/// Everything else of git only reads.
#[test]
fn only_opening_a_pull_request_changes_a_repository() {
    let allowed = ["git.rs", "pull_requests/setting_up.rs"];
    assert_only_in(CORE, r"\bset_up_with_git\b", &allowed);
}

/// It has to work for every program, so what kind it is stays in its script and in the settings.
#[test]
fn live_programs_know_no_kind_of_program() {
    for source in read_sources(CORE) {
        if source.path.starts_with("live_programs") {
            let kinds = r"(?i)godot|blender|\b(rendering|web_apps)::";
            assert_eq!(find_lines(&source, kinds), [""; 0]);
        }
    }
}

/// Something new in a review gets a type of its own, as the web pages have. The review gives it what it needs, and hears
/// back what happened. This list only gets shorter.
#[test]
fn the_review_does_not_grow() {
    let files = [
        "review/arranging.rs",
        "review/bar.rs",
        "review/enlarging.rs",
        "review/groups.rs",
        "review/loaded.rs",
        "review/navigation.rs",
        "review/overview.rs",
        "review/past.rs",
        "review/previews.rs",
        "review/searching.rs",
        "review/since_comments.rs",
        "review/stepping.rs",
        "review/summary.rs",
        "review/view.rs",
    ];
    assert_only_in(WINDOW, r"^impl LoadedReview", &files);
}

/// A type of file only gets the content. Reading, comparing and showing is the same for all of them.
#[test]
fn file_types_stay_apart_from_the_rest() {
    let shared = ["previews/content.rs", "previews/tree.rs"];
    for source in read_sources(CORE) {
        if source.path.starts_with("previews/") && !shared.contains(&source.path.as_str()) {
            let others = find_lines(&source, r"\bcrate::")
                .into_iter()
                .filter(|line| !line.contains("crate::previews::tree::"));
            assert_eq!(others.collect::<Vec<_>>(), [""; 0], "in {}", source.path);
        }
    }
}

/// One that is missing leaves an empty button.
#[test]
fn every_extra_icon_is_in_the_program() {
    let sources = read_sources(WINDOW);
    let find = |pattern: &str| -> BTreeSet<String> {
        let pattern = Regex::new(pattern).unwrap();
        let codes = sources.iter().map(|source| source.code.as_str());
        let found = codes.flat_map(|code| pattern.captures_iter(code));
        found.map(|found| found[1].to_owned()).collect()
    };
    let listed = find(r"icon_assets!\(\s*ExtraIcons,\s*\[([^\]]*)\]");
    let listed: BTreeSet<String> = listed
        .iter()
        .flat_map(|icons| icons.split(','))
        .map(|icon| icon.trim().to_owned())
        .collect();

    assert_eq!(find(r"assets::IconName::(\w+)"), listed);
}

#[test]
fn limits_and_weights_of_the_groups_are_in_the_settings() {
    for source in read_sources(CORE) {
        if source.path.starts_with("groups") {
            assert_eq!(
                find_lines(&source, r"\bconst \w+: [fiu]|\d\.\d"),
                [""; 0],
                "put it in default-settings.json, under `grouping`"
            );
        }
    }
}

#[test]
fn every_setting_is_used() {
    let defaults = fs::read_to_string(crate_folder(CORE).join("default-settings.json")).unwrap();
    let mut names = BTreeSet::new();
    collect_names(&serde_json::from_str(&defaults).unwrap(), &mut names);
    let code: String = [CORE, WINDOW]
        .into_iter()
        .flat_map(read_sources)
        .map(|source| source.code)
        .collect();

    let is_used = |name: &String| {
        // `repository` is a choice in the settings, so `Repository` in code.
        let choice = format!("{}{}", name[..1].to_uppercase(), &name[1..]);
        let use_of = format!(r"\.\s*{}\b|::{choice}\b", as_field(name));
        Regex::new(&use_of).unwrap().is_match(&code)
    };
    let unused: Vec<String> = names.into_iter().filter(|name| !is_used(name)).collect();

    assert_eq!(unused, [""; 0]);
}

#[test]
fn a_circle_is_found_through_other_modules() {
    let source = |path: &str, code: &str| Source {
        path: path.to_owned(),
        code: code.to_owned(),
    };
    let uses = find_uses(&[
        source("inbox.rs", "use crate::branches::Stacks;"),
        source("branches/below.rs", "use crate::{git, settings::Settings};"),
        source("git.rs", "fn read() { crate::inbox::find(); }"),
        source("settings.rs", ""),
    ]);

    assert_eq!(
        find_all_used("inbox", &uses),
        ["branches", "git", "inbox", "settings"]
            .map(str::to_owned)
            .into()
    );
    assert!(find_all_used("settings", &uses).is_empty());
}

#[track_caller]
fn assert_only_in(krate: &str, pattern: &str, allowed: &[&str]) {
    let found: Vec<String> = read_sources(krate)
        .iter()
        .filter(|source| !allowed.contains(&source.path.as_str()))
        .flat_map(|source| find_lines(source, pattern))
        .collect();

    assert_eq!(found, [""; 0], "{krate}: only allowed in {allowed:?}");
}

fn find_lines(source: &Source, pattern: &str) -> Vec<String> {
    let pattern = Regex::new(pattern).unwrap();
    (1..)
        .zip(source.code.lines())
        .filter(|(_, line)| pattern.is_match(line))
        .map(|(number, line)| format!("{}:{number}: {}", source.path, line.trim()))
        .collect()
}

/// Which modules at the top of the crate each one names.
fn find_uses(sources: &[Source]) -> BTreeMap<String, BTreeSet<String>> {
    let module_of = |source: &Source| {
        let end = source.path.find(['/', '.']).unwrap();
        source.path[..end].to_owned()
    };
    let path = Regex::new(r"crate::(?:(\w+)|\{([^;]*)\};)").unwrap();
    let word = Regex::new(r"\w+").unwrap();
    let mut uses: BTreeMap<String, BTreeSet<String>> = sources
        .iter()
        .map(|source| (module_of(source), BTreeSet::new()))
        .collect();
    let modules: BTreeSet<String> = uses.keys().cloned().collect();
    for source in sources {
        let module = module_of(source);
        for found in path.captures_iter(&source.code) {
            let names = found.get(1).or(found.get(2)).unwrap().as_str();
            let used = word
                .find_iter(names)
                .map(|name| name.as_str().to_owned())
                .filter(|name| modules.contains(name) && *name != module);
            uses.get_mut(&module).unwrap().extend(used);
        }
    }
    uses
}

fn find_all_used(module: &str, uses: &BTreeMap<String, BTreeSet<String>>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut next: Vec<&String> = uses[module].iter().collect();
    while let Some(used) = next.pop() {
        if found.insert(used.clone()) {
            next.extend(&uses[used]);
        }
    }
    found
}

fn collect_names(settings: &Value, names: &mut BTreeSet<String>) {
    for (name, value) in settings.as_object().into_iter().flatten() {
        names.insert(name.clone());
        // These names are for other programs.
        if name == "environment" || name == "neededFolders" {
            continue;
        }
        // In here are names of file types, which `previews.rs` checks, and of programs.
        let is_by_name = ["types", "renderers", "kinds"].contains(&name.as_str());
        let types = value.as_object().filter(|_| is_by_name);
        match types {
            Some(types) => types.values().for_each(|one| collect_names(one, names)),
            None => collect_names(value, names),
        }
    }
}

/// `activeDays` is `active_days` in code.
fn as_field(name: &str) -> String {
    let capital = Regex::new("[A-Z]").unwrap();
    capital.replace_all(name, "_$0").to_lowercase()
}

fn crate_folder(krate: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(krate)
}

fn read_sources(krate: &str) -> Vec<Source> {
    let root = crate_folder(krate).join("src");
    let mut sources = Vec::new();
    let mut folders = vec![root.clone()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let shown = path.strip_prefix(&root).unwrap().to_str().unwrap();
            let shown = shown.replace('\\', "/");
            // Whole files of tests, such as `shell/tests.rs`.
            if shown.ends_with("tests.rs") {
                continue;
            }
            let text = fs::read_to_string(&path).unwrap();
            let code = text.split("#[cfg(test)]\nmod tests {").next().unwrap();
            sources.push(Source {
                path: shown,
                code: code.to_owned(),
            });
        }
    }
    sources
}
