//! A web server that runs for as long as its pages are looked at.

use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use std::{io, thread};

use crate::platform::Family;
use crate::running::RunningError;
use crate::running::progress::{Log, Working};
use crate::running::{failed, show_command};

const TIME_BETWEEN_TRIES: Duration = Duration::from_millis(100);
/// Of a server that was asked to.
const LONGEST_STOP: Duration = Duration::from_secs(3);
const LONGEST_TRY: Duration = Duration::from_millis(500);

pub struct Server {
    first: Child,
    _family: Family,
    pub address: SocketAddr,
}

impl Server {
    /// Waits until it answers, or until the user doesn't want it any more. `log` is where the program writes what it says.
    pub fn start(
        name: &str,
        mut command: Command,
        port: u16,
        log: Log,
        longest: Duration,
        working: &Working,
    ) -> Result<Self, RunningError> {
        let mut start = || {
            let (said, start) = log.start(&show_command(&command))?;
            let started = Family::start(command.stdout(said.try_clone()?).stderr(said))?;
            Ok((started, start))
        };
        let ((mut first, family), start) =
            start().map_err(|error: io::Error| failed(name, &error.to_string()))?;
        // Programs differ in which of the two they mean with localhost.
        let places = [
            SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
        ];
        let started = Instant::now();
        while started.elapsed() < longest {
            if !matches!(first.try_wait(), Ok(None)) {
                return Err(failed(name, &log.read_from(start)));
            }
            let answers =
                |place: &&SocketAddr| TcpStream::connect_timeout(place, LONGEST_TRY).is_ok();
            if let Some(place) = places.iter().find(answers) {
                return Ok(Self {
                    first,
                    _family: family,
                    address: *place,
                });
            }
            working.check()?;
            thread::sleep(TIME_BETWEEN_TRIES);
        }
        Err(RunningError::TooSlow(name.to_owned(), longest.as_secs()))
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.first.try_wait(), Ok(None))
    }
}

/// Also the one of a server that stops at this moment, because the system needs a while for that.
pub fn is_soon_free(port: u16) -> bool {
    let is_free = |place: SocketAddr| match TcpListener::bind(place) {
        Ok(_) => true,
        // Not every PC has both.
        Err(error) => error.kind() == io::ErrorKind::AddrNotAvailable,
    };
    let started = Instant::now();
    loop {
        if is_free((Ipv4Addr::LOCALHOST, port).into())
            && is_free((Ipv6Addr::LOCALHOST, port).into())
        {
            return true;
        }
        if started.elapsed() > LONGEST_STOP {
            return false;
        }
        thread::sleep(TIME_BETWEEN_TRIES);
    }
}

pub fn find_free_port() -> io::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    Ok(listener.local_addr()?.port())
}
