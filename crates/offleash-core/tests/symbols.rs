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
