//! Marks and comments hang on the name of a branch. This moves them along when the branch gets another name.

use std::path::Path;

use rusqlite::{TransactionBehavior, params};

use crate::comments::WorktreeKey;
use crate::database::{DatabaseError, check_version, open_database};
use crate::git::read_git;
use crate::reviewed::start_of_comparison;

/// What git writes in the history of a branch when it gets another name.
const START: &str = "Branch: renamed refs/heads/";
const BETWEEN: &str = " to refs/heads/";

/// Gives everything that was saved for the earlier names of `branch` its name of now.
pub fn follow_renames(
    data_folder: &Path,
    root: &Path,
    worktree: &WorktreeKey,
    branch: &str,
) -> Result<(), DatabaseError> {
    let earlier = find_earlier_names(root, branch);
    if earlier.is_empty() {
        return Ok(());
    }
    let mut database = open_database(data_folder)?;
    check_version(&database)?;
    let transaction = database.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for name in &earlier {
        let names = params![worktree.as_str(), name, branch];
        // What was already saved under the new name is newer, so that stays.
        transaction.execute(
            "UPDATE OR IGNORE review_progress SET branch = ?3 WHERE worktree = ?1 AND branch = ?2",
            names,
        )?;
        transaction.execute(
            "UPDATE OR IGNORE summaries SET branch = ?3 WHERE worktree = ?1 AND branch = ?2",
            names,
        )?;
        let has_groups: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM arranged_groups WHERE worktree = ?1 AND branch = ?2)",
            params![worktree.as_str(), branch],
            |row| row.get(0),
        )?;
        // Two lists of groups can't be mixed.
        if !has_groups {
            for table in ["arranged_groups", "arranged_files"] {
                transaction.execute(
                    &format!("UPDATE {table} SET branch = ?3 WHERE worktree = ?1 AND branch = ?2"),
                    names,
                )?;
            }
        }
        transaction.execute(
            "UPDATE comments SET branch = ?3 WHERE worktree = ?1 AND branch = ?2",
            names,
        )?;
        transaction.execute(
            "UPDATE discussions SET branch = ?3 WHERE worktree = ?1 AND branch = ?2",
            names,
        )?;
        let has_check: bool = transaction.query_row(
            "SELECT EXISTS (SELECT 1 FROM note_check_times WHERE worktree = ?1 AND branch = ?2)",
            params![worktree.as_str(), branch],
            |row| row.get(0),
        )?;
        // The counts of two checks can't be mixed.
        if !has_check {
            for table in ["note_checks", "note_check_times"] {
                transaction.execute(
                    &format!("UPDATE OR REPLACE {table} SET branch = ?3 WHERE worktree = ?1 AND branch = ?2"),
                    names,
                )?;
            }
        }
        for table in ["reviewed_files", "commented_changes"] {
            transaction.execute(
                &format!(
                    "UPDATE OR IGNORE {table} SET comparison = ?3 || substr(comparison, length(?2) + 1)
                     WHERE worktree = ?1 AND substr(comparison, 1, length(?2)) = ?2"
                ),
                params![
                    worktree.as_str(),
                    start_of_comparison(Some(name)),
                    start_of_comparison(Some(branch))
                ],
            )?;
        }
    }
    transaction.commit()?;
    Ok(())
}

/// Without the names that another branch has by now. Empty when git keeps no history of the branch.
fn find_earlier_names(root: &Path, branch: &str) -> Vec<String> {
    let branch = format!("refs/heads/{branch}");
    let history = read_git(root, &["reflog", "show", "--format=%gs", &branch, "--"]);
    let mut names = read_earlier_names(&history.unwrap_or_default());
    names.retain(|name| {
        let name = format!("refs/heads/{name}");
        read_git(root, &["show-ref", "--verify", "--quiet", &name]).is_err()
    });
    names
}

/// The latest one first.
fn read_earlier_names(history: &str) -> Vec<String> {
    let renames = history.lines().filter_map(|line| line.strip_prefix(START));
    let names = renames.filter_map(|names| Some(names.split_once(BETWEEN)?.0.to_owned()));
    names.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_can_have_had_many_names() {
        let history = "commit: more\n\
                       Branch: renamed refs/heads/feat/b to refs/heads/c\n\
                       commit: Branch: renamed\n\
                       Branch: renamed refs/heads/a to refs/heads/feat/b\n\
                       branch: Created from main\n";

        assert_eq!(read_earlier_names(history), ["feat/b", "a"]);
    }
}
