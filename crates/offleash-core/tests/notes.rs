mod repository;

use std::fs;
use std::path::Path;

use offleash_core::changes::{FileChange, read_changes};
use offleash_core::commented::{CommentedChanges, CommentedStore};
use offleash_core::comments::{
    About, Comment, CommentPlace, CommentStore, NewAnswer, NewComment, Side,
};
use offleash_core::notes::{
    Check, CommentedCode, Import, NewNote, Note, NoteFilter, NoteMatch, NotePlace, NoteStore,
    NotesInChanges, PatternProblem, Proposal, ProposedPattern, SharingError, TryError, Verdict,
    WrittenPattern, find_commented_code, find_in_changes, plan_import, read_notes, remember_fix,
    try_pattern, write_notes,
};
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;
use tempfile::TempDir;

use repository::{commit, run_git, worktree_with_one_commit};

const BY_HAND: &str = "let shown = date.format(\"%d\");";

/// A worktree with changes, and the notes of the user.
struct Review {
    worktree: TempDir,
    data: TempDir,
    notes: NoteStore,
    place: NotePlace,
}

impl Review {
    fn start() -> Self {
        let (worktree, data) = (worktree_with_one_commit(), TempDir::new().unwrap());
        run_git(worktree.path(), &["switch", "--quiet", "--create", "work"]);
        Self {
            notes: NoteStore::open(data.path()).unwrap(),
            place: NotePlace::find(worktree.path(), Some("work".to_owned())).unwrap(),
            worktree,
            data,
        }
    }

    fn root(&self) -> &Path {
        self.worktree.path()
    }

    fn write(&self, path: &str, lines: &[&str]) {
        fs::write(self.root().join(path), lines.join("\n") + "\n").unwrap();
    }

    fn changes(&self) -> Vec<FileChange> {
        let settings = SettingsFile::in_folder(self.data.path()).read().unwrap();
        read_changes(self.root(), &Version::Worktree, "main", &settings).unwrap()
    }

    fn look(&self) -> NotesInChanges {
        self.look_from("main")
    }

    fn look_from(&self, base: &str) -> NotesInChanges {
        find_in_changes(&self.notes, &self.place, base, &self.changes()).unwrap()
    }

    /// As when an agent asks for the matches.
    fn check(&mut self) {
        let (changes, found) = (self.changes(), self.look());
        self.notes
            .save_check(&self.place, "main", &found.matches, &changes)
            .unwrap();
    }

    fn comment(&self, path: &str, line: usize, code: &str) -> i64 {
        let about = About::Lines(CommentPlace {
            path: path.to_owned(),
            side: Side::New,
            line,
            lines_above: 0,
            code: code.to_owned(),
        });
        self.comment_about(&about)
    }

    fn comment_about(&self, about: &About) -> i64 {
        let store = CommentStore::open(self.data.path()).unwrap();
        let comment = NewComment {
            commit: "",
            branch: Some("work"),
            about,
            text: "Use our date helper",
            is_held: false,
        };
        store.add(&self.place.worktree, &comment).unwrap()
    }

    fn read_comment(&self, id: i64) -> Comment {
        let store = CommentStore::open(self.data.path()).unwrap();
        let all = store.read_all(&self.place.worktree).unwrap();
        all.into_iter().find(|comment| comment.id == id).unwrap()
    }

    fn close(&self, comment: i64) {
        let store = CommentStore::open(self.data.path()).unwrap();
        store.close(comment).unwrap();
    }

    /// For a comment that is done.
    fn remember(&mut self, pattern: &str, repository: Option<String>) -> i64 {
        let comment = self.comment("old.rs", 1, "earlier");
        self.close(comment);
        let repository_of_comment = self.place.repository.clone();
        self.notes
            .add(
                &note(pattern, "*.rs", repository),
                comment,
                &repository_of_comment,
            )
            .unwrap()
    }
}

fn note(pattern: &str, files: &str, repository: Option<String>) -> NewNote {
    NewNote {
        text: "Use our date helper".to_owned(),
        pattern: written(pattern, files),
        repository,
    }
}

fn written(code: &str, files: &str) -> WrittenPattern {
    WrittenPattern {
        code: code.to_owned(),
        files: files.to_owned(),
    }
}

fn places(found: &NotesInChanges) -> Vec<(&str, usize)> {
    let open = found.open_matches();
    open.map(|one| (one.path.as_str(), one.line)).collect()
}

#[test]
fn a_note_finds_only_new_and_changed_lines() {
    let mut review = Review::start();
    review.write("a.rs", &[BY_HAND, "one"]);
    commit(review.root());
    run_git(review.root(), &["branch", "--force", "main"]);
    review.write("a.rs", &[BY_HAND, "two", BY_HAND]);
    review.write("b.txt", &[BY_HAND]);
    review.write("c.rs", &["same", BY_HAND]);

    review.remember(r"\.format\(", None);

    assert_eq!(places(&review.look()), [("a.rs", 3), ("c.rs", 2)]);
}

#[test]
fn a_note_counts_for_its_own_repository_or_for_all() {
    let mut review = Review::start();
    review.write("a.rs", &[BY_HAND]);
    let own = review.place.repository.clone();

    let elsewhere = review.remember("format", Some("/another".to_owned()));
    assert_eq!(review.look().notes, []);
    let here = review.remember("format", Some(own));
    let everywhere = review.remember("format", None);

    let found = review.look().matches;
    let found: Vec<i64> = found.iter().map(|one| one.note).collect();
    assert_eq!(found, [here, everywhere]);
    let all = review.notes.read_all().unwrap();
    let all: Vec<i64> = all.iter().map(|note| note.id).collect();
    assert_eq!(all, [elsewhere, here, everywhere]);
}

#[test]
fn a_note_knows_how_often_it_was_asked() {
    let mut review = Review::start();
    let id = review.remember("format", None);
    let again = review.comment("b.rs", 1, BY_HAND);
    let repository = review.place.repository.clone();

    for _ in 0..2 {
        review.notes.ask_again(id, again, &repository).unwrap();
    }

    let known = review.notes.read_all().unwrap().remove(0);
    let written_at = review.read_comment(again).written_at;
    assert_eq!((known.times, known.last_asked_at), (2, Some(written_at)));
}

#[test]
fn what_the_user_calls_fine_stays_away_and_an_agent_can_not_change_that() {
    let mut review = Review::start();
    review.write("a.rs", &[BY_HAND]);
    let id = review.remember("format", None);
    let repository = review.place.repository.clone();
    let found = review.look().matches.remove(0);
    let verdict = |review: &Review| review.look().matches[0].verdict.clone();

    review
        .notes
        .say_does_not_fit(&repository, &found, "It is a log")
        .unwrap();
    assert_eq!(
        verdict(&review),
        Verdict::DoesNotFit("It is a log".to_owned())
    );
    review.notes.say_fine(&repository, &found).unwrap();
    review
        .notes
        .say_does_not_fit(&repository, &found, "It is a log")
        .unwrap();
    // The code stays the same when it moves or gets other spaces.
    review.write("a.rs", &["one", &format!("    {BY_HAND}")]);

    assert_eq!(verdict(&review), Verdict::Fine);
    let fine_count = |review: &Review| review.notes.read_all().unwrap()[0].fine_count;
    assert_eq!(fine_count(&review), 1);
    review.notes.keep(id).unwrap();
    assert_eq!(fine_count(&review), 0);
    assert_eq!(verdict(&review), Verdict::Fine);
}

#[test]
fn a_line_with_an_open_comment_for_the_note_is_not_told_twice() {
    let mut review = Review::start();
    review.write("a.rs", &[BY_HAND]);
    let id = review.remember("format", None);
    let comment = review.comment("a.rs", 1, BY_HAND);
    let repository = review.place.repository.clone();

    review.notes.ask_again(id, comment, &repository).unwrap();
    assert_eq!(review.look().matches[0].verdict, Verdict::Asked);
    assert!(review.look().remembered.contains(&comment));
    // An agent can say that it is done without a change.
    CommentStore::open(review.data.path())
        .unwrap()
        .resolve(
            &review.place.worktree,
            comment,
            &NewAnswer::new("Done", false),
        )
        .unwrap();

    assert_eq!(places(&review.look()), [("a.rs", 1)]);
}

#[test]
fn only_what_is_gone_from_the_code_counts_as_fixed() {
    let mut review = Review::start();
    review.write("a.rs", &[BY_HAND, "x", BY_HAND]);
    review.write("b.rs", &[BY_HAND]);
    let id = review.remember("format", None);
    assert_eq!(review.look().check, None);
    let check = |fixed, does_not_fit, left, is_outdated| {
        Some(Check {
            fixed,
            does_not_fit,
            left,
            is_outdated,
        })
    };

    review.check();
    assert_eq!(review.look().check, check(0, 0, 3, false));

    // Other code that the note still finds is no fix.
    review.write("a.rs", &["date.format(1)", "x", "helper(date)"]);
    assert_eq!(review.look().check, check(1, 0, 2, true));
    review.check();
    assert_eq!(review.look().check, check(1, 0, 2, false));

    let found = review.look().matches.remove(0);
    let repository = review.place.repository.clone();
    review
        .notes
        .say_does_not_fit(&repository, &found, "It is a log")
        .unwrap();
    fs::remove_file(review.root().join("b.rs")).unwrap();
    let checked = review.look().check;
    assert_eq!(checked, check(2, 1, 0, true));
    assert_eq!(checked.unwrap().matched(), 3);

    // Compared with something else, a line can be gone without a fix.
    assert_eq!(review.look_from("HEAD").check, None);

    // With another pattern, less is found without a fix.
    review
        .notes
        .edit(id, &note("nowhere", "*.rs", None))
        .unwrap();
    assert_eq!(review.look().check, check(0, 0, 0, true));
}

#[test]
fn a_deleted_note_leaves_nothing_behind() {
    let mut review = Review::start();
    review.write("a.rs", &[BY_HAND]);
    let id = review.remember("format", None);
    review.check();
    let found = review.look().matches.remove(0);
    let repository = review.place.repository.clone();
    review.notes.say_fine(&repository, &found).unwrap();

    review.notes.delete(id).unwrap();

    assert_eq!(review.look().notes, []);
    assert_eq!(review.look().check, Some(Check::default()));
    // An agent can still know the old number.
    assert_ne!(review.remember("format", None), id);
    assert_eq!(review.look().matches[0].verdict, Verdict::Nothing);
}

#[test]
fn a_proposal_is_no_note_until_the_user_approves_it() {
    let mut review = Review::start();
    let comment = review.comment("a.rs", 1, BY_HAND);
    let proposal = |code| Proposal {
        comment,
        text: "Use our date helper".to_owned(),
        pattern: written(code, "*.rs"),
    };

    review.notes.propose(&proposal("first")).unwrap();
    review.notes.propose(&proposal("second")).unwrap();
    assert_eq!(review.look().proposals, [proposal("second")]);
    assert_eq!(review.look().notes, []);

    // An agent can't push what the user declined.
    review.notes.decline(comment).unwrap();
    review.notes.propose(&proposal("again")).unwrap();
    assert_eq!(review.look().proposals, []);
    assert!(review.notes.is_declined(comment).unwrap());

    review.notes.allow_proposal(comment).unwrap();
    assert!(!review.notes.is_known(comment).unwrap());
    review.notes.propose(&proposal("third")).unwrap();
    let repository = review.place.repository.clone();
    review
        .notes
        .add(&note("third", "", None), comment, &repository)
        .unwrap();
    assert_eq!(review.look().proposals, []);
    assert_eq!(review.look().notes.len(), 1);
    assert!(review.notes.is_known(comment).unwrap());

    // A better one can come too late.
    review.notes.propose(&proposal("fourth")).unwrap();
    assert_eq!(review.look().proposals, []);
}

#[test]
fn a_proposal_is_only_shown_with_the_branch_of_its_comment() {
    let mut review = Review::start();
    let comment = review.comment("a.rs", 1, BY_HAND);
    let proposal = Proposal {
        comment,
        text: "Use our date helper".to_owned(),
        pattern: written("format", ""),
    };
    review.notes.propose(&proposal).unwrap();
    assert_eq!(review.look().proposals, [proposal]);

    review.place.branch = Some("other".to_owned());
    assert_eq!(review.look().proposals, []);
}

#[test]
fn a_pattern_is_tried_on_the_whole_repository() {
    let review = Review::start();
    review.write("a.rs", &["one", BY_HAND]);
    commit(review.root());
    review.write("b.rs", &[BY_HAND, BY_HAND]);
    let commented = CommentedCode {
        path: "a.rs".to_owned(),
        lines: vec![BY_HAND.to_owned()],
    };
    let attempt = |code: &str, files: &str, most| {
        let version = Version::Worktree;
        let pattern = written(code, files);
        try_pattern(&pattern, review.root(), &version, Some(&commented), most)
    };

    let tried = attempt("format", "", 2).unwrap();
    let found = tried.found.iter();
    let found: Vec<(&str, usize)> = found
        .map(|line| (line.place.path.as_str(), line.place.line))
        .collect();
    assert_eq!(found, [("a.rs", 2), ("b.rs", 1)]);
    assert!(tried.has_more && !tried.misses_comment);

    // Neither the wrong code nor the wrong file.
    assert!(attempt("one", "", 9).unwrap().misses_comment);
    let other_file = attempt("format", "b.rs", 9).unwrap();
    assert_eq!((other_file.found.len(), other_file.has_more), (2, false));
    assert!(other_file.misses_comment);
    let problem = attempt("", "", 9).unwrap_err();
    assert!(matches!(problem, TryError::Pattern(PatternProblem::Empty)));
}

#[test]
fn a_fix_is_known_in_its_own_repository_only() {
    let mut review = Review::start();
    review.write("a.rs", &["top", "one", BY_HAND, "two", "three"]);
    let comment = review.comment("a.rs", 3, BY_HAND);
    let open = CommentedStore::open(
        review.data.path(),
        review.place.worktree.clone(),
        Some("work"),
        "main",
    );
    let mut commented = open.unwrap();
    let sent = CommentedChanges::new(&review.changes());
    commented.save(&sent).unwrap();
    // The far change was for something else.
    review.write(
        "a.rs",
        &["other top", "one", "helper(date)", "two", "three"],
    );
    let answered = review.read_comment(comment);
    let changes = review.changes();

    remember_fix(&mut review.notes, &commented, &answered, &changes, 1).unwrap();
    let repository = review.place.repository.clone();
    let id = review
        .notes
        .add(&note("format", "", None), comment, &repository)
        .unwrap();

    let fix = format!(" one\n-{BY_HAND}\n+helper(date)\n two");
    assert_eq!(review.look().notes[0].fix, Some(fix));
    let elsewhere = review.notes.read_for("/another").unwrap().remove(0);
    assert_eq!((elsewhere.id, elsewhere.fix), (id, None));
    // The pattern is still about the code from before the fix.
    let code = find_commented_code(&review.notes, review.root(), &Version::Worktree, &answered);
    let lines = code.unwrap().unwrap().lines;
    assert!(lines.iter().all(|line| line == BY_HAND));
}

#[test]
fn a_comment_on_several_lines_is_about_all_of_them() {
    let review = Review::start();
    review.write("a.rs", &["zero", "one", BY_HAND, "last"]);
    let about = |lines_above| {
        About::Lines(CommentPlace {
            path: "a.rs".to_owned(),
            side: Side::New,
            line: 4,
            lines_above,
            code: "last".to_owned(),
        })
    };
    let read = |about: &About| {
        let comment = review.read_comment(review.comment_about(about));
        let version = Version::Worktree;
        find_commented_code(&review.notes, review.root(), &version, &comment).unwrap()
    };

    assert_eq!(read(&about(2)).unwrap().lines, ["one", BY_HAND, "last"]);
    assert_eq!(read(&about(0)).unwrap().lines, ["last"]);
    let file = read(&About::File("a.rs".to_owned())).unwrap();
    assert_eq!(file.lines, [""; 0]);
    assert_eq!(read(&About::Everything), None);
}

#[test]
fn a_generated_file_has_no_matches() {
    let mut review = Review::start();
    review.write("a.gen.rs", &[BY_HAND]);

    review.remember("format", None);

    assert_eq!(review.look().matches, Vec::<NoteMatch>::new());
}

#[test]
fn an_agent_proposes_the_pattern_of_a_note_without_one() {
    let mut review = Review::start();
    review.write("a.rs", &[BY_HAND]);
    review.notes.add_all(&[note("", "", None)]).unwrap();
    let read = |review: &Review| review.notes.read_all().unwrap().remove(0);
    assert_eq!(read(&review).proposed_pattern, ProposedPattern::Nothing);
    assert_eq!(review.look().matches, []);

    let pattern = written("format", "*.rs");
    review.notes.propose_pattern(1, &pattern).unwrap();
    let waiting = ProposedPattern::Waiting(pattern.clone());
    assert_eq!(read(&review).proposed_pattern, waiting);
    assert_eq!(review.look().matches, []);

    review.notes.decline_pattern(1).unwrap();
    review.notes.propose_pattern(1, &pattern).unwrap();
    assert_eq!(read(&review).proposed_pattern, ProposedPattern::Declined);

    // Changing the note starts again.
    review.notes.edit(1, &note("", "", None)).unwrap();
    assert_eq!(read(&review).proposed_pattern, ProposedPattern::Nothing);
    review.notes.edit(1, &note("format", "*.rs", None)).unwrap();
    review.notes.propose_pattern(1, &pattern).unwrap();
    assert_eq!(read(&review).proposed_pattern, ProposedPattern::Nothing);
    assert_eq!(places(&review.look()), [("a.rs", 1)]);
    review.notes.delete(1).unwrap();
}

#[test]
fn notes_go_to_another_pc_and_back() {
    let mut review = Review::start();
    let shop = "C:\\work\\shop".to_owned();
    let all = [
        note("global", "", None),
        note("shop", "*.rs", Some(shop.clone())),
        note("web", "", Some("/work/web".to_owned())),
    ];
    review.notes.add_all(&all).unwrap();
    let saved = review.notes.read_all().unwrap();
    let file = review.data.path().join("notes.json");
    write_notes(&file, saved.iter()).unwrap();
    assert!(!fs::read_to_string(&file).unwrap().contains("work"));
    let shared = read_notes(&file).unwrap();
    let at_home = [
        "/home/shop".to_owned(),
        "/a/web".to_owned(),
        "/b/web".to_owned(),
    ];
    let plan = |known: &[Note], into| plan_import(&shared, known, &at_home, &into);
    let home = Some(at_home[0].clone());

    // Two repositories have the name of the last one.
    let expected = Import {
        new: vec![note("global", "", None), note("shop", "*.rs", home.clone())],
        known: 0,
        unknown_repositories: ["web".to_owned()].into(),
    };
    assert_eq!(plan(&[], NoteFilter::All), expected);
    let into_one = plan(&[], NoteFilter::Repository(at_home[0].clone()));
    assert!(into_one.new.iter().all(|note| note.repository == home));
    assert_eq!(into_one.new.len(), 3);

    // The same file a second time adds nothing.
    let again = plan(&saved, NoteFilter::Global);
    assert_eq!((again.new.len(), again.known), (2, 1));
    let fits = |filter: NoteFilter| saved.iter().filter(|note| filter.fits(note)).count();
    let counts = [
        NoteFilter::All,
        NoteFilter::Global,
        NoteFilter::Repository(shop),
    ];
    assert_eq!(counts.map(fits), [3, 1, 1]);
}

#[test]
fn a_file_with_a_mistake_is_not_imported() {
    let folder = TempDir::new().unwrap();
    let file = folder.path().join("notes.json");
    let read = |text: &str| {
        fs::write(&file, text).unwrap();
        read_notes(&file).unwrap_err()
    };
    let one = |text: &str, pattern: &str| {
        format!(
            r#"{{"format": 1, "notes": [{{"text": "{text}", "pattern": "{pattern}", "files": "", "repository": null}}]}}"#
        )
    };

    assert!(matches!(read("{}"), SharingError::NotNotes(_)));
    let without_repository = one("a", "b").replace(r#", "repository": null"#, "");
    assert!(matches!(
        read(&without_repository),
        SharingError::NotNotes(_)
    ));
    assert!(matches!(read(r#"{"format": 2}"#), SharingError::TooNew));
    assert!(matches!(read(&one(" ", "b")), SharingError::NoText));
    assert!(matches!(
        read(&one("a", "(")),
        SharingError::Pattern { text, .. } if text == "a"
    ));
}
