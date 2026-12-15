//! The virtual serial port and the core process (Linux only; elsewhere
//! both report that L3 needs Linux, so the rest builds and tests on any
//! PC).
//!
//! - [`Pty`]: a pseudo-terminal pair. The core opens the slave end
//!   (`/dev/pts/N`) with `--serial`, exactly as it opens `/dev/ttyAMA0` on
//!   the Pi (raw 115200 8N1 through termios); the scripted MCU reads and
//!   writes the master end. The harness keeps the slave open itself, so the
//!   pair survives the core stopping and starting, and bytes sent while no
//!   core reads are dropped instead of blocking.
//! - [`CoreProcess`]: the real `bess-core` binary on that port with its own
//!   database, backup folder and log file.

use crate::runner::{Core, Port};
use std::io;
use std::path::{Path, PathBuf};

#[cfg(target_os = "linux")]
pub use linux::{CoreProcess, Pty};
#[cfg(not(target_os = "linux"))]
pub use other::{CoreProcess, Pty};

/// The files of one core run inside its output folder.
fn db_path(dir: &Path) -> PathBuf {
    dir.join("bess.db")
}

fn log_path(dir: &Path) -> PathBuf {
    dir.join("core.log")
}

#[cfg(target_os = "linux")]
mod linux {
    use super::{Core, Path, PathBuf, Port, db_path, io, log_path};
    use rustix::fd::OwnedFd;
    use rustix::fs::{Mode, OFlags};
    use rustix::process::{Pid, Signal, kill_process};
    use rustix::pty::{OpenptFlags, grantpt, openpt, ptsname, unlockpt};
    use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};
    use std::fs::File;
    use std::io::{Read, Write};
    use std::process::{Child, Command, Stdio};

    /// The pty pair: the MCU end (master) and the path the core opens.
    pub struct Pty {
        master: File,
        /// Held open so the pair outlives each core process.
        _slave: OwnedFd,
        path: PathBuf,
    }

    impl Pty {
        /// Opens a new pair with the slave set raw.
        ///
        /// # Errors
        ///
        /// No pty available, or a termios call fails.
        pub fn open() -> io::Result<Pty> {
            let master = openpt(OpenptFlags::RDWR | OpenptFlags::NOCTTY | OpenptFlags::CLOEXEC)?;
            grantpt(&master)?;
            unlockpt(&master)?;
            let path =
                PathBuf::from(ptsname(&master, Vec::new())?.into_string().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "pty name is not UTF-8")
                })?);
            let slave = rustix::fs::open(
                &path,
                OFlags::RDWR | OFlags::NOCTTY | OFlags::CLOEXEC,
                Mode::empty(),
            )?;
            // Raw before the core opens it: no echo of MCU bytes back to the
            // MCU, no line editing (the core sets the same again).
            let mut t = tcgetattr(&slave)?;
            t.make_raw();
            tcsetattr(&slave, OptionalActions::Now, &t)?;
            let flags = rustix::fs::fcntl_getfl(&master)?;
            rustix::fs::fcntl_setfl(&master, flags | OFlags::NONBLOCK)?;
            Ok(Pty {
                master: File::from(master),
                _slave: slave,
                path,
            })
        }

        /// The device the core opens (`/dev/pts/N`).
        #[must_use]
        pub fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Port for Pty {
        fn send(&mut self, mut bytes: &[u8]) -> io::Result<()> {
            while !bytes.is_empty() {
                match self.master.write(bytes) {
                    Ok(n) => bytes = &bytes[n..],
                    // The slave's input queue is full: no core reads it.
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }

        fn receive(&mut self, into: &mut Vec<u8>) -> io::Result<()> {
            let mut buf = [0_u8; 1024];
            loop {
                match self.master.read(&mut buf) {
                    Ok(0) => return Ok(()),
                    Ok(n) => into.extend_from_slice(&buf[..n]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }

    /// The `bess-core` binary under test.
    pub struct CoreProcess {
        bin: PathBuf,
        dir: PathBuf,
        serial: PathBuf,
        child: Option<Child>,
        /// The status of the last process, once it ended.
        exited: Option<bool>,
    }

    impl CoreProcess {
        /// A core that will run `bin` on `serial`, with its database, backups
        /// and log in `dir`.
        #[must_use]
        pub fn new(bin: &Path, dir: &Path, serial: &Path) -> CoreProcess {
            CoreProcess {
                bin: bin.to_owned(),
                dir: dir.to_owned(),
                serial: serial.to_owned(),
                child: None,
                exited: Some(true),
            }
        }
    }

    impl Core for CoreProcess {
        fn start(&mut self) -> Result<(), String> {
            if self.exited()?.is_none() {
                return Err("the core is running already".into());
            }
            let log = File::options()
                .create(true)
                .append(true)
                .open(log_path(&self.dir))
                .map_err(|e| format!("core.log: {e}"))?;
            let err = log.try_clone().map_err(|e| e.to_string())?;
            let child = Command::new(&self.bin)
                .arg("--db")
                .arg(db_path(&self.dir))
                .arg("--serial")
                .arg(&self.serial)
                .arg("--backup-dir")
                .arg(self.dir.join("backup"))
                .stdin(Stdio::null())
                .stdout(log)
                .stderr(err)
                .spawn()
                .map_err(|e| format!("{}: {e}", self.bin.display()))?;
            self.child = Some(child);
            self.exited = None;
            Ok(())
        }

        fn signal(&mut self, kill: bool) -> Result<(), String> {
            let Some(child) = &self.child else {
                return Err("the core is not running".into());
            };
            let signal = if kill { Signal::KILL } else { Signal::TERM };
            kill_process(Pid::from_child(child), signal).map_err(|e| e.to_string())
        }

        fn exited(&mut self) -> Result<Option<bool>, String> {
            if let Some(child) = &mut self.child
                && let Some(status) = child.try_wait().map_err(|e| e.to_string())?
            {
                self.exited = Some(status.success());
                self.child = None;
            }
            Ok(self.exited)
        }

        fn db(&self) -> PathBuf {
            db_path(&self.dir)
        }

        fn log(&self) -> String {
            std::fs::read_to_string(log_path(&self.dir)).unwrap_or_default()
        }
    }

    impl Drop for CoreProcess {
        /// Never leaves a core behind, whatever happened.
        fn drop(&mut self) {
            if let Some(child) = &mut self.child {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod other {
    use super::{Core, Path, PathBuf, Port, db_path, io, log_path};

    const LINUX_ONLY: &str = "L3 needs Linux (a pty and the bess-core serial port): run it in CI, \
                              in WSL or on the Pi; `mcu-sim check` works here";

    /// No pty here.
    pub struct Pty;

    impl Pty {
        /// # Errors
        ///
        /// Always: L3 needs Linux.
        pub fn open() -> io::Result<Pty> {
            Err(io::Error::new(io::ErrorKind::Unsupported, LINUX_ONLY))
        }

        #[expect(clippy::unused_self, reason = "the same API as the Linux pty")]
        pub fn path(&self) -> &Path {
            Path::new("")
        }
    }

    impl Port for Pty {
        fn send(&mut self, _: &[u8]) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::Unsupported, LINUX_ONLY))
        }

        fn receive(&mut self, _: &mut Vec<u8>) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::Unsupported, LINUX_ONLY))
        }
    }

    /// No core process here.
    pub struct CoreProcess {
        dir: PathBuf,
    }

    impl CoreProcess {
        pub fn new(_: &Path, dir: &Path, _: &Path) -> CoreProcess {
            CoreProcess {
                dir: dir.to_owned(),
            }
        }
    }

    impl Core for CoreProcess {
        fn start(&mut self) -> Result<(), String> {
            Err(LINUX_ONLY.into())
        }

        fn signal(&mut self, _: bool) -> Result<(), String> {
            Err(LINUX_ONLY.into())
        }

        fn exited(&mut self) -> Result<Option<bool>, String> {
            Ok(Some(true))
        }

        fn db(&self) -> PathBuf {
            db_path(&self.dir)
        }

        fn log(&self) -> String {
            std::fs::read_to_string(log_path(&self.dir)).unwrap_or_default()
        }
    }
}
