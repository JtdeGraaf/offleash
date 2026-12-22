use offleash_core::changes::FileChange;
use offleash_core::flow::{Flow, Step, work_out_flow};
use offleash_core::index::Index;
use offleash_core::language::Languages;

const CONTROLLER: &str = "import app.Service;
class Controller {
  Service service;
  void create() { check(); service.save(); }
  void check() { log(); }
  void log() {}
}";
const SERVICE: &str = "interface Service {
  void save();
}";
const DISK_SERVICE: &str = "class DiskService implements Service {
  public void save() { new Store().write(); }
}";
const STORE: &str = "class Store {
  void write() {}
  void clear() {}
}";
const STORE_TEST: &str = "class StoreTest {
  void writes() { new Store().write(); }
}";

#[test]
fn steps_follow_the_calls_through_interfaces_with_tests_beside_their_code() {
    let flow = flow_of(&[
        ("a/DiskService.java", DISK_SERVICE),
        ("a/Service.java", SERVICE),
        ("a/Store.java", STORE),
        ("src/test/StoreTest.java", STORE_TEST),
        ("z/Controller.java", CONTROLLER),
        ("README.md", "text"),
    ]);

    assert_eq!(
        outline(&flow),
        [
            "Controller.create [z/Controller.java]",
            "  Service.save [a/Service.java]",
            "  DiskService.save [a/DiskService.java]",
            "    Store.write [a/Store.java, src/test/StoreTest.java]",
            "Store.clear [a/Store.java]",
        ]
    );
    let rest: Vec<&str> = flow
        .rest
        .iter()
        .map(|change| change.path.as_str())
        .collect();
    assert_eq!(rest, ["README.md"]);
}

#[test]
fn every_changed_line_is_in_the_flow_exactly_once() {
    let files = [
        ("a/DiskService.java", DISK_SERVICE),
        ("a/Service.java", SERVICE),
        ("a/Store.java", STORE),
        ("src/test/StoreTest.java", STORE_TEST),
        ("z/Controller.java", CONTROLLER),
        ("README.md", "text"),
    ];

    let flow = flow_of(&files);

    let parts = flow.steps.iter().flat_map(|step| &step.parts);
    let mut shown: Vec<String> = parts.chain(&flow.rest).flat_map(changed_lines).collect();
    shown.sort();
    let mut expected: Vec<String> = files
        .iter()
        .flat_map(|(path, source)| changed_lines(&added(path, source)))
        .collect();
    expected.sort();
    assert_eq!(shown, expected);
}

#[test]
fn counts_callers_that_did_not_change_and_notices_missing_tests() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("Store.java", STORE);
    index.update_file(
        "Old.java",
        "class Old { Store store;\n void a() { store.write(); }\n void b() { store.write(); }\n}",
    );
    index.update_file("StoreTest.java", STORE_TEST);

    let flow = work_out_flow(&index, &[added("Store.java", STORE)]);

    let marks: Vec<_> = flow
        .steps
        .iter()
        .map(|step| {
            (
                step.name.as_str(),
                step.callers,
                step.callers_outside,
                step.has_test,
            )
        })
        .collect();
    assert_eq!(
        marks,
        [("Store.write", 2, 2, true), ("Store.clear", 0, 0, false)]
    );
}

#[test]
fn a_call_on_something_unknown_is_no_caller_but_may_be_a_test() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("Store.java", "class Store {\n void write() {}\n}");
    index.update_file("Old.java", "class Old { void a() { first().write(); } }");
    index.update_file(
        "StoreTest.java",
        "class StoreTest { void a() { first().write(); } }",
    );

    let change = added("Store.java", "class Store {\n void write() {}\n}");
    let step = work_out_flow(&index, &[change]).steps.remove(0);

    assert_eq!((step.callers, step.has_test), (0, true));
}

#[test]
fn methods_that_call_each_other_are_not_lost() {
    let flow = flow_of(&[
        ("A.java", "class A { B b;\n void a() { b.b(); }\n}"),
        ("B.java", "class B { A a;\n void b() { a.a(); }\n}"),
    ]);

    assert_eq!(outline(&flow), ["A.a [A.java]", "  B.b [B.java]"]);
}

#[test]
fn tests_that_are_calls_go_with_the_code_they_call() {
    let flow = flow_of(&[
        ("save.ts", "export function save() {}\n"),
        ("save.test.ts", "test('saves', () => {\n  save()\n})\n"),
    ]);

    assert_eq!(outline(&flow), ["save [save.ts, save.test.ts]"]);
    assert_eq!(flow.rest, []);
}

#[test]
fn tests_inside_a_rust_file_are_no_steps_of_their_own() {
    let flow = flow_of(&[(
        "src/save.rs",
        "fn save() {}\n#[cfg(test)]\nmod tests {\n  #[test]\n  fn saves() { run(); }\n  fn run() { save(); }\n}\n",
    )]);

    assert_eq!(outline(&flow), ["save [src/save.rs]"]);
    assert_eq!(flow.rest, []);
}

fn flow_of(files: &[(&str, &str)]) -> Flow {
    let mut index = Index::new(Languages::load().unwrap());
    for (path, source) in files {
        index.update_file(path, source);
    }
    let changes: Vec<FileChange> = files
        .iter()
        .map(|(path, source)| added(path, source))
        .collect();
    work_out_flow(&index, &changes)
}

fn added(path: &str, source: &str) -> FileChange {
    let lines: Vec<String> = source.lines().map(|line| format!("+{line}\n")).collect();
    FileChange {
        path: path.to_owned(),
        patch: format!(
            "--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{} @@\n{}",
            lines.len(),
            lines.concat()
        ),
        changed_at: None,
        is_generated: false,
    }
}

fn outline(flow: &Flow) -> Vec<String> {
    let describe = |step: &Step| {
        let paths: Vec<&str> = step.parts.iter().map(|part| part.path.as_str()).collect();
        format!(
            "{}{} [{}]",
            "  ".repeat(step.depth),
            step.name,
            paths.join(", ")
        )
    };
    flow.steps.iter().map(describe).collect()
}

/// With the path and the line number, so a line shown at the wrong place counts as wrong.
fn changed_lines(change: &FileChange) -> Vec<String> {
    let mut lines = Vec::new();
    let mut number = 0;
    for line in change.patch.lines() {
        if let Some((_, start)) = line
            .strip_prefix("@@")
            .and_then(|hunk| hunk.split_once('+'))
        {
            number = start.split(',').next().unwrap().parse().unwrap();
        } else if line.starts_with('+') && number > 0 {
            lines.push(format!("{}:{number} {line}", change.path));
            number += 1;
        }
    }
    lines
}
