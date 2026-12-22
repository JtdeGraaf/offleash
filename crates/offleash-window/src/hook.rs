use std::error::Error;
use std::io::{self, Read as _};
use std::process::exit;

use offleash_core::agent::answer_hook;
use offleash_core::comments::CommentStore;
use offleash_core::settings::{SettingsFile, find_data_folder};

/// Answers a Claude Code hook without opening a window.
pub fn run() -> ! {
    match answer() {
        Ok(answer) => {
            print!("{}", answer.unwrap_or_default());
            exit(0)
        }
        // Claude Code shows the user why, and Claude works on.
        Err(error) => {
            eprintln!("offleash hook: {error}");
            exit(1)
        }
    }
}

fn answer() -> Result<Option<String>, Box<dyn Error>> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let folder = find_data_folder()?;
    let settings = SettingsFile::in_folder(&folder).read()?;
    let mut store = CommentStore::open(&folder)?;
    Ok(answer_hook(&input, &mut store, settings.longest_hook_text)?)
}
