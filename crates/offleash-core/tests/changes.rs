mod repository;

use std::fs;
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, SystemTime};

use offleash_core::changes::{ChangeStart, Changes, Edit, FileChange, read_changes};
use offleash_core::comments::Side;
use offleash_core::git::{GitError, read_git};
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;
use tempfile::TempDir;

use repository::{commit, run_git, run_git_with_input, worktree_with_one_commit};

#[test]
fn read_changes_covers_commits_and_edits_since_the_branch_started() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("notes.txt"), "second").unwrap();
    commit(folder);
    fs::write(folder.join("notes.txt"), "third").unwrap();

    let changes = read(folder, "base").unwrap();

    assert_eq!(changed_lines(&changes), ["-first", "+third"]);
}

#[test]
fn every_piece_of_changed_code_has_one_start() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join("notes.txt"), "one\ntwo\nthree\n").unwrap();
    commit(folder);
    fs::write(folder.join("notes.txt"), "1\n1b\ntwo\nthree\nfour\n").unwrap();

    let starts = read(folder, "HEAD").unwrap()[0].change_starts();

    let start = |side, line, new_line| ChangeStart {
        side,
        line,
        new_line,
    };
    assert_eq!(starts, [start(Side::Old, 1, 1), start(Side::New, 5, 5)]);
}

#[test]
fn a_long_piece_of_new_code_also_stops_at_what_it_declares() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join("new.txt"), "line\n".repeat(20)).unwrap();
    let change = &read(folder, "HEAD").unwrap()[0];

    assert_eq!(change.added_lines(), [Range { start: 1, end: 21 }]);
    let stops = |declared: &[usize]| -> Vec<usize> {
        let stops = change.places_to_stop(declared, 5).into_iter();
        stops.map(|stop| stop.new_line).collect()
    };
    assert_eq!(stops(&[]), [1]);
    // Too close to the start, and too close to the one before it.
    assert_eq!(stops(&[3, 6, 8, 11, 40]), [1, 6, 11]);
}

#[test]
fn read_changes_leaves_out_what_happened_on_the_base_later() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["switch", "--quiet", "--create", "base"]);
    fs::write(folder.join("notes.txt"), "on the base").unwrap();
    commit(folder);
    run_git(folder, &["switch", "--quiet", "-"]);

    assert_eq!(read(folder, "base").unwrap(), []);
}

#[test]
fn read_changes_ignores_the_users_diff_settings() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["config", "diff.noprefix", "true"]);
    run_git(folder, &["config", "color.diff", "always"]);
    fs::write(folder.join("notes.txt"), "second").unwrap();

    let changes = read(folder, "HEAD").unwrap();

    assert!(
        changes[0]
            .patch
            .starts_with("diff --git a/notes.txt b/notes.txt\n")
    );
    assert_eq!(changed_lines(&changes), ["-first", "+second"]);
}

#[test]
fn read_changes_shows_text_in_an_old_encoding() {
    let worktree = worktree_with_one_commit();
    fs::write(worktree.path().join("notes.txt"), b"caf\xe9").unwrap();

    let changes = read(worktree.path(), "HEAD").unwrap();

    assert_eq!(changed_lines(&changes), ["-first", "+caf\u{fffd}"]);
}

#[test]
fn a_file_with_an_odd_name_is_in_the_list() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    // Windows can't have such files on disk, but a branch from elsewhere can.
    let names = [
        "a \"b\".txt",
        "back\\slash.txt",
        "new\nline.txt",
        "caf\u{e9}.txt",
        "end\"",
    ];
    let blob = read_git(folder, &["rev-parse", "HEAD:notes.txt"]).unwrap();
    let entries: String = names
        .iter()
        .map(|name| format!("100644 blob {}\t{name}\0", blob.trim_end()))
        .collect();
    let tree = run_git_with_input(folder, &["mktree", "-z"], &entries);
    let commit = run_git_with_input(folder, &["commit-tree", &tree, "-p", "HEAD"], "odd");
    let version = Version::Branch {
        name: "odd".to_owned(),
        commit,
    };

    let changes = read_version(folder, &version, "HEAD").unwrap();

    let mut paths: Vec<&str> = changes.iter().map(|file| file.path.as_str()).collect();
    paths.retain(|path| *path != "notes.txt");
    paths.sort_unstable();
    let mut expected = names;
    expected.sort_unstable();
    assert_eq!(paths, expected);
}

#[test]
fn a_branch_with_a_file_name_in_an_old_encoding_still_shows_its_files() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    let blob = read_git(folder, &["rev-parse", "HEAD:notes.txt"]).unwrap();
    let entries = format!(
        "100644 blob {0}\tnotes.txt\0100644 blob {0}\tcaf",
        blob.trim_end()
    );
    let entries = [entries.as_bytes(), b"\xe9.txt\0"].concat();
    let tree = run_git_with_input(folder, &["mktree", "-z"], entries);
    let commit = run_git_with_input(folder, &["commit-tree", &tree, "-p", "HEAD"], "odd");
    let version = Version::Branch {
        name: "odd".to_owned(),
        commit,
    };

    let changes = read_version(folder, &version, "HEAD").unwrap();
    let files = version.list_files(folder).unwrap();

    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, "caf\u{fffd}.txt");
    assert_eq!(files, ["caf\u{fffd}.txt", "notes.txt"]);
}

/// Only Linux can have such a file on disk.
#[cfg(target_os = "linux")]
#[test]
fn a_new_file_with_a_name_in_an_old_encoding_does_not_hide_the_others() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join(OsStr::from_bytes(b"caf\xe9.txt")), "one").unwrap();
    fs::write(folder.join("new.txt"), "two").unwrap();

    let changes = read(folder, "HEAD").unwrap();
    let files = Version::Worktree.list_files(folder).unwrap();

    let mut paths: Vec<&str> = changes.iter().map(|file| file.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["caf\u{fffd}.txt", "new.txt"]);
    assert_eq!(files, ["caf\u{fffd}.txt", "new.txt", "notes.txt"]);
}

/// Only Windows lets a program do that.
#[cfg(windows)]
#[test]
fn a_new_file_that_another_program_keeps_to_itself_is_in_the_list() {
    use std::os::windows::fs::OpenOptionsExt as _;

    let worktree = worktree_with_one_commit();
    let path = worktree.path().join("locked.txt");
    let _locked = fs::File::options()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .open(path)
        .unwrap();

    let changes = read(worktree.path(), "HEAD").unwrap();

    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, "locked.txt");
}

#[test]
fn another_repository_inside_is_not_a_file_until_it_is_added() {
    let (worktree, inner) = (worktree_with_one_commit(), worktree_with_one_commit());
    let folder = worktree.path();
    let source = inner.path().to_str().unwrap();
    run_git(folder, &["config", "diff.submodule", "log"]);
    run_git(folder, &["clone", "--quiet", source, "inner"]);
    assert_eq!(read(folder, "HEAD").unwrap(), []);

    run_git(
        folder,
        &["-c", "advice.addEmbeddedRepo=false", "add", "inner"],
    );

    let changes = read(folder, "HEAD").unwrap();
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].path, "inner");
}

fn changed_lines(changes: &[FileChange]) -> Vec<&str> {
    changes
        .iter()
        .flat_map(|file| file.patch.lines())
        .filter(|line| line.starts_with(['-', '+']))
        .filter(|line| !line.starts_with("---") && !line.starts_with("+++"))
        .collect()
}

#[test]
fn read_changes_has_new_files_that_were_never_added() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join(".gitignore"), "*.log\n").unwrap();
    fs::write(folder.join("a new file.txt"), "one\ntwo").unwrap();
    fs::write(folder.join("debug.log"), "noise").unwrap();
    fs::write(folder.join("logo.png"), [1, 0, 2]).unwrap();
    fs::write(folder.join("empty.txt"), "").unwrap();

    let changes = read(folder, "HEAD").unwrap();

    let paths: Vec<&str> = changes.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(
        paths,
        [".gitignore", "a new file.txt", "empty.txt", "logo.png"]
    );
    assert_eq!(changed_lines(&changes), ["+*.log", "+one", "+two"]);
}

/// Making a link to a file needs extra rights on Windows.
#[cfg(unix)]
#[test]
fn a_new_link_shows_where_it_leads_and_not_the_file_there() {
    let (worktree, elsewhere) = (worktree_with_one_commit(), TempDir::new().unwrap());
    let secret = elsewhere.path().join("secret.txt");
    fs::write(&secret, "secret").unwrap();
    std::os::unix::fs::symlink(&secret, worktree.path().join("link.txt")).unwrap();

    let changes = read(worktree.path(), "HEAD").unwrap();

    let target = secret.to_str().unwrap();
    assert_eq!(changed_lines(&changes), [format!("+{target}")]);
}

#[test]
fn a_file_git_no_longer_tracks_is_one_change() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("new.txt"), "new").unwrap();
    commit(folder);
    run_git(folder, &["rm", "--quiet", "--cached", "new.txt"]);

    let changes = read(folder, "base").unwrap();

    let paths: Vec<&str> = changes.iter().map(|change| change.path.as_str()).collect();
    assert_eq!(paths, ["new.txt"]);
}

#[test]
fn read_changes_knows_the_path_of_every_kind_of_change() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join("old name.txt"), "a\nb\nc\n").unwrap();
    fs::write(folder.join("gone.txt"), "gone\n").unwrap();
    fs::write(folder.join("a logo.png"), [1, 0, 2]).unwrap();
    fs::write(folder.join("caf\u{e9}.txt"), "one\n").unwrap();
    commit(folder);
    run_git(folder, &["mv", "old name.txt", "new name.txt"]);
    fs::remove_file(folder.join("gone.txt")).unwrap();
    fs::write(folder.join("a logo.png"), [1, 0, 3]).unwrap();
    fs::write(folder.join("caf\u{e9}.txt"), "diff --git a/x b/x\n").unwrap();

    let mut paths: Vec<String> = read(folder, "HEAD")
        .unwrap()
        .into_iter()
        .map(|file| file.path)
        .collect();
    paths.sort();

    assert_eq!(
        paths,
        ["a logo.png", "caf\u{e9}.txt", "gone.txt", "new name.txt"]
    );
}

#[test]
fn an_update_tells_which_line_changed_and_puts_that_file_on_top() {
    let mut changes = Changes::new(vec![
        change("first.txt", "@@ -1,2 +1,3 @@\n one\n+two\n three\n", 1),
        change("second.txt", "@@ -1 +1 @@\n-a\n+b\n", 2),
    ]);

    let edits = changes.update(
        vec![
            change(
                "first.txt",
                "@@ -1,2 +1,4 @@\n one\n+two\n+more\n three\n",
                3,
            ),
            change("second.txt", "@@ -1 +1 @@\n-a\n+b\n", 2),
        ],
        moment(4),
    );

    assert_eq!(edits, [edit("first.txt", Some(3))]);
    let order: Vec<&str> = changes
        .files()
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(order, ["first.txt", "second.txt"]);
}

#[test]
fn an_update_skips_the_unchanged_lines_around_an_edit() {
    let mut changes = Changes::default();

    let edits = changes.update(
        vec![change(
            "first.txt",
            "@@ -7,3 +7,3 @@
 one
-two
+more
 three
",
            3,
        )],
        moment(4),
    );

    assert_eq!(edits, [edit("first.txt", Some(8))]);
}

#[test]
fn an_update_covers_deleted_and_restored_files() {
    let mut changes = Changes::new(vec![change("restored.txt", "@@ -1 +1 @@\n-a\n+b\n", 2)]);
    let mut deleted = change("deleted.txt", "@@ -1 +0,0 @@\n-a\n", 0);
    deleted.changed_at = None;

    let edits = changes.update(vec![deleted], moment(4));

    assert_eq!(
        edits,
        [edit("deleted.txt", Some(1)), edit("restored.txt", None)]
    );
    assert_eq!(changes.files()[0].changed_at, Some(moment(4)));
}

#[test]
fn finds_an_unchanged_line_in_the_new_code() {
    let file = change(
        "first.txt",
        "@@ -1,3 +1,4 @@
 one
-two
+more
+extra
 three
@@ -9,2 +10,2 @@
 nine
 ten
",
        1,
    );

    let lines: Vec<_> = [1, 2, 3, 5, 10].map(|line| file.new_line_of(line)).into();

    assert_eq!(lines, [Some(1), None, Some(4), None, Some(11)]);
}

#[test]
fn telling_lines_leave_out_comments_unless_there_is_nothing_else() {
    let comments = ["--".to_owned()];
    let lines = |patch: &str| -> Vec<String> {
        let change = change("a.sql", &format!("@@ -1 +1,4 @@\n{patch}"), 1);
        let shown = change.telling_lines(2, &comments);
        shown.into_iter().map(str::to_owned).collect()
    };

    assert_eq!(
        lines("+-- Why.\n+\n+DROP TABLE a;\n+  -- And.\n-SELECT 1;\n+SELECT 2;\n"),
        ["+DROP TABLE a;", "-SELECT 1;"]
    );
    assert_eq!(lines("+-- Why.\n"), ["+-- Why."]);
}

#[test]
fn an_update_without_a_difference_has_no_edits() {
    let same = || vec![change("first.txt", "@@ -1 +1 @@\n-a\n+b\n", 1)];
    let mut changes = Changes::new(same());

    assert_eq!(changes.update(same(), moment(4)), []);
}

fn change(path: &str, patch: &str, second: u64) -> FileChange {
    FileChange {
        path: path.to_owned(),
        patch: patch.to_owned(),
        changed_at: Some(moment(second)),
        is_generated: false,
    }
}

fn edit(path: &str, line: Option<usize>) -> Edit {
    Edit {
        path: path.to_owned(),
        line,
    }
}

fn moment(second: u64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(second)
}

fn read(folder: &Path, base: &str) -> Result<Vec<FileChange>, GitError> {
    read_version(folder, &Version::Worktree, base)
}

fn read_version(folder: &Path, version: &Version, base: &str) -> Result<Vec<FileChange>, GitError> {
    let data = TempDir::new().unwrap();
    let settings = SettingsFile::in_folder(data.path()).read().unwrap();
    read_changes(folder, version, base, &settings)
}

#[test]
fn a_new_file_that_is_too_large_is_listed_without_its_content() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    let data = TempDir::new().unwrap();
    let mut settings = SettingsFile::in_folder(data.path()).read().unwrap();
    settings.largest_new_file = 4;
    let read = || read_changes(folder, &Version::Worktree, "HEAD", &settings).unwrap();
    fs::write(folder.join("fits.txt"), "1234").unwrap();
    fs::write(folder.join("large.txt"), "12345").unwrap();
    let find = |path: &str| read().into_iter().find(|change| change.path == path);

    let large = find("large.txt").unwrap();

    assert_eq!(find("fits.txt").unwrap().changed_lines(), ["+1234"]);
    assert_eq!(large.changed_lines(), [""; 0]);
    fs::write(folder.join("large.txt"), "123456").unwrap();
    assert_ne!(
        find("large.txt").unwrap().fingerprint(),
        large.fingerprint()
    );
}

#[test]
fn generated_files_come_last() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::create_dir(folder.join("web")).unwrap();
    fs::write(folder.join("page.ts"), "page").unwrap();
    fs::write(folder.join("web/package-lock.json"), "{}").unwrap();

    let changes = Changes::new(read(folder, "HEAD").unwrap());

    let files: Vec<_> = changes
        .files()
        .iter()
        .map(|file| (file.path.as_str(), file.is_generated))
        .collect();
    assert_eq!(files, [("page.ts", false), ("web/package-lock.json", true)]);
}

#[test]
fn everything_is_new_in_a_repository_without_a_commit() {
    let worktree = TempDir::new().unwrap();
    let folder = worktree.path();
    run_git(folder, &["init", "--quiet", "--initial-branch=main"]);
    fs::write(folder.join("added.txt"), "one\n").unwrap();
    run_git(folder, &["add", "added.txt"]);
    fs::write(folder.join("new.txt"), "two\n").unwrap();

    let mut changes = read(folder, "HEAD").unwrap();

    changes.sort_by(|one, other| one.path.cmp(&other.path));
    assert_eq!(changed_lines(&changes), ["+one", "+two"]);
}

#[test]
fn a_copied_file_is_a_new_one_whatever_the_user_set() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    fs::write(folder.join("notes.txt"), "one\ntwo\nthree\nfour\n").unwrap();
    commit(folder);
    run_git(folder, &["config", "diff.renames", "copies"]);
    fs::copy(folder.join("notes.txt"), folder.join("a copy.txt")).unwrap();
    fs::write(folder.join("notes.txt"), "one\ntwo\nthree\n4\n").unwrap();
    run_git(folder, &["add", "--all"]);

    let changes = read(folder, "HEAD").unwrap();

    let mut paths: Vec<&str> = changes.iter().map(|change| change.path.as_str()).collect();
    paths.sort_unstable();
    assert_eq!(paths, ["a copy.txt", "notes.txt"]);
}

#[test]
fn a_new_file_without_text_has_the_same_change_after_it_is_committed() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    run_git(folder, &["branch", "base"]);
    fs::write(folder.join("logo.png"), b"\0one").unwrap();
    fs::write(folder.join("__init__.py"), "").unwrap();
    let fingerprints = || {
        let mut changes = read(folder, "base").unwrap();
        changes.sort_by(|one, other| one.path.cmp(&other.path));
        let fingerprints = changes.iter().map(FileChange::fingerprint);
        fingerprints.collect::<Vec<_>>()
    };
    let new = fingerprints();

    commit(folder);
    assert_eq!(fingerprints(), new);

    fs::write(folder.join("logo.png"), b"\0two").unwrap();
    let edited = fingerprints();
    assert_eq!(edited[0], new[0]);
    assert_ne!(edited[1], new[1]);
}

/// Windows needs special rights to make a link, but git can have one.
#[test]
fn a_file_that_became_a_link_is_one_change() {
    let worktree = worktree_with_one_commit();
    let folder = worktree.path();
    let target = run_git_with_input(folder, &["hash-object", "-w", "--stdin"], "other.txt");
    let entry = format!("120000 blob {target}\tnotes.txt\0");
    let tree = run_git_with_input(folder, &["mktree", "-z"], entry);
    let commit = run_git_with_input(folder, &["commit-tree", &tree, "-p", "HEAD"], "link");
    let version = Version::Branch {
        name: "link".to_owned(),
        commit,
    };

    let changes = read_version(folder, &version, "HEAD").unwrap();

    assert_eq!(changed_lines(&changes), ["-first", "+other.txt"]);
    assert_eq!(changes.len(), 1);
}
