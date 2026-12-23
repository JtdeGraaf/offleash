use offleash_core::changes::FileChange;
use offleash_core::moved::{MovedCode, MovedPiece, find_moved_code};
use offleash_core::settings::SettingsFile;
use tempfile::TempDir;

const AREA: [&str; 5] = [
    "double area() {",
    "    double width = right - left;",
    "    double height = bottom - top;",
    "    return width * height;",
    "}",
];

#[test]
fn finds_code_that_moved_to_another_file_with_another_indentation() {
    let indented = AREA.map(|line| format!("    {line}"));
    let changes = [
        change("Room.java", &[" class Room {"], &removed(&AREA)),
        change("Shape.java", &[" class Shape {", " "], &added(&indented)),
    ];

    assert_eq!(
        find(&changes),
        [moved("Room.java", "Shape.java", &[(2, 3, 5)])]
    );
}

#[test]
fn a_line_that_changed_during_the_move_is_left_out() {
    let mut new = AREA;
    new[3] = "    return Math.abs(width * height);";
    let mut old = AREA.to_vec();
    let more = [
        "void clear() {",
        "    left = right = top = bottom = 0;",
        "}",
    ];
    old.extend(more);
    let mut new = new.to_vec();
    new.extend(more);
    let changes = [
        change("Room.java", &[], &removed(&old)),
        change("Shape.java", &[], &added(&new)),
    ];

    assert_eq!(
        find(&changes),
        [moved("Room.java", "Shape.java", &[(1, 1, 3), (5, 5, 4)])]
    );
}

#[test]
fn every_line_moves_only_once_and_to_where_most_of_it_went() {
    let changes = [
        change("Room.java", &[], &removed(&AREA)),
        change("Part.java", &[], &added(&AREA[..4])),
        change("Whole.java", &[], &added(&AREA)),
    ];

    assert_eq!(
        find(&changes),
        [moved("Room.java", "Whole.java", &[(1, 1, 5)])]
    );
}

#[test]
fn says_nothing_about_code_that_stayed_or_is_too_short_or_generated() {
    let mut wrapped = removed(&AREA);
    wrapped.push("+if (isOpen) {".to_owned());
    wrapped.extend(added(&AREA.map(|line| format!("    {line}"))));
    wrapped.push("+}".to_owned());
    assert_eq!(find(&[change("Room.java", &[], &wrapped)]), []);

    let short = ["}", "", "return 0;", "}"];
    let changes = [
        change("Room.java", &[], &removed(&short)),
        change("Shape.java", &[], &added(&short)),
    ];
    assert_eq!(find(&changes), []);

    let mut generated = [
        change("Room.java", &[], &removed(&AREA)),
        change("Shape.java", &[], &added(&AREA)),
    ];
    generated[1].is_generated = true;
    assert_eq!(find(&generated), []);
}

fn find(changes: &[FileChange]) -> Vec<MovedCode> {
    let settings = SettingsFile::in_folder(TempDir::new().unwrap().path())
        .read()
        .unwrap();
    find_moved_code(changes, &settings.moved_code)
}

fn moved(from: &str, to: &str, pieces: &[(usize, usize, usize)]) -> MovedCode {
    MovedCode {
        from_path: from.to_owned(),
        to_path: to.to_owned(),
        pieces: pieces
            .iter()
            .map(|&(old_line, new_line, count)| MovedPiece {
                old_line,
                new_line,
                count,
            })
            .collect(),
    }
}

fn removed(lines: &[impl AsRef<str>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| format!("-{}", line.as_ref()))
        .collect()
}

fn added(lines: &[impl AsRef<str>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| format!("+{}", line.as_ref()))
        .collect()
}

/// The unchanged lines come first.
fn change(path: &str, unchanged: &[&str], changed: &[String]) -> FileChange {
    let mut patch = format!("--- a/{path}\n+++ b/{path}\n@@ -1,9 +1,9 @@\n");
    for line in unchanged
        .iter()
        .copied()
        .chain(changed.iter().map(String::as_str))
    {
        patch.push_str(line);
        patch.push('\n');
    }
    FileChange {
        path: path.to_owned(),
        patch,
        changed_at: None,
        is_generated: false,
    }
}
