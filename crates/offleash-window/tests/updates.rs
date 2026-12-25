//! Updates the real program with a release from a server on this PC.

use std::io::{BufRead as _, BufReader, Write as _};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::{env, fs, thread};

use offleash_core::installation::Installation;
use offleash_core::updates::{LeftToDo, UpdateError, current_version, find_newer, install};
use semver::Version;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tempfile::TempDir;

const PROGRAM: &str = env!("CARGO_BIN_EXE_offleash");
const HOOKS: &str = include_str!("../../../.claude/settings.json");

#[test]
fn a_new_version_takes_the_place_of_a_program_that_runs() {
    let release = Released::new();
    let (folder, installation) = install_old_program();
    let mut running = Command::new(&installation.program)
        .arg("mcp")
        .env("OFFLEASH_DATA", folder.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let newer = find_newer(&release.serve(true), &Version::new(0, 0, 1));
    let newer = newer.unwrap().unwrap();

    let left = install(&newer, &installation).unwrap();

    assert_eq!(newer.version, current_version());
    assert_eq!(left, LeftToDo::default());
    let started = Command::new(&installation.program).arg("version").output();
    let version = String::from_utf8(started.unwrap().stdout).unwrap();
    assert_eq!(version.trim(), current_version().to_string());
    assert!(running.try_wait().unwrap().is_none(), "it still runs");
    running.kill().unwrap();
    running.wait().unwrap();
}

#[test]
fn a_file_that_is_not_the_released_one_changes_nothing() {
    let release = Released::new();
    let (folder, installation) = install_old_program();
    let before = fs::read(&installation.program).unwrap();
    let newer = find_newer(&release.serve(false), &Version::new(0, 0, 1));

    let failed = install(&newer.unwrap().unwrap(), &installation);

    assert!(matches!(failed, Err(UpdateError::WrongFile)));
    assert!(fs::read(&installation.program).unwrap() == before);
    assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 1);
}

fn install_old_program() -> (TempDir, Installation) {
    let folder = TempDir::new().unwrap();
    let program = folder.path().join(Path::new(PROGRAM).file_name().unwrap());
    fs::copy(PROGRAM, &program).unwrap();
    let installation = Installation {
        program,
        folder: folder.path().to_owned(),
        start_menu: folder.path().join("menu"),
        skill: folder.path().join("skill"),
    };
    (folder, installation)
}

/// Packed the way `scripts/package.sh` does.
struct Released {
    name: String,
    archive: Vec<u8>,
}

impl Released {
    fn new() -> Self {
        let folder = TempDir::new().unwrap();
        let is_windows = env::consts::OS == "windows";
        let system = if is_windows { "windows" } else { "linux" };
        let ending = if is_windows { "zip" } else { "tar.gz" };
        let packed = format!("offleash-{}-{system}-x64", current_version());
        let name = format!("{packed}.{ending}");
        let unpacked = folder.path().join(&packed);
        fs::create_dir(&unpacked).unwrap();
        let program = Path::new(PROGRAM);
        fs::copy(program, unpacked.join(program.file_name().unwrap())).unwrap();
        let hooks = HOOKS.replace(".cargo/bin/offleash", ".offleash/offleash");
        fs::write(unpacked.join("hooks.json"), hooks).unwrap();
        let status = Command::new(find_tar(is_windows))
            .args(["-a", "-cf", &name, &packed])
            .current_dir(folder.path())
            .status();
        assert!(status.unwrap().success());
        let archive = fs::read(folder.path().join(&name)).unwrap();
        Self { name, archive }
    }

    /// Gives back the address of the latest release.
    fn serve(self, has_right_hash: bool) -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", server.local_addr().unwrap());
        let hash = Sha256::digest(if has_right_hash {
            &self.archive
        } else {
            &[][..]
        });
        let hash: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        let latest = json!({
            "tag_name": current_version(),
            "html_url": address,
            "assets": [{
                "name": self.name,
                "browser_download_url": format!("{address}/file"),
                "digest": format!("sha256:{hash}"),
            }],
        });
        let latest = latest.to_string().into_bytes();
        thread::spawn(move || {
            for asked in server.incoming() {
                let mut asked = asked.unwrap();
                let mut lines = BufReader::new(asked.try_clone().unwrap()).lines();
                let wants_file = lines.next().unwrap().unwrap().contains("/file");
                // The rest of the request ends with an empty line.
                lines.find(|line| line.as_ref().unwrap().is_empty());
                let body = if wants_file { &self.archive } else { &latest };
                let length = body.len();
                write!(
                    asked,
                    "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                asked.write_all(body).unwrap();
            }
        });
        address
    }
}

/// Git for Windows brings another one, which makes no zip files.
fn find_tar(is_windows: bool) -> PathBuf {
    if !is_windows {
        return PathBuf::from("tar");
    }
    Path::new(&env::var_os("SystemRoot").unwrap()).join("System32/tar.exe")
}
