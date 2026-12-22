use std::fs;
use std::process::Command;

use offleash_core::index::{Index, Place};
use offleash_core::language::Languages;
use tempfile::TempDir;

const SERVICE: &str = "class ViewerService {
  private final ViewerRepository viewers;
  private final List<Email> emails;
  void create() {
    viewers.save();
    emails.save();
    check();
    new Viewer();
    first().save();
  }
  void check() {}
}";
const REPOSITORY: &str = "interface ViewerRepository {
  void save();
}";
const OTHER_REPOSITORY: &str = "interface PlanRepository {
  void save();
}";
const VIEWER: &str = "class Viewer {
  private String slug;
}";

#[test]
fn a_variable_leads_to_the_method_of_its_type() {
    assert_eq!(definitions(5), ["ViewerRepository.java:2"]);
}

#[test]
fn a_type_from_a_library_leads_nowhere() {
    assert_eq!(definitions(6), [""; 0]);
}

#[test]
fn an_imported_type_from_a_library_leads_nowhere() {
    let mut index = viewer_index();
    index.update_file(
        "Page.java",
        "import java.util.List;
class Page { void show() { List.save(); } }",
    );

    assert_eq!(definitions_in(&index, "Page.java", 2), [""; 0]);
}

#[test]
fn a_method_named_like_a_type_is_not_a_new_object() {
    let mut index = viewer_index();
    index.update_file(
        "ViewerTest.java",
        "class ViewerTest { void test() { Viewer(); }\n Viewer Viewer() { return null; } }",
    );

    assert_eq!(
        definitions_in(&index, "ViewerTest.java", 1),
        ["ViewerTest.java:2"]
    );
}

#[test]
fn a_variable_without_a_written_type_gives_every_method_with_that_name() {
    let mut index = viewer_index();
    index.update_file(
        "Page.java",
        "class Page { void show() { var viewers = load(); viewers.save(); } }",
    );

    assert_eq!(
        definitions_in(&index, "Page.java", 1),
        ["PlanRepository.java:2", "ViewerRepository.java:2"]
    );
}

#[test]
fn a_library_type_in_rust_leads_nowhere() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file(
        "repo.rs",
        "struct Repo;
impl Repo { fn new() -> Self { Vec::new() } }
fn open() { Repo::new(); }",
    );

    assert_eq!(definitions_in(&index, "repo.rs", 2), [""; 0]);
    assert_eq!(definitions_in(&index, "repo.rs", 3), ["repo.rs:2"]);
}

#[test]
fn a_call_stays_within_its_language_family() {
    let mut index = viewer_index();
    index.update_file("save.ts", "function save() {}");
    index.update_file("Form.tsx", "function Form() { save(); }");

    assert_eq!(definitions_in(&index, "Form.tsx", 1), ["save.ts:1"]);
}

#[test]
fn a_call_without_receiver_leads_to_the_own_class() {
    assert_eq!(definitions(7), ["ViewerService.java:11"]);
}

#[test]
fn a_new_object_leads_to_its_class_when_it_has_no_constructor() {
    assert_eq!(definitions(8), ["Viewer.java:1"]);
}

#[test]
fn an_unknown_receiver_gives_every_method_with_that_name() {
    assert_eq!(
        definitions(9),
        ["PlanRepository.java:2", "ViewerRepository.java:2"]
    );
}

#[test]
fn a_generated_getter_leads_to_its_field() {
    let mut index = viewer_index();
    index.update_file(
        "Page.java",
        "class Page { void show(Viewer viewer) { viewer.getSlug(); } }",
    );

    assert_eq!(definitions_in(&index, "Page.java", 1), ["Viewer.java:2"]);
}

#[test]
fn finds_the_callers_of_a_method() {
    let index = viewer_index();
    let method = &index.files()["PlanRepository.java"].methods[0];

    assert_eq!(
        shown(index.find_callers("PlanRepository.java", method)),
        ["ViewerService.java:9"]
    );
}

#[test]
fn a_call_links_to_its_method_and_a_method_to_its_callers() {
    let index = viewer_index();

    // `    viewers.save();` and `  void save();`
    assert_eq!(index.find_link("ViewerService.java", 5, 12), Some(12..16));
    assert_eq!(
        shown(index.follow_link("ViewerService.java", 5, 15)),
        ["ViewerRepository.java:2"]
    );
    assert_eq!(index.find_link("ViewerRepository.java", 2, 7), Some(7..11));
    assert_eq!(
        shown(index.follow_link("ViewerRepository.java", 2, 7)),
        ["ViewerService.java:5", "ViewerService.java:9"]
    );
}

#[test]
fn there_is_no_link_beside_a_name_or_on_a_call_into_a_library() {
    let index = viewer_index();

    assert_eq!(index.find_link("ViewerService.java", 5, 11), None);
    assert_eq!(index.find_link("ViewerService.java", 5, 16), None);
    assert_eq!(index.find_link("ViewerService.java", 6, 11), None);
    assert_eq!(
        shown(index.follow_link("ViewerService.java", 6, 11)),
        [""; 0]
    );
}

#[test]
fn an_updated_file_replaces_what_was_known_about_it() {
    let mut index = viewer_index();

    index.update_file(
        "ViewerRepository.java",
        "interface ViewerRepository {\n\n  void save();\n}",
    );
    assert_eq!(
        definitions_in(&index, "ViewerService.java", 5),
        ["ViewerRepository.java:3"]
    );

    index.remove_file("ViewerRepository.java");
    assert_eq!(definitions_in(&index, "ViewerService.java", 5), [""; 0]);
}

#[test]
fn reads_a_repository_without_its_ignored_files() {
    let folder = TempDir::new().unwrap();
    fs::write(folder.path().join(".gitignore"), "build/").unwrap();
    fs::write(folder.path().join("Viewer.java"), VIEWER).unwrap();
    fs::create_dir(folder.path().join("build")).unwrap();
    fs::write(folder.path().join("build/Copy.java"), VIEWER).unwrap();
    let is_created = Command::new("git")
        .arg("-C")
        .arg(folder.path())
        .args(["init", "--quiet"])
        .status()
        .unwrap()
        .success();
    assert!(is_created);

    let index = Index::of_repository(folder.path(), Languages::load().unwrap()).unwrap();

    assert_eq!(index.files().keys().collect::<Vec<_>>(), ["Viewer.java"]);
}

fn viewer_index() -> Index {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("ViewerService.java", SERVICE);
    index.update_file("ViewerRepository.java", REPOSITORY);
    index.update_file("PlanRepository.java", OTHER_REPOSITORY);
    index.update_file("Viewer.java", VIEWER);
    index
}

fn definitions(line: usize) -> Vec<String> {
    definitions_in(&viewer_index(), "ViewerService.java", line)
}

/// Looks up the last call on the line.
fn definitions_in(index: &Index, path: &str, line: usize) -> Vec<String> {
    let call = index.files()[path]
        .calls
        .iter()
        .rfind(|call| call.line == line)
        .unwrap();
    shown(index.find_definitions(path, call))
}

fn shown(places: Vec<Place>) -> Vec<String> {
    places
        .iter()
        .map(|place| format!("{}:{}", place.path, place.line))
        .collect()
}
