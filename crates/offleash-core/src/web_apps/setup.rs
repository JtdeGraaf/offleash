//! What the user or an agent fills in to set up a web app, and what is wrong with it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::running::copies::find_inside;
use crate::settings::{WebApp, make_file_patterns};
use crate::web_apps::repository_of;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SetupProblem {
    #[error("{0} is not a folder on this PC")]
    NoRepository(String),
    #[error("{0} is not in a git repository")]
    NotInGit(String),
    #[error("this leads out of the repository: {0}")]
    LeadsOut(String),
    #[error("this has to be only the name of a folder: {0}")]
    NoName(String),
    #[error("the command to start the app is missing")]
    NoStart,
    #[error("the start command has no {{port}}, and no environment value has it")]
    NoPort,
    #[error("the address has to start with http:// or https://")]
    NoAddress,
    #[error("a page has to start with a slash: {0}")]
    NoPage(String),
    #[error("a quote is not closed: {0}")]
    OpenQuote(String),
    #[error("an environment value is written as NAME=value: {0}")]
    NoValue(String),
    #[error("this pattern is not right: {0}")]
    Pattern(String),
}

/// Each field as the user types it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WrittenApp {
    pub repository: String,
    pub folder: String,
    pub install: String,
    pub install_when_changed: String,
    pub build: String,
    pub build_when_changed: String,
    pub built_folders: String,
    pub start: String,
    /// `NAME=value` on each line. A value with several lines is between double quotes.
    pub environment: String,
    pub address: String,
    pub pages: String,
    pub browser: String,
}

impl From<&WebApp> for WrittenApp {
    fn from(app: &WebApp) -> Self {
        let environment = app.environment.iter();
        let environment = environment.map(|(name, value)| format!("{name}={}", write_value(value)));
        Self {
            repository: app.repository.display().to_string(),
            folder: app.folder.clone(),
            install: write_command(&app.install),
            install_when_changed: app.install_when_changed.join(", "),
            build: write_command(&app.build),
            build_when_changed: app.build_when_changed.join(", "),
            built_folders: app.built_folders.join(", "),
            start: write_command(&app.start),
            environment: environment.collect::<Vec<_>>().join("\n"),
            address: app.address.clone(),
            pages: app.pages.join(", "),
            browser: app.browser.clone(),
        }
    }
}

impl WrittenApp {
    /// The first page is `/` when none is given.
    pub fn read(&self) -> Result<WebApp, SetupProblem> {
        let mut pages = read_pages(&self.pages);
        if pages.is_empty() {
            pages.push("/".to_owned());
        }
        let folder = self.folder.trim().replace('\\', "/");
        let app = WebApp {
            repository: read_repository(self.repository.trim())?,
            folder: folder.trim_matches('/').to_owned(),
            install: read_command(&self.install)?,
            install_when_changed: read_list(&self.install_when_changed),
            build: read_command(&self.build)?,
            build_when_changed: read_list(&self.build_when_changed),
            built_folders: read_list(&self.built_folders),
            start: read_command(&self.start)?,
            environment: read_environment(&self.environment)?,
            address: self.address.trim().trim_end_matches('/').to_owned(),
            pages,
            browser: self.browser.clone(),
        };
        check(&app)?;
        Ok(app)
    }
}

/// A folder in it and another worktree of it stand for the repository itself, because that is how an app is found.
fn read_repository(written: &str) -> Result<PathBuf, SetupProblem> {
    let folder = Path::new(written);
    if !folder.is_dir() {
        return Err(SetupProblem::NoRepository(written.to_owned()));
    }
    repository_of(folder).map_err(|_| SetupProblem::NotInGit(written.to_owned()))
}

/// An agent doesn't know the values of the user, so those that it left out stay. The browser is up to the user.
pub fn with_own_values(mut proposed: WebApp, own: Option<&WebApp>) -> WebApp {
    let Some(own) = own else {
        proposed.browser.clear();
        return proposed;
    };
    proposed.browser.clone_from(&own.browser);
    for (name, value) in &own.environment {
        let kept = proposed.environment.entry(name.clone());
        kept.or_insert_with(|| value.clone());
    }
    proposed
}

/// Whether the app can be started like this.
pub fn check(app: &WebApp) -> Result<(), SetupProblem> {
    if !app.repository.is_dir() {
        let repository = app.repository.display().to_string();
        return Err(SetupProblem::NoRepository(repository));
    }
    if find_inside("", &app.folder).is_none() {
        return Err(SetupProblem::LeadsOut(app.folder.clone()));
    }
    let mut read = app.install_when_changed.iter();
    if let Some(out) = read.find(|file| find_inside(&app.folder, file).is_none()) {
        return Err(SetupProblem::LeadsOut(out.clone()));
    }
    let mut built = app.built_folders.iter();
    if let Some(path) = built.find(|name| name.contains(['/', '\\'])) {
        return Err(SetupProblem::NoName(path.clone()));
    }
    if app.start.is_empty() {
        return Err(SetupProblem::NoStart);
    }
    let mut texts = app.start.iter().chain(app.environment.values());
    if !texts.any(|text| text.contains("{port}")) {
        return Err(SetupProblem::NoPort);
    }
    let is_web = |start: &str| app.address.len() > start.len() && app.address.starts_with(start);
    if !is_web("http://") && !is_web("https://") {
        return Err(SetupProblem::NoAddress);
    }
    if let Some(page) = app.pages.iter().find(|page| !page.starts_with('/')) {
        return Err(SetupProblem::NoPage(page.clone()));
    }
    make_file_patterns(&app.build_when_changed)
        .map(drop)
        .map_err(|error| SetupProblem::Pattern(error.to_string()))
}

fn read_environment(text: &str) -> Result<BTreeMap<String, String>, SetupProblem> {
    let mut environment = BTreeMap::new();
    let mut rest = text;
    while !rest.is_empty() {
        let (line, after) = split_line(rest);
        if line.trim().is_empty() {
            rest = after;
            continue;
        }
        let no_value = || SetupProblem::NoValue(line.trim().to_owned());
        let (name, value) = line.split_once('=').ok_or_else(no_value)?;
        if name.trim().is_empty() {
            return Err(no_value());
        }
        let is_quoted = value.trim_start().starts_with('"');
        let (value, after) = if is_quoted {
            // The rest of it can be on the next lines.
            let quoted = rest[name.len() + 1..].trim_start();
            let (value, after) = read_quoted(quoted)
                .ok_or_else(|| SetupProblem::OpenQuote(line.trim().to_owned()))?;
            let (more, after) = split_line(after);
            if !more.trim().is_empty() {
                return Err(no_value());
            }
            (value, after)
        } else {
            (value.trim().to_owned(), after)
        };
        environment.insert(name.trim().to_owned(), value);
        rest = after;
    }
    Ok(environment)
}

fn split_line(text: &str) -> (&str, &str) {
    text.split_once('\n').unwrap_or((text, ""))
}

/// What is between the quotes, and what comes after them. Null when they are not closed.
fn read_quoted(text: &str) -> Option<(String, &str)> {
    let mut value = String::new();
    let mut letters = text.strip_prefix('"')?.chars();
    loop {
        match letters.next()? {
            '"' => return Some((value, letters.as_str())),
            '\\' if letters.as_str().starts_with(['"', '\\']) => value.extend(letters.next()),
            letter => value.push(letter),
        }
    }
}

/// Only with quotes when it would be read as something else without them.
fn write_value(value: &str) -> String {
    let is_plain = value.trim() == value && !value.contains('\n') && !value.starts_with('"');
    if is_plain {
        return value.to_owned();
    }
    let value = value.replace('\\', r"\\").replace('"', r#"\""#);
    format!("\"{value}\"")
}

/// Separated by commas or lines. A comma between braces is a part of a pattern, such as `{web,shared}/**`.
fn read_list(text: &str) -> Vec<String> {
    let mut open_braces = 0_usize;
    let parts = text.split(|letter| {
        match letter {
            '{' => open_braces += 1,
            '}' => open_braces = open_braces.saturating_sub(1),
            _ => {}
        }
        letter == '\n' || (letter == ',' && open_braces == 0)
    });
    let parts = parts.map(str::trim);
    let parts = parts.filter(|part| !part.is_empty());
    parts.map(ToOwned::to_owned).collect()
}

/// A page can have a comma in it. The next one starts with a slash, or after a space.
fn read_pages(text: &str) -> Vec<String> {
    let mut pages: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut is_first = true;
        for part in line.split(',') {
            let is_next = is_first || part.is_empty() || part.starts_with(['/', ' ']);
            match pages.last_mut() {
                Some(page) if !is_next => *page = format!("{page},{part}"),
                _ => pages.push(part.to_owned()),
            }
            is_first = false;
        }
    }
    let pages = pages.iter().map(|page| page.trim());
    let pages = pages.filter(|page| !page.is_empty());
    pages.map(ToOwned::to_owned).collect()
}

/// Words with a space in them have quotes around them. A backslash is only a part of a path.
fn read_command(text: &str) -> Result<Vec<String>, SetupProblem> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    for letter in text.chars() {
        match (letter, quote) {
            (_, Some(open)) if letter == open => quote = None,
            ('"' | '\'', None) => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            (_, None) if letter.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(letter),
        }
    }
    if quote.is_some() {
        return Err(SetupProblem::OpenQuote(text.to_owned()));
    }
    words.extend(word);
    Ok(words)
}

pub fn write_command(words: &[String]) -> String {
    let write = |word: &String| {
        let is_special = |letter: char| letter.is_whitespace() || matches!(letter, '\'' | '"');
        let needs_quotes = word.is_empty() || word.contains(is_special);
        match (needs_quotes, word.contains('"')) {
            (false, _) => word.clone(),
            // A single quote can't be between single quotes, so it gets double ones.
            (true, true) => format!("'{}'", word.replace('\'', r#"'"'"'"#)),
            (true, false) => format!("\"{word}\""),
        }
    };
    words.iter().map(write).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use std::process::Command;

    use tempfile::TempDir;

    use super::*;

    fn repository() -> TempDir {
        let folder = TempDir::new().unwrap();
        let mut git = Command::new("git");
        git.args(["init", "--quiet"]).current_dir(folder.path());
        assert!(git.status().unwrap().success());
        fs::create_dir(folder.path().join("inside")).unwrap();
        folder
    }

    #[test]
    fn a_folder_in_a_repository_stands_for_the_repository() {
        let repository = repository();
        let mut inside = written(&repository);
        inside.repository = repository.path().join("inside").display().to_string();

        assert_eq!(inside.read(), written(&repository).read());
        let elsewhere = TempDir::new().unwrap();
        inside.repository = elsewhere.path().display().to_string();
        assert_eq!(
            inside.read(),
            Err(SetupProblem::NotInGit(inside.repository.clone()))
        );
    }

    fn written(repository: &TempDir) -> WrittenApp {
        WrittenApp {
            repository: repository.path().display().to_string(),
            folder: "/packages/web/".to_owned(),
            install: "yarn install".to_owned(),
            build: r#"cmd /c "yarn build-package""#.to_owned(),
            built_folders: "dist".to_owned(),
            start: "yarn dev --port {port}".to_owned(),
            environment: "API=https://test/?a=b\n\nKEY = secret".to_owned(),
            address: "http://localhost:5173/".to_owned(),
            pages: "/, /map?at=1,2,/settings".to_owned(),
            ..Default::default()
        }
    }

    #[test]
    fn what_the_user_types_becomes_an_app_and_back() {
        let repository = repository();
        let app = written(&repository).read().unwrap();

        assert_eq!(app.folder, "packages/web");
        assert_eq!(app.build, ["cmd", "/c", "yarn build-package"]);
        assert_eq!(app.environment["API"], "https://test/?a=b");
        assert_eq!(app.environment["KEY"], "secret");
        assert_eq!(app.address, "http://localhost:5173");
        assert_eq!(app.pages, ["/", "/map?at=1,2", "/settings"]);
        assert_eq!(WrittenApp::from(&app).read().unwrap(), app);
    }

    #[test]
    fn a_value_stays_as_it_is() {
        let repository = repository();
        let mut app = written(&repository).read().unwrap();
        for value in [
            "-----BEGIN\nabc=\n\nEND=",
            " spaces around ",
            "\"quoted\"",
            "--a=\"b c\"",
            r"C:\new\",
            "two\nlines with \\ and \"",
            "",
        ] {
            app.environment.insert("KEY".to_owned(), value.to_owned());
            assert_eq!(WrittenApp::from(&app).read().unwrap(), app, "{value}");
        }

        let mut typed = written(&repository);
        typed.environment = "A = \"C:\\my dir\\file\nlast\"\nB=2".to_owned();
        let environment = typed.read().unwrap().environment;
        assert_eq!(environment["A"], "C:\\my dir\\file\nlast");
        assert_eq!(environment["B"], "2");
    }

    #[test]
    fn a_mistake_is_told_before_anything_runs() {
        let repository = repository();
        let problem_with = |change: fn(&mut WrittenApp)| {
            let mut written = written(&repository);
            change(&mut written);
            written.read().unwrap_err()
        };

        let missing = problem_with(|app| app.repository = "/not/here".to_owned());
        assert_eq!(missing, SetupProblem::NoRepository("/not/here".to_owned()));
        let elsewhere = problem_with(|app| app.folder = "web/../../other".to_owned());
        assert_eq!(
            elsewhere,
            SetupProblem::LeadsOut("web/../../other".to_owned())
        );
        let out = problem_with(|app| app.install_when_changed = "../../../a".to_owned());
        assert_eq!(out, SetupProblem::LeadsOut("../../../a".to_owned()));
        let path = problem_with(|app| app.built_folders = "web/dist".to_owned());
        assert_eq!(path, SetupProblem::NoName("web/dist".to_owned()));
        assert_eq!(problem_with(|app| app.start.clear()), SetupProblem::NoStart);
        let no_port = problem_with(|app| app.start = "yarn dev".to_owned());
        assert_eq!(no_port, SetupProblem::NoPort);
        let no_address = problem_with(|app| app.address = "localhost:5173".to_owned());
        assert_eq!(no_address, SetupProblem::NoAddress);
        let no_page = problem_with(|app| app.pages = "settings".to_owned());
        assert_eq!(no_page, SetupProblem::NoPage("settings".to_owned()));
        let open = problem_with(|app| app.install = "sh -c 'yarn".to_owned());
        assert_eq!(open, SetupProblem::OpenQuote("sh -c 'yarn".to_owned()));
        let no_value = problem_with(|app| app.environment = "KEY".to_owned());
        assert_eq!(no_value, SetupProblem::NoValue("KEY".to_owned()));
        let open = problem_with(|app| app.environment = "KEY=\"a\nB=2".to_owned());
        assert_eq!(open, SetupProblem::OpenQuote("KEY=\"a".to_owned()));
        let more = problem_with(|app| app.environment = "KEY=\"a\" b".to_owned());
        assert_eq!(more, SetupProblem::NoValue("KEY=\"a\" b".to_owned()));
    }

    #[test]
    fn an_agent_does_not_take_away_the_values_of_the_user() {
        let repository = repository();
        let mut own = written(&repository).read().unwrap();
        own.browser = "chrome".to_owned();
        let mut proposed = own.clone();
        proposed.browser = "other".to_owned();
        proposed.environment = [("API".to_owned(), "http://new".to_owned())].into();

        let merged = with_own_values(proposed.clone(), Some(&own));
        assert_eq!(merged.browser, "chrome");
        assert_eq!(merged.environment["API"], "http://new");
        assert_eq!(merged.environment["KEY"], "secret");
        assert_eq!(with_own_values(proposed, None).browser, "");
    }

    #[test]
    fn a_comma_in_a_pattern_does_not_split_it() {
        let patterns = read_list("{web,shared}/**, *.lock\nlast/*");
        assert_eq!(patterns, ["{web,shared}/**", "*.lock", "last/*"]);
    }

    #[test]
    fn words_with_spaces_and_quotes_stay_one_word() {
        for words in [
            vec!["sh", "-c", "a && b"],
            vec!["say", "it's"],
            vec!["say", "two\nlines"],
            vec!["say", "a \"b\" c"],
            vec!["sh", "-c", "echo 'a b' \"c d\" && it's"],
            vec![r"C:\My Tools\node.exe", ""],
        ] {
            let words: Vec<String> = words.into_iter().map(ToOwned::to_owned).collect();
            assert_eq!(read_command(&write_command(&words)).unwrap(), words);
        }
    }
}
