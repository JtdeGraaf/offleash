//! Shows the flow order of a real change, to judge by hand:
//! `cargo run --release --example flow_trial -- <worktree folder> <base>`.

use std::env;
use std::path::Path;
use std::time::Instant;

use offleash_core::changes::{Changes, read_changes};
use offleash_core::flow::work_out_flow;
use offleash_core::index::Index;
use offleash_core::language::Languages;
use offleash_core::settings::SettingsFile;

fn main() {
    let folder = env::args().nth(1).expect("pass the folder of a worktree");
    let base = env::args().nth(2).expect("pass a base branch or commit");
    let root = Path::new(&folder);
    let settings = SettingsFile::find().unwrap().read().unwrap();
    let changes = Changes::new(read_changes(root, &base, 3, &settings.generated_files).unwrap());
    let index = Index::of_repository(root, Languages::load().unwrap()).unwrap();

    let start = Instant::now();
    let flow = work_out_flow(&index, changes.files());
    println!(
        "{} files became {} steps and {} left over, in {:.2?}\n",
        changes.files().len(),
        flow.steps.len(),
        flow.rest.len(),
        start.elapsed()
    );
    for (number, step) in flow.steps.iter().enumerate() {
        let others: Vec<&str> = step
            .parts
            .iter()
            .skip(1)
            .map(|part| part.path.as_str())
            .collect();
        println!(
            "{:>3}. {}{}  ({}:{}) callers {}, outside {}, test {}{}",
            number + 1,
            "  ".repeat(step.depth),
            step.name,
            step.place.path,
            step.place.line,
            step.callers,
            step.callers_outside,
            step.has_test,
            if others.is_empty() {
                String::new()
            } else {
                format!("\n          with {}", others.join(", "))
            }
        );
    }
    println!("\nNot in the flow:");
    for change in &flow.rest {
        println!("  {}", change.path);
    }
}
