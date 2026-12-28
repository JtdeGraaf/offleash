use std::collections::BTreeSet;

use offleash_core::index::Index;
use offleash_core::language::Languages;
use offleash_core::named_places::{LinkedText, link_names};

#[test]
fn a_file_is_found_by_the_end_of_its_path_and_its_line() {
    let found = link("Start at Cart.java:3, then src/mail/Mail.java. Not read.me.");

    assert_eq!(
        names(&found),
        [
            ("Cart.java:3", "src/cart/Cart.java", Some(3)),
            ("src/mail/Mail.java", "src/mail/Mail.java", None),
        ]
    );
    assert!(found.unknown.is_empty());
}

#[test]
fn code_is_found_by_its_name_but_an_ordinary_word_is_not_a_link() {
    let found = link("Look at addTotal and Cart.addTotal(), total() too. Then clear the total.");

    let line = |line| ("src/cart/Cart.java", Some(line));
    let places: Vec<_> = names(&found)
        .into_iter()
        .map(|(name, path, line)| (name, (path, line)))
        .collect();
    assert_eq!(
        places,
        [
            ("addTotal", line(2)),
            ("Cart.addTotal()", line(2)),
            ("total()", line(3)),
        ]
    );
}

#[test]
fn backticks_make_any_word_a_name_and_are_left_out() {
    let found = link("Now `clear` empties `Cart`. See `Basket` and `a + b`.");

    assert_eq!(found.text, "Now clear empties Cart. See Basket and a + b.");
    assert_eq!(
        names(&found),
        [
            ("clear", "src/cart/Cart.java", Some(4)),
            ("Cart", "src/cart/Cart.java", Some(1)),
        ]
    );
    assert_eq!(found.unknown, ["Basket"]);
}

#[test]
fn a_name_in_two_files_is_only_a_link_when_the_text_is_about_one_of_them() {
    let text = "Look at send_all";
    assert_eq!(names(&link(text)), []);

    let found = link_about(text, &["src/mail/Mail.java"]);

    assert_eq!(names(&found), [("send_all", "src/mail/Mail.java", Some(2))]);
}

#[test]
fn a_file_name_means_the_first_of_the_files_the_text_is_about() {
    let index = Index::new(Languages::load().unwrap());
    let paths = ["src/cart.rs", "tests/cart.rs"].map(str::to_owned);
    let changed = BTreeSet::from(paths.clone());

    let of_group = link_names("See `cart.rs`", &index, &paths, &changed);
    let of_all = link_names("See `cart.rs`", &index, &[], &changed);

    assert_eq!(names(&of_group), [("cart.rs", "src/cart.rs", None)]);
    assert_eq!(names(&of_all), []);
}

#[test]
fn a_single_backtick_stays_and_other_letters_are_no_problem() {
    let found = link("Één ` met ü: Cart.java:1…");

    assert_eq!(found.text, "Één ` met ü: Cart.java:1…");
    assert_eq!(
        names(&found),
        [("Cart.java:1", "src/cart/Cart.java", Some(1))]
    );
}

fn link(text: &str) -> LinkedText {
    link_about(text, &[])
}

fn link_about(text: &str, closest: &[&str]) -> LinkedText {
    let mut index = Index::new(Languages::load().unwrap());
    let cart = "class Cart {\n    void addTotal() {}\n    int total() { return 1; }\n    void clear() {}\n}\n";
    index.update_file("src/cart/Cart.java", cart);
    index.update_file(
        "src/mail/Mail.java",
        "class Mail {\n    void send_all() {}\n}\n",
    );
    index.update_file(
        "src/sms/Sms.java",
        "class Sms {\n    void send_all() {}\n}\n",
    );
    let changed: BTreeSet<String> = index.files().keys().cloned().collect();
    let closest: Vec<String> = closest.iter().map(|&path| path.to_owned()).collect();
    link_names(text, &index, &closest, &changed)
}

/// The text of each link, and where it goes.
fn names(linked: &LinkedText) -> Vec<(&str, &str, Option<usize>)> {
    let links = linked.links.iter();
    links
        .map(|link| {
            let name = &linked.text[link.range.clone()];
            (name, link.path.as_str(), link.line)
        })
        .collect()
}
