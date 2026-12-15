//! The `expect` checks that read what the core stored: events and fault
//! snapshots, through `bess-core`'s own read-only queries (the ones the
//! screen and the API use), so a check sees what a user would see.

use crate::script::{Before, EventMatch, EventName};
use bess_core::db::{EventLog, Store, StoredEvent};
use std::path::Path;
use std::time::Duration;

/// More events than any scenario makes.
const ROW_LIMIT: u32 = 100_000;

/// The core's database, read-only, as the API will open it (DD-15).
///
/// # Errors
///
/// The file does not exist yet, or is not a migrated `bess-core` database.
pub fn open(db: &Path) -> Result<Store, String> {
    if !db.exists() {
        return Err(format!(
            "{} does not exist (has the core started?)",
            db.display()
        ));
    }
    Store::open_read_only(db).map_err(|e| format!("{}: {e}", db.display()))
}

/// Every stored event, faults and system events, newest first.
///
/// # Errors
///
/// The store's errors.
pub fn events(store: &Store) -> Result<Vec<StoredEvent>, String> {
    let mut all = store
        .events(EventLog::Faults, None, ROW_LIMIT)
        .map_err(|e| e.to_string())?;
    all.extend(
        store
            .events(EventLog::System, None, ROW_LIMIT)
            .map_err(|e| e.to_string())?,
    );
    all.sort_by_key(|e| std::cmp::Reverse((e.ts, e.id)));
    Ok(all)
}

/// Whether `e` is an event the line means.
pub fn matches(e: &StoredEvent, m: &EventMatch) -> bool {
    let name = match &m.name {
        EventName::Code(n) => e.code == Some(*n),
        EventName::System(t) => e.system_type.as_deref() == Some(t.as_str()),
    };
    name && m.open.is_none_or(|open| e.cleared.is_none() == open)
        && m.severity
            .as_deref()
            .is_none_or(|s| format!("{:?}", e.severity).eq_ignore_ascii_case(s))
        && m.detail
            .as_deref()
            .is_none_or(|d| e.detail.as_deref().is_some_and(|x| x.contains(d)))
        && (!m.snapshot || e.snapshot_id.is_some())
}

/// `Ok` when the stored events satisfy an `expect event` line: at least
/// one match, or exactly `count`.
///
/// # Errors
///
/// What is wrong, with the events of that name that are there.
pub fn event(events: &[StoredEvent], m: &EventMatch) -> Result<(), String> {
    let n = events.iter().filter(|e| matches(e, m)).count();
    let ok = match m.count {
        Some(want) => n == want,
        None => n > 0,
    };
    if ok {
        return Ok(());
    }
    let want = m
        .count
        .map_or_else(|| "at least 1".to_owned(), |c| c.to_string());
    Err(format!(
        "{n} matching event(s), want {want}; {} stored: {}",
        m.name,
        describe(events, &m.name)
    ))
}

/// `Ok` when no stored event matches an `expect no event` line.
///
/// # Errors
///
/// The events that match.
pub fn no_event(events: &[StoredEvent], m: &EventMatch) -> Result<(), String> {
    let found: Vec<StoredEvent> = events.iter().filter(|e| matches(e, m)).cloned().collect();
    if found.is_empty() {
        Ok(())
    } else {
        Err(format!("found {}", describe(&found, &m.name)))
    }
}

/// `Ok` when the newest snapshot of fault `code` reaches `before` back
/// from the raise and holds 1 s rows to `after` past it (DD-07, S10.6).
///
/// # Errors
///
/// No such fault, no snapshot, or a snapshot that does not cover the span.
pub fn snapshot(
    store: &Store,
    events: &[StoredEvent],
    code: u8,
    before: Before,
    after: Duration,
) -> Result<(), String> {
    let Some(raise) = events.iter().find(|e| e.code == Some(code)) else {
        return Err(format!("no E{code:02} event stored"));
    };
    let Some(id) = raise.snapshot_id else {
        return Err(format!("E{code:02} raised at {} has no snapshot", raise.ts));
    };
    let rows = store
        .snapshot_rows(id)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("snapshot {id} of E{code:02} is gone"))?;
    let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
        return Err(format!("snapshot {id} of E{code:02} has no rows"));
    };
    let at = raise.ts.as_millisecond();
    if spans(
        first.ts.as_millisecond(),
        last.ts.as_millisecond(),
        at,
        before,
        after,
    ) {
        Ok(())
    } else {
        let (bound, d) = match before {
            Before::AtLeast(d) => ("at least", d),
            Before::AtMost(d) => ("at most", d),
        };
        Err(format!(
            "snapshot {id} of E{code:02} (raised {}) has {} rows from {} to {}, \
             want {bound} {} s before to {} s after",
            raise.ts,
            rows.len(),
            first.ts,
            last.ts,
            d.as_secs(),
            after.as_secs()
        ))
    }
}

/// Whether rows from `first` to `last` (Unix ms) around a raise at `at`
/// reach back as `before` asks and on to at least `after` past it.
fn spans(first: i64, last: i64, at: i64, before: Before, after: Duration) -> bool {
    let back = match before {
        Before::AtLeast(d) => first <= at - millis(d),
        Before::AtMost(d) => first >= at - millis(d),
    };
    back && last >= at + millis(after)
}

/// `PRAGMA integrity_check` passes (S10.1).
///
/// # Errors
///
/// The store's errors, or a failed check.
pub fn integrity(store: &Store) -> Result<(), String> {
    match store.integrity_ok() {
        Ok(true) => Ok(()),
        Ok(false) => Err("PRAGMA integrity_check failed".into()),
        Err(e) => Err(e.to_string()),
    }
}

fn millis(d: Duration) -> i64 {
    i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
}

/// The events of this name, for a failure report.
fn describe(events: &[StoredEvent], name: &EventName) -> String {
    let all = EventMatch {
        name: name.clone(),
        open: None,
        severity: None,
        detail: None,
        snapshot: false,
        count: None,
    };
    let lines: Vec<String> = events
        .iter()
        .filter(|e| matches(e, &all))
        .map(|e| {
            format!(
                "[{} {:?}{}{}{}]",
                e.ts,
                e.severity,
                if e.cleared.is_some() {
                    " cleared"
                } else {
                    " open"
                },
                e.snapshot_id
                    .map_or_else(String::new, |s| format!(" snapshot {s}")),
                e.detail
                    .as_deref()
                    .map_or_else(String::new, |d| format!(" \"{d}\"")),
            )
        })
        .collect();
    if lines.is_empty() {
        "none".into()
    } else {
        lines.join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bess_core::db::{EventKind, EventSeverity, EventSource, NewEvent, SystemType};
    use jiff::Timestamp;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn fault(at: &str, code: u8, severity: EventSeverity) -> NewEvent {
        NewEvent {
            kind: if severity == EventSeverity::Warning {
                EventKind::Warning
            } else {
                EventKind::Fault
            },
            code: Some(code),
            severity,
            source: EventSource::Mcu,
            system_type: None,
            ..NewEvent::system(ts(at), SystemType::Startup, None)
        }
    }

    fn line(name: EventName) -> EventMatch {
        EventMatch {
            name,
            open: None,
            severity: None,
            detail: None,
            snapshot: false,
            count: None,
        }
    }

    fn store() -> Store {
        let mut s = Store::open_in_memory().unwrap();
        s.insert_event(&NewEvent::system(
            ts("2026-12-15T10:00:00Z"),
            SystemType::Startup,
            Some("app 0.1.0".into()),
        ))
        .unwrap();
        s.insert_event(&NewEvent::system(
            ts("2026-12-15T10:05:00Z"),
            SystemType::LogGap,
            Some("clean: nothing logged".into()),
        ))
        .unwrap();
        let e13 = s
            .insert_event(&fault("2026-12-15T10:01:00Z", 13, EventSeverity::Warning))
            .unwrap();
        s.clear_event(e13, ts("2026-12-15T10:02:00Z")).unwrap();
        s.insert_event(&fault("2026-12-15T10:03:00Z", 5, EventSeverity::Protection))
            .unwrap();
        s
    }

    #[test]
    fn events_reads_both_logs_newest_first() {
        let all = events(&store()).unwrap();
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].system_type.as_deref(), Some("LOG_GAP"));
        assert_eq!(all[3].system_type.as_deref(), Some("STARTUP"));
    }

    #[test]
    fn match_by_name_state_severity_and_detail() {
        let all = events(&store()).unwrap();
        let ok = |m: &EventMatch| event(&all, m);
        assert!(ok(&line(EventName::System("STARTUP".into()))).is_ok());
        assert!(ok(&line(EventName::Code(5))).is_ok());
        assert!(ok(&line(EventName::Code(8))).is_err());
        assert!(
            ok(&EventMatch {
                open: Some(false),
                severity: Some("WARNING".into()),
                ..line(EventName::Code(13))
            })
            .is_ok()
        );
        assert!(
            ok(&EventMatch {
                open: Some(true),
                ..line(EventName::Code(13))
            })
            .is_err()
        );
        assert!(
            ok(&EventMatch {
                severity: Some("CRITICAL".into()),
                ..line(EventName::Code(5))
            })
            .is_err()
        );
        assert!(
            ok(&EventMatch {
                detail: Some("clean:".into()),
                ..line(EventName::System("LOG_GAP".into()))
            })
            .is_ok()
        );
        assert!(
            ok(&EventMatch {
                detail: Some("crash".into()),
                ..line(EventName::System("LOG_GAP".into()))
            })
            .is_err()
        );
        assert!(
            ok(&EventMatch {
                snapshot: true,
                ..line(EventName::Code(5))
            })
            .is_err()
        );
    }

    #[test]
    fn count_is_exact() {
        let all = events(&store()).unwrap();
        let m = |count| EventMatch {
            count: Some(count),
            ..line(EventName::System("STARTUP".into()))
        };
        assert!(event(&all, &m(1)).is_ok());
        let e = event(&all, &m(2)).unwrap_err();
        assert!(e.contains("1 matching event(s), want 2"), "{e}");
        assert!(
            e.contains("app 0.1.0"),
            "the report lists what is there: {e}"
        );
    }

    #[test]
    fn no_event_lists_what_it_found() {
        let all = events(&store()).unwrap();
        assert!(no_event(&all, &line(EventName::Code(8))).is_ok());
        let e = no_event(&all, &line(EventName::Code(13))).unwrap_err();
        assert!(e.contains("cleared"), "{e}");
    }

    #[test]
    fn snapshot_needs_a_fault_with_one() {
        let s = store();
        let all = events(&s).unwrap();
        let d = Duration::from_secs(55);
        let b = Before::AtLeast(d);
        assert!(snapshot(&s, &all, 8, b, d).unwrap_err().contains("no E08"));
        assert!(
            snapshot(&s, &all, 5, b, d)
                .unwrap_err()
                .contains("no snapshot")
        );
    }

    #[test]
    fn a_full_window_reaches_back_at_least_as_far_as_asked() {
        let s = Duration::from_secs;
        let at = 100_000;
        let full = Before::AtLeast(s(55));
        assert!(spans(40_000, 160_000, at, full, s(55)));
        assert!(spans(45_000, 155_000, at, full, s(55)), "boundaries count");
        assert!(!spans(46_000, 160_000, at, full, s(55)), "starts too late");
        assert!(!spans(40_000, 154_000, at, full, s(55)), "ends too early");
    }

    #[test]
    fn a_start_up_window_reaches_back_no_further_than_asked() {
        // A fault just after start-up: the ring buffer holds only the few
        // seconds since the link came up (S10.6).
        let s = Duration::from_secs;
        let at = 100_000;
        let short = Before::AtMost(s(15));
        assert!(spans(93_000, 160_000, at, short, s(55)));
        assert!(spans(85_000, 155_000, at, short, s(55)), "boundaries count");
        assert!(!spans(40_000, 160_000, at, short, s(55)), "a full window");
        assert!(!spans(84_000, 160_000, at, short, s(55)), "reaches too far");
        assert!(!spans(93_000, 154_000, at, short, s(55)), "ends too early");
    }

    #[test]
    fn integrity_of_a_good_store() {
        assert!(integrity(&store()).is_ok());
    }

    #[test]
    fn open_needs_the_file() {
        let e = open(Path::new("no/such/dir/bess.db")).unwrap_err();
        assert!(e.contains("does not exist"), "{e}");
    }
}
