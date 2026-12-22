use std::path::Path;

use offleash_core::language::Languages;
use offleash_core::symbols::{Receiver, Symbols, read_symbols};

#[test]
fn reads_java() {
    let symbols = read(
        "SharedViewerService.java",
        "class SharedViewerService {
  SharedViewerService(Clock clock) {}
  void create(Email email) {
    this.viewers.save(new SharedViewer(email));
    emails.stream().map(Email::normalise).toList();
    check(email);
  }
}",
    );

    assert_eq!(
        methods(&symbols),
        [
            "SharedViewerService.SharedViewerService 2-2",
            "SharedViewerService.create 3-7"
        ]
    );
    assert_eq!(
        calls(&symbols),
        [
            "create: this.viewers.save 4",
            "create: SharedViewer 4",
            "create: emails.stream 5",
            "create: ?.map 5",
            "create: Email.normalise 5",
            "create: ?.toList 5",
            "create: check 6",
        ]
    );
}

#[test]
fn reads_typescript() {
    let symbols = read(
        "share.ts",
        "export const createShareLink = async (id: string) => {
  await api.post(id);
};
function open() { createShareLink('1'); }
class Links { copy() { return new Link(); } }
open();",
    );

    assert_eq!(
        methods(&symbols),
        ["createShareLink 1-3", "open 4-4", "Links.copy 5-5"]
    );
    assert_eq!(
        calls(&symbols),
        [
            "createShareLink: api.post 2",
            "open: createShareLink 4",
            "copy: Link 5",
            "-: open 6"
        ]
    );
}

#[test]
fn reads_components_in_markup_as_calls() {
    let symbols = read(
        "ShareDialog.tsx",
        "function ShareDialog() { return <div><CopyButton /><Panel>{label()}</Panel></div>; }",
    );

    assert_eq!(
        calls(&symbols),
        [
            "ShareDialog: CopyButton 1",
            "ShareDialog: Panel 1",
            "ShareDialog: label 1"
        ]
    );
}

#[test]
fn reads_csharp() {
    let symbols = read(
        "Sprint.cs",
        "record Sprint {
  public void Land() { board.Clear(); Find<Ticket>(); feature?.Install(); new Release<int>(); }
}",
    );

    assert_eq!(methods(&symbols), ["Sprint.Land 2-2"]);
    assert_eq!(
        calls(&symbols),
        [
            "Land: board.Clear 2",
            "Land: Find 2",
            "Land: ?.Install 2",
            "Land: Release 2"
        ]
    );
}

#[test]
fn reads_rust() {
    let symbols = read(
        "git.rs",
        "impl Repo<Local> {
  fn status(&self) { self.git.read(); Command::new(\"git\"); parse::<Status>(); }
}
fn main() { status(); }",
    );

    assert_eq!(methods(&symbols), ["Repo.status 2-2", "main 4-4"]);
    assert_eq!(
        calls(&symbols),
        [
            "status: self.git.read 2",
            "status: Command.new 2",
            "status: parse 2",
            "main: status 4"
        ]
    );
}

#[test]
fn keeps_reading_after_a_mistake_in_the_code() {
    let symbols = read(
        "Half.java",
        "class Half { void typing() { save( } void done() { load(); } }",
    );

    assert!(calls(&symbols).contains(&"done: load 1".to_owned()));
}

#[test]
fn knows_no_language_for_other_files() {
    let languages = Languages::load().unwrap();

    assert!(languages.for_file(Path::new("README.md")).is_none());
}

fn read(file_name: &str, source: &str) -> Symbols {
    let languages = Languages::load().unwrap();
    read_symbols(languages.for_file(Path::new(file_name)).unwrap(), source)
}

fn methods(symbols: &Symbols) -> Vec<String> {
    symbols
        .methods
        .iter()
        .map(|method| {
            let type_prefix = method
                .type_name
                .as_ref()
                .map_or(String::new(), |name| format!("{name}."));
            format!(
                "{type_prefix}{} {}-{}",
                method.name, method.first_line, method.last_line
            )
        })
        .collect()
}

fn calls(symbols: &Symbols) -> Vec<String> {
    symbols
        .calls
        .iter()
        .map(|call| {
            let caller = call
                .caller
                .map_or("-", |index| symbols.methods[index].name.as_str());
            let receiver = match &call.receiver {
                Receiver::Nothing => String::new(),
                Receiver::Named(name) => format!("{name}."),
                Receiver::Expression => "?.".to_owned(),
            };
            format!("{caller}: {receiver}{} {}", call.name, call.line)
        })
        .collect()
}
