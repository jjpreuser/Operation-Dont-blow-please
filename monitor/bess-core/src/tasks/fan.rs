//! The `fan_controller` task (docs/design/architecture.md §2,
//! fan-control.md §3–4; DD-16, DD-26, DD-42, DD-51, DD-91).
//!
//! It runs the [`FanController`] rules on every MCU frame, on every link
//! change and on its 1 s timer (so the OFFLINE hold-then-off rule runs on
//! without frames), with the CONFIG and link state from the link watch and
//! the latest frame from the fault-frame broadcast. It publishes the duty
//! on a `watch` (for the live state and the stored samples), writes it to
//! the fan output when there is one, and publishes the time it last ran,
//! which `uart_tx` checks before every HEARTBEAT (DD-26).
//!
//! Expo 3 build (DD-109): the outputs are up to [`FANS`] EMC2101s, one per
//! fan ([`crate::emc2101`], DD-86), each written with the same duty on
//! every run (D4, DD-51). A failed write to either does not feed the
//! liveness time, so the HEARTBEAT stops as DD-51 asks; the next run tries
//! again. Logged on stderr, per fan, when a write starts failing, when a
//! chip is (re)initialised and when it works again. After every write that
//! worked that fan's speed is read from its chip's tach. A failed read is
//! logged once, like a failed write.
//!
//! The speeds and the Expo dead-fan rule ([`crate::deadfan`]) go out on
//! their own `watch` ([`FanStatus`]): the speeds (`None` = not known: no
//! output, a failed write or a failed read) for the live state and
//! `fan1_rpm` / `fan2_rpm` in the samples (DD-58), the stopped fans for
//! E12 on the screen and in the event log. A stopped fan makes the next
//! run's duty 100 % for both fans; it is logged when it stops and when it
//! turns again.
//!
//! Not in the Expo build: the DD-54 E12 against calibrated RPMs, the
//! switched-off dead fan and "Re-enable fan" of DD-85, the 100 % write on
//! exit (DD-59).

use super::hub::{McuFrame, TICK, now};
use crate::deadfan::{self, FanStatus, Reading, StopCheck};
use crate::emc2101::{self, Bus, Emc2101, Written};
use crate::fan::{FanController, FanDemand, FanInputs};
use crate::link::LinkView;
use protocol::messages::Telemetry;
use std::time::Instant;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, watch};

pub use crate::fan::{FANS, FanSpeeds};

/// Where the duty goes: the fan controller chip.
pub trait FanOutput: Send + std::fmt::Debug {
    /// Writes `duty_pct` (0–100 %).
    ///
    /// # Errors
    ///
    /// The chip is not driven (bus, chip or read-back error).
    fn write(&mut self, duty_pct: u8) -> Result<Written, emc2101::Error>;

    /// Reads the fan speed from the tach, rpm (0 = stopped).
    ///
    /// # Errors
    ///
    /// The chip cannot be read.
    fn read_rpm(&mut self) -> Result<u16, emc2101::Error>;
}

impl<B: Bus + Send + std::fmt::Debug> FanOutput for Emc2101<B> {
    fn write(&mut self, duty_pct: u8) -> Result<Written, emc2101::Error> {
        self.set_duty(duty_pct)
    }

    fn read_rpm(&mut self) -> Result<u16, emc2101::Error> {
        Emc2101::read_rpm(self)
    }
}

/// The `fan_controller` task's logic around [`FanController`].
#[derive(Debug, Clone, Default)]
pub struct FanTask {
    ctl: FanController,
    /// The latest valid frame, kept as the live state keeps it: only while
    /// the link uses the fault bitmap (DD-69).
    frame: Option<Telemetry>,
    /// Per fan: the output failed on the last write (so a failure is
    /// logged once).
    failing: [bool; FANS],
    /// Per fan: the last tach read failed (logged once, as `failing`).
    rpm_failing: [bool; FANS],
    /// The Expo dead-fan rule (DD-109).
    stop: StopCheck,
}

impl FanTask {
    /// A task that has not evaluated yet.
    #[must_use]
    pub fn new() -> FanTask {
        FanTask::default()
    }

    /// One MCU frame from the broadcast.
    pub fn on_frame(&mut self, frame: &McuFrame) {
        if let (true, Some(t)) = (frame.link.shows_faults(), frame.telemetry()) {
            self.frame = Some(*t);
        }
    }

    /// The duty now.
    pub fn evaluate(&mut self, now: Instant, link: &LinkView) -> FanDemand {
        let demand = self.ctl.evaluate(
            now,
            FanInputs {
                link: link.state,
                config: link.config(),
                frame: self.frame.as_ref(),
            },
        );
        deadfan::apply(demand, self.stop.stopped())
    }

    /// After a run that commanded `duty_pct`: runs the stop check on each
    /// fan's `readings` (`None` = no controller for it) and gives the status
    /// to publish and the lines to log (a fan stopped, a fan turns again).
    pub fn after_run(
        &mut self,
        now: Instant,
        duty_pct: u8,
        link: &LinkView,
        readings: [Option<Reading>; FANS],
    ) -> (FanStatus, Vec<String>) {
        let before = self.stop.stopped();
        let (min_pct, after) = deadfan::limits(link.config());
        let stopped = self.stop.update(now, duty_pct, min_pct, after, readings);
        let rpm = readings.map(|r| match r {
            Some(Reading::Rpm(rpm)) => Some(rpm),
            Some(Reading::Failed) | None => None,
        });
        let status = FanStatus { rpm, stopped };
        let mut lines = Vec::new();
        for fan in 0..FANS {
            let n = fan + 1;
            match (before[fan], stopped[fan]) {
                (false, true) => lines.push(format!(
                    "fan_controller: E12 fan {n} stopped ({}), both fans at 100 %",
                    status.detail().unwrap_or_default()
                )),
                (true, false) => {
                    lines.push(format!("fan_controller: fan {n} turns again, E12 cleared"));
                }
                _ => {}
            }
        }
        (status, lines)
    }

    /// Takes the result of one output write to `fan` (0 = fan 1): whether
    /// the duty reached that fan (the liveness time may only be fed when it
    /// reached every fan, DD-51), and the line to log, if any.
    ///
    /// # Panics
    ///
    /// `fan` is not below [`FANS`].
    pub fn on_write(
        &mut self,
        fan: usize,
        result: &Result<Written, emc2101::Error>,
    ) -> (bool, Option<String>) {
        let was_failing = std::mem::replace(&mut self.failing[fan], result.is_err());
        let n = fan + 1;
        let line = match result {
            Err(e) if !was_failing => Some(format!("fan_controller: fan {n} output failed: {e}")),
            Ok(Written::Reinitialised) => {
                Some(format!("fan_controller: fan {n} EMC2101 initialised"))
            }
            Ok(Written::Written) if was_failing => {
                Some(format!("fan_controller: fan {n} output works again"))
            }
            Err(_) | Ok(Written::Written) => None,
        };
        (result.is_ok(), line)
    }

    /// Takes the result of one tach read of `fan` (0 = fan 1): the speed to
    /// publish (`None` when the read failed) and the line to log, if any.
    ///
    /// # Panics
    ///
    /// `fan` is not below [`FANS`].
    pub fn on_rpm(
        &mut self,
        fan: usize,
        result: &Result<u16, emc2101::Error>,
    ) -> (Option<u16>, Option<String>) {
        let was_failing = std::mem::replace(&mut self.rpm_failing[fan], result.is_err());
        let n = fan + 1;
        let line = match result {
            Err(e) if !was_failing => {
                Some(format!("fan_controller: fan {n} speed read failed: {e}"))
            }
            Ok(_) if was_failing => Some(format!("fan_controller: fan {n} speed read works again")),
            Err(_) | Ok(_) => None,
        };
        (result.as_ref().ok().copied(), line)
    }
}

/// The channels of the `fan_controller` task.
#[derive(Debug)]
pub struct FanIo {
    /// The MCU frames.
    pub frames: broadcast::Receiver<McuFrame>,
    /// The link, for the installed CONFIG.
    pub link: watch::Receiver<LinkView>,
    /// The duty and the rule that set it, for the other tasks.
    pub demand: watch::Sender<Option<FanDemand>>,
    /// When the task last evaluated the rules and the duty reached the fan
    /// (the DD-26 gate).
    pub alive: watch::Sender<Instant>,
    /// The measured fan speeds and the stopped fans.
    pub rpm: watch::Sender<FanStatus>,
    /// The fan controller chips, fan 1 first; empty = no fan output
    /// (preview, tests). Only the first [`FANS`] are driven.
    pub outputs: Vec<Box<dyn FanOutput>>,
}

/// Runs the task until `link_supervisor` stops.
pub async fn run(mut task: FanTask, mut io: FanIo) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            frame = io.frames.recv() => match frame {
                Ok(frame) => task.on_frame(&frame),
                Err(RecvError::Lagged(n)) => eprintln!("fan_controller: {n} frames missed"),
                Err(RecvError::Closed) => break,
            },
            changed = io.link.changed() => if changed.is_err() { break },
            _ = tick.tick() => {}
        }
        let link = io.link.borrow_and_update().clone();
        let now = now();
        let demand = task.evaluate(now, &link);
        io.demand.send_if_modified(|d| {
            let changed = *d != Some(demand);
            *d = Some(demand);
            changed
        });
        let mut reached = true;
        let mut readings: [Option<Reading>; FANS] = [None; FANS];
        for (fan, output) in io.outputs.iter_mut().take(FANS).enumerate() {
            // A few bytes at 100 kHz per chip: well under a millisecond.
            let (ok, message) = task.on_write(fan, &output.write(demand.duty_pct));
            if let Some(message) = message {
                eprintln!("{message}");
            }
            reached &= ok;
            readings[fan] = Some(Reading::Failed);
            if ok {
                let (speed, message) = task.on_rpm(fan, &output.read_rpm());
                if let Some(message) = message {
                    eprintln!("{message}");
                }
                if let Some(speed) = speed {
                    readings[fan] = Some(Reading::Rpm(speed));
                }
            }
        }
        let (status, lines) = task.after_run(now, demand.duty_pct, &link, readings);
        for line in lines {
            eprintln!("{line}");
        }
        io.rpm.send_if_modified(|s| {
            let changed = *s != status;
            *s = status;
            changed
        });
        if reached {
            io.alive.send_replace(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    fn bus_error() -> Result<Written, emc2101::Error> {
        Err(emc2101::Error::Bus(io::Error::other("no ACK")))
    }

    fn read_error() -> Result<u16, emc2101::Error> {
        Err(emc2101::Error::Bus(io::Error::other("no ACK")))
    }

    #[test]
    fn a_failure_is_logged_once_and_blocks_the_liveness() {
        let mut task = FanTask::new();
        assert_eq!(
            task.on_write(0, &Ok(Written::Reinitialised)),
            (
                true,
                Some("fan_controller: fan 1 EMC2101 initialised".to_owned())
            )
        );
        assert_eq!(task.on_write(0, &Ok(Written::Written)), (true, None));
        assert_eq!(
            task.on_write(0, &bus_error()),
            (
                false,
                Some("fan_controller: fan 1 output failed: I2C: no ACK".to_owned())
            )
        );
        assert_eq!(task.on_write(0, &bus_error()), (false, None));
    }

    #[test]
    fn recovery_is_logged() {
        let mut task = FanTask::new();
        let _ = task.on_write(0, &bus_error());
        assert_eq!(
            task.on_write(0, &Ok(Written::Written)),
            (
                true,
                Some("fan_controller: fan 1 output works again".to_owned())
            )
        );
        let _ = task.on_write(0, &bus_error());
        assert_eq!(
            task.on_write(0, &Ok(Written::Reinitialised)),
            (
                true,
                Some("fan_controller: fan 1 EMC2101 initialised".to_owned())
            )
        );
        assert_eq!(task.on_write(0, &Ok(Written::Written)), (true, None));
    }

    #[test]
    fn each_fan_is_logged_on_its_own() {
        let mut task = FanTask::new();
        let _ = task.on_write(0, &Ok(Written::Reinitialised));
        let _ = task.on_write(1, &Ok(Written::Reinitialised));
        // Fan 2 fails: logged once, under its own number; fan 1 stays quiet.
        assert_eq!(
            task.on_write(1, &bus_error()),
            (
                false,
                Some("fan_controller: fan 2 output failed: I2C: no ACK".to_owned())
            )
        );
        assert_eq!(task.on_write(0, &Ok(Written::Written)), (true, None));
        assert_eq!(task.on_write(1, &bus_error()), (false, None));
        assert_eq!(
            task.on_write(1, &Ok(Written::Written)),
            (
                true,
                Some("fan_controller: fan 2 output works again".to_owned())
            )
        );
        // A failing fan 2 tach does not hide the speed of fan 1.
        assert_eq!(
            task.on_rpm(1, &read_error()),
            (
                None,
                Some("fan_controller: fan 2 speed read failed: I2C: no ACK".to_owned())
            )
        );
        assert_eq!(task.on_rpm(0, &Ok(1500)), (Some(1500), None));
    }

    #[test]
    fn a_speed_read_failure_is_logged_once_and_gives_no_speed() {
        let mut task = FanTask::new();
        assert_eq!(task.on_rpm(0, &Ok(1500)), (Some(1500), None));
        assert_eq!(task.on_rpm(0, &Ok(0)), (Some(0), None));
        assert_eq!(
            task.on_rpm(0, &read_error()),
            (
                None,
                Some("fan_controller: fan 1 speed read failed: I2C: no ACK".to_owned())
            )
        );
        assert_eq!(task.on_rpm(0, &read_error()), (None, None));
        assert_eq!(
            task.on_rpm(0, &Ok(1490)),
            (
                Some(1490),
                Some("fan_controller: fan 1 speed read works again".to_owned())
            )
        );
        assert_eq!(task.on_rpm(0, &Ok(1490)), (Some(1490), None));
    }
}
