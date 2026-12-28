mod repository;

use std::time::{Duration, SystemTime};

use offleash_core::change_size::ChangeSize;
use offleash_core::comments::CommentCounts;
use offleash_core::inbox::{Worktree, read_worktrees};
use offleash_core::next_step::{NextStep, Standing};
use offleash_core::reviewed::Progress;
use offleash_core::sessions::SessionStatus;
use offleash_core::settings::{Settings, SettingsFile};
use tempfile::TempDir;

use repository::worktree_with_one_commit;

#[test]
fn a_question_goes_before_reading_and_reading_before_the_agent() {
    let (worktree, seen_at) = seen_worktree();
    let ready = Standing {
        size: Some(size(3, 20, 4)),
        ..Standing::default()
    };
    let with_comments = |comments| Standing { comments, ..ready };
    let step = |standing: Standing| standing.next_step(&worktree);

    let answered = CommentCounts {
        answered: 1,
        waiting: 1,
        ..CommentCounts::default()
    };
    let held = CommentCounts {
        held: 1,
        ..CommentCounts::default()
    };
    let waiting = CommentCounts {
        waiting: 1,
        ..CommentCounts::default()
    };
    let working = Some(SessionStatus::Working);
    assert_eq!(step(with_comments(answered)), NextStep::NeedsYou);
    assert_eq!(step(with_comments(held)), NextStep::NeedsYou);
    assert_eq!(step(with_comments(waiting)), NextStep::ReadyToReview);
    let after_reading = |session| {
        step(Standing {
            progress: progress(3, 3, seen_at),
            session,
            ..with_comments(waiting)
        })
    };
    assert_eq!(after_reading(None), NextStep::WithAgent);
    let is_waiting = Some(SessionStatus::Waiting);
    assert_eq!(after_reading(is_waiting), NextStep::WithAgent);
    let has_stopped = Some(SessionStatus::Stopped);
    assert_eq!(after_reading(has_stopped), NextStep::NeedsYou);
    assert_eq!(
        step(Standing {
            session: working,
            ..ready
        }),
        NextStep::WithAgent
    );
    assert_eq!(step(ready), NextStep::ReadyToReview);
    assert_eq!(step(Standing::default()), NextStep::ReadyToReview);
    let empty = Standing {
        size: Some(size(0, 0, 0)),
        progress: progress(1, 3, seen_at),
        ..ready
    };
    assert_eq!(step(empty), NextStep::Nothing);
    let old = Standing {
        size: None,
        is_old: true,
        ..ready
    };
    assert_eq!(step(old), NextStep::Nothing);
}

#[test]
fn a_reviewed_change_is_ready_again_after_an_edit() {
    let (mut worktree, seen_at) = seen_worktree();
    let reviewed = |count| Standing {
        progress: progress(count, 3, seen_at),
        size: Some(size(3, 20, 4)),
        ..Standing::default()
    };
    assert_eq!(reviewed(2).next_step(&worktree), NextStep::ReadyToReview);
    assert_eq!(reviewed(3).next_step(&worktree), NextStep::Nothing);

    worktree.last_change = Some(seen_at + Duration::from_secs(2));

    assert!(reviewed(3).has_changed_since(&worktree));
    assert_eq!(reviewed(3).next_step(&worktree), NextStep::ReadyToReview);
}

/// With a review that was on screen at its last change.
fn seen_worktree() -> (Worktree, SystemTime) {
    let repository = worktree_with_one_commit();
    let found = read_worktrees(repository.path(), &default_settings()).unwrap();
    let worktree = found.into_iter().next().unwrap();
    let seen_at = worktree.last_change.unwrap();
    (worktree, seen_at)
}

fn progress(reviewed: usize, files: usize, seen_at: SystemTime) -> Option<(Progress, SystemTime)> {
    Some((Progress { reviewed, files }, seen_at))
}

fn size(files: usize, added: usize, removed: usize) -> ChangeSize {
    ChangeSize {
        files,
        added,
        removed,
    }
}

fn default_settings() -> Settings {
    let folder = TempDir::new().unwrap();
    SettingsFile::in_folder(folder.path()).read().unwrap()
}
