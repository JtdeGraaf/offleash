//! Prints the moved code in a real change, to judge by hand.
//!
//! `cargo run -p offleash-core --release --example moved_trial -- <folder> <base>`

use std::env;
use std::error::Error;
use std::path::Path;
use std::time::Instant;

use offleash_core::changes::read_changes;
use offleash_core::moved::find_moved_code;
use offleash_core::settings::{SettingsFile, find_data_folder};
use offleash_core::version::Version;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let [folder, base] = arguments.as_slice() else {
        return Err("give a folder and a base".into());
    };
    let settings = SettingsFile::in_folder(&find_data_folder()?).read()?;
    let changes = read_changes(
        Path::new(folder),
        &Version::Worktree,
        base,
        settings.hidden_lines_around_change,
        &settings.generated_files,
    )?;
    let start = Instant::now();
    let moved = find_moved_code(&changes, &settings.moved_code);
    println!("{} files, {:?}", changes.len(), start.elapsed());
    for one in moved {
        println!("{} -> {}", one.from_path, one.to_path);
        for piece in one.pieces {
            println!(
                "    {} -> {}: {} lines",
                piece.old_line, piece.new_line, piece.count
            );
        }
    }
    Ok(())
}
