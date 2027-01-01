use offleash_core::arrangement::ArrangedGroup;
use offleash_core::changes::FileChange;
use offleash_core::groups::{
    Group, GroupKind, GroupPlace, Grouping, find_next_to_review, group_changes, join_groups,
    number_groups,
};
use offleash_core::index::Index;
use offleash_core::language::Languages;
use offleash_core::settings::SettingsFile;
use tempfile::TempDir;

#[test]
fn finishing_goes_on_to_what_still_needs_a_look() {
    let kinds = [
        GroupKind::Settings,
        GroupKind::Code,
        GroupKind::Code,
        GroupKind::Generated,
    ];
    let is_reviewed = |number| number == 1;

    assert_eq!(find_next_to_review(&kinds, 1, is_reviewed), Some(2));
    assert_eq!(find_next_to_review(&kinds, 3, is_reviewed), Some(0));
    assert_eq!(find_next_to_review(&kinds[3..], 0, |_| false), None);
    assert_eq!(find_next_to_review(&[], 0, |_| false), None);
}

#[test]
fn groups_with_the_same_title_in_two_repositories_are_one() {
    let (code, arranged, docs) = (GroupKind::Code, GroupKind::Arranged, GroupKind::Docs);
    let database = vec![(arranged, "Discounts"), (docs, "Documentation")];
    let backend = vec![(code, "Order"), (arranged, "Discounts"), (code, "Order")];
    let web = vec![(code, "Documentation"), (docs, "Documentation")];
    let places = |joined: Vec<Vec<GroupPlace>>| -> Vec<Vec<(usize, usize)>> {
        let joined = joined.iter();
        let as_numbers = |place: &GroupPlace| (place.review, place.group);
        joined
            .map(|places| places.iter().map(as_numbers).collect())
            .collect()
    };

    assert_eq!(
        places(join_groups(&[database, backend.clone(), web])),
        [
            vec![(0, 0), (1, 1)],
            vec![(1, 0)],
            vec![(1, 2)],
            vec![(2, 0)],
            vec![(0, 1), (2, 1)],
        ]
    );
    let alone = places(join_groups(&[backend]));
    assert_eq!(alone, [vec![(0, 0)], vec![(0, 1)], vec![(0, 2)]]);
}

#[test]
fn only_groups_with_an_order_get_a_number() {
    let kinds = [
        GroupKind::Code,
        GroupKind::Settings,
        GroupKind::Arranged,
        GroupKind::Generated,
    ];

    let numbers = number_groups(&kinds.map(group_of_kind));

    assert_eq!(numbers, [Some(1), None, Some(2), None]);
}

fn group_of_kind(kind: GroupKind) -> Group {
    Group {
        kind,
        names: Vec::new(),
        note: None,
        unnamed_files: 0,
        folder: String::new(),
        paths: vec!["a".to_owned()],
    }
}

#[test]
fn screens_come_before_what_they_use_and_tests_go_with_their_code() {
    let groups = groups_of(&[
        new_file(
            "backend/src/main/shares/ShareService.java",
            &java(
                "ShareService",
                "ShareStore store; void share() { store.save(); }",
            ),
        ),
        new_file(
            "backend/src/main/shares/ShareStore.java",
            &java("ShareStore", "void save() {}"),
        ),
        new_file(
            "backend/src/test/shares/ShareStoreTest.java",
            &java(
                "ShareStoreTest",
                "void saves() { new ShareStore().save(); }",
            ),
        ),
        new_file(
            "frontend/src/ShareDialog.tsx",
            "export function ShareDialog() {}\n",
        ),
    ]);

    assert_eq!(
        outline(&groups),
        [
            "Code ShareDialog: ShareDialog.tsx",
            "Code ShareService, ShareStore: ShareService.java ShareStore.java ShareStoreTest.java",
        ]
    );
}

#[test]
fn different_work_in_one_change_becomes_different_groups() {
    let long = |name: &str| java(name, &"void step() {}\n".repeat(120));
    let groups = groups_of(&[
        new_file("app/orders/OrderPage.java", &long("OrderPage")),
        new_file(
            "app/orders/OrderList.java",
            &java("OrderList", "OrderPage page;"),
        ),
        new_file("app/invoices/InvoicePage.java", &long("InvoicePage")),
        new_file(
            "app/invoices/InvoiceList.java",
            &java("InvoiceList", "InvoicePage page;"),
        ),
    ]);

    assert_eq!(
        outline(&groups),
        [
            "Code InvoicePage: InvoiceList.java InvoicePage.java",
            "Code OrderPage: OrderList.java OrderPage.java",
        ]
    );
}

#[test]
fn every_file_is_in_exactly_one_group_and_small_settings_come_first() {
    let changes = [
        new_file("app/Page.java", &java("Page", "")),
        new_file("app/other/PageHelp.md", "text\n"),
        new_file("app/i18n/nl.json", "{}\n"),
        new_file("app/logo.svg", "<svg/>\n"),
        edited("pom.xml", "-<version>3</version>\n+<version>2</version>\n"),
        edited("app/Old.java", "-// old\n+// new\n"),
        generated("yarn.lock"),
        new_file("src/test/LonelyTest.java", &java("LonelyTest", "")),
    ];

    let groups = groups_of(&changes);

    assert_eq!(
        outline(&groups),
        [
            "Code Page: Page.java",
            "Settings: pom.xml",
            "OtherTests: LonelyTest.java",
            "Assets: logo.svg",
            "Docs: PageHelp.md",
            "Translations: nl.json",
            "NoCode: Old.java",
            "Generated: yarn.lock",
        ]
    );
    let mut paths: Vec<&str> = groups
        .iter()
        .flat_map(|group| group.paths.iter().map(String::as_str))
        .collect();
    paths.sort_unstable();
    let mut expected: Vec<&str> = changes.iter().map(|change| change.path.as_str()).collect();
    expected.sort_unstable();
    assert_eq!(paths, expected);
}

#[test]
fn a_folder_with_capitals_and_a_language_without_an_index_are_still_known() {
    let groups = groups_of(&[
        new_file("game/Locales/ui.csv", "ok,OK\n"),
        new_file("tools/report.py", "print(1)\n"),
        new_file("app/Latest.java", &java("Latest", "")),
        new_file("lib/room.dart", "class Room {}\n"),
    ]);

    assert_eq!(
        outline(&groups),
        [
            "Code Latest: Latest.java",
            "Code room: room.dart",
            "Code report: report.py",
            "Translations: ui.csv",
        ]
    );
}

#[test]
fn a_test_goes_with_the_file_it_is_named_after() {
    let body = |name: &str| format!("export class {name} {{}}\n");
    let groups = groups_of(&[
        new_file("a/one/orders.controller.ts", &body("OrdersController")),
        new_file("b/two/orders.service.ts", &body("OrdersService")),
        new_file("b/two/orders.service.spec.ts", "test();\n"),
        new_file("c/three/index.ts", &body("Three")),
        new_file("d/four/index.ts", &body("Four")),
        new_file("d/four/index.test.ts", "test();\n"),
    ]);

    let groups = outline(&groups);
    for together in [
        "orders.service.ts orders.service.spec.ts",
        "index.ts index.test.ts",
    ] {
        assert!(
            groups.iter().any(|group| group.contains(together)),
            "{groups:?}"
        );
    }
}

#[test]
fn work_across_projects_in_the_top_folder_is_one_group() {
    let groups = groups_of(&[
        new_file(
            "Shop.Api/OrderController.java",
            &java("OrderController", "OrderService service;"),
        ),
        new_file("Shop.Core/OrderService.java", &java("OrderService", "")),
    ]);

    assert_eq!(
        outline(&groups),
        ["Code OrderController, OrderService: OrderController.java OrderService.java"]
    );
}

#[test]
fn database_changes_and_settings_are_easy_to_miss() {
    let changes = [
        new_file("app/Page.java", &java("Page", "")),
        new_file(
            "app/resources/db/migration/V2__rooms.sql",
            "DROP TABLE rooms;\n",
        ),
        edited("pom.xml", "-<version>3</version>\n+<version>2</version>\n"),
    ];

    assert_eq!(
        arrange(&changes, &[]).easy_to_miss,
        ["app/resources/db/migration/V2__rooms.sql", "pom.xml"]
    );
}

#[test]
fn only_comments_imports_and_layout_need_no_careful_reading_in_every_language() {
    for (path, change) in [
        (
            "A.java",
            "-import a.B;\n+import a.C;\n+/** What it is. */\n",
        ),
        ("a.ts", "-import { b } from './b'\n+// Why it is.\n"),
        ("A.cs", "-using A.B;\n+/// <summary>What it is.</summary>\n"),
        ("a.rs", "-use a::b;\n+//! What it is.\n"),
        ("b.rs", "-fn  a() {}\n+fn a()  {}\n"),
    ] {
        let kinds: Vec<GroupKind> = groups_of(&[edited(path, change)])
            .iter()
            .map(|group| group.kind)
            .collect();
        assert_eq!(kinds, [GroupKind::NoCode], "{path}");
    }
}

#[test]
fn real_changes_are_never_put_away_as_quiet() {
    for (path, change) in [
        (
            "code_after_comment.java",
            "-int a = 1; // one\n+int a = 2; // one\n",
        ),
        ("pointer.rs", "-*count = 1;\n+*count = 5;\n"),
        (
            "space_in_text.java",
            "-String a = \"a b\";\n+String a = \"ab\";\n",
        ),
        (
            "comment_in_text.ts",
            "-const a = 'http://a'\n+const a = 'http://b'\n",
        ),
        ("only_gone.java", "-check(user);\n"),
        ("capitals.java", "-is(\"Admin\");\n+is(\"admin\");\n"),
        ("spaces.java", "-is(\"a  b\");\n+is(\"a b\");\n"),
        ("indent.py", "-    return 1\n+        return 1\n"),
        ("package-info.java", "-@NullMarked\n package a;\n"),
        ("index.ts", "+export { a } from './a'\n"),
        ("effect.ts", "+import './polyfill'\n"),
        ("public.rs", "+pub use a::b;\n"),
    ] {
        let kinds: Vec<GroupKind> = groups_of(&[edited(path, change)])
            .iter()
            .map(|group| group.kind)
            .collect();
        assert_eq!(kinds, [GroupKind::Code], "{path}");
    }
}

#[test]
fn the_same_small_edit_in_many_files_is_one_group() {
    let rename = |name: &str| {
        edited(
            &format!("app/{name}.java"),
            "-Dennis boss;\n+Manager boss;\n",
        )
    };
    let mut changes = vec![
        new_file("app/Manager.java", &java("Manager", "")),
        rename("One"),
        rename("Two"),
        rename("Three"),
    ];
    assert!(!kinds_of(&changes).contains(&GroupKind::RepeatedEdit));

    changes.push(rename("Four"));
    assert_eq!(
        outline(&groups_of(&changes)),
        [
            "Code Manager: Manager.java",
            "RepeatedEdit: Four.java One.java Three.java Two.java",
        ]
    );
}

#[test]
fn another_type_or_value_in_many_files_is_not_a_rename() {
    for edit in [
        "-int size;\n+Integer size;\n",
        "-Action<TextKey> said;\n+Action<ChatLine> said;\n",
        "-claim(\"org\");\n+claim(\"workspace\");\n",
        "-wait(5);\n+wait(50);\n",
    ] {
        // Both types are still there.
        let mut changes = vec![
            new_file("app/TextKey.java", &java("TextKey", "")),
            new_file("app/ChatLine.java", &java("ChatLine", "")),
        ];
        changes.extend(
            ["One", "Two", "Three", "Four"].map(|name| edited(&format!("app/{name}.java"), edit)),
        );
        let kinds = kinds_of(&changes);
        assert!(
            kinds.iter().all(|kind| *kind == GroupKind::Code),
            "{edit}: {kinds:?}"
        );
    }
}

#[test]
fn a_repeated_edit_that_adds_or_widens_something_stays_in_sight() {
    let names = ["One", "Two", "Three", "Four"];
    let widened = names.map(|name| {
        edited(
            &format!("app/{name}.java"),
            "-allow(\"/api/viewer/**\");\n+allow(\"/api/*/viewer/**\");\n",
        )
    });
    assert_eq!(kinds_of(&widened), [GroupKind::Code]);

    let added = names.map(|name| edited(&format!("app/{name}.java"), "+skipCheck();\n"));
    assert_eq!(kinds_of(&added), [GroupKind::Code]);
}

#[test]
fn a_database_script_goes_with_the_class_of_its_table() {
    let long = |name: &str| java(name, &"int x;\n".repeat(200));
    let groups = groups_of(&[
        new_file("app/viewers/SharedViewer.java", &long("SharedViewer")),
        new_file("app/plans/FloorPlan.java", &long("FloorPlan")),
        new_file(
            "app/resources/db/V1__viewers.sql",
            "CREATE TABLE IF NOT EXISTS shared_viewers (id INT);\n",
        ),
    ]);

    assert_eq!(
        outline(&groups),
        [
            "Code FloorPlan: FloorPlan.java",
            "Code SharedViewer: SharedViewer.java V1__viewers.sql",
        ]
    );
}

#[test]
fn an_edit_that_changes_what_was_edited_last_moves_nothing() {
    let mut changes = [
        new_file("app/OnePage.java", &java("OnePage", "")),
        new_file("app/TwoPage.java", &java("TwoPage", "OnePage one;")),
    ];
    let before = groups_of(&changes);

    changes.reverse();

    assert_eq!(groups_of(&changes), before);
}

#[test]
fn arranged_groups_keep_their_order_and_no_file_gets_lost() {
    let changes = [
        new_file("app/OnePage.java", &java("OnePage", "TwoPage two;")),
        new_file("app/TwoPage.java", &java("TwoPage", "")),
        new_file("app/Late.java", &java("Late", "")),
        edited("pom.xml", "-<version>3</version>\n+<version>2</version>\n"),
        edited("app.properties", "-a=1\n+a=2\n"),
    ];
    let group = |title: &str, paths: &[&str]| ArrangedGroup {
        title: title.to_owned(),
        note: Some(format!("About {title}")),
        paths: paths.iter().map(|path| (*path).to_owned()).collect(),
    };
    let own = arrange(&changes, &[]);

    let grouping = arrange(
        &changes,
        &[
            group("Second page", &["app/TwoPage.java", "pom.xml"]),
            group("First page", &["app/Gone.java", "app/OnePage.java"]),
            group("Reverted", &["app/Gone2.java"]),
        ],
    );

    assert_eq!(
        outline(&grouping.groups),
        [
            "Arranged Second page: TwoPage.java pom.xml",
            "Arranged First page: OnePage.java",
            "Code Late: Late.java",
            "Settings: app.properties",
        ]
    );
    assert_eq!(
        grouping.groups[0].note.as_deref(),
        Some("About Second page")
    );
    assert_eq!(grouping.easy_to_miss, ["app.properties", "pom.xml"]);
    assert_eq!(own.easy_to_miss, grouping.easy_to_miss);
}

#[test]
fn rust_tests_in_a_file_beside_the_code_are_tests() {
    let changes = [
        new_file("shell/tests.rs", "fn opens() { open_door(); }\n"),
        new_file("shell/door.rs", "pub fn open_door() {}\n"),
    ];

    assert_eq!(
        outline(&groups_of(&changes)),
        ["Code door: door.rs tests.rs"]
    );
}

#[test]
fn no_changes_give_no_groups() {
    assert_eq!(groups_of(&[]), []);
}

fn kinds_of(changes: &[FileChange]) -> Vec<GroupKind> {
    groups_of(changes).iter().map(|group| group.kind).collect()
}

fn groups_of(changes: &[FileChange]) -> Vec<Group> {
    arrange(changes, &[]).groups
}

fn arrange(changes: &[FileChange], arranged: &[ArrangedGroup]) -> Grouping {
    let mut index = Index::new(Languages::load().unwrap());
    for change in changes {
        let source: String = change
            .patch
            .lines()
            .skip_while(|line| !line.starts_with("@@"))
            .skip(1)
            .filter(|line| !line.starts_with('-'))
            .map(|line| format!("{}\n", &line[1..]))
            .collect();
        index.update_file(&change.path, &source);
    }
    let data = TempDir::new().unwrap();
    let settings = SettingsFile::in_folder(data.path()).read().unwrap();
    group_changes(&index, changes, &settings, arranged)
}

/// The kind, the names and the files without their folders.
fn outline(groups: &[Group]) -> Vec<String> {
    groups
        .iter()
        .map(|group| {
            let title = format!("{:?} {}", group.kind, group.names.join(", "));
            let files: Vec<&str> = group
                .paths
                .iter()
                .map(|path| path.rsplit('/').next().unwrap())
                .collect();
            format!("{}: {}", title.trim_end(), files.join(" "))
        })
        .collect()
}

fn java(name: &str, body: &str) -> String {
    format!("class {name} {{\n{body}\n}}\n")
}

fn new_file(path: &str, source: &str) -> FileChange {
    let lines: String = source.lines().map(|line| format!("+{line}\n")).collect();
    let count = source.lines().count();
    change(
        path,
        format!(
            "new file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{count} @@\n{lines}"
        ),
    )
}

fn edited(path: &str, lines: &str) -> FileChange {
    let count = |sign: char| lines.lines().filter(|line| !line.starts_with(sign)).count();
    change(
        path,
        format!(
            "--- a/{path}\n+++ b/{path}\n@@ -1,{} +1,{} @@\n{lines}",
            count('+'),
            count('-')
        ),
    )
}

fn generated(path: &str) -> FileChange {
    FileChange {
        is_generated: true,
        ..edited(path, "-1\n+2\n")
    }
}

fn change(path: &str, patch: String) -> FileChange {
    FileChange {
        path: path.to_owned(),
        patch,
        changed_at: None,
        is_generated: false,
    }
}
