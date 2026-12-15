//! What the screens read besides the live state (D14 §4 data map), until
//! `api_server` serves it (D14 §5): the database the core writes, through
//! a read-only connection of its own, and the core's ring buffer.
//!
//! Reads are cached for a few seconds each, so the screen does not query
//! SQLite on every frame. Without a database file (in-memory fallback)
//! everything here is `None` and the pages say so.

use bess_core::db::{BackupStatus, EventLog, Store, StoredCounts, StoredEvent};
use bess_core::history::{self, AggTable, Point, Range, Totals};
use bess_core::ring::RingBuffer;
use bess_core::signals::{CURRENT_A, PACK_V};
use bess_core::tasks::hub::SharedRing;
use bess_core::wallclock::add_ms;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Rows the fault log and event log read at most.
const LOG_ROWS: u32 = 500;
/// The 10-min interval, ms.
const INTERVAL_MS: i64 = bess_core::aggregate::INTERVAL_MS;
/// Before anything this app can have written.
const EVERYTHING_FROM: &str = "2000-01-01T00:00:00Z";

/// One cached read.
struct Slot<T> {
    at: Option<Instant>,
    value: Option<Result<T, String>>,
}

impl<T> Default for Slot<T> {
    fn default() -> Self {
        Slot {
            at: None,
            value: None,
        }
    }
}

impl<T> Slot<T> {
    fn due(&self, every: Duration) -> bool {
        self.at.is_none_or(|at| at.elapsed() >= every)
    }

    fn set(&mut self, value: Result<T, String>) {
        self.at = Some(Instant::now());
        self.value = Some(value);
    }

    fn get(&self) -> Option<&Result<T, String>> {
        self.value.as_ref()
    }
}

/// What a graph shows: one tier's points over a range (DD-101).
pub struct GraphData {
    pub range: Range,
    pub tier: history::Tier,
    pub points: Vec<Point>,
}

/// The usage totals of the System page (S9.11, Table B).
pub struct Usage {
    /// Every daily record plus today.
    pub totals: Totals,
    /// The first stored day or 10-min interval.
    pub since: Option<Timestamp>,
    pub counts: StoredCounts,
    pub used_bytes: u64,
    /// The last backup and the newest failure (DD-48).
    pub backup: BackupStatus,
}

/// The cached reads.
pub struct Stored {
    path: Option<PathBuf>,
    store: Option<Store>,
    open_error: Option<(Instant, String)>,
    ring: SharedRing,
    tz: TimeZone,
    open_faults: Slot<Vec<(u8, Timestamp)>>,
    today: Slot<Totals>,
    fault_log: Slot<Vec<StoredEvent>>,
    event_log: Slot<Vec<StoredEvent>>,
    usage: Slot<Usage>,
    graph: Slot<GraphData>,
    graph_key: Option<(i64, Option<AggTable>)>,
    snapshot: Slot<(i64, Vec<history::SampleRow>)>,
}

impl Stored {
    #[must_use]
    pub fn new(path: Option<PathBuf>, ring: SharedRing, tz: TimeZone) -> Stored {
        Stored {
            path,
            store: None,
            open_error: None,
            ring,
            tz,
            open_faults: Slot::default(),
            today: Slot::default(),
            fault_log: Slot::default(),
            event_log: Slot::default(),
            usage: Slot::default(),
            graph: Slot::default(),
            graph_key: None,
            snapshot: Slot::default(),
        }
    }

    #[must_use]
    pub fn tz(&self) -> &TimeZone {
        &self.tz
    }

    /// The read-only connection, opened on first use and retried every
    /// 2 s (the core may still be creating the file).
    fn store(&mut self) -> Result<&Store, String> {
        if self.store.is_none() {
            let Some(path) = &self.path else {
                return Err("no database file (in-memory)".to_owned());
            };
            if let Some((at, error)) = &self.open_error
                && at.elapsed() < Duration::from_secs(2)
            {
                return Err(error.clone());
            }
            match Store::open_read_only(path) {
                Ok(store) => {
                    self.store = Some(store);
                    self.open_error = None;
                }
                Err(e) => {
                    let e = e.to_string();
                    self.open_error = Some((Instant::now(), e.clone()));
                    return Err(e);
                }
            }
        }
        self.store.as_ref().ok_or_else(String::new)
    }

    /// The raise time of each open fault, newest per code.
    pub fn open_faults(&mut self) -> Option<&[(u8, Timestamp)]> {
        if self.open_faults.due(Duration::from_secs(1)) {
            let value = self
                .store()
                .and_then(|s| s.open_fault_times().map_err(|e| e.to_string()));
            self.open_faults.set(value);
        }
        self.open_faults.get()?.as_ref().ok().map(Vec::as_slice)
    }

    /// Ah / Wh in and out since local midnight (S8.7, Table B).
    pub fn today(&mut self, now: Timestamp, period: Duration) -> Option<&Totals> {
        if self.today.due(Duration::from_secs(2)) {
            let midnight = local_midnight(now, &self.tz);
            let points = self.store().and_then(|s| {
                s.points(
                    AggTable::TenMin,
                    &Range {
                        from: midnight,
                        to: now,
                    },
                )
                .map_err(|e| e.to_string())
            });
            let value = points.map(|p| today_totals(&p, &self.ring.lock(), midnight, period));
            self.today.set(value);
        }
        self.today.get()?.as_ref().ok()
    }

    /// The fault log (S9.9) or event log (S9.10), newest first.
    pub fn log(&mut self, log: EventLog) -> Result<&[StoredEvent], String> {
        let due = match log {
            EventLog::Faults => self.fault_log.due(Duration::from_secs(2)),
            EventLog::System => self.event_log.due(Duration::from_secs(2)),
        };
        if due {
            let value = self
                .store()
                .and_then(|s| s.events(log, None, LOG_ROWS).map_err(|e| e.to_string()));
            match log {
                EventLog::Faults => self.fault_log.set(value),
                EventLog::System => self.event_log.set(value),
            }
        }
        let slot = match log {
            EventLog::Faults => &self.fault_log,
            EventLog::System => &self.event_log,
        };
        match slot.get() {
            Some(Ok(rows)) => Ok(rows.as_slice()),
            Some(Err(e)) => Err(e.clone()),
            None => Ok(&[]),
        }
    }

    /// The System page's usage and data figures.
    pub fn usage(&mut self, now: Timestamp, period: Duration) -> Result<&Usage, String> {
        if self.usage.due(Duration::from_secs(5)) {
            let today = self.today(now, period).copied().unwrap_or_default();
            let value = self.store().and_then(|s| {
                let e = |e: bess_core::db::StoreError| e.to_string();
                let from = EVERYTHING_FROM.parse().unwrap_or(Timestamp::MIN);
                let daily = s
                    .points(AggTable::Daily, &Range { from, to: now })
                    .map_err(e)?;
                let mut totals = today;
                totals.equiv_cycles = None;
                for p in &daily {
                    if let Some(t) = p.totals {
                        totals.ah_chg += t.ah_chg;
                        totals.ah_dis += t.ah_dis;
                        totals.wh_chg += t.wh_chg;
                        totals.wh_dis += t.wh_dis;
                        if let Some(c) = t.equiv_cycles {
                            *totals.equiv_cycles.get_or_insert(0.0) += c;
                        }
                    }
                }
                let since = match daily.first() {
                    Some(p) => Some(p.ts),
                    None => s
                        .points(
                            AggTable::TenMin,
                            &Range {
                                from: add_ms(now, -history::TEN_MIN_TIER_MS),
                                to: now,
                            },
                        )
                        .map_err(e)?
                        .first()
                        .map(|p| p.ts),
                };
                Ok(Usage {
                    totals,
                    since,
                    counts: s.stored_counts().map_err(e)?,
                    used_bytes: s.used_bytes().map_err(e)?,
                    backup: s.backup_status().map_err(e)?,
                })
            });
            self.usage.set(value);
        }
        match self.usage.get() {
            Some(Ok(u)) => Ok(u),
            Some(Err(e)) => Err(e.clone()),
            None => Err(String::new()),
        }
    }

    /// The graph points of `span_ms` back from `now` (`None`: everything),
    /// from the tier DD-49 picks; the 1 s tier comes from the ring buffer.
    pub fn graph(&mut self, span_ms: Option<i64>, now: Timestamp) -> Result<&GraphData, String> {
        let from = span_ms.map_or_else(
            || EVERYTHING_FROM.parse().unwrap_or(Timestamp::MIN),
            |ms| add_ms(now, -ms),
        );
        let range = Range { from, to: now };
        let tier = history::choose_tier(&range, now, None);
        let key = (span_ms.unwrap_or(-1), tier.table());
        let every = match tier {
            history::Tier::Ring => Duration::from_secs(1),
            history::Tier::TenMin | history::Tier::Daily => Duration::from_secs(10),
        };
        if self.graph_key != Some(key) || self.graph.due(every) {
            self.graph_key = Some(key);
            let value = match tier.table() {
                None => Ok(history::ring_points(&self.ring.lock(), &range)),
                Some(table) => self
                    .store()
                    .and_then(|s| s.points(table, &range).map_err(|e| e.to_string())),
            };
            self.graph.set(value.map(|points| GraphData {
                range,
                tier,
                points,
            }));
        }
        match self.graph.get() {
            Some(Ok(g)) => Ok(g),
            Some(Err(e)) => Err(e.clone()),
            None => Err(String::new()),
        }
    }

    /// The ±60 s snapshot rows of a fault (DD-21), read once per snapshot.
    pub fn snapshot(&mut self, id: i64) -> Option<&[history::SampleRow]> {
        let current = matches!(self.snapshot.get(), Some(Ok((have, _))) if *have == id);
        if !current {
            let value = self.store().and_then(|s| {
                s.snapshot_rows(id)
                    .map_err(|e| e.to_string())
                    .map(|rows| (id, rows.unwrap_or_default()))
            });
            self.snapshot.set(value);
        }
        match self.snapshot.get() {
            Some(Ok((_, rows))) => Some(rows.as_slice()),
            _ => None,
        }
    }

    /// The time of the newest ring buffer sample: the last BMS update the
    /// screen shows (Table B; D14 §4 "receive time of the last valid
    /// frame", until the live state carries it).
    #[must_use]
    pub fn last_update(&self) -> Option<Timestamp> {
        self.ring.lock().latest().and_then(|e| e.utc)
    }
}

/// Local midnight of the day `now` is in (DD-95).
#[must_use]
pub fn local_midnight(now: Timestamp, tz: &TimeZone) -> Timestamp {
    let day = bess_core::wallclock::local_date(now, tz);
    bess_core::wallclock::local_day_bounds(day, tz).map_or(now, |(start, _)| start)
}

/// Today's Ah / Wh: the stored 10-min rows from `midnight` on, plus the
/// ring buffer samples after the last of them (the open interval, which is
/// not stored yet). Each sample with a valid current counts for one
/// telemetry `period`, as in the aggregator (DD-46).
#[must_use]
pub fn today_totals(
    stored: &[Point],
    ring: &RingBuffer,
    midnight: Timestamp,
    period: Duration,
) -> Totals {
    let mut t = Totals::default();
    let mut tail_from = midnight;
    for p in stored.iter().filter(|p| p.ts >= midnight) {
        if let Some(p_t) = p.totals {
            t.ah_chg += p_t.ah_chg;
            t.ah_dis += p_t.ah_dis;
            t.wh_chg += p_t.wh_chg;
            t.wh_dis += p_t.wh_dis;
        }
        tail_from = tail_from.max(add_ms(p.ts, INTERVAL_MS));
    }
    let hours = period.as_secs_f64() / 3600.0;
    for e in ring
        .iter()
        .filter(|e| e.utc.is_some_and(|ts| ts >= tail_from))
    {
        let values = e.signals.values();
        let Some(i) = values[CURRENT_A] else { continue };
        let ah = i.abs() * hours;
        let wh = values[PACK_V].map_or(0.0, |v| (v * i).abs() * hours);
        if i > 0.0 {
            t.ah_chg += ah;
            t.wh_chg += wh;
        } else if i < 0.0 {
            t.ah_dis += ah;
            t.wh_dis += wh;
        }
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;
    use bess_core::aggregate::Stat;
    use bess_core::ring::RingEntry;
    use bess_core::signals::{SIGNAL_COUNT, Signals};
    use protocol::messages::McuState;

    fn ts(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn row(at: &str, ah_chg: f64, ah_dis: f64) -> Point {
        Point {
            ts: ts(at),
            sample_count: 600,
            stats: [Stat::default(); SIGNAL_COUNT],
            totals: Some(Totals {
                ah_chg,
                ah_dis,
                wh_chg: ah_chg * 13.0,
                wh_dis: ah_dis * 13.0,
                equiv_cycles: None,
            }),
        }
    }

    fn ring(samples: &[(&str, f64)]) -> RingBuffer {
        let mut ring = RingBuffer::new();
        let start = Instant::now();
        for (n, (at, current)) in samples.iter().enumerate() {
            let mut signals = Signals::default();
            signals.sample.current_a = Some(*current);
            signals.sample.pack_v = Some(13.0);
            ring.push(RingEntry {
                at: start + Duration::from_secs(u64::try_from(n).unwrap()),
                utc: Some(ts(at)),
                state: McuState::Charging,
                signals,
            });
        }
        ring
    }

    #[test]
    fn today_sums_the_stored_rows_and_the_ring_after_them() {
        let midnight = ts("2026-11-29T23:00:00Z"); // 00:00 in Amsterdam
        let stored = [
            row("2026-11-29T22:50:00Z", 5.0, 0.0), // yesterday: left out
            row("2026-11-29T23:00:00Z", 1.0, 0.0),
            row("2026-11-30T10:00:00Z", 0.5, 0.25),
        ];
        // Inside the last stored row: already counted, left out. After it:
        // two charging seconds at 3.6 A and one discharging at 7.2 A.
        let ring = ring(&[
            ("2026-11-30T10:09:59Z", 3.6),
            ("2026-11-30T10:10:00Z", 3.6),
            ("2026-11-30T10:10:01Z", 3.6),
            ("2026-11-30T10:10:02Z", -7.2),
        ]);
        let t = today_totals(&stored, &ring, midnight, Duration::from_secs(1));
        assert!(close(t.ah_chg, 1.5 + 2.0 * 3.6 / 3600.0), "{t:?}");
        assert!(close(t.ah_dis, 0.25 + 7.2 / 3600.0));
        assert!(close(t.wh_chg, 1.5 * 13.0 + 2.0 * 3.6 * 13.0 / 3600.0));
        assert!(close(t.wh_dis, 0.25 * 13.0 + 7.2 * 13.0 / 3600.0));
    }

    #[test]
    fn without_stored_rows_today_is_the_ring_since_midnight() {
        let midnight = ts("2026-11-29T23:00:00Z");
        let ring = ring(&[("2026-11-29T22:59:59Z", 3.6), ("2026-11-29T23:00:00Z", 3.6)]);
        let t = today_totals(&[], &ring, midnight, Duration::from_secs(1));
        assert!(close(t.ah_chg, 3.6 / 3600.0));
        assert!(close(t.ah_dis, 0.0));
    }

    #[test]
    fn local_midnight_follows_the_time_zone() {
        let tz = TimeZone::get("Europe/Amsterdam").unwrap();
        assert_eq!(
            local_midnight(ts("2026-11-30T10:00:00Z"), &tz),
            ts("2026-11-29T23:00:00Z")
        );
        assert_eq!(
            local_midnight(ts("2026-07-01T10:00:00Z"), &tz),
            ts("2026-06-30T22:00:00Z")
        );
    }
}
