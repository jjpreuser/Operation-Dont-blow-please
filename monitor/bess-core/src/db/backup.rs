//! The database side of the backups (docs/design/data-lifecycle.md §5;
//! S10.12, S10.14; DD-48, DD-108): the online copy and what the System page
//! shows about the last backup. The files, targets and schedule are in
//! [`crate::backup`].

use super::{CoreKey, Result, Store, StoreError};
use crate::wallclock::parse_utc_text;
use jiff::Timestamp;
use rusqlite::backup::{Backup, StepResult};
use rusqlite::{Connection, OptionalExtension};
use std::path::Path;
use std::time::{Duration, Instant};

/// How long the copy waits while the source stays busy (it only is while
/// SQLite recovers the WAL, so in practice never).
const BUSY_WAIT: Duration = Duration::from_secs(10);

/// What the System page shows about the backups (D14 §3.5, DD-48).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BackupStatus {
    /// The last successful backup (`core_state.last_backup_ts`).
    pub last_ok: Option<Timestamp>,
    /// Where it went, for example `SD card /var/lib/bess/backup`
    /// (`core_state.last_backup_target`).
    pub target: Option<String>,
    /// The newest `BACKUP_FAILED` event and its detail.
    pub last_failure: Option<(Timestamp, Option<String>)>,
}

impl BackupStatus {
    /// Whether the newest attempt failed: a failure after the last success.
    #[must_use]
    pub fn failing(&self) -> bool {
        match (&self.last_failure, self.last_ok) {
            (Some((failed, _)), Some(ok)) => *failed > ok,
            (Some(_), None) => true,
            (None, _) => false,
        }
    }
}

impl Store {
    /// Copies the whole database into a new file at `dest` with the SQLite
    /// online backup API, in one step, so the copy is one consistent read
    /// of the database. On a read-only connection in WAL mode this never
    /// blocks the writer (DD-48). `dest` must not exist yet, or be a file
    /// this copy may overwrite. The copy is switched from WAL to the
    /// rollback journal, so it is one self-contained file: opening it
    /// (on a laptop, from a USB stick) leaves no `-wal` / `-shm` files.
    ///
    /// # Errors
    ///
    /// SQLite errors (target not writable, disk full), also when the source
    /// stays busy for longer than 10 s.
    pub fn copy_to(&self, dest: &Path) -> Result<()> {
        let mut to = Connection::open(dest)?;
        {
            let backup = Backup::new(&self.conn, &mut to)?;
            let started = Instant::now();
            // Anything but Done (More, Busy, Locked): try again.
            while !matches!(backup.step(-1)?, StepResult::Done) {
                if started.elapsed() > BUSY_WAIT {
                    return Err(StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                        rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                        Some("database stayed busy during the backup".into()),
                    )));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        let _mode: String =
            to.pragma_update_and_check(None, "journal_mode", "DELETE", |row| row.get(0))?;
        Ok(())
    }

    /// The last backup and the newest `BACKUP_FAILED`, for the System page.
    ///
    /// # Errors
    ///
    /// SQLite errors and a stored time that is not a timestamp.
    pub fn backup_status(&self) -> Result<BackupStatus> {
        let time = |text: String| parse_utc_text(&text).ok_or(StoreError::BadTimestamp(text));
        let last_ok = self
            .core_state(CoreKey::LastBackupTs)?
            .map(time)
            .transpose()?;
        let failure: Option<(String, Option<String>)> = self
            .conn
            .query_row(
                "SELECT ts, detail FROM event WHERE system_type = 'BACKUP_FAILED'
                 ORDER BY ts DESC, id DESC LIMIT 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(BackupStatus {
            last_ok,
            target: self.core_state(CoreKey::LastBackupTarget)?,
            last_failure: failure
                .map(|(ts, detail)| time(ts).map(|t| (t, detail)))
                .transpose()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{NewEvent, SystemType};
    use crate::test_util::ts;

    fn file_store(dir: &Path) -> Store {
        let mut store = Store::open(&dir.join("bess.db")).unwrap();
        for i in 0..200 {
            store
                .insert_event(&NewEvent::system(
                    ts("2026-12-01T10:00:00Z"),
                    SystemType::StateChange,
                    Some(format!("event {i}")),
                ))
                .unwrap();
        }
        store
    }

    #[test]
    fn copy_holds_every_committed_row_and_passes_the_integrity_check() {
        let dir = tempfile::tempdir().unwrap();
        // The writer keeps its connection open, so the rows are still in
        // the WAL file, not in bess.db itself.
        let writer = file_store(dir.path());
        let reader = Store::open_read_only(&dir.path().join("bess.db")).unwrap();
        let dest = dir.path().join("copy.db");
        reader.copy_to(&dest).unwrap();

        let copy = Store::open_read_only(&dest).unwrap();
        assert!(copy.integrity_ok().unwrap());
        assert_eq!(copy.stored_counts().unwrap().events, 200);
        drop(writer);
    }

    #[test]
    fn the_writer_goes_on_writing_during_a_copy() {
        let dir = tempfile::tempdir().unwrap();
        let mut writer = file_store(dir.path());
        let reader = Store::open_read_only(&dir.path().join("bess.db")).unwrap();
        reader.copy_to(&dir.path().join("copy.db")).unwrap();
        // The reader's connection is still open: a write is not blocked.
        writer
            .insert_event(&NewEvent::system(
                ts("2026-12-01T10:00:01Z"),
                SystemType::StateChange,
                None,
            ))
            .unwrap();
        assert_eq!(reader.stored_counts().unwrap().events, 201);
    }

    #[test]
    fn copy_into_a_missing_folder_fails() {
        let dir = tempfile::tempdir().unwrap();
        let _writer = file_store(dir.path());
        let reader = Store::open_read_only(&dir.path().join("bess.db")).unwrap();
        assert!(
            reader
                .copy_to(&dir.path().join("no such folder").join("copy.db"))
                .is_err()
        );
    }

    #[test]
    fn backup_status_reads_the_last_success_and_the_newest_failure() {
        let mut store = Store::open_in_memory().unwrap();
        assert_eq!(store.backup_status().unwrap(), BackupStatus::default());
        assert!(!BackupStatus::default().failing());

        store
            .set_core_state(CoreKey::LastBackupTs, "2026-12-01T23:05:00.000Z")
            .unwrap();
        store
            .set_core_state(CoreKey::LastBackupTarget, "SD card /var/lib/bess/backup")
            .unwrap();
        let ok = store.backup_status().unwrap();
        assert_eq!(ok.last_ok, Some(ts("2026-12-01T23:05:00Z")));
        assert_eq!(ok.target.as_deref(), Some("SD card /var/lib/bess/backup"));
        assert!(!ok.failing());

        store
            .insert_event(&NewEvent::system(
                ts("2026-12-02T23:05:00Z"),
                SystemType::BackupFailed,
                Some("disk full".into()),
            ))
            .unwrap();
        let failed = store.backup_status().unwrap();
        assert_eq!(
            failed.last_failure,
            Some((ts("2026-12-02T23:05:00Z"), Some("disk full".into())))
        );
        assert!(failed.failing());

        // The next success clears it.
        store
            .set_core_state(CoreKey::LastBackupTs, "2026-12-03T23:05:00.000Z")
            .unwrap();
        assert!(!store.backup_status().unwrap().failing());
    }
}
