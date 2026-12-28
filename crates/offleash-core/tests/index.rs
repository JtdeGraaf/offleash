use std::collections::BTreeSet;
use std::fs;
use std::process::Command;

use offleash_core::index::{Index, IndexUpdate, Place};
use offleash_core::language::Languages;
use offleash_core::version::Version;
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
fn a_variable_of_another_function_tells_nothing_about_a_call() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("review.rs", "impl Review {\n fn undo(&self) {}\n}");
    index.update_file(
        "view.rs",
        "fn keys() {
 on_key(|review| review.undo());
}
fn show(review: &Entity<Review>) {
 review.undo();
}",
    );

    assert_eq!(definitions_in(&index, "view.rs", 2), ["review.rs:2"]);
    // An entity is from a library.
    assert_eq!(definitions_in(&index, "view.rs", 5), [""; 0]);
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
fn a_new_object_leads_to_its_constructor_in_every_language() {
    for (file, class, call) in [
        (
            "Viewer.java",
            "class Viewer {\n  Viewer() {}\n}",
            "class Page { void show() { new Viewer(); } }",
        ),
        (
            "Viewer.cs",
            "class Viewer {\n  Viewer() {}\n}",
            "class Page { void Show() { new Viewer(); } }",
        ),
        (
            "viewer.ts",
            "class Viewer {\n  constructor() {}\n}",
            "function show() { new Viewer(); }",
        ),
    ] {
        let mut index = Index::new(Languages::load().unwrap());
        let page = file.replace("iewer", "iewerPage");
        index.update_file(file, class);
        index.update_file(&page, call);

        assert_eq!(definitions_in(&index, &page, 1), [format!("{file}:2")]);
        let constructor = &index.files()[file].methods[0];
        assert_eq!(
            shown(index.find_callers(file, constructor)),
            [format!("{page}:1")]
        );
    }
}

#[test]
fn a_type_that_can_be_empty_still_counts() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("viewer.ts", "class Viewer {\n  close() {}\n}");
    index.update_file("plan.ts", "class Plan {\n  close() {}\n}");
    index.update_file(
        "page.ts",
        "function show(viewer: Viewer | null | undefined) { viewer.close(); }",
    );

    assert_eq!(definitions_in(&index, "page.ts", 1), ["viewer.ts:2"]);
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
    assert_eq!(links(&index, "ViewerService.java", 5), [(12, 16)]);
    assert_eq!(
        shown(index.follow_link("ViewerService.java", 5, 15).places),
        ["ViewerRepository.java:2"]
    );
    assert_eq!(links(&index, "ViewerRepository.java", 2), [(7, 11)]);
    assert_eq!(
        shown(index.follow_link("ViewerRepository.java", 2, 7).places),
        ["ViewerService.java:5", "ViewerService.java:9"]
    );
}

#[test]
fn there_is_no_link_beside_a_name_or_on_a_call_into_a_library() {
    let index = viewer_index();

    for beside in [11, 16] {
        assert_eq!(
            shown(index.follow_link("ViewerService.java", 5, beside).places),
            [""; 0]
        );
    }
    assert_eq!(links(&index, "ViewerService.java", 6), []);
    assert_eq!(
        shown(index.follow_link("ViewerService.java", 6, 11).places),
        [""; 0]
    );
}

#[test]
fn a_type_leads_to_its_declaration_and_that_to_where_it_is_used() {
    let cases = [
        (
            "rs",
            "struct Plan;\nimpl Plan {}",
            "fn show(plan: &Plan) {}\nfn load() -> Vec<Plan> {}",
        ),
        (
            "java",
            "class Plan {}\n",
            "class Page {\n void show(Plan plan) {} }",
        ),
        (
            "cs",
            "class Plan {}\n",
            "class Page {\n void Show(Plan plan) {} }",
        ),
        (
            "ts",
            "type Plan = { id: string }\n",
            "\nfunction show(plan: Plan) {}",
        ),
    ];
    for (ending, declaring, using) in cases {
        let (plan, page) = (format!("plan.{ending}"), format!("page.{ending}"));
        let mut index = Index::new(Languages::load().unwrap());
        index.update_file(&plan, declaring);
        index.update_file(&page, using);
        let line = if ending == "rs" { 1 } else { 2 };
        let code = using.lines().nth(line - 1).unwrap();
        let used_at = code.find("Plan").unwrap();

        let declared = index.follow_link(&page, line, used_at);
        assert_eq!(shown(declared.places), [format!("{plan}:1")]);
        assert!(!declared.is_guess);

        let declared_at = declaring.find("Plan").unwrap();
        let used = shown(index.follow_link(&plan, 1, declared_at).places);
        if ending == "rs" {
            assert_eq!(used, ["page.rs:1", "page.rs:2", "plan.rs:2"]);
        } else {
            assert_eq!(used, [format!("{page}:2")]);
        }
    }
}

#[test]
fn a_type_from_a_library_is_no_link() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("page.rs", "impl String {}\nfn show(name: String) {}");

    assert_eq!(links(&index, "page.rs", 2), [(3, 7)]);
}

#[test]
fn a_type_in_the_same_file_comes_before_others_with_its_name() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("other.rs", "struct Row;");
    index.update_file("page.rs", "struct Row;\nfn show(row: Row) {}");

    let target = index.follow_link("page.rs", 2, 13);
    assert_eq!(shown(target.places), ["page.rs:1"]);
    let used = index.follow_link("other.rs", 1, 7);
    assert_eq!(shown(used.places), [""; 0]);
}

#[test]
fn a_method_found_by_its_name_only_is_a_guess() {
    let mut index = viewer_index();
    index.update_file(
        "Page.java",
        "class Page { void show() { first().check(); } }",
    );

    let target = index.follow_link("Page.java", 1, 35);
    assert!(target.is_guess);
    assert_eq!(shown(target.places), ["ViewerService.java:11"]);
}

#[test]
fn a_call_leads_to_the_closest_inherited_method() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file(
        "Base.java",
        "class Base {\n void save() {}\n void load() {}\n}",
    );
    index.update_file(
        "Page.java",
        "class Page extends Base<Row> {\n void save() {}\n}",
    );
    index.update_file(
        "SubPage.java",
        "class SubPage extends app.Page {\n void go() { load(); }\n}",
    );
    index.update_file(
        "Use.java",
        "class Use { SubPage page;\n void a() { page.save(); }\n void b() { page.load(); }\n}",
    );

    assert_eq!(definitions_in(&index, "Use.java", 2), ["Page.java:2"]);
    assert_eq!(definitions_in(&index, "Use.java", 3), ["Base.java:3"]);
    assert_eq!(definitions_in(&index, "SubPage.java", 2), ["Base.java:3"]);
}

#[test]
fn usages_include_calls_through_an_interface_in_every_language() {
    for (ending, interface, class, other_class, caller) in [
        (
            "java",
            "interface Store {\n void save();\n}",
            "class Disk implements Store {\n public void save() {}\n}",
            "class Cloud implements Store {\n public void save() {}\n}",
            "class Use { Store store;\n void a() { store.save(); }\n}",
        ),
        (
            "cs",
            "interface Store {\n void save();\n}",
            "class Disk : Base, Store {\n public void save() {}\n}",
            "record Cloud(int X) : Store {\n public void save() {}\n}",
            "class Use { Store store;\n void a() { store.save(); }\n}",
        ),
        (
            "ts",
            "abstract class Store {\n save() {}\n}",
            "class Disk extends Store {\n save() {}\n}",
            "class Cloud extends Store {\n save() {}\n}",
            "class Use { store: Store;\n a() { this.store.save(); }\n}",
        ),
        (
            "rs",
            "trait Store {\n fn save(&self);\n}",
            "impl Store for Disk {\n fn save(&self) {}\n}",
            "impl<T> stores::Store for Cloud<T> {\n fn save(&self) {}\n}",
            "fn a(store: &dyn Store) {\n store.save();\n}",
        ),
    ] {
        let mut index = Index::new(Languages::load().unwrap());
        for (name, source) in [
            ("store", interface),
            ("disk", class),
            ("cloud", other_class),
            ("use", caller),
        ] {
            index.update_file(&format!("{name}.{ending}"), source);
        }
        let usages = |name: &str| {
            let path = format!("{name}.{ending}");
            shown(index.find_callers(&path, &index.files()[&path].methods[0]))
        };

        let through_interface = [format!("use.{ending}:2")];
        assert_eq!(usages("disk"), through_interface, "{ending}");
        assert_eq!(usages("cloud"), through_interface, "{ending}");
        assert_eq!(usages("store"), through_interface, "{ending}");
    }
}

#[test]
fn a_call_on_one_class_is_no_usage_of_its_sibling() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("Store.java", "interface Store {\n void save();\n}");
    index.update_file(
        "Disk.java",
        "class Disk implements Store {\n public void save() {}\n}",
    );
    index.update_file(
        "Cloud.java",
        "class Cloud implements Store {\n public void save() {}\n}",
    );
    index.update_file(
        "Use.java",
        "class Use { Disk disk;\n void a() { disk.save(); }\n}",
    );
    let usages = |path: &str| shown(index.find_callers(path, &index.files()[path].methods[0]));

    assert_eq!(usages("Cloud.java"), [""; 0]);
    assert_eq!(usages("Disk.java"), ["Use.java:2"]);
    assert_eq!(usages("Store.java"), ["Use.java:2"]);
}

#[test]
fn a_call_on_a_property_of_another_object_leads_to_the_type_of_the_property() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("Stock.cs", "class Stock {\n void Count() {}\n}");
    index.update_file("Desk.cs", "class Desk {\n void Count() {}\n}");
    index.update_file("Room.cs", "class Room { public Stock Stock { get; } }");
    index.update_file(
        "Shop.cs",
        "class Shop : Room { public string Name { get; } }",
    );
    index.update_file(
        "Use.cs",
        "class Use { void A(Shop shop) {
 shop.Stock.Count();
 shop.Name.Count();
 other.Stock2.Count();
 System.Math.Count();
} }",
    );

    assert_eq!(definitions_in(&index, "Use.cs", 2), ["Stock.cs:2"]);
    // A string is from a library.
    assert_eq!(definitions_in(&index, "Use.cs", 3), [""; 0]);
    // Nothing is known about this one, so it can be both.
    let both = ["Desk.cs:2", "Stock.cs:2"];
    assert_eq!(definitions_in(&index, "Use.cs", 4), both);
    assert_eq!(definitions_in(&index, "Use.cs", 5), [""; 0]);
}

#[test]
fn a_place_is_listed_once_when_a_variable_is_named_like_its_type() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file("Stock.cs", "class Stock {\n void Count() {}\n}");
    index.update_file(
        "Use.cs",
        "class Use { Stock Stock;\n void A() { Stock.Count(); }\n}",
    );

    assert_eq!(definitions_in(&index, "Use.cs", 2), ["Stock.cs:2"]);
}

#[test]
fn types_that_inherit_from_each_other_do_not_go_round_forever() {
    let mut index = Index::new(Languages::load().unwrap());
    index.update_file(
        "Loop.java",
        "class A extends B { void go() {\n save(); }\n}\nclass B extends A {}",
    );

    assert_eq!(definitions_in(&index, "Loop.java", 2), [""; 0]);
}

#[test]
fn takes_over_moved_folders_new_and_deleted_files() {
    let folder = TempDir::new().unwrap();
    let root = folder.path();
    let is_created = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["init", "--quiet"])
        .status()
        .unwrap()
        .success();
    assert!(is_created);
    fs::create_dir(root.join("old")).unwrap();
    fs::write(root.join("old/Viewer.java"), VIEWER).unwrap();
    fs::write(root.join("old.java"), "class Old {}").unwrap();
    fs::write(root.join("Gone.java"), "class Gone {}").unwrap();
    let mut index =
        Index::of_repository(root, &Version::Worktree, Languages::load().unwrap()).unwrap();

    fs::rename(root.join("old"), root.join("moved")).unwrap();
    fs::remove_file(root.join("Gone.java")).unwrap();
    fs::write(root.join("New.java"), "class New {}").unwrap();
    let changed: BTreeSet<String> = ["old", "moved", "Gone.java", "New.java", "notes.txt"]
        .map(str::to_owned)
        .into();
    index.take_over(IndexUpdate::read(root, &changed, &index.languages()));

    assert_eq!(
        index.files().keys().collect::<Vec<_>>(),
        ["New.java", "moved/Viewer.java", "old.java"]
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

    let index = Index::of_repository(
        folder.path(),
        &Version::Worktree,
        Languages::load().unwrap(),
    )
    .unwrap();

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

/// The first column of each link, and the one after its last.
fn links(index: &Index, path: &str, line: usize) -> Vec<(usize, usize)> {
    let links = index.find_links(path, line);
    links.map(|columns| (columns.start, columns.end)).collect()
}
