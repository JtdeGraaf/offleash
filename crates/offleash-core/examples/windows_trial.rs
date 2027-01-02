//! Uses a program with a window out of sight, to see whether it works and how fast it is.
//!
//! `cargo run -p offleash-core --release --example windows_trial -- <what to do> <folder for pictures> <program> [<argument>...]`
//!
//! What to do is JSON: a list of steps, each with a list of inputs as in `user_input.rs`. After each step there is a picture.

use std::error::Error;
use std::path::Path;
use std::process::{Command, exit};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

use offleash_core::live_programs::in_between::run_in_between;
use offleash_core::live_programs::{LiveProgram, Start, Step, step_together};
use offleash_core::platform::run_own_command;
use offleash_core::running::progress::Working;

const TIME_FOR_CHANGES: Duration = Duration::from_millis(600);
const STEPS: u32 = 60;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    let run_own = |first: &String| run_own_command(first).or_else(|| run_in_between(first));
    if let Some(ended) = arguments.first().and_then(run_own) {
        exit(ended? as i32);
    }
    let [what, folder, program, rest @ ..] = arguments.as_slice() else {
        return Err("give what to do, a folder and a program".into());
    };
    let steps: Vec<Step> = serde_json::from_str(&fs::read_to_string(what)?)?;
    let folder = Path::new(folder);
    let started = Instant::now();
    let mut command = Command::new(program);
    command.args(rest);
    let mut program = LiveProgram::start(
        Start {
            name: program.clone(),
            command,
            opens_window: true,
            uses_windows: true,
            log: folder.join("said.log"),
            longest_start: Duration::from_secs(30),
            longest_step: Duration::from_secs(10),
        },
        &Working::default(),
    )?;
    let mut picture = Vec::new();
    let mut go_on = |step: &Step| -> Result<Vec<u8>, Box<dyn Error>> {
        let moment = step_together([&mut program], step).remove(0)?;
        if !moment.picture.is_empty() {
            picture = moment.picture;
        }
        Ok(picture.clone())
    };
    go_on(&Step::default())?;
    println!("started in {:?}", started.elapsed());
    thread::sleep(TIME_FOR_CHANGES * 3);
    fs::write(folder.join("0.jpg"), go_on(&Step::default())?)?;
    for (number, step) in steps.iter().enumerate() {
        go_on(step)?;
        thread::sleep(TIME_FOR_CHANGES);
        let picture = go_on(&Step::default())?;
        fs::write(folder.join(format!("{}.jpg", number + 1)), picture)?;
    }
    let using = Instant::now();
    for _ in 0..STEPS {
        go_on(&Step::default())?;
    }
    println!("{:?} for a step", using.elapsed() / STEPS);
    Ok(())
}
