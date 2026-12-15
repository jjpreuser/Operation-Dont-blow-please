//! The dead-fan rule of the Expo 3 build (DD-109; DD-76 and DD-85 adapted;
//! docs/design/fan-control.md §5).
//!
//! Each fan has its own EMC2101 and tach (DD-84, DD-86). A fan counts as
//! **stopped** when, while it should turn (commanded duty at or above
//! `fan_min_pct`), its tach reads 0 rpm or its controller does not answer
//! for `fan_fault_ms` (5 s, which covers the spin-up). Then:
//!
//! - **Both fans run at 100 %** (the reason shows which fan stopped). The
//!   rule comes after E05 / E17 and before the curves (DD-85), so E-STOP,
//!   no CONFIG, OFFLINE and E05 / E17 still win.
//! - **E12** (`FAN_FAULT`, WARNING, source PI, DD-39) is active while a fan is
//!   stopped: merged into the fault set on the screen and in the event log,
//!   the detail naming the fan ("fan 2: 0 rpm").
//! - **Auto-recover** (the Expo difference from DD-85): the stopped fan is
//!   not switched off but also gets 100 %, so it restarts by itself when it
//!   is plugged back in. Once it turns again for `fan_fault_ms`, E12 clears
//!   and the curves drive the duty again. No "Re-enable fan" action, nothing
//!   kept in `core_state`.
//! - Below `fan_min_pct` (fans off: curve off, E-STOP, OFFLINE off) nothing
//!   is checked and a stopped fan is forgotten, as E12 → DISABLED in §5.
//!
//! "Turning" is any tach reading above 0 rpm: the CONFIG carries no
//! calibrated expected RPMs for the Expo build, so the DD-54 "below
//! `fan_speed_min_pct` × expected" check cannot run; a stopped or unplugged
//! fan reads `0xFFFF` = 0 rpm.

use crate::fan::{FANS, FanDemand, FanSpeeds, Reason};
use protocol::config::Config;
use protocol::messages::FaultCode;
use std::time::{Duration, Instant};

/// E12 `FAN_FAULT`.
pub const E12: FaultCode = match FaultCode::new(12) {
    Some(code) => code,
    None => unreachable!(),
};

/// How long a fan must read stopped (or turning again) when CONFIG gives no
/// `fan_fault_ms` (5 s, fan-control.md §5).
pub const DEFAULT_AFTER: Duration = Duration::from_secs(5);
/// The duty from which a fan must turn when there is no CONFIG
/// (`fan_min_pct` of the reference CONFIG).
pub const DEFAULT_MIN_PCT: u8 = 30;

/// One fan's result of one `fan_controller` run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reading {
    /// The duty was written and the tach read: rpm (0 = stopped).
    Rpm(u16),
    /// The controller did not answer (write or tach read failed).
    Failed,
}

/// What `fan_controller` knows about the fans after a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FanStatus {
    /// Measured speed per fan; `None` = not known.
    pub rpm: FanSpeeds,
    /// Per fan: stopped while it should turn (E12).
    pub stopped: [bool; FANS],
}

impl FanStatus {
    /// E12 is active: a fan is stopped.
    #[must_use]
    pub fn e12(&self) -> bool {
        self.stopped.contains(&true)
    }

    /// The E12 detail naming the stopped fans, for example
    /// `fan 2: 0 rpm` or `fan 1: controller not answering`; `None` without
    /// E12.
    #[must_use]
    pub fn detail(&self) -> Option<String> {
        let parts: Vec<String> = (0..FANS)
            .filter(|&i| self.stopped[i])
            .map(|i| match self.rpm[i] {
                Some(rpm) => format!("fan {}: {rpm} rpm", i + 1),
                None => format!("fan {}: controller not answering", i + 1),
            })
            .collect();
        (!parts.is_empty()).then(|| parts.join("; "))
    }
}

/// The rule (DD-85 order): a stopped fan overrides the curves with 100 %
/// for both fans; the rules before the curves are left alone.
#[must_use]
pub fn apply(demand: FanDemand, stopped: [bool; FANS]) -> FanDemand {
    if matches!(demand.reason, Reason::Curve(_)) && stopped.contains(&true) {
        FanDemand {
            duty_pct: 100,
            reason: Reason::FanStopped(stopped),
        }
    } else {
        demand
    }
}

/// `fan_min_pct` and `fan_fault_ms` from `config`, or the defaults without
/// one (or with `fan_fault_ms` 0 or undecided, 65535).
#[must_use]
pub fn limits(config: Option<&Config>) -> (u8, Duration) {
    match config {
        Some(c) => {
            let after = match c.fan_fault_ms {
                0 | u16::MAX => DEFAULT_AFTER,
                ms => Duration::from_millis(u64::from(ms)),
            };
            (c.fan_min_pct, after)
        }
        None => (DEFAULT_MIN_PCT, DEFAULT_AFTER),
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Check {
    stopped: bool,
    /// Since when the fan reads the opposite of `stopped`.
    since: Option<Instant>,
}

/// The stop check for every fan.
#[derive(Debug, Clone, Default)]
pub struct StopCheck {
    fans: [Check; FANS],
}

impl StopCheck {
    /// A check with every fan turning.
    #[must_use]
    pub fn new() -> StopCheck {
        StopCheck::default()
    }

    /// Per fan: stopped now.
    #[must_use]
    pub fn stopped(&self) -> [bool; FANS] {
        self.fans.map(|c| c.stopped)
    }

    /// One run at `now`: `duty_pct` was commanded, `min_pct` and `after`
    /// come from [`limits`], `readings[i]` is fan i's result (`None` = that
    /// fan has no controller, so it is not checked). Returns
    /// [`StopCheck::stopped`].
    pub fn update(
        &mut self,
        now: Instant,
        duty_pct: u8,
        min_pct: u8,
        after: Duration,
        readings: [Option<Reading>; FANS],
    ) -> [bool; FANS] {
        let should_turn = duty_pct >= min_pct.max(1);
        for (check, reading) in self.fans.iter_mut().zip(readings) {
            let Some(reading) = reading.filter(|_| should_turn) else {
                *check = Check::default();
                continue;
            };
            let turning = matches!(reading, Reading::Rpm(rpm) if rpm > 0);
            if turning == check.stopped {
                // Reads the opposite of its state: long enough flips it.
                let since = *check.since.get_or_insert(now);
                if now.saturating_duration_since(since) >= after {
                    *check = Check {
                        stopped: !check.stopped,
                        since: None,
                    };
                }
            } else {
                check.since = None;
            }
        }
        self.stopped()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::config::Table;

    const AFTER: Duration = Duration::from_secs(5);

    fn at(t0: Instant, s: u64) -> Instant {
        t0 + Duration::from_secs(s)
    }

    /// Runs one reading per second for fan 1 and fan 2 from `from` to `to` s.
    fn run(
        c: &mut StopCheck,
        t0: Instant,
        from: u64,
        to: u64,
        duty: u8,
        r: [Option<Reading>; FANS],
    ) -> [bool; FANS] {
        let mut out = c.stopped();
        for s in from..=to {
            out = c.update(at(t0, s), duty, 30, AFTER, r);
        }
        out
    }

    const OK: Option<Reading> = Some(Reading::Rpm(1500));
    const ZERO: Option<Reading> = Some(Reading::Rpm(0));
    const FAILED: Option<Reading> = Some(Reading::Failed);

    #[test]
    fn a_fan_at_0_rpm_for_5_s_is_stopped_and_recovers_after_5_s_turning() {
        let t0 = Instant::now();
        let mut c = StopCheck::new();
        assert_eq!(run(&mut c, t0, 0, 10, 50, [OK, OK]), [false, false]);
        // Fan 2 unplugged at 11 s: not yet at 15 s (4 s), stopped at 16 s.
        assert_eq!(run(&mut c, t0, 11, 15, 50, [OK, ZERO]), [false, false]);
        assert_eq!(run(&mut c, t0, 16, 16, 50, [OK, ZERO]), [false, true]);
        assert_eq!(run(&mut c, t0, 17, 30, 100, [OK, ZERO]), [false, true]);
        // Plugged back in at 31 s: still stopped at 35 s, recovered at 36 s.
        assert_eq!(run(&mut c, t0, 31, 35, 100, [OK, OK]), [false, true]);
        assert_eq!(run(&mut c, t0, 36, 36, 100, [OK, OK]), [false, false]);
    }

    #[test]
    fn a_short_dip_or_spin_up_is_not_a_stop() {
        let t0 = Instant::now();
        let mut c = StopCheck::new();
        // Spin-up from off: 0 rpm for 4 s, then turning.
        assert_eq!(run(&mut c, t0, 0, 3, 40, [ZERO, ZERO]), [false, false]);
        assert_eq!(run(&mut c, t0, 4, 20, 40, [OK, OK]), [false, false]);
        // A 0 rpm reading in between restarts the 5 s.
        assert_eq!(run(&mut c, t0, 21, 24, 40, [ZERO, OK]), [false, false]);
        assert_eq!(run(&mut c, t0, 25, 25, 40, [OK, OK]), [false, false]);
        assert_eq!(run(&mut c, t0, 26, 29, 40, [ZERO, OK]), [false, false]);
    }

    #[test]
    fn a_controller_that_does_not_answer_is_a_stopped_fan() {
        let t0 = Instant::now();
        let mut c = StopCheck::new();
        assert_eq!(run(&mut c, t0, 0, 5, 50, [FAILED, OK]), [true, false]);
    }

    #[test]
    fn below_fan_min_pct_nothing_is_checked_and_a_stop_is_forgotten() {
        let t0 = Instant::now();
        let mut c = StopCheck::new();
        // Fans off by the curve: 0 rpm is expected.
        assert_eq!(run(&mut c, t0, 0, 20, 0, [ZERO, ZERO]), [false, false]);
        assert_eq!(run(&mut c, t0, 21, 30, 29, [ZERO, ZERO]), [false, false]);
        // Stopped, then E-STOP (0 %): E12 goes (fan-control.md §5).
        assert_eq!(run(&mut c, t0, 31, 40, 50, [ZERO, OK]), [true, false]);
        assert_eq!(run(&mut c, t0, 41, 41, 0, [ZERO, OK]), [false, false]);
    }

    #[test]
    fn a_fan_without_a_controller_is_not_checked() {
        let t0 = Instant::now();
        let mut c = StopCheck::new();
        assert_eq!(run(&mut c, t0, 0, 20, 50, [OK, None]), [false, false]);
        assert_eq!(run(&mut c, t0, 21, 30, 50, [ZERO, None]), [true, false]);
    }

    #[test]
    fn both_fans_stopped_are_both_named() {
        let t0 = Instant::now();
        let mut c = StopCheck::new();
        assert_eq!(run(&mut c, t0, 0, 5, 50, [ZERO, FAILED]), [true, true]);
        let status = FanStatus {
            rpm: [Some(0), None],
            stopped: c.stopped(),
        };
        assert!(status.e12());
        assert_eq!(
            status.detail().as_deref(),
            Some("fan 1: 0 rpm; fan 2: controller not answering")
        );
        assert_eq!(FanStatus::default().detail(), None);
    }

    #[test]
    fn a_stopped_fan_overrides_only_the_curves() {
        let curve = FanDemand {
            duty_pct: 34,
            reason: Reason::Curve(Table::Battery),
        };
        assert_eq!(apply(curve, [false, false]), curve);
        assert_eq!(
            apply(curve, [false, true]),
            FanDemand {
                duty_pct: 100,
                reason: Reason::FanStopped([false, true])
            }
        );
        // The rules before the curves still win (DD-85 order).
        for (duty_pct, reason) in [
            (0, Reason::EStop),
            (100, Reason::NoConfig),
            (0, Reason::OfflineOff),
            (100, Reason::E05),
            (100, Reason::E17),
        ] {
            let d = FanDemand { duty_pct, reason };
            assert_eq!(apply(d, [true, true]), d);
        }
        assert_eq!(
            Reason::FanStopped([false, true]).to_string(),
            "fan 2 stopped"
        );
        assert_eq!(
            Reason::FanStopped([true, false]).to_string(),
            "fan 1 stopped"
        );
        assert_eq!(
            Reason::FanStopped([true, true]).to_string(),
            "both fans stopped"
        );
    }

    #[test]
    fn limits_come_from_config_or_the_defaults() {
        assert_eq!(limits(None), (30, Duration::from_secs(5)));
        let mut c = protocol::reference::config();
        c.fan_min_pct = 25;
        c.fan_fault_ms = 3000;
        assert_eq!(limits(Some(&c)), (25, Duration::from_secs(3)));
        c.fan_fault_ms = u16::MAX;
        assert_eq!(limits(Some(&c)), (25, Duration::from_secs(5)));
    }
}
