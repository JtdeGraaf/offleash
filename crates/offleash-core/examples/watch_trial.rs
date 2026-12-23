//! Edits, commits and deletes worktrees while they are watched and read, and counts git commands that fail:
//! `cargo run --release --example watch_trial [-- inbox]`. With `inbox`, the inbox is read without a pause too.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;
use std::{env, fs, thread};

use offleash_core::changes::read_changes;
use offleash_core::inbox::read_worktrees;
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;
use offleash_core::watch::{WatchEvent, watch_worktree};

const ROUNDS: usize = 25;
const COMMITS: usize = 4;
const FILES: usize = 40;

fn main() {
    let folder = env::temp_dir().join(format!("offleash-watch-trial-{}", std::process::id()));
    let repository = folder.join("repository");
    fs::create_dir_all(&repository).unwrap();
    assert!(git(
        &repository,
        &["init", "--quiet", "--initial-branch=main"]
    ));
    write_files(&repository, 0);
    assert!(commit(&repository));
    let settings = SettingsFile::in_folder(&folder).read().unwrap();

    let is_done = Arc::new(AtomicBool::new(false));
    let inbox = (env::args().nth(1).as_deref() == Some("inbox")).then(|| {
        let (repository, settings, is_done) =
            (repository.clone(), settings.clone(), is_done.clone());
        thread::spawn(move || {
            while !is_done.load(Ordering::Relaxed) {
                let _ = read_worktrees(&repository, &settings);
            }
        })
    });

    let reads = Arc::new(AtomicUsize::new(0));
    let gone = Arc::new(AtomicUsize::new(0));
    let (mut failed_commits, mut failed_deletes, mut left_behind) = (0, 0, 0);
    for round in 0..ROUNDS {
        let path = folder.join(format!("work-{round}"));
        let shown_path = path.to_str().unwrap().to_owned();
        assert!(git(
            &repository,
            &["worktree", "add", "--quiet", &shown_path]
        ));
        let watch = watch_worktree(path.clone(), "main", &settings.watch, {
            let (root, reads, gone): (PathBuf, _, _) = (path.clone(), reads.clone(), gone.clone());
            let generated_files = settings.generated_files.clone();
            move |event| match event {
                WatchEvent::Edited(_) => {
                    let _ = read_changes(&root, &Version::Worktree, "main", 3, &generated_files);
                    reads.fetch_add(1, Ordering::Relaxed);
                }
                WatchEvent::Gone => {
                    gone.fetch_add(1, Ordering::Relaxed);
                }
            }
        })
        .unwrap();

        for number in 1..=COMMITS {
            write_files(&path, number);
            // Around the moment the app starts reading.
            thread::sleep(Duration::from_millis(250 + 25 * (round % 8) as u64));
            failed_commits += usize::from(!commit(&path));
        }
        failed_deletes += usize::from(!git(
            &repository,
            &["worktree", "remove", "--force", &shown_path],
        ));
        thread::sleep(Duration::from_millis(700));
        left_behind += usize::from(path.exists());
        drop(watch);
    }
    is_done.store(true, Ordering::Relaxed);
    if let Some(inbox) = inbox {
        inbox.join().unwrap();
    }

    println!(
        "{failed_commits} of {} commits failed, {failed_deletes} of {ROUNDS} deletes failed, \
         {left_behind} folders left; {} reads, {} worktrees seen going",
        ROUNDS * COMMITS,
        reads.load(Ordering::Relaxed),
        gone.load(Ordering::Relaxed)
    );
    let _ = fs::remove_dir_all(&folder);
}

fn write_files(folder: &Path, number: usize) {
    for file in 0..FILES {
        fs::write(
            folder.join(format!("file-{file}.txt")),
            format!("text {number}\n"),
        )
        .unwrap();
    }
}

fn commit(folder: &Path) -> bool {
    let identity = [
        "-c",
        "user.name=Trial",
        "-c",
        "user.email=trial@example.com",
    ];
    let message = [
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--quiet",
        "-m",
        "trial",
    ];
    git(folder, &["add", "--all"]) && git(folder, &[&identity[..], &message[..]].concat())
}

fn git(folder: &Path, arguments: &[&str]) -> bool {
    let output = Command::new("git")
        .arg("-C")
        .arg(folder)
        .args(arguments)
        .output()
        .unwrap();
    if !output.status.success() {
        println!(
            "{arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    output.status.success()
}
