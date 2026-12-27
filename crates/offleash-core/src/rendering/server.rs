//! A web server that runs for as long as its pages are looked at.

use std::fs::{self, File};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use std::{io, thread};

use crate::platform::Family;
use crate::rendering::RenderingError;
use crate::rendering::running::failed;

const TIME_BETWEEN_TRIES: Duration = Duration::from_millis(100);
const LONGEST_TRY: Duration = Duration::from_millis(500);

pub struct Server {
    first: Child,
    _family: Family,
    pub address: SocketAddr,
}

impl Server {
    /// Waits until it answers. `log` is where the program writes what it says.
    pub fn start(
        name: &str,
        mut command: Command,
        port: u16,
        log: &Path,
        longest: Duration,
    ) -> Result<Self, RenderingError> {
        let mut start = || {
            let said = File::create(log)?;
            Family::start(command.stdout(said.try_clone()?).stderr(said))
        };
        let (mut first, family) =
            start().map_err(|error: io::Error| failed(name, &error.to_string()))?;
        // Programs differ in which of the two they mean with localhost.
        let places = [
            SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
        ];
        let started = Instant::now();
        while started.elapsed() < longest {
            if !matches!(first.try_wait(), Ok(None)) {
                let said = fs::read(log).unwrap_or_default();
                return Err(failed(name, &String::from_utf8_lossy(&said)));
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
            thread::sleep(TIME_BETWEEN_TRIES);
        }
        Err(RenderingError::TooSlow(name.to_owned(), longest.as_secs()))
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.first.try_wait(), Ok(None))
    }
}

pub fn find_free_port() -> io::Result<u16> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    Ok(listener.local_addr()?.port())
}
