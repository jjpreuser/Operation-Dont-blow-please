//! The daily database backup and the database download
//! (docs/design/data-lifecycle.md §5; S10.12, S10.14; DD-48, DD-108).
//!
//! - **Copy:** the SQLite online backup from a read-only connection
//!   ([`Store::copy_to`]), so the writer is never blocked; written to
//!   `<name>.part` first, flushed, then renamed, so an interrupted copy is
//!   never mistaken for a backup.
//! - **Target:** the USB stick at `backup_usb` when one is mounted there
//!   and writable, else the SD card folder (`/var/lib/bess/backup`).
//! - **Keep the newest 7** `bess-YYYYMMDDTHHMMSSZ.db` files on the target
//!   used (UTC in the name, so the names sort by time and have no `:`,
//!   which a FAT stick does not allow); older ones and stale `.part` files
//!   are deleted after a successful copy. Other files are never touched.
//! - **Download** (S10.12): [`copy_database`] makes the same copy anywhere.
//!
//! When it runs is up to the `maintenance` task.

use crate::db::{Result, Store};
use jiff::Timestamp;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// Backups kept on a target (S10.14).
pub const KEEP: usize = 7;

/// Where the copies go (DD-48; DD-24: Pi-only settings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSettings {
    /// The database file, `/var/lib/bess/bess.db`.
    pub db: PathBuf,
    /// The SD card folder, used when no USB stick is ready.
    pub sd_dir: PathBuf,
    /// The USB stick's mount point, if the cabinet has one.
    pub usb: Option<PathBuf>,
}

/// Which kind of target a copy went to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    /// The USB stick.
    Usb,
    /// The SD card folder, when no USB stick is ready.
    Sd,
}

impl fmt::Display for TargetKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TargetKind::Usb => "USB stick",
            TargetKind::Sd => "SD card",
        })
    }
}

/// A target folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// USB stick or SD card.
    pub kind: TargetKind,
    /// The folder the backups go to.
    pub dir: PathBuf,
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.kind, self.dir.display())
    }
}

/// A backup that was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    /// Where it went.
    pub target: Target,
    /// The backup file.
    pub file: PathBuf,
    /// Its size in bytes.
    pub bytes: u64,
    /// Old backups and stale `.part` files deleted.
    pub removed: usize,
    /// The copy is made, but deleting old ones failed: the target fills up.
    pub prune_error: Option<String>,
}

/// A backup that failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// Where it was meant to go.
    pub target: Target,
    /// What went wrong.
    pub reason: String,
}

/// The file name of a backup made at `utc`: `bess-20261202T000500Z.db`.
#[must_use]
pub fn file_name(utc: Timestamp) -> String {
    utc.strftime("bess-%Y%m%dT%H%M%SZ.db").to_string()
}

/// Whether `name` is a backup this module wrote (`bess-…Z.db`).
fn is_backup(name: &str) -> bool {
    let Some(stamp) = name
        .strip_prefix("bess-")
        .and_then(|n| n.strip_suffix(".db"))
    else {
        return false;
    };
    let b = stamp.as_bytes();
    b.len() == 16
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'T'
        && b[9..15].iter().all(u8::is_ascii_digit)
        && b[15] == b'Z'
}

/// Whether `name` is an unfinished copy this module left (`bess-…Z.db.part`).
fn is_part(name: &str) -> bool {
    name.strip_suffix(".part").is_some_and(is_backup)
}

fn part_path(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

/// The USB stick if one is ready, else the SD card folder. `usb_ready` is
/// [`usb_ready`] on the Pi.
pub fn choose_target(settings: &BackupSettings, usb_ready: impl Fn(&Path) -> bool) -> Target {
    match &settings.usb {
        Some(usb) if usb_ready(usb) => Target {
            kind: TargetKind::Usb,
            dir: usb.clone(),
        },
        _ => Target {
            kind: TargetKind::Sd,
            dir: settings.sd_dir.clone(),
        },
    }
}

/// Whether a USB stick is mounted at `path` and writable: `path` is on
/// another device than its parent folder, so an empty mount point on the SD
/// card does not count.
#[cfg(target_os = "linux")]
#[must_use]
pub fn usb_ready(path: &Path) -> bool {
    use rustix::fs::{Access, access, stat};
    let Some(parent) = path.parent() else {
        return false;
    };
    match (stat(path), stat(parent)) {
        (Ok(here), Ok(up)) => here.st_dev != up.st_dev && access(path, Access::WRITE_OK).is_ok(),
        _ => false,
    }
}

/// Off the Pi (the preview) a USB folder counts when it exists.
#[cfg(not(target_os = "linux"))]
#[must_use]
pub fn usb_ready(path: &Path) -> bool {
    path.is_dir()
}

/// Copies the database at `source` to `dest` through `<dest>.part`: a
/// consistent copy (one read of the database), flushed to disk before it
/// gets its name. Returns its size in bytes. An existing `dest` is replaced.
///
/// # Errors
///
/// The database's and the file system's errors (target full, not
/// writable, missing). The `.part` file is removed again.
pub fn copy_database(source: &Path, dest: &Path) -> Result<u64> {
    let part = part_path(dest);
    let journal = {
        let mut j = part.as_os_str().to_owned();
        j.push("-journal");
        PathBuf::from(j)
    };
    let _ = fs::remove_file(&part);
    let copy = || -> Result<u64> {
        Store::open_read_only(source)?.copy_to(&part)?;
        let file = fs::OpenOptions::new().write(true).open(&part)?;
        file.sync_all()?;
        let bytes = file.metadata()?.len();
        drop(file);
        fs::rename(&part, dest)?;
        sync_dir(dest)?;
        Ok(bytes)
    };
    let result = copy();
    if result.is_err() {
        let _ = fs::remove_file(&part);
        let _ = fs::remove_file(&journal);
    }
    result
}

/// Flushes the rename to disk (Linux: fsync of the folder).
#[cfg(unix)]
fn sync_dir(file: &Path) -> std::io::Result<()> {
    match file.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => fs::File::open(dir)?.sync_all(),
        _ => Ok(()),
    }
}

#[cfg(not(unix))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "same signature as the unix version"
)]
fn sync_dir(_file: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Deletes all but the newest `keep` backups in `dir`, and any `.part`
/// file left by an interrupted copy. Returns how many files went.
///
/// # Errors
///
/// File system errors; files deleted before the error stay deleted.
pub fn prune(dir: &Path, keep: usize) -> std::io::Result<usize> {
    let mut backups = Vec::new();
    let mut removed = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if is_part(name) {
            fs::remove_file(entry.path())?;
            removed += 1;
        } else if is_backup(name) {
            backups.push(name.to_owned());
        }
    }
    // The UTC time in the name sorts as text.
    backups.sort_unstable();
    let old = backups.len().saturating_sub(keep);
    for name in &backups[..old] {
        fs::remove_file(dir.join(name))?;
        removed += 1;
    }
    Ok(removed)
}

/// One backup at `now`: target, copy, then the newest [`KEEP`] kept.
///
/// # Errors
///
/// [`Failed`] with the target and the reason; nothing is deleted then.
pub fn run(
    settings: &BackupSettings,
    now: Timestamp,
    usb_ready: impl Fn(&Path) -> bool,
) -> std::result::Result<Done, Failed> {
    let target = choose_target(settings, usb_ready);
    let fail = |reason: String| Failed {
        target: target.clone(),
        reason,
    };
    // The SD folder is the app's own; a USB mount point is never created.
    if target.kind == TargetKind::Sd {
        fs::create_dir_all(&target.dir).map_err(|e| fail(e.to_string()))?;
    }
    let file = target.dir.join(file_name(now));
    let bytes = copy_database(&settings.db, &file).map_err(|e| fail(e.to_string()))?;
    let (removed, prune_error) = match prune(&target.dir, KEEP) {
        Ok(n) => (n, None),
        Err(e) => (0, Some(e.to_string())),
    };
    Ok(Done {
        target,
        file,
        bytes,
        removed,
        prune_error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{NewEvent, SystemType};
    use crate::test_util::ts;

    fn database(dir: &Path) -> (Store, PathBuf) {
        let path = dir.join("bess.db");
        let mut store = Store::open(&path).unwrap();
        store
            .insert_event(&NewEvent::system(
                ts("2026-12-01T10:00:00Z"),
                SystemType::Startup,
                None,
            ))
            .unwrap();
        (store, path)
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut n: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        n.sort();
        n
    }

    #[test]
    fn file_names_sort_by_time_and_have_no_colons() {
        assert_eq!(
            file_name(ts("2026-12-02T00:05:00Z")),
            "bess-20261202T000500Z.db"
        );
        assert!(file_name(ts("2026-12-02T00:05:00Z")) < file_name(ts("2026-12-10T00:00:00Z")));
        assert!(is_backup("bess-20261202T000500Z.db"));
        assert!(is_part("bess-20261202T000500Z.db.part"));
        for other in [
            "bess.db",
            "bess-latest.db",
            "bess-20261202T000500Z.db.part",
            "bess-20261202T000500.db",
            "notes.txt",
        ] {
            assert!(!is_backup(other), "{other}");
        }
    }

    #[test]
    fn usb_stick_when_ready_else_the_sd_card() {
        let settings = BackupSettings {
            db: "/var/lib/bess/bess.db".into(),
            sd_dir: "/var/lib/bess/backup".into(),
            usb: Some("/media/bess-usb".into()),
        };
        let usb = choose_target(&settings, |_| true);
        assert_eq!(usb.kind, TargetKind::Usb);
        assert_eq!(usb.dir, PathBuf::from("/media/bess-usb"));
        let sd = choose_target(&settings, |_| false);
        assert_eq!(sd.kind, TargetKind::Sd);
        assert_eq!(sd.to_string(), "SD card /var/lib/bess/backup");
        let no_usb = BackupSettings {
            usb: None,
            ..settings
        };
        assert_eq!(choose_target(&no_usb, |_| true).kind, TargetKind::Sd);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_folder_on_the_same_disk_is_not_a_usb_stick() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!usb_ready(dir.path()));
        assert!(!usb_ready(&dir.path().join("missing")));
        assert!(!usb_ready(Path::new("/")));
    }

    #[test]
    fn copy_is_a_complete_database_and_leaves_no_part_file() {
        let dir = tempfile::tempdir().unwrap();
        let (_writer, db) = database(dir.path());
        let out = dir.path().join("out");
        fs::create_dir(&out).unwrap();
        let dest = out.join("copy.db");
        let bytes = copy_database(&db, &dest).unwrap();
        assert_eq!(bytes, fs::metadata(&dest).unwrap().len());
        assert_eq!(names(&out), ["copy.db"]);
        let copy = Store::open_read_only(&dest).unwrap();
        assert!(copy.integrity_ok().unwrap());
        assert_eq!(copy.last_system_type().unwrap().as_deref(), Some("STARTUP"));

        drop(copy);
        // A second copy replaces the first.
        copy_database(&db, &dest).unwrap();
        assert_eq!(names(&out), ["copy.db"]);
    }

    #[test]
    fn a_failed_copy_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        // No database at all.
        let dest = dir.path().join("copy.db");
        assert!(copy_database(&dir.path().join("missing.db"), &dest).is_err());
        assert!(names(dir.path()).is_empty());
    }

    #[test]
    fn prune_keeps_the_newest_and_removes_stale_parts_only() {
        let dir = tempfile::tempdir().unwrap();
        for day in 1..=9 {
            fs::write(
                dir.path().join(format!("bess-202612{day:02}T000500Z.db")),
                b"x",
            )
            .unwrap();
        }
        fs::write(dir.path().join("bess-20261130T000500Z.db.part"), b"x").unwrap();
        fs::write(dir.path().join("bess.db"), b"x").unwrap();
        fs::write(dir.path().join("readme.txt"), b"x").unwrap();

        assert_eq!(prune(dir.path(), KEEP).unwrap(), 3);
        let left = names(dir.path());
        assert_eq!(left.len(), 9);
        assert_eq!(left[0], "bess-20261203T000500Z.db");
        assert_eq!(left[6], "bess-20261209T000500Z.db");
        assert!(left.contains(&"bess.db".to_owned()));
        assert!(left.contains(&"readme.txt".to_owned()));
        // Nothing more to do.
        assert_eq!(prune(dir.path(), KEEP).unwrap(), 0);
    }

    #[test]
    fn eight_daily_backups_keep_seven_on_the_sd_card() {
        let dir = tempfile::tempdir().unwrap();
        let (_writer, db) = database(dir.path());
        let settings = BackupSettings {
            db,
            sd_dir: dir.path().join("backup"),
            usb: Some(dir.path().join("usb")),
        };
        let mut last = None;
        for day in 1..=8 {
            let now = ts(&format!("2026-12-{day:02}T23:05:00Z"));
            let done = run(&settings, now, |_| false).unwrap();
            assert_eq!(done.target.kind, TargetKind::Sd);
            assert_eq!(done.prune_error, None);
            last = Some(done);
        }
        let last = last.unwrap();
        assert_eq!(last.removed, 1);
        assert_eq!(
            last.file,
            dir.path().join("backup").join("bess-20261208T230500Z.db")
        );
        let left = names(&dir.path().join("backup"));
        assert_eq!(left.len(), KEEP);
        assert_eq!(left[0], "bess-20261202T230500Z.db");
        assert!(
            Store::open_read_only(&last.file)
                .unwrap()
                .integrity_ok()
                .unwrap()
        );
    }

    #[test]
    fn backup_goes_to_a_ready_usb_stick() {
        let dir = tempfile::tempdir().unwrap();
        let (_writer, db) = database(dir.path());
        let usb = dir.path().join("usb");
        fs::create_dir(&usb).unwrap();
        let settings = BackupSettings {
            db,
            sd_dir: dir.path().join("backup"),
            usb: Some(usb.clone()),
        };
        let done = run(&settings, ts("2026-12-02T23:05:00Z"), |_| true).unwrap();
        assert_eq!(done.target.kind, TargetKind::Usb);
        assert_eq!(names(&usb), ["bess-20261202T230500Z.db"]);
        // The SD folder was not even created.
        assert!(!dir.path().join("backup").exists());
    }

    #[test]
    fn a_target_that_cannot_be_written_fails_and_says_where() {
        let dir = tempfile::tempdir().unwrap();
        let (_writer, db) = database(dir.path());
        // "Ready" but gone by the time of the copy, like a stick pulled out.
        let settings = BackupSettings {
            db,
            sd_dir: dir.path().join("backup"),
            usb: Some(dir.path().join("pulled-out")),
        };
        let failed = run(&settings, ts("2026-12-02T23:05:00Z"), |_| true).unwrap_err();
        assert_eq!(failed.target.kind, TargetKind::Usb);
        assert!(!failed.reason.is_empty());
    }
}
