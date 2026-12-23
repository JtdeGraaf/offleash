//! Shows the groups of a real change, to judge by hand:
//! `cargo run --release --example groups_trial -- <worktree folder> <base>`.

use std::env;
use std::path::Path;
use std::time::Instant;

use offleash_core::changes::{Changes, read_changes};
use offleash_core::groups::group_changes;
use offleash_core::index::Index;
use offleash_core::language::Languages;
use offleash_core::settings::SettingsFile;
use offleash_core::version::Version;

fn main() {
    let folder = env::args().nth(1).expect("pass the folder of a worktree");
    let base = env::args().nth(2).expect("pass a base branch or commit");
    let root = Path::new(&folder);
    let settings = SettingsFile::find().unwrap().read().unwrap();
    let lines_around = settings.hidden_lines_around_change;
    let files = read_changes(
        root,
        &Version::Worktree,
        &base,
        lines_around,
        &settings.generated_files,
    )
    .unwrap();
    let changes = Changes::new(files);
    let index = Index::of_repository(root, &Version::Worktree, Languages::load().unwrap()).unwrap();

    let start = Instant::now();
    let groups = group_changes(&index, changes.files(), &settings.file_kinds, &[]).groups;
    println!(
        "{} files became {} groups, in {:.2?}",
        changes.files().len(),
        groups.len(),
        start.elapsed()
    );
    for (number, group) in groups.iter().enumerate() {
        println!(
            "\n{number}. {:?} {} +{} ({})",
            group.kind,
            group.names.join(", "),
            group.unnamed_files,
            group.folder
        );
        for path in &group.paths {
            println!("   - {path}");
        }
    }
}
