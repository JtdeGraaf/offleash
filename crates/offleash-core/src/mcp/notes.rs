//! The tools for the notes: what the user asked to change before. An agent reads and answers them, and can propose one. Only
//! the user saves, changes or deletes them.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use rmcp::handler::server::wrapper::Parameters;
use rmcp::{schemars, tool, tool_router};
use serde::Deserialize;

use crate::agent::on_one_line;
use crate::commented::CommentedStore;
use crate::comments::{Comment, CommentStore, WorktreeKey};
use crate::mcp::{ChangedWorktree, OffleashTools, OpenReview, as_text, find_key};
use crate::notes::{
    Note, NoteMatch, NotePlace, NoteStore, NotesInChanges, Proposal, ProposedPattern, Tried,
    Verdict, WrittenPattern, find_commented_code, find_in_changes, remember_fix, try_pattern,
};
use crate::platform::with_slashes;
use crate::settings::SettingsFile;
use crate::version::Version;

/// With `{count}` for the number of lines.
const CHECK_NOTES: &str = include_str!("../../agent-texts/check-notes.md");
/// With `{count}` for the number of notes.
const PROPOSE_PATTERNS: &str = include_str!("../../agent-texts/propose-patterns.md");
const REMEMBER_COMMENT: &str = include_str!("../../agent-texts/remember-comment.md");

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct NotesOf {
    /// The absolute path of the folder you are working in.
    folder: PathBuf,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct AnswerNote {
    /// The absolute path of the folder you are working in.
    folder: PathBuf,
    /// The number of the note.
    note: i64,
    /// The path relative to the worktree, such as src/Page.java.
    file: String,
    /// The line as it is in the file now, counted from 1.
    line: usize,
    /// Why the note doesn't fit this code, in one sentence for the user.
    reason: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ProposeNote {
    /// The absolute path of the folder you are working in.
    folder: PathBuf,
    /// The number of the comment to remember.
    comment: i64,
    /// What the user wants from now on, in one short sentence, as they would say it. Such as `Use our date helper`.
    note: String,
    /// A regular expression that finds the code that was wrong, and not the code that is right. It looks at one line at a
    /// time, and can't look ahead or back. Such as `\bnew Date\(`.
    pattern: String,
    /// The files it is about, with commas in between, such as `*.ts, web/**`. Empty for all files.
    files: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ProposePattern {
    /// The absolute path of the folder you are working in.
    folder: PathBuf,
    /// The number of the note.
    note: i64,
    /// A regular expression that finds the code that is wrong, and not the code that is right. It looks at one line at a
    /// time, and can't look ahead or back. Such as `\bnew Date\(`.
    pattern: String,
    /// The files it is about, with commas in between, such as `*.ts, web/**`. Empty for all files.
    files: String,
}

/// The notes in the changes of one worktree.
struct LookedAt {
    worktree: ChangedWorktree,
    store: NoteStore,
    place: NotePlace,
    found: NotesInChanges,
}

#[tool_router(router = notes_router, vis = "pub(super)")]
impl OffleashTools {
    #[tool(
        description = "Reads what the user asked to change in earlier reviews and wants to be remembered for this repository. Read it before you write code."
    )]
    fn get_notes(
        &self,
        Parameters(NotesOf { folder }): Parameters<NotesOf>,
    ) -> Result<String, String> {
        let place = NotePlace::find(find_key(&folder)?.folder(), None).map_err(as_text)?;
        let notes = NoteStore::open(&self.data_folder)
            .and_then(|store| store.read_for(&place.repository))
            .map_err(as_text)?;
        if notes.is_empty() {
            return Ok("The user has no notes for this repository.".to_owned());
        }
        Ok(notes.iter().map(describe_note).collect())
    }

    #[tool(
        description = "Looks for the user's notes in the lines you added or changed, and gives each line that a note finds. Use it before you say that your work is done, and again after you fixed something."
    )]
    fn check_notes(
        &self,
        Parameters(NotesOf { folder }): Parameters<NotesOf>,
    ) -> Result<String, String> {
        let worktree = self.read_changed_worktree(&folder, None)?;
        if self.is_of_someone_else(&worktree.key)? {
            return Err(
                "These are the changes of someone else, so they are not yours to fix.".to_owned(),
            );
        }
        let mut looked = self.look_for_notes(worktree)?;
        looked
            .store
            .save_check(
                &looked.place,
                &looked.worktree.base,
                &looked.found.matches,
                &looked.worktree.changes,
            )
            .map_err(as_text)?;
        let most = looked.worktree.settings.notes.most_found;
        Ok(describe_open_matches(&looked.found, most))
    }

    #[tool(
        description = "Says why a note of the user doesn't fit a line that it finds. The user still sees the note there, with your reason. Only for code that is right as it is: fix it otherwise."
    )]
    fn answer_note(&self, Parameters(asked): Parameters<AnswerNote>) -> Result<String, String> {
        let reason = asked.reason.trim();
        if reason.is_empty() {
            return Err("The user needs a reason.".to_owned());
        }
        let worktree = self.read_changed_worktree(&asked.folder, None)?;
        let mut looked = self.look_for_notes(worktree)?;
        let (note, path, line) = (asked.note, with_slashes(&asked.file), asked.line);
        let is_asked =
            |found: &&NoteMatch| found.note == note && found.path == path && found.line == line;
        let found = looked.found.matches.iter().find(is_asked).ok_or_else(|| {
            format!("Note {note} finds nothing at {path}:{line} in your changes. Use check_notes for the lines as they are now.")
        })?;
        match found.verdict {
            Verdict::Fine => Ok("The user already said that this code is fine.".to_owned()),
            Verdict::Asked => Err(
                "The user has a comment on this line that asks for the same. Handle that comment."
                    .to_owned(),
            ),
            Verdict::Nothing | Verdict::DoesNotFit(_) => {
                let repository = &looked.place.repository;
                looked
                    .store
                    .say_does_not_fit(repository, found, reason)
                    .map_err(as_text)?;
                Ok("The user sees the note with your reason.".to_owned())
            }
        }
    }

    #[tool(
        description = "Proposes a note, so the user never has to write the same comment again. Tells what its pattern finds in the whole repository now, so you can make it better. The user sees it in Offleash, and accepts, declines or improves it there."
    )]
    fn propose_note(&self, Parameters(asked): Parameters<ProposeNote>) -> Result<String, String> {
        let worktree = find_key(&asked.folder)?;
        let comment = self.find_comment(&worktree, asked.comment)?;
        let settings = SettingsFile::in_folder(&self.data_folder)
            .read()
            .map_err(as_text)?;
        let mut store = NoteStore::open(&self.data_folder).map_err(as_text)?;
        if store.is_declined(comment.id).map_err(as_text)? {
            return Err("The user doesn't want to remember this comment.".to_owned());
        }
        if store.is_remembered(comment.id).map_err(as_text)? {
            return Err("The user remembers this comment already.".to_owned());
        }
        let text = asked.note.trim().to_owned();
        if text.is_empty() {
            return Err("The note needs a text.".to_owned());
        }
        let (root, version) = (worktree.folder(), Version::Worktree);
        let commented = find_commented_code(&store, root, &version, &comment).map_err(as_text)?;
        if commented.is_none() {
            return Err(
                "This comment is not about a line or a file, so no pattern can find it.".to_owned(),
            );
        }
        let pattern = WrittenPattern {
            code: asked.pattern,
            files: asked.files.trim().to_owned(),
        };
        let most = settings.notes.most_found;
        let tried =
            try_pattern(&pattern, root, &version, commented.as_ref(), most).map_err(as_text)?;
        store
            .propose(&Proposal {
                comment: comment.id,
                text,
                pattern,
            })
            .map_err(as_text)?;
        Ok(describe_tried(&tried))
    }

    #[tool(
        description = "Proposes a pattern for a note that the user wrote without one. Tells what it finds in the whole repository now, so you can make it better. The user sees it in Offleash, and accepts or declines it there."
    )]
    fn propose_pattern(
        &self,
        Parameters(asked): Parameters<ProposePattern>,
    ) -> Result<String, String> {
        let worktree = find_key(&asked.folder)?;
        let root = worktree.folder();
        let place = NotePlace::find(root, None).map_err(as_text)?;
        let settings = SettingsFile::in_folder(&self.data_folder)
            .read()
            .map_err(as_text)?;
        let mut store = NoteStore::open(&self.data_folder).map_err(as_text)?;
        let notes = store.read_for(&place.repository).map_err(as_text)?;
        let note = notes
            .iter()
            .find(|note| note.id == asked.note)
            .ok_or_else(|| format!("There is no note {} for this repository.", asked.note))?;
        if note.pattern.has_code() {
            return Err("This note has a pattern already. Only the user changes it.".to_owned());
        }
        if note.proposed_pattern == ProposedPattern::Declined {
            return Err("The user doesn't want a pattern for this note.".to_owned());
        }
        let pattern = WrittenPattern {
            code: asked.pattern,
            files: asked.files.trim().to_owned(),
        };
        let most = settings.notes.most_found;
        let tried = try_pattern(&pattern, root, &Version::Worktree, None, most).map_err(as_text)?;
        store.propose_pattern(note.id, &pattern).map_err(as_text)?;
        Ok(describe_tried(&tried))
    }
}

impl OffleashTools {
    /// What an agent has to do about the notes before the user reads its changes. Null when it said something about each
    /// match. The review opens just as well without it, so a problem is not told.
    pub(super) fn ask_to_check(&self, asked: &OpenReview) -> Option<String> {
        let worktree = self.read_changed_worktree(&asked.folder, asked.base.clone());
        let worktree = worktree.ok()?;
        if asked.pull_request.is_some() || self.is_of_someone_else(&worktree.key).ok()? {
            return None;
        }
        let looked = self.look_for_notes(worktree).ok()?;
        let count = looked.found.open_matches().count();
        (count > 0).then(|| CHECK_NOTES.replace("{count}", &count.to_string()))
    }

    /// Null when every note has a pattern, or one that the user has to decide about. The review opens just as well without
    /// it, so a problem is not told.
    pub(super) fn ask_for_patterns(&self, asked: &OpenReview) -> Option<String> {
        let place = NotePlace::find(find_key(&asked.folder).ok()?.folder(), None).ok()?;
        let store = NoteStore::open(&self.data_folder).ok()?;
        let notes = store.read_for(&place.repository).ok()?;
        let count = notes.iter().filter(|note| wants_pattern(note)).count();
        (count > 0).then(|| PROPOSE_PATTERNS.replace("{count}", &count.to_string()))
    }

    /// For a note about the comment, now or later. The comment is handled just as well without it, so a problem is not
    /// told.
    pub(super) fn keep_fix_of(&self, folder: &Path, comment: i64) -> Option<()> {
        let worktree = self.read_changed_worktree(folder, None).ok()?;
        let comment = self.find_comment(&worktree.key, comment).ok()?;
        let commented = CommentedStore::open(
            &self.data_folder,
            worktree.key.clone(),
            worktree.branch.as_deref(),
            &worktree.base,
        );
        let mut notes = NoteStore::open(&self.data_folder).ok()?;
        let lines_around = worktree.settings.notes.lines_around_fix;
        remember_fix(
            &mut notes,
            &commented.ok()?,
            &comment,
            &worktree.changes,
            lines_around,
        )
        .ok()
    }

    /// Asks the agent to think about a comment that it just handled. Null when the user decided about it already, or when
    /// no pattern can find what it is about. The comment is handled just as well without it, so a problem is not told.
    pub(super) fn ask_to_remember(&self, worktree: &WorktreeKey, comment: i64) -> Option<&str> {
        let comment = self.find_comment(worktree, comment).ok()?;
        comment.about.path()?;
        let store = NoteStore::open(&self.data_folder).ok()?;
        let is_known = store.is_known(comment.id).ok()?;
        (!is_known).then_some(REMEMBER_COMMENT)
    }

    /// Such work is not this agent's to change.
    fn is_of_someone_else(&self, worktree: &WorktreeKey) -> Result<bool, String> {
        let link = CommentStore::open(&self.data_folder)
            .map_err(as_text)?
            .pull_request_of(worktree)
            .map_err(as_text)?;
        Ok(link.is_some())
    }

    fn look_for_notes(&self, worktree: ChangedWorktree) -> Result<LookedAt, String> {
        let place = NotePlace::find(&worktree.root, worktree.branch.clone()).map_err(as_text)?;
        let store = NoteStore::open(&self.data_folder).map_err(as_text)?;
        let found =
            find_in_changes(&store, &place, &worktree.base, &worktree.changes).map_err(as_text)?;
        Ok(LookedAt {
            worktree,
            store,
            place,
            found,
        })
    }

    /// Also a closed one, or one that the user did not send yet: they can want to remember that already.
    fn find_comment(&self, worktree: &WorktreeKey, id: i64) -> Result<Comment, String> {
        let comments = CommentStore::open(&self.data_folder)
            .map_err(as_text)?
            .read_all(worktree)
            .map_err(as_text)?;
        let mut comments = comments.into_iter();
        comments
            .find(|comment| comment.id == id)
            .ok_or_else(|| format!("There is no comment {id} in this worktree."))
    }
}

fn wants_pattern(note: &Note) -> bool {
    !note.pattern.has_code() && note.proposed_pattern == ProposedPattern::Nothing
}

fn describe_note(note: &Note) -> String {
    let mut text = describe_wish(note);
    let WrittenPattern { code, files } = &note.pattern;
    if wants_pattern(note) {
        text += "Pattern: none yet. Propose one with propose_pattern.\n\n";
        return text;
    }
    if !note.pattern.has_code() {
        text += "Pattern: none.\n\n";
        return text;
    }
    let files = if files.is_empty() { "all" } else { files };
    write!(text, "Pattern: {code}\nFiles: {files}\n\n").expect("writing to a string never fails");
    text
}

fn describe_wish(note: &Note) -> String {
    let mut text = format!("Note {}: {}\n", note.id, note.text);
    if note.times > 1 {
        writeln!(text, "The user asked this {} times.", note.times)
            .expect("writing to a string never fails");
    }
    if let Some(fix) = &note.fix {
        text += "The change that came of it the last time:\n";
        for line in fix.lines() {
            writeln!(text, "  {line}").expect("writing to a string never fails");
        }
    }
    text
}

/// `most` lines at a time, because a pattern can find very many.
fn describe_open_matches(found: &NotesInChanges, most: usize) -> String {
    let mut open: Vec<&NoteMatch> = found.open_matches().collect();
    if open.is_empty() {
        return "No note is left to look at in your changes.".to_owned();
    }
    open.sort_by_key(|one| one.note);
    let more = open.len().saturating_sub(most);
    open.truncate(most);
    let mut text = String::new();
    for lines in open.chunk_by(|one, next| one.note == next.note) {
        text += &found
            .find_note(lines[0].note)
            .map(describe_wish)
            .unwrap_or_default();
        for NoteMatch {
            path, line, code, ..
        } in lines
        {
            let (path, code) = (on_one_line(path), on_one_line(code.trim()));
            writeln!(text, "Found at {path}:{line}: {code}")
                .expect("writing to a string never fails");
        }
        text.push('\n');
    }
    if more > 0 {
        writeln!(
            text,
            "There are more lines: {more}. You get them after these.\n"
        )
        .expect("writing to a string never fails");
    }
    text += "Fix each line, or say with answer_note why the note doesn't fit it. Then use check_notes again.";
    text
}

fn describe_tried(tried: &Tried) -> String {
    let mut text = "The user sees your proposal, and decides about it.\n".to_owned();
    if tried.misses_comment {
        text += "It does NOT find the code that the comment is about. Propose a better one.\n";
    }
    let more = if tried.has_more { " or more" } else { "" };
    writeln!(
        text,
        "Lines it finds in the repository now: {}{more}.",
        tried.found.len()
    )
    .expect("writing to a string never fails");
    for found in &tried.found {
        let (path, code) = (on_one_line(&found.place.path), on_one_line(&found.code));
        writeln!(text, "{path}:{}: {code}", found.place.line)
            .expect("writing to a string never fails");
    }
    text
}
