//! The MCP server. An AI tool starts it as its own process, so it also works while the window is closed.

mod notes;
mod pages;
mod pull_requests;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};
use std::{error, io, thread};

use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{ServerCapabilities, ServerConfig};
use rmcp::transport::stdio;
use rmcp::{ServerHandler, ServiceExt as _, schemars, tool, tool_handler, tool_router};
use serde::Deserialize;

use crate::agent::{self, describe, describe_groups, describe_worktrees, read_comments};
use crate::answers::find_place;
use crate::arrangement::{ArrangedGroup, Arrangements, check_arrangement, count_without_group};
use crate::changes::{FileChange, read_changes};
use crate::comments::{CommentPlace, CommentStore, NewAnswer, WorktreeKey};
use crate::discussions::{Discussions, read_discussions};
use crate::git::find_commit;
use crate::groups::group_changes;
use crate::inbox::{Worktree, add_to_inbox, find_worktree, read_all_worktrees, read_branch};
use crate::index::Index;
use crate::language::Languages;
use crate::named_places::link_names;
use crate::open_tabs::OpenTabs;
use crate::platform::with_slashes;
use crate::sessions::{Sessions, current_session};
use crate::settings::{Settings, SettingsFile};
use crate::summary::{Summaries, check_summary};
use crate::version::Version;
use crate::window::{WindowRequest, WindowRequests, claim_window};

const INSTRUCTIONS: &str = include_str!("../agent-texts/server.md");
/// With `{count}` for the number of files.
const EXPLAIN_CHANGES: &str = include_str!("../agent-texts/explain-changes.md");

/// A review of a big repository can take longer. The agent goes on then.
const LONGEST_WAIT_FOR_REVIEW: Duration = Duration::from_secs(5);
const PAUSE_BETWEEN_LOOKS: Duration = Duration::from_millis(50);

/// Starts the program that shows the window.
pub type StartWindow = Arc<dyn Fn() -> io::Result<()> + Send + Sync>;

/// Serves the tools over standard input and output, until the AI tool hangs up.
pub fn serve(data_folder: PathBuf, start_window: StartWindow) -> Result<(), Box<dyn error::Error>> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let tools = OffleashTools {
        data_folder: data_folder.into(),
        start_window,
    };
    runtime.block_on(async {
        tools.serve(stdio()).await?.waiting().await?;
        Ok(())
    })
}

#[derive(Clone)]
struct OffleashTools {
    data_folder: Arc<Path>,
    start_window: StartWindow,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct GetComments {
    /// The absolute path of the folder you are working in.
    folder: PathBuf,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ResolveComment {
    /// The absolute path of the folder you are working in.
    folder: PathBuf,
    /// The number of the comment.
    id: i64,
    /// What you did about it, or the answer to the question, in one or two sentences for the user.
    answer: String,
    /// True when you did not do what it asks, when you doubt it, or when the user has to decide something. The answer
    /// then stands out.
    needs_user: bool,
    /// The lines you changed for it, the most important one first and at most five. The user goes there with one click.
    /// Leave out when you changed no code.
    places: Option<Vec<ChangedPlace>>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ChangedPlace {
    /// The path relative to the worktree, such as src/Page.java.
    file: String,
    /// The line as it is in the file now, counted from 1.
    line: usize,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct ListWorktrees {
    /// Only worktrees with this in their ticket, branch, repository or folder. Leave out for all.
    search: Option<String>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct OpenReview {
    /// The absolute path of the worktree to show.
    folder: PathBuf,
    /// A short name for what you do in this conversation, in at most five words. The user sees it next to the review,
    /// to tell your session from others.
    session_name: String,
    /// A file to jump to, relative to the worktree, such as src/Page.java.
    file: Option<String>,
    /// A line in that file.
    line: Option<usize>,
    /// The branch to compare with, such as the one a pull request goes into. Leave out to let Offleash find it.
    base: Option<String>,
    /// The link to the pull request, when it is not the user's own. Its comments then stay in Offleash until the user
    /// finishes the review, and are for you to check and post, not to work on. Only the user can undo this.
    pull_request: Option<String>,
    /// The absolute paths of worktrees in other repositories with the rest of the same work, such as the frontend of a
    /// change in the backend. The user reviews them together with this one. Leave out when there are none.
    together: Option<Vec<PathBuf>>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct GetGroups {
    /// The absolute path of the worktree.
    folder: PathBuf,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SetGroups {
    /// The absolute path of the worktree.
    folder: PathBuf,
    /// All your groups, in the order to review them. An empty list goes back to the groups Offleash makes itself.
    groups: Vec<NewGroup>,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct NewGroup {
    /// What the files do together, in a few words.
    title: String,
    /// What the user should know before reading it, in one or two sentences. Leave out when the title says enough.
    note: Option<String>,
    /// Changed files, relative to the worktree, in the order to read them. A file can be in one group only.
    files: Vec<String>,
}

impl From<NewGroup> for ArrangedGroup {
    fn from(group: NewGroup) -> Self {
        let on_one_line = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let note = group.note.as_deref().map(on_one_line);
        Self {
            title: on_one_line(&group.title),
            note: note.filter(|note| !note.is_empty()),
            paths: group.files.iter().map(|file| with_slashes(file)).collect(),
        }
    }
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SetSummary {
    /// Any folder in the worktree.
    folder: PathBuf,
    /// At most five short sentences of plain text: what someone who uses the program notices, how it works now, and what
    /// to look at closely. Not a list of files, and never that something needs no review.
    summary: String,
}

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
struct SetPullRequestComments {
    /// The absolute path of the worktree with the code of the pull request.
    folder: PathBuf,
    /// The absolute path of a file with one JSON object for each discussion:
    /// {"file", "side": "old" or "new", "line", "first_line", "code", "is_resolved", "messages": [{"author", "text",
    /// "link", "written_at"}]}. Leave out `line` when that line is gone, and `file` too when it is about the pull
    /// request as a whole. `code` is the text of the line, and `written_at` is in seconds since 1970.
    file: PathBuf,
}

/// The changes of a worktree, compared with the same base as the user sees.
struct ChangedWorktree {
    root: PathBuf,
    base: String,
    key: WorktreeKey,
    /// Null when a commit is checked out.
    branch: Option<String>,
    settings: Settings,
    changes: Vec<FileChange>,
}

impl ChangedWorktree {
    fn read_index(&self) -> Result<Index, String> {
        let languages = Languages::load().expect("the built-in language files are valid");
        Index::of_repository(&self.root, &Version::Worktree, languages).map_err(as_text)
    }
}

#[tool_router]
impl OffleashTools {
    #[tool(
        description = "Reads the user's open review comments on the worktree you are working in."
    )]
    fn get_comments(
        &self,
        Parameters(GetComments { folder }): Parameters<GetComments>,
    ) -> Result<String, String> {
        let worktree = find_key(&folder)?;
        let comments = read_comments(&self.data_folder, &worktree, current_session().as_deref())
            .map_err(as_text)?;
        if comments.is_empty() {
            return Ok("There are no open comments.".to_owned());
        }
        let pull_request = CommentStore::open(&self.data_folder)
            .map_err(as_text)?
            .pull_request_of(&worktree)
            .map_err(as_text)?;
        let branch = read_branch(&folder);
        Ok(describe(
            &comments,
            branch.as_deref(),
            pull_request.as_deref(),
        ))
    }

    #[tool(
        description = "Marks a review comment as handled, after you did what it asks, or to say why you didn't. The user sees your answer."
    )]
    fn resolve_comment(
        &self,
        Parameters(asked): Parameters<ResolveComment>,
    ) -> Result<String, String> {
        let ResolveComment {
            folder,
            id,
            answer,
            needs_user,
            places,
        } = asked;
        let worktree = find_key(&folder)?;
        let places = places.unwrap_or_default().into_iter();
        let places: Vec<CommentPlace> = places
            .map(|place| find_place(worktree.folder(), &place.file, place.line))
            .collect::<Result<_, _>>()
            .map_err(as_text)?;
        let answer = NewAnswer {
            text: answer.trim(),
            needs_user,
            places: &places,
        };
        let session = current_session();
        let session = session.as_deref();
        agent::resolve_comment(&self.data_folder, &worktree, session, id, &answer)
            .map_err(as_text)?;
        let mut told = format!("Comment {id} is marked as handled.");
        if !needs_user {
            self.keep_fix_of(&folder, id);
            if let Some(question) = self.ask_to_remember(&worktree, id) {
                told += "\n\n";
                told += question.trim_end();
            }
        }
        Ok(told)
    }

    #[tool(
        description = "Lists the worktrees of the user's repositories, the last changed one first."
    )]
    fn list_worktrees(
        &self,
        Parameters(ListWorktrees { search }): Parameters<ListWorktrees>,
    ) -> Result<String, String> {
        let settings = SettingsFile::in_folder(&self.data_folder)
            .read()
            .map_err(as_text)?;
        let (worktrees, problems) = read_all_worktrees(&settings);
        let search = search.unwrap_or_default();
        Ok(describe_worktrees(
            worktrees,
            &problems,
            &search,
            SystemTime::now(),
        ))
    }

    #[tool(
        description = "Shows a worktree to the user in Offleash, with its changes since the branch it is stacked on, or else the main branch. Starts Offleash when it is closed."
    )]
    fn open_review(&self, Parameters(asked): Parameters<OpenReview>) -> Result<String, String> {
        let settings = SettingsFile::in_folder(&self.data_folder)
            .read()
            .map_err(as_text)?;
        let worktree = find_worktree(&asked.folder, &settings).map_err(as_text)?;
        let shown = worktree.path.display().to_string();
        if let Some(base) = &asked.base {
            find_commit(&worktree.path, base).map_err(as_text)?;
        }
        let others = self.find_together(&asked, &worktree.path, &settings)?;
        let requests = self.ask_for_work(&asked, &others);
        // Before the user can see it and write a comment.
        if let Some(link) = &asked.pull_request {
            self.start_pull_request_review(&worktree.path, link)?;
        }
        let key = find_key(&worktree.path)?;
        self.link_session(&asked.session_name, &key)?;
        for other in &others {
            self.link_session(&asked.session_name, &find_key(&other.path)?)?;
        }
        let request = WindowRequest {
            worktree: Some(worktree.path),
            base: asked.base.clone(),
            path: asked.file.map(|file| with_slashes(&file)),
            line: asked.line,
            together: others.iter().map(|other| other.path.clone()).collect(),
        };
        ask_for_window(&self.data_folder, &request, &self.start_window).map_err(as_text)?;
        if let Some(base) = &asked.base {
            self.wait_until_compared_with(base, &key, &asked.folder);
        }
        let others = others.iter().map(|other| other.path.display().to_string());
        let shown: Vec<String> = [shown].into_iter().chain(others).collect();
        let shows = format!("Offleash shows {}.", shown.join(" and "));
        let answers = [shows].into_iter().chain(requests);
        Ok(answers.collect::<Vec<_>>().join("\n\n"))
    }

    #[tool(
        description = "Reads the groups the user reviews the changes of a worktree in, with every changed file."
    )]
    fn get_groups(
        &self,
        Parameters(GetGroups { folder }): Parameters<GetGroups>,
    ) -> Result<String, String> {
        let worktree = self.read_changed_worktree(&folder, None)?;
        if worktree.changes.is_empty() {
            return Ok(format!("There are no changes since {}.", worktree.base));
        }
        let arranged = Arrangements::open(&self.data_folder)
            .and_then(|arrangements| arrangements.read(&worktree.key, worktree.branch.as_deref()))
            .map_err(as_text)?;
        let index = worktree.read_index()?;
        let grouping = group_changes(&index, &worktree.changes, &worktree.settings, &arranged);
        Ok(describe_groups(&grouping.groups))
    }

    #[tool(
        description = "Makes, renames, reorders or removes the groups the user reviews the changes of a worktree in. Your list takes the place of all earlier groups from an AI tool. Changed files you leave out stay in groups Offleash makes itself, after yours."
    )]
    fn set_groups(
        &self,
        Parameters(SetGroups { folder, groups }): Parameters<SetGroups>,
    ) -> Result<String, String> {
        let worktree = self.read_changed_worktree(&folder, None)?;
        let groups: Vec<ArrangedGroup> = groups.into_iter().map(ArrangedGroup::from).collect();
        check_arrangement(&groups, &worktree.changes).map_err(as_text)?;
        Arrangements::open(&self.data_folder)
            .and_then(|mut arrangements| {
                arrangements.save(&worktree.key, worktree.branch.as_deref(), &groups)
            })
            .map_err(as_text)?;
        if groups.is_empty() {
            return Ok("Offleash uses its own groups again.".to_owned());
        }
        let grouped: usize = groups.iter().map(|group| group.paths.len()).sum();
        let changed = worktree.changes.iter().map(|change| change.path.clone());
        let changed: BTreeSet<String> = changed.collect();
        let index = worktree.read_index()?;
        let unknown = groups.iter().filter_map(|group| {
            let linked = link_names(group.note.as_ref()?, &index, &group.paths, &changed);
            Some(linked.unknown)
        });
        let unknown: BTreeSet<String> = unknown.flatten().collect();
        let mut answer = format!(
            "Groups saved: {}. Changed files that are not in them: {}.",
            groups.len(),
            worktree.changes.len() - grouped
        );
        if !unknown.is_empty() {
            let unknown: Vec<String> = unknown.into_iter().collect();
            answer += &format!(
                " These names in your notes are not links, because the changes have none or more than one of them: {}. Check them.",
                unknown.join(", ")
            );
        }
        Ok(answer)
    }

    #[tool(
        description = "Shows your summary of the changes in a worktree above everything else in its review. It takes the place of the summary before it, and an empty one removes that."
    )]
    fn set_summary(
        &self,
        Parameters(SetSummary { folder, summary }): Parameters<SetSummary>,
    ) -> Result<String, String> {
        let settings = SettingsFile::in_folder(&self.data_folder)
            .read()
            .map_err(as_text)?;
        let summary = summary.trim();
        check_summary(summary, settings.longest_summary).map_err(as_text)?;
        let (worktree, branch) = (find_key(&folder)?, read_branch(&folder));
        Summaries::open(&self.data_folder)
            .and_then(|mut summaries| summaries.save(&worktree, branch.as_deref(), summary))
            .map_err(as_text)?;
        Ok(if summary.is_empty() {
            "The summary is removed.".to_owned()
        } else {
            "The user sees your summary at the top of the review.".to_owned()
        })
    }

    #[tool(
        description = "Puts the comments that are already on a pull request into its review as notes, for the user to read. They are never work for you. The file takes the place of all earlier notes, and an empty one removes them."
    )]
    fn set_pull_request_comments(
        &self,
        Parameters(asked): Parameters<SetPullRequestComments>,
    ) -> Result<String, String> {
        let SetPullRequestComments { folder, file } = asked;
        let worktree = find_key(&folder)?;
        let discussions = read_discussions(&file).map_err(as_text)?;
        Discussions::open(&self.data_folder)
            .and_then(|mut saved| {
                saved.save(&worktree, read_branch(&folder).as_deref(), &discussions)
            })
            .map_err(as_text)?;
        let resolved = discussions.iter().filter(|one| one.is_resolved).count();
        Ok(format!(
            "Discussions in the review: {}. Resolved ones among them: {resolved}.",
            discussions.len()
        ))
    }
}

impl OffleashTools {
    fn start_pull_request_review(&self, folder: &Path, link: &str) -> Result<(), String> {
        // The window opens it in the browser.
        if !link.starts_with("https://") {
            return Err(format!("{link} is not a link that starts with https://."));
        }
        CommentStore::open(&self.data_folder)
            .map_err(as_text)?
            .start_pull_request_review(&find_key(folder)?, link)
            .map_err(as_text)
    }

    /// The groups an agent asks for next are those of the review on screen. It opens just as well without this.
    fn wait_until_compared_with(&self, base: &str, worktree: &WorktreeKey, folder: &Path) {
        let Ok(tabs) = OpenTabs::open(&self.data_folder) else {
            return;
        };
        let branch = read_branch(folder);
        let end = Instant::now() + LONGEST_WAIT_FOR_REVIEW;
        while Instant::now() < end {
            let shown = tabs.read().unwrap_or_default();
            if shown.find_base(worktree, branch.as_deref()).as_deref() == Some(base) {
                return;
            }
            thread::sleep(PAUSE_BETWEEN_LOOKS);
        }
    }

    /// The worktrees to show together with the one that is asked for, each one once.
    fn find_together(
        &self,
        asked: &OpenReview,
        asked_for: &Path,
        settings: &Settings,
    ) -> Result<Vec<Worktree>, String> {
        let mut found: Vec<Worktree> = Vec::new();
        for folder in asked.together.iter().flatten() {
            let other = find_worktree(folder, settings).map_err(as_text)?;
            let is_known = |path: &Path| path == other.path;
            if !is_known(asked_for) && !found.iter().any(|one| is_known(&one.path)) {
                found.push(other);
            }
        }
        if !found.is_empty() && asked.pull_request.is_some() {
            return Err("Open the pull request of someone else on its own.".to_owned());
        }
        Ok(found)
    }

    /// What the agent still has to do, for each worktree.
    fn ask_for_work(&self, asked: &OpenReview, others: &[Worktree]) -> Vec<String> {
        let ask = |asked: &OpenReview| {
            let requests = [
                self.ask_to_check(asked),
                self.ask_to_explain(asked),
                self.ask_for_patterns(asked),
            ];
            requests.into_iter().flatten().collect::<Vec<_>>()
        };
        let mut requests = ask(asked);
        for other in others {
            let asked = OpenReview {
                folder: other.path.clone(),
                session_name: asked.session_name.clone(),
                file: None,
                line: None,
                base: None,
                pull_request: None,
                together: None,
            };
            let folder = other.path.display();
            let about = ask(&asked).into_iter();
            requests.extend(about.map(|request| format!("For {folder}: {request}")));
        }
        requests
    }

    /// The hook does this as well, and knows it better after Claude Code continued an older session. But not every
    /// project has the hook.
    fn link_session(&self, name: &str, worktree: &WorktreeKey) -> Result<(), String> {
        let sessions = Sessions::open(&self.data_folder);
        let linked = sessions.and_then(|mut sessions| match current_session() {
            Some(session) => sessions.link(&session, Some(name), worktree),
            // This AI tool doesn't say which session it is. The comments are no longer for an earlier one.
            None => sessions.unlink(worktree),
        });
        linked.map_err(as_text)
    }

    /// Null for a small change, and for one the agent explained already. The review opens just as well without it, so a
    /// problem is not told.
    fn ask_to_explain(&self, asked: &OpenReview) -> Option<String> {
        // The work of someone else is not this agent's to explain.
        if asked.pull_request.is_some() {
            return None;
        }
        let worktree = self
            .read_changed_worktree(&asked.folder, asked.base.clone())
            .ok()?;
        let wanted = &worktree.settings.explanations;
        let arrangements = Arrangements::open(&self.data_folder).ok()?;
        let arranged = arrangements
            .read(&worktree.key, worktree.branch.as_deref())
            .ok()?;
        let count = count_without_group(&worktree.changes, &arranged);
        let is_wanted = wanted.ask && count >= wanted.fewest_files;
        is_wanted.then(|| EXPLAIN_CHANGES.replace("{count}", &count.to_string()))
    }

    /// `base` is null to compare with what the review on screen does.
    fn read_changed_worktree(
        &self,
        folder: &Path,
        base: Option<String>,
    ) -> Result<ChangedWorktree, String> {
        let settings = SettingsFile::in_folder(&self.data_folder)
            .read()
            .map_err(as_text)?;
        let worktree = find_worktree(folder, &settings).map_err(as_text)?;
        let key = find_key(&worktree.path)?;
        // The user or an AI tool can have chosen another one than Offleash finds by itself.
        let shown_base = OpenTabs::open(&self.data_folder)
            .and_then(|tabs| tabs.read())
            .map_err(as_text)?
            .find_base(&key, worktree.branch.as_deref());
        let base = base.or(shown_base).unwrap_or(worktree.base);
        let changes =
            read_changes(&worktree.path, &Version::Worktree, &base, &settings).map_err(as_text)?;
        Ok(ChangedWorktree {
            key,
            branch: worktree.branch,
            root: worktree.path,
            base,
            settings,
            changes,
        })
    }
}

#[tool_handler(router = (Self::tool_router() + Self::notes_router() + Self::pages_router() + Self::pull_requests_router()))]
impl ServerHandler for OffleashTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_instructions(INSTRUCTIONS)
    }
}

/// Has the open window show something, or starts one that does.
pub fn ask_for_window(
    data_folder: &Path,
    request: &WindowRequest,
    start_window: &StartWindow,
) -> Result<(), Box<dyn error::Error>> {
    if let Some(worktree) = &request.worktree {
        // The review opens just as well without it.
        let _ = add_to_inbox(worktree, &SettingsFile::in_folder(data_folder));
    }
    WindowRequests::open(data_folder)?.ask(request)?;
    // Let go of again right away, so the new window can have it.
    let is_closed = claim_window(data_folder)?.is_some();
    if is_closed {
        start_window()?;
    }
    Ok(())
}

fn find_key(folder: &Path) -> Result<WorktreeKey, String> {
    WorktreeKey::find(folder)
        .ok_or_else(|| format!("{} is not in a git worktree.", folder.display()))
}

fn as_text(error: impl ToString) -> String {
    error.to_string()
}
