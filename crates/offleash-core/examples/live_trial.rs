//! Plays a Godot game in two versions at once, to see whether it works and how fast it is.
//!
//! `cargo run -p offleash-core --release --example live_trial -- <godot program> <copy of a game> <another copy>`
//!
//! It writes in both folders, so only give it copies.

use std::error::Error;
use std::path::Path;
use std::process::{Command, exit};
use std::time::{Duration, Instant};
use std::{env, fs};

use offleash_core::live_programs::{
    Input, LiveProgram, Moment, MouseButton, Start, Step, step_together,
};
use offleash_core::platform::run_own_command;
use offleash_core::running::RunningError;
use offleash_core::running::progress::Working;
use offleash_core::spot::Spot;

const SCRIPT: &str = include_str!("../renderers/godot_live.gd");
const AUTOLOAD: &str = include_str!("../renderers/godot_live.cfg");
const STEPS: u32 = 300;

fn main() -> Result<(), Box<dyn Error>> {
    let arguments: Vec<String> = env::args().skip(1).collect();
    if let Some(ended) = arguments.first().and_then(|first| run_own_command(first)) {
        exit(ended? as i32);
    }
    let [godot, folders @ ..] = arguments.as_slice() else {
        return Err("give a program and copies of a game".into());
    };
    let started = Instant::now();
    let mut games = Vec::new();
    for folder in folders {
        games.push(start(godot, Path::new(folder))?);
    }
    step(&mut games, &Step::default())?;
    println!("started in {:?}", started.elapsed());

    let (button, field) = (Spot { x: 100., y: 55. }, Spot { x: 100., y: 90. });
    let click = |at| {
        [true, false].map(|is_down| Input::Button {
            at,
            button: MouseButton::Left,
            is_down,
            clicks: 1,
        })
    };
    let key = |name: &str, text: &str, is_down| Input::Key {
        name: name.to_owned(),
        text: text.to_owned(),
        is_down,
    };
    let steps = [
        click(button).to_vec(),
        vec![key("right", "", true)],
        [vec![key("right", "", false)], click(field).to_vec()].concat(),
        vec![key("h", "h", true), key("h", "h", false)],
        vec![key("i", "i", true), key("i", "i", false)],
    ];
    for inputs in steps {
        let point_at = Some(button);
        step(&mut games, &Step { inputs, point_at })?;
        for _ in 0..30 {
            step(&mut games, &Step::default())?;
        }
    }

    let playing = Instant::now();
    for _ in 0..STEPS {
        step(&mut games, &Step::default())?;
    }
    println!("{:?} for a step of all", playing.elapsed() / STEPS);
    for at in [button, Spot { x: 700., y: 400. }] {
        let pointing = Step {
            inputs: Vec::new(),
            point_at: Some(at),
        };
        let found = step(&mut games, &pointing)?;
        for (folder, moment) in folders.iter().zip(found) {
            println!("{folder}: {:?} at {at:?}", moment.pointed_at);
            fs::write(Path::new(folder).join("last.jpg"), moment.picture)?;
        }
    }
    Ok(())
}

fn step(games: &mut [LiveProgram], step: &Step) -> Result<Vec<Moment>, RunningError> {
    step_together(games, step).into_iter().collect()
}

fn start(godot: &str, folder: &Path) -> Result<LiveProgram, Box<dyn Error>> {
    fs::write(folder.join("offleash_live.gd"), SCRIPT)?;
    fs::write(folder.join("override.cfg"), AUTOLOAD)?;
    let mut command = Command::new(godot);
    command.arg("--path").arg(folder);
    command.args([
        "--audio-driver",
        "Dummy",
        "--fixed-fps",
        "60",
        "--disable-vsync",
    ]);
    let start = Start {
        name: folder.display().to_string(),
        command,
        opens_window: true,
        uses_windows: false,
        log: folder.join("said.log"),
        longest_start: Duration::from_secs(30),
        longest_step: Duration::from_secs(10),
    };
    Ok(LiveProgram::start(start, &Working::default())?)
}
