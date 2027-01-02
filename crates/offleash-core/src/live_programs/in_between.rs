//! Lets Offleash use a program with an ordinary window, that has no script inside of it. Offleash starts itself once more,
//! between the two. That one starts the program, uses its windows, and talks to Offleash like a script does.
//!
//! The program goes on by itself between two steps, so both versions don't show exactly the same moment.

use std::net::{Ipv4Addr, TcpStream};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use std::{env, io, thread};

use jpeg_encoder::{ColorType, Encoder};

use crate::live_programs::{Step, Told, read_message, write_message};
use crate::platform::{Look, ProgramWindows, command_after, through_itself};

const USE_WINDOWS: &str = "use-windows";
const TIME_BETWEEN_TRIES: Duration = Duration::from_millis(20);
/// Some only start another program, which then has the window.
const LONGEST_FOR_ANOTHER: Duration = Duration::from_secs(10);
/// Of 100. Letters get stains below this.
const PICTURE_QUALITY: u8 = 92;

/// The same command, for a program that only has a window. Fails on a system where this isn't possible yet.
pub(super) fn use_windows(command: &Command) -> io::Result<Command> {
    through_itself(USE_WINDOWS, command)
}

/// A command that Offleash only gives to itself, and how it ended. Null when it is another one.
pub fn run_in_between(name: &str) -> Option<io::Result<u32>> {
    (name == USE_WINDOWS).then(run)
}

fn run() -> io::Result<u32> {
    let read = |name| env::var(name).map_err(io::Error::other);
    let (port, secret) = (read("OFFLEASH_PORT")?, read("OFFLEASH_SECRET")?);
    let port = port.parse().map_err(io::Error::other)?;
    let mut running = command_after(USE_WINDOWS)?
        .env_remove("OFFLEASH_PORT")
        .env_remove("OFFLEASH_SECRET")
        .spawn()?;

    let mut windows = ProgramWindows::new();
    let mut ended_at = None;
    let mut last = loop {
        if let Some(look) = windows.look() {
            break look;
        }
        if let Some(status) = running.try_wait()? {
            let waited = ended_at.get_or_insert_with(Instant::now).elapsed();
            if !status.success() || waited > LONGEST_FOR_ANOTHER {
                eprintln!("the program stopped without a window: {status}");
                return Ok(status.code().unwrap_or(1).cast_unsigned().max(1));
            }
        }
        thread::sleep(TIME_BETWEEN_TRIES);
    };
    let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    line.set_nodelay(true)?;
    io::Write::write_all(&mut line, secret.as_bytes())?;
    let mut is_first = true;
    // Offleash is done with it when nothing comes any more.
    while let Ok(step) = read_message(&mut line) {
        let step: Step = serde_json::from_slice(&step)?;
        for input in &step.inputs {
            windows.act(input);
        }
        let now = windows.look();
        if now.is_none() && has_stopped(&mut running)? {
            return Ok(1);
        }
        let picture = match now {
            Some(now) if is_first || now != last => {
                last = now;
                as_picture(&last)?
            }
            _ if is_first => as_picture(&last)?,
            _ => Vec::new(),
        };
        is_first = false;
        let told = serde_json::to_vec(&Told { pointed_at: None })?;
        write_message(&mut line, &told)?;
        write_message(&mut line, &picture)?;
    }
    Ok(0)
}

/// One that only starts another program can be gone while that still has a window.
fn has_stopped(running: &mut Child) -> io::Result<bool> {
    let stopped = running.try_wait()?;
    if let Some(status) = stopped {
        eprintln!("the program stopped: {status}");
    }
    Ok(stopped.is_some())
}

fn as_picture(look: &Look) -> io::Result<Vec<u8>> {
    let side = |pixels: usize| u16::try_from(pixels).map_err(io::Error::other);
    let (width, height) = (side(look.width)?, side(look.height)?);
    let mut picture = Vec::new();
    let encoder = Encoder::new(&mut picture, PICTURE_QUALITY);
    let encoded = encoder.encode(&look.pixels, width, height, ColorType::Bgra);
    encoded.map_err(io::Error::other)?;
    Ok(picture)
}
