use offleash_core::changes::FileChange;
use offleash_core::index::Index;
use offleash_core::language::Languages;
use offleash_core::outline::{Declaration, outline_changes, pick_telling};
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
