use offleash_core::index::{Index, Place};
use offleash_core::language::Languages;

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
    index.add_file(
        "Page.java",
        "import java.util.List;
class Page { void show() { List.save(); } }",
    );

    assert_eq!(definitions_in(&index, "Page.java", 2), [""; 0]);
}

#[test]
fn a_method_named_like_a_type_is_not_a_new_object() {
    let mut index = viewer_index();
    index.add_file(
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
    index.add_file(
        "Page.java",
        "class Page { void show() { var viewers = load(); viewers.save(); } }",
    );

    assert_eq!(
        definitions_in(&index, "Page.java", 1),
        ["PlanRepository.java:2", "ViewerRepository.java:2"]
    );
}

#[test]
fn a_call_stays_within_its_language_family() {
    let mut index = viewer_index();
    index.add_file("save.ts", "function save() {}");
    index.add_file("Form.tsx", "function Form() { save(); }");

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

fn viewer_index() -> Index {
    let mut index = Index::new(Languages::load().unwrap());
    index.add_file("ViewerService.java", SERVICE);
    index.add_file("ViewerRepository.java", REPOSITORY);
    index.add_file("PlanRepository.java", OTHER_REPOSITORY);
    index.add_file("Viewer.java", VIEWER);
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
