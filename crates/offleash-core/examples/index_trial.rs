//! Measures the index on a real repository: `cargo run --release --example index_trial -- <folder> [file ending] [skipped calls]`.
//! Shows 50 calls with where they lead, to judge by hand.

use std::path::Path;
use std::time::Instant;
use std::{env, fs};

use offleash_core::index::Index;
use offleash_core::language::Languages;
use offleash_core::version::Version;

const SAMPLED_CALLS: usize = 50;
const SHOWN_PLACES: usize = 4;

fn main() {
    let folder = env::args().nth(1).expect("pass the folder of a repository");
    let ending = env::args().nth(2).unwrap_or_default();
    let skipped_calls = env::args().nth(3).map_or(0, |count| count.parse().unwrap());
    let root = Path::new(&folder);
    let line_text = |path: &str, line: usize| {
        let content = fs::read(root.join(path)).unwrap();
        let text = String::from_utf8_lossy(&content);
        text.lines().nth(line - 1).unwrap().trim().to_owned()
    };

    let start = Instant::now();
    let mut index =
        Index::of_repository(root, &Version::Worktree, Languages::load().unwrap()).unwrap();
    let full_index_time = start.elapsed();
    let memory = memory_stats::memory_stats().unwrap().physical_mem / 1_000_000;

    let longest_path = index
        .files()
        .iter()
        .max_by_key(|(_, symbols)| symbols.calls.len())
        .map(|(path, _)| path.clone())
        .unwrap();
    let source = fs::read_to_string(root.join(&longest_path)).unwrap();
    let start = Instant::now();
    index.update_file(&longest_path, &source);
    let update_time = start.elapsed();

    let methods: usize = index.files().values().map(|file| file.methods.len()).sum();
    let calls: usize = index.files().values().map(|file| file.calls.len()).sum();
    println!(
        "{} files, {methods} methods, {calls} calls",
        index.files().len()
    );
    println!("full index {full_index_time:.2?}, {memory} MB; largest file again {update_time:.2?}");

    let declared: std::collections::HashSet<&str> = index
        .files()
        .values()
        .flat_map(|file| &file.methods)
        .map(|method| method.name.as_str())
        .collect();
    let candidates: Vec<_> = index
        .files()
        .iter()
        .filter(|(path, _)| path.ends_with(&ending))
        .flat_map(|(path, file)| file.calls.iter().map(move |call| (path, call)))
        .filter(|(_, call)| declared.contains(call.name.as_str()))
        .collect();
    for (number, (path, call)) in candidates
        .iter()
        .skip(skipped_calls)
        .step_by((candidates.len() / SAMPLED_CALLS).max(1))
        .take(SAMPLED_CALLS)
        .enumerate()
    {
        let places = index.find_definitions(path, call);
        println!("\n{}. {} in {path}:{}", number + 1, call.name, call.line);
        println!("   {}", line_text(path, call.line));
        println!("   {} found", places.len());
        for place in places.iter().take(SHOWN_PLACES) {
            println!(
                "   > {}:{} {}",
                place.path,
                place.line,
                line_text(&place.path, place.line)
            );
        }
    }
}
