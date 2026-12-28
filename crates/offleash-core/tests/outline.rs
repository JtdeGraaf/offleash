use offleash_core::changes::FileChange;
use offleash_core::index::Index;
use offleash_core::language::Languages;
use offleash_core::moved::find_moved_code;
use offleash_core::outline::{Declaration, Fate, join_moved, outline_changes, pick_telling};
use offleash_core::settings::SettingsFile;
use tempfile::TempDir;

const CART: &str = " class Cart {
-    int total;
+    long total;
     // The total.
     int total() {
-        return total;
+        // Never below zero.
+        return Math.max(0, total);
     }
     // Next.
+    void apply(
+        Discount discount,
+        Date now
+    ) {
+        Runnable later = new Runnable() {
+            public void run() {}
+        };
+    }
-    void clear() {
-        total = 0;
-    }
     void print() {
+        // Later.
     }
     void open() {
-        go();
+            go();
     }
 }
";

#[test]
fn tells_what_is_new_changed_and_gone_in_the_order_of_the_file() {
    assert_eq!(
        outline("src/Cart.java", CART),
        [
            "Changed 1 class Cart",
            "Changed 4 int total()",
            "New 9 void apply(Discount discount, Date now)",
            "Gone 8 void clear()",
        ]
    );
}

#[test]
fn a_method_that_moved_to_another_file_is_told_once() {
    let method = "void pay() {\n    takeMoneyFromTheCard();\n    sendTheReceiptToTheBuyer();\n    closeTheOrderOfToday();\n}\n";
    let marked = |mark: char| -> String {
        let lines = method.lines();
        lines.map(|line| format!("{mark}    {line}\n")).collect()
    };
    let change = |path: &str, header: &str, code: String| FileChange {
        path: path.to_owned(),
        patch: format!("{header}\n class A {{\n{code} }}\n"),
        changed_at: None,
        is_generated: false,
    };
    let changes = [
        change("Cart.java", "@@ -1,7 +1,2 @@", marked('-')),
        change("Desk.java", "@@ -1,2 +1,7 @@", marked('+')),
    ];
    let data = TempDir::new().unwrap();
    let settings = SettingsFile::in_folder(data.path()).read().unwrap();
    let index = Index::new(Languages::load().unwrap());

    let mut outline = outline_changes(&index, &changes, &settings);
    join_moved(
        &mut outline,
        &find_moved_code(&changes, &settings.moved_code),
    );

    assert!(outline["Cart.java"].iter().all(|one| one.is_type));
    let moved: Vec<&Fate> = outline["Desk.java"].iter().map(|one| &one.fate).collect();
    assert_eq!(moved, [&Fate::Moved("Cart.java".to_owned())]);
}

#[test]
fn a_method_with_the_same_name_as_another_is_new_on_its_own() {
    let patch = " class Cart {
+    void add(int count) {
+        add();
+    }
     void add() {
     }
 }
";

    assert_eq!(
        outline("src/Cart.java", patch),
        ["New 2 void add(int count)"]
    );
}

#[test]
fn a_changed_name_line_is_a_change_and_not_a_new_method() {
    let patch = " class Cart {
-    void add() {
+    void add(int count) {
     }
 }
";

    assert_eq!(
        outline("src/Cart.java", patch),
        ["Changed 2 void add(int count)"]
    );
}

#[test]
fn a_type_that_is_opened_more_than_once_is_told_once() {
    let patch = "\
+struct Cart(u32);
+impl Cart {
+    fn total(&self) -> u32 {
+        self.0
+    }
+}
";

    assert_eq!(
        outline("src/cart.rs", patch),
        ["New 1 struct Cart(u32)", "New 3 fn total(&self) -> u32"]
    );
}

#[test]
fn of_a_deleted_type_only_the_type_is_told() {
    let patch = "-class Cart {\n-    void add() {\n-    }\n-}\n";

    assert_eq!(outline("src/Cart.java", patch), ["Gone 1 class Cart"]);
}

#[test]
fn tests_and_files_without_code_have_nothing_to_tell() {
    let patch = "+class CartTest {\n+    void adds() {\n+    }\n+}\n";

    assert_eq!(outline("src/test/CartTest.java", patch), [""; 0]);
    assert_eq!(outline("src/cart.txt", patch), [""; 0]);
}

#[test]
fn the_most_telling_ones_keep_their_order() {
    let all = read("src/Cart.java", CART);

    let picked = pick_telling(all.clone(), 2, |one| one);

    assert_eq!(picked, [all[1].clone(), all[2].clone()]);
    assert_eq!(pick_telling(all.clone(), 10, |one| one), all);
}

fn outline(path: &str, lines: &str) -> Vec<String> {
    let found = read(path, lines).into_iter();
    let as_text = |one: Declaration| format!("{:?} {} {}", one.fate, one.line, one.code);
    found.map(as_text).collect()
}

fn read(path: &str, lines: &str) -> Vec<Declaration> {
    let change = FileChange {
        path: path.to_owned(),
        patch: format!("--- a/{path}\n+++ b/{path}\n@@ -1 +1 @@\n{lines}"),
        changed_at: None,
        is_generated: false,
    };
    let folder = TempDir::new().unwrap();
    let settings = SettingsFile::in_folder(folder.path()).read().unwrap();
    let index = Index::new(Languages::load().unwrap());
    let mut found = outline_changes(&index, &[change], &settings);
    found.remove(path).unwrap_or_default()
}
