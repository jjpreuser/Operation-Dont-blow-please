//! Clock validity (docs/design/lifecycle.md §4, DD-31, DD-79): which source
//! the Pi's time comes from, for System and Service (D14 §3.5, §3.6).
//!
//! - **NTP**: chrony (no own NTP client, DD-31) reports a sync, and its
//!   last one is at most [`NTP_HOLD_MS`] (24 h) old.
//! - **RTC**: the RTC is readable and its year is at least
//!   [`BUILD_YEAR`]; also the state after more than [`NTP_HOLD_MS`] (24 h) without
//!   NTP. The Pi has no network most of the time, so this is the normal
//!   state.
//! - **Not valid**: neither.
//!
//! This module only decides; `clock_manager` ([`crate::tasks::clock`]) reads
//! chrony and the RTC with [`read`]. The tasks' timestamps still follow
//! [`crate::runtime::interim_clock`] (DD-99 (5)) until this status gates
//! them (DD-107).

use crate::runtime::BUILD_YEAR;
use jiff::Timestamp;
use std::fmt;

/// After this long without an NTP sync the Pi runs on the RTC (DD-79).
pub const NTP_HOLD_MS: i64 = 24 * 3600 * 1000;

/// The RTC as the kernel exposes it: seconds since 1970 UTC.
pub const RTC_PATH: &str = "/sys/class/rtc/rtc0/since_epoch";

/// chrony's reference id when it has none, and for its own `local`
/// reference: neither is an NTP sync.
const NO_REFERENCE: [&str; 2] = ["00000000", "7F7F0101"];

/// The three states of lifecycle.md §4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockState {
    /// chrony is synchronised to an NTP server.
    NtpSynced,
    /// No NTP, but the RTC holds a plausible time.
    RtcValid,
    /// Neither: the time cannot be trusted (DD-11).
    Invalid,
}

impl ClockState {
    /// Whether timestamps may be written.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self != ClockState::Invalid
    }
}

impl fmt::Display for ClockState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ClockState::NtpSynced => "NTP",
            ClockState::RtcValid => "RTC",
            ClockState::Invalid => "not valid",
        })
    }
}

/// What `chronyc -c tracking` says.
#[derive(Debug, Clone, PartialEq)]
pub struct Chrony {
    /// chrony has a reference and its leap status is not "Not synchronised".
    pub synced: bool,
    /// The server it follows (name or address); empty without one.
    pub source: String,
    /// Its last update from that server.
    pub last_sync: Option<Timestamp>,
    /// How far the system clock is from NTP time, in seconds.
    pub offset_s: f64,
}

/// Parses the one CSV line of `chronyc -c tracking`: reference id, name,
/// stratum, reference time (s since 1970), system time offset, … , leap
/// status (the 14th field). `None` for anything else.
#[must_use]
pub fn parse_tracking(text: &str) -> Option<Chrony> {
    let fields: Vec<&str> = text.trim().split(',').collect();
    if fields.len() < 14 {
        return None;
    }
    let ref_time: f64 = fields[3].parse().ok()?;
    let offset_s: f64 = fields[4].parse().ok()?;
    let leap = fields[13];
    let has_reference = !NO_REFERENCE.contains(&fields[0].to_ascii_uppercase().as_str());
    #[expect(
        clippy::cast_possible_truncation,
        reason = "seconds since 1970 fit an i64; the fraction is not needed"
    )]
    let last_sync = (ref_time > 0.0)
        .then(|| Timestamp::from_second(ref_time as i64).ok())
        .flatten();
    Some(Chrony {
        synced: has_reference && leap != "Not synchronised",
        source: if has_reference {
            fields[1].to_owned()
        } else {
            String::new()
        },
        last_sync,
        offset_s,
    })
}

/// Parses the RTC file ([`RTC_PATH`]).
#[must_use]
pub fn parse_rtc(text: &str) -> Option<Timestamp> {
    Timestamp::from_second(text.trim().parse().ok()?).ok()
}

/// One look at the clock sources.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClockReading {
    /// `None`: chrony is not installed or not running.
    pub chrony: Option<Chrony>,
    /// `None`: no RTC, or it cannot be read.
    pub rtc: Option<Timestamp>,
}

/// The state for `reading` with the system clock at `system` (DD-79).
#[must_use]
pub fn state(reading: &ClockReading, system: Timestamp) -> ClockState {
    let ntp = reading.chrony.as_ref().is_some_and(|c| {
        c.synced
            && c.last_sync
                .is_some_and(|t| system.as_millisecond() - t.as_millisecond() <= NTP_HOLD_MS)
    });
    if ntp {
        ClockState::NtpSynced
    } else if reading
        .rtc
        .is_some_and(|t| t.to_zoned_datetime(jiff::tz::TimeZone::UTC).year() >= BUILD_YEAR)
    {
        ClockState::RtcValid
    } else {
        ClockState::Invalid
    }
}

/// What `clock_manager` publishes.
#[derive(Debug, Clone, PartialEq)]
pub struct ClockStatus {
    /// The state from this look.
    pub state: ClockState,
    /// What the sources said.
    pub reading: ClockReading,
    /// When the clock last went from not valid to valid (system time then).
    pub valid_since: Option<Timestamp>,
    /// The system time of the last look; `None` before the first.
    pub checked: Option<Timestamp>,
}

impl Default for ClockStatus {
    fn default() -> ClockStatus {
        ClockStatus {
            state: ClockState::Invalid,
            reading: ClockReading::default(),
            valid_since: None,
            checked: None,
        }
    }
}

/// The `clock_manager` logic: keeps "valid since" across looks.
#[derive(Debug, Clone, Default)]
pub struct ClockManager {
    status: ClockStatus,
}

impl ClockManager {
    /// A manager that has not looked yet: clock invalid.
    #[must_use]
    pub fn new() -> ClockManager {
        ClockManager::default()
    }

    /// A new look at the sources, at system time `system`.
    pub fn update(&mut self, reading: ClockReading, system: Timestamp) -> &ClockStatus {
        let state = state(&reading, system);
        let valid_since = match (self.status.valid_since, state.is_valid()) {
            (_, false) => None,
            (Some(since), true) => Some(since),
            (None, true) => Some(system),
        };
        self.status = ClockStatus {
            state,
            reading,
            valid_since,
            checked: Some(system),
        };
        &self.status
    }

    /// The status from the last look.
    #[must_use]
    pub fn status(&self) -> &ClockStatus {
        &self.status
    }
}

/// Reads chrony (`chronyc -c tracking`) and the RTC ([`RTC_PATH`]). Blocks
/// for as long as `chronyc` takes; where neither exists (a PC) both are
/// `None`.
#[must_use]
pub fn read() -> ClockReading {
    let chrony = std::process::Command::new("chronyc")
        .args(["-c", "tracking"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_tracking(&String::from_utf8_lossy(&o.stdout)));
    let rtc = std::fs::read_to_string(RTC_PATH)
        .ok()
        .and_then(|t| parse_rtc(&t));
    ClockReading { chrony, rtc }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SYNCED: &str = "C0A80101,192.168.1.1,3,1795600000.123456789,-0.000012345,\
        0.000001,0.000020,-12.345,0.001,0.050,0.012,0.001,64.2,Normal\n";
    const UNSYNCED: &str = "00000000,,0,0.000000000,0.000000000,0.000000000,0.000000000,\
        0.000,0.000,0.000,1.000000000,1.000000000,0.0,Not synchronised\n";

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn chrony(last: &str) -> Chrony {
        Chrony {
            synced: true,
            source: "pool".into(),
            last_sync: Some(ts(last)),
            offset_s: 0.0,
        }
    }

    #[test]
    fn parses_a_synced_tracking_line() {
        let c = parse_tracking(SYNCED).unwrap();
        assert!(c.synced);
        assert_eq!(c.source, "192.168.1.1");
        assert_eq!(
            c.last_sync,
            Some(Timestamp::from_second(1_795_600_000).unwrap())
        );
        assert!((c.offset_s + 0.000_012_345).abs() < 1e-12);
    }

    #[test]
    fn unsynced_local_and_broken_lines_are_not_a_sync() {
        let c = parse_tracking(UNSYNCED).unwrap();
        assert!(!c.synced);
        assert_eq!(c.source, "");
        assert_eq!(c.last_sync, None);
        let local = SYNCED.replace("C0A80101,192.168.1.1", "7F7F0101,LOCAL");
        assert!(
            !parse_tracking(&local).unwrap().synced,
            "chrony's own local reference"
        );
        let leap = SYNCED.replace("Normal", "Not synchronised");
        assert!(!parse_tracking(&leap).unwrap().synced);
        assert_eq!(parse_tracking(""), None);
        assert_eq!(parse_tracking("506 Cannot talk to daemon"), None);
        assert_eq!(
            parse_tracking(&SYNCED.replace("1795600000.123456789", "x")),
            None
        );
    }

    #[test]
    fn parses_the_rtc_file() {
        assert_eq!(
            parse_rtc("1795600000\n"),
            Some(Timestamp::from_second(1_795_600_000).unwrap())
        );
        assert_eq!(parse_rtc(""), None);
        assert_eq!(parse_rtc("x"), None);
    }

    #[test]
    fn ntp_wins_while_its_last_sync_is_at_most_a_day_old() {
        let now = ts("2026-12-01T12:00:00Z");
        let reading = |last, rtc: Option<&str>| ClockReading {
            chrony: Some(chrony(last)),
            rtc: rtc.map(ts),
        };
        assert_eq!(
            state(&reading("2026-11-30T12:00:00Z", None), now),
            ClockState::NtpSynced,
            "exactly 24 h"
        );
        // NTP lost > 24 h: keeps running on the RTC (DD-79).
        let stale = reading("2026-11-30T11:59:59Z", Some("2026-12-01T12:00:01Z"));
        assert_eq!(state(&stale, now), ClockState::RtcValid);
        let stale = reading("2026-11-30T11:59:59Z", None);
        assert_eq!(state(&stale, now), ClockState::Invalid);
    }

    #[test]
    fn rtc_counts_from_the_build_year_on() {
        let now = ts("2026-12-01T12:00:00Z");
        let rtc = |t| ClockReading {
            chrony: None,
            rtc: Some(ts(t)),
        };
        assert_eq!(
            state(&rtc("2026-01-01T00:00:00Z"), now),
            ClockState::RtcValid
        );
        // A flat RTC battery restarts it in 1970 or 2000.
        assert_eq!(
            state(&rtc("2025-12-31T23:59:59Z"), now),
            ClockState::Invalid
        );
        assert_eq!(state(&ClockReading::default(), now), ClockState::Invalid);
        let unsynced = ClockReading {
            chrony: parse_tracking(UNSYNCED),
            rtc: None,
        };
        assert_eq!(state(&unsynced, now), ClockState::Invalid);
    }

    #[test]
    fn valid_since_is_kept_across_sources_and_cleared_when_invalid() {
        let mut m = ClockManager::new();
        assert_eq!(m.status().checked, None);
        let t = |s| ts(s);
        let rtc = ClockReading {
            chrony: None,
            rtc: Some(t("2026-12-01T10:00:00Z")),
        };
        let none = ClockReading::default();

        let s = m.update(none.clone(), t("2026-12-01T09:59:00Z"));
        assert_eq!((s.state, s.valid_since), (ClockState::Invalid, None));
        let s = m.update(rtc.clone(), t("2026-12-01T10:00:00Z"));
        assert_eq!(s.state, ClockState::RtcValid);
        assert_eq!(s.valid_since, Some(t("2026-12-01T10:00:00Z")));
        // RTC → NTP: still valid since the same moment.
        let ntp = ClockReading {
            chrony: Some(chrony("2026-12-01T10:05:00Z")),
            rtc: rtc.rtc,
        };
        let s = m.update(ntp, t("2026-12-01T10:05:00Z"));
        assert_eq!(s.state, ClockState::NtpSynced);
        assert_eq!(s.valid_since, Some(t("2026-12-01T10:00:00Z")));
        assert_eq!(s.checked, Some(t("2026-12-01T10:05:00Z")));
        // Invalid again, then valid: a new "since".
        assert_eq!(m.update(none, t("2026-12-01T11:00:00Z")).valid_since, None);
        let s = m.update(rtc, t("2026-12-01T11:00:10Z"));
        assert_eq!(s.valid_since, Some(t("2026-12-01T11:00:10Z")));
    }

    #[test]
    fn reading_on_this_pc_does_not_fail() {
        // Without chrony or an RTC (CI, Windows) both are None; on a Pi they
        // may be set. Either way it returns.
        let _ = read();
    }
}
