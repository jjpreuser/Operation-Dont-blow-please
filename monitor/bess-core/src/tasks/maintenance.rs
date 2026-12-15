//! The `maintenance` task (docs/design/architecture.md §2, data-lifecycle.md
//! §4–5; D3 §4; DD-23, DD-30, DD-47, DD-48, DD-108).
//!
//! - The size guard after each completed snapshot (D3 §4).
//! - `core_state.last_alive_ts` every 60 s, from which the next start tells
//!   a crash from a power loss (DD-30).
//! - The daily backup (S10.14, [`crate::backup`]): at 00:05 local, after
//!   the daily job of 00:00:05 (DD-47 order: the daily job takes well under
//!   a second); and once, 5 min after the clock is first valid, when the
//!   last backup is more than 24 h old or there is none, so a Pi that is off
//!   at midnight still gets one. The copy runs on a blocking thread, so the
//!   other timers go on; its result goes to `db_writer`: `last_backup_ts`
//!   and `last_backup_target`, or a `BACKUP_FAILED` event.
//!
//! The retention delete runs inside the daily job (DD-47).

use super::hub::{Clock, TICK, now, send_db};
use crate::backup::{self, BackupSettings, Done, Failed};
use crate::db::{CoreKey, NewEvent, SystemType};
use crate::wallclock::{add_ms, next_local_midnight, utc_text};
use crate::writer::DbCommand;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// `core_state.last_alive_ts` is written this often (DD-30).
pub const ALIVE_EVERY: Duration = Duration::from_secs(60);

/// The daily backup runs this long after local midnight, after the daily
/// job (DD-47, DD-108).
pub const BACKUP_AFTER_MIDNIGHT_MS: i64 = 5 * 60 * 1000;

/// The catch-up backup runs this long after the clock is first valid, so it
/// does not slow down the start.
pub const CATCH_UP_AFTER_MS: i64 = 5 * 60 * 1000;

/// A last backup older than this gets a catch-up backup.
pub const CATCH_UP_IF_OLDER_MS: i64 = 24 * 60 * 60 * 1000;

/// If the next local midnight cannot be computed, the backup is tried this
/// much later.
const BACKUP_RETRY_MS: i64 = 60 * 60 * 1000;

/// The outcome of one backup.
pub type Outcome = Result<Done, Failed>;

#[derive(Debug, Clone)]
struct BackupSchedule {
    tz: TimeZone,
    /// The last successful backup.
    last: Option<Timestamp>,
    /// `None` until the first valid clock.
    next: Option<Timestamp>,
    /// The start time of the copy now running.
    running: Option<Timestamp>,
}

impl BackupSchedule {
    fn after_midnight(&self, utc: Timestamp) -> Timestamp {
        next_local_midnight(utc, &self.tz).map_or_else(
            |_| add_ms(utc, BACKUP_RETRY_MS),
            |m| add_ms(m, BACKUP_AFTER_MIDNIGHT_MS),
        )
    }
}

/// The `maintenance` task's timers.
#[derive(Debug, Clone, Default)]
pub struct MaintenanceTask {
    next_alive: Option<Instant>,
    /// `None`: no backups (tests and tools without a backup folder).
    backup: Option<BackupSchedule>,
}

impl MaintenanceTask {
    /// Without backups.
    #[must_use]
    pub fn new() -> MaintenanceTask {
        MaintenanceTask::default()
    }

    /// With the daily backup; `tz` is the local time zone (DD-95),
    /// `last_backup` is `core_state.last_backup_ts`.
    #[must_use]
    pub fn with_backups(tz: TimeZone, last_backup: Option<Timestamp>) -> MaintenanceTask {
        MaintenanceTask {
            next_alive: None,
            backup: Some(BackupSchedule {
                tz,
                last: last_backup,
                next: None,
                running: None,
            }),
        }
    }

    /// The 1 s timer: `last_alive_ts` once the clock is valid, then every
    /// [`ALIVE_EVERY`].
    pub fn tick(&mut self, now: Instant, utc: Option<Timestamp>) -> Option<DbCommand> {
        let utc = utc?;
        if self.next_alive.is_some_and(|t| now < t) {
            return None;
        }
        self.next_alive = Some(now + ALIVE_EVERY);
        Some(DbCommand::CoreState {
            key: CoreKey::LastAliveTs,
            value: utc_text(utc),
        })
    }

    /// The 1 s timer: `Some(start time)` when a backup is to start now.
    /// Nothing without a valid clock (DD-11) or while a copy runs.
    pub fn backup_due(&mut self, utc: Option<Timestamp>) -> Option<Timestamp> {
        let utc = utc?;
        let s = self.backup.as_mut()?;
        if s.running.is_some() {
            return None;
        }
        let next = if let Some(next) = s.next {
            next
        } else {
            let recent = s
                .last
                .is_some_and(|l| utc.as_millisecond() - l.as_millisecond() < CATCH_UP_IF_OLDER_MS);
            let first = if recent {
                s.after_midnight(utc)
            } else {
                add_ms(utc, CATCH_UP_AFTER_MS)
            };
            s.next = Some(first);
            first
        };
        if utc < next {
            return None;
        }
        s.running = Some(utc);
        s.next = Some(s.after_midnight(utc));
        Some(utc)
    }

    /// A copy has finished: what to write. `utc` is the clock now, for the
    /// time of a `BACKUP_FAILED`.
    pub fn backup_finished(&mut self, outcome: Outcome, utc: Option<Timestamp>) -> Vec<DbCommand> {
        let Some(s) = self.backup.as_mut() else {
            return Vec::new();
        };
        let Some(started) = s.running.take() else {
            return Vec::new();
        };
        let failed = |detail: String| {
            DbCommand::Event(NewEvent::system(
                utc.unwrap_or(started),
                SystemType::BackupFailed,
                Some(detail),
            ))
        };
        match outcome {
            Ok(done) => {
                s.last = Some(started);
                let mut out = vec![
                    DbCommand::CoreState {
                        key: CoreKey::LastBackupTs,
                        value: utc_text(started),
                    },
                    DbCommand::CoreState {
                        key: CoreKey::LastBackupTarget,
                        value: done.target.to_string(),
                    },
                ];
                if let Some(e) = done.prune_error {
                    out.push(failed(format!(
                        "{}: copy made, old copies not deleted: {e}",
                        done.target
                    )));
                }
                out
            }
            Err(f) => vec![failed(format!("{}: {}", f.target, f.reason))],
        }
    }
}

/// The channels of the `maintenance` task.
#[derive(Debug)]
pub struct MaintenanceIo {
    /// "A snapshot is complete" from `event_detector`; closed when it stops.
    pub snapshot_done: mpsc::Receiver<()>,
    /// To `db_writer`.
    pub db: std::sync::mpsc::Sender<DbCommand>,
    /// Where the backups go; `None` makes none.
    pub backup: Option<BackupSettings>,
}

/// Runs the task until `event_detector` stops; a backup still running then
/// is finished and its result written.
pub async fn run(mut task: MaintenanceTask, mut io: MaintenanceIo, clock: Clock) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let (done_tx, mut done_rx) = mpsc::channel::<Outcome>(1);
    let mut job: Option<tokio::task::JoinHandle<()>> = None;
    loop {
        tokio::select! {
            done = io.snapshot_done.recv() => {
                if done.is_none() {
                    break;
                }
                if let Some(now) = clock() {
                    send_db(&io.db, DbCommand::SizeGuard { now });
                }
            }
            _ = tick.tick() => {
                let utc = clock();
                if let Some(command) = task.tick(now(), utc) {
                    send_db(&io.db, command);
                }
                if let Some(settings) = &io.backup
                    && let Some(at) = task.backup_due(utc)
                {
                    let settings = settings.clone();
                    let tx = done_tx.clone();
                    job = Some(tokio::task::spawn_blocking(move || {
                        let _ = tx.blocking_send(backup::run(&settings, at, backup::usb_ready));
                    }));
                }
            }
            Some(outcome) = done_rx.recv() => {
                job = None;
                for command in task.backup_finished(outcome, clock()) {
                    send_db(&io.db, command);
                }
            }
        }
    }
    if let Some(job) = job {
        let _ = job.await;
    }
    while let Ok(outcome) = done_rx.try_recv() {
        for command in task.backup_finished(outcome, clock()) {
            send_db(&io.db, command);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::{Target, TargetKind};
    use crate::test_util::{amsterdam, ts};

    #[test]
    fn last_alive_waits_for_a_valid_clock_then_runs_every_minute() {
        let t0 = Instant::now();
        let utc: Timestamp = "2026-11-24T10:00:00Z".parse().unwrap();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut task = MaintenanceTask::new();
        assert!(task.tick(at(0), None).is_none(), "DD-11");
        assert!(matches!(
            task.tick(at(1), Some(utc)),
            Some(DbCommand::CoreState { key: CoreKey::LastAliveTs, value })
                if value == "2026-11-24T10:00:00.000Z"
        ));
        assert!(task.tick(at(60), Some(utc)).is_none());
        assert!(task.tick(at(61), Some(utc)).is_some());
    }

    fn done() -> Done {
        Done {
            target: Target {
                kind: TargetKind::Sd,
                dir: "/var/lib/bess/backup".into(),
            },
            file: "/var/lib/bess/backup/bess-20261202T230500Z.db".into(),
            bytes: 4096,
            removed: 0,
            prune_error: None,
        }
    }

    #[test]
    fn no_backups_without_settings_or_a_valid_clock() {
        let mut off = MaintenanceTask::new();
        assert_eq!(off.backup_due(Some(ts("2026-12-02T10:00:00Z"))), None);
        let mut on = MaintenanceTask::with_backups(amsterdam(), None);
        assert_eq!(on.backup_due(None), None, "DD-11");
    }

    #[test]
    fn first_backup_comes_5_min_after_start_without_a_recent_one() {
        let mut task = MaintenanceTask::with_backups(amsterdam(), None);
        assert_eq!(task.backup_due(Some(ts("2026-12-02T10:00:00Z"))), None);
        assert_eq!(task.backup_due(Some(ts("2026-12-02T10:04:59Z"))), None);
        let at = ts("2026-12-02T10:05:00Z");
        assert_eq!(task.backup_due(Some(at)), Some(at));
        // Not again while it runs.
        assert_eq!(task.backup_due(Some(ts("2026-12-02T10:05:01Z"))), None);
    }

    #[test]
    fn a_backup_from_the_last_24_h_waits_for_midnight() {
        // 23:05 UTC on 1 December is 00:05 local on 2 December.
        let last = ts("2026-12-01T23:05:00Z");
        let mut task = MaintenanceTask::with_backups(amsterdam(), Some(last));
        assert_eq!(task.backup_due(Some(ts("2026-12-02T10:00:00Z"))), None);
        assert_eq!(task.backup_due(Some(ts("2026-12-02T10:05:00Z"))), None);
        // Next local midnight 23:00 UTC, plus 5 min.
        assert_eq!(task.backup_due(Some(ts("2026-12-02T23:04:59Z"))), None);
        let at = ts("2026-12-02T23:05:00Z");
        assert_eq!(task.backup_due(Some(at)), Some(at));
    }

    #[test]
    fn an_old_backup_gets_a_catch_up() {
        let last = ts("2026-11-30T23:05:00Z");
        let mut task = MaintenanceTask::with_backups(amsterdam(), Some(last));
        assert_eq!(task.backup_due(Some(ts("2026-12-02T10:00:00Z"))), None);
        assert!(task.backup_due(Some(ts("2026-12-02T10:05:00Z"))).is_some());
    }

    #[test]
    fn after_a_backup_the_next_is_at_00_05_local_also_across_dst() {
        let mut task = MaintenanceTask::with_backups(amsterdam(), None);
        // Saturday 24 October 2026, 22:05 UTC = 00:05 CEST on the 25th.
        task.backup_due(Some(ts("2026-10-24T21:00:00Z")));
        let first = ts("2026-10-24T21:05:00Z");
        assert_eq!(task.backup_due(Some(first)), Some(first));
        let out = task.backup_finished(Ok(done()), Some(first));
        assert_eq!(out.len(), 2);
        // Midnight of the 25th is 22:00 UTC (CEST, +2).
        assert_eq!(task.backup_due(Some(ts("2026-10-24T22:04:59Z"))), None);
        let second = ts("2026-10-24T22:05:00Z");
        assert_eq!(task.backup_due(Some(second)), Some(second));
        task.backup_finished(Ok(done()), Some(second));
        // The 25th has 25 hours: the next midnight is 23:00 UTC (CET, +1).
        assert_eq!(task.backup_due(Some(ts("2026-10-25T22:05:00Z"))), None);
        let third = ts("2026-10-25T23:05:00Z");
        assert_eq!(task.backup_due(Some(third)), Some(third));
    }

    #[test]
    fn success_writes_the_time_and_the_target() {
        let mut task = MaintenanceTask::with_backups(amsterdam(), None);
        task.backup_due(Some(ts("2026-12-02T10:00:00Z")));
        let at = ts("2026-12-02T10:05:00Z");
        task.backup_due(Some(at));
        let out = task.backup_finished(Ok(done()), Some(ts("2026-12-02T10:05:03Z")));
        assert_eq!(
            out,
            vec![
                DbCommand::CoreState {
                    key: CoreKey::LastBackupTs,
                    value: "2026-12-02T10:05:00.000Z".into(),
                },
                DbCommand::CoreState {
                    key: CoreKey::LastBackupTarget,
                    value: "SD card /var/lib/bess/backup".into(),
                },
            ]
        );
        // A result with no copy running is ignored.
        assert!(task.backup_finished(Ok(done()), Some(at)).is_empty());
    }

    #[test]
    fn failure_logs_backup_failed_with_target_and_reason() {
        let mut task = MaintenanceTask::with_backups(amsterdam(), None);
        task.backup_due(Some(ts("2026-12-02T10:00:00Z")));
        task.backup_due(Some(ts("2026-12-02T10:05:00Z")));
        let failed = Err(Failed {
            target: Target {
                kind: TargetKind::Usb,
                dir: "/media/bess-usb".into(),
            },
            reason: "No space left on device".into(),
        });
        let out = task.backup_finished(failed, Some(ts("2026-12-02T10:05:02Z")));
        let [DbCommand::Event(e)] = &out[..] else {
            panic!("{out:?}")
        };
        assert_eq!(e.system_type, Some(SystemType::BackupFailed));
        assert_eq!(e.ts, ts("2026-12-02T10:05:02Z"));
        assert_eq!(
            e.detail.as_deref(),
            Some("USB stick /media/bess-usb: No space left on device")
        );
        // The failure does not count as a backup: the next is at midnight,
        // as after a success (no retry loop on a full stick).
        assert_eq!(task.backup_due(Some(ts("2026-12-02T10:06:00Z"))), None);
        assert!(task.backup_due(Some(ts("2026-12-02T23:05:00Z"))).is_some());
    }

    #[test]
    fn copy_made_but_not_pruned_is_a_backup_and_a_warning() {
        let mut task = MaintenanceTask::with_backups(amsterdam(), None);
        task.backup_due(Some(ts("2026-12-02T10:00:00Z")));
        task.backup_due(Some(ts("2026-12-02T10:05:00Z")));
        let mut d = done();
        d.prune_error = Some("permission denied".into());
        let out = task.backup_finished(Ok(d), None);
        assert_eq!(out.len(), 3);
        assert!(matches!(
            &out[2],
            DbCommand::Event(e) if e.system_type == Some(SystemType::BackupFailed)
                && e.ts == ts("2026-12-02T10:05:00Z")
        ));
    }
}
