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
//! Expo 3 build (DD-109): the output is one EMC2101 driving one fan
//! ([`crate::emc2101`]), written on every run (DD-51). A failed write does
//! not feed the liveness time, so the HEARTBEAT stops as DD-51 asks; the
//! next run tries again. Logged on stderr when the write starts failing,
//! when the chip is (re)initialised and when it works again.
//!
//! Not in the Expo build: the RPM reading, E12 and the dead-fan rule
//! (DD-54, DD-84 to DD-86: one fan, no tach), the 100 % write on exit
//! (DD-59).

use super::hub::{McuFrame, TICK, now};
use crate::emc2101::{self, Bus, Emc2101, Written};
use crate::fan::{FanController, FanDemand, FanInputs};
use crate::link::LinkView;
use protocol::messages::Telemetry;
use std::time::Instant;
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, watch};

/// Where the duty goes: the fan controller chip.
pub trait FanOutput: Send + std::fmt::Debug {
    /// Writes `duty_pct` (0–100 %).
    ///
    /// # Errors
    ///
    /// The chip is not driven (bus, chip or read-back error).
    fn write(&mut self, duty_pct: u8) -> Result<Written, emc2101::Error>;
}

impl<B: Bus + Send + std::fmt::Debug> FanOutput for Emc2101<B> {
    fn write(&mut self, duty_pct: u8) -> Result<Written, emc2101::Error> {
        self.set_duty(duty_pct)
    }
}

/// The `fan_controller` task's logic around [`FanController`].
#[derive(Debug, Clone, Default)]
pub struct FanTask {
    ctl: FanController,
    /// The latest valid frame, kept as the live state keeps it: only while
    /// the link uses the fault bitmap (DD-69).
    frame: Option<Telemetry>,
    /// The output failed on the last write (so a failure is logged once).
    failing: bool,
}

impl FanTask {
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
        self.ctl.evaluate(
            now,
            FanInputs {
                link: link.state,
                config: link.config(),
                frame: self.frame.as_ref(),
            },
        )
    }

    /// Takes the result of one output write: whether the duty reached the
    /// fan (and so the liveness time may be fed, DD-51), and the line to log,
    /// if any.
    pub fn on_write(&mut self, result: &Result<Written, emc2101::Error>) -> (bool, Option<String>) {
        let was_failing = std::mem::replace(&mut self.failing, result.is_err());
        let line = match result {
            Err(e) if !was_failing => Some(format!("fan_controller: fan output failed: {e}")),
            Ok(Written::Reinitialised) => Some("fan_controller: EMC2101 initialised".to_owned()),
            Ok(Written::Written) if was_failing => {
                Some("fan_controller: fan output works again".to_owned())
            }
            Err(_) | Ok(Written::Written) => None,
        };
        (result.is_ok(), line)
    }
}

/// The channels of the `fan_controller` task.
#[derive(Debug)]
pub struct FanIo {
    pub frames: broadcast::Receiver<McuFrame>,
    pub link: watch::Receiver<LinkView>,
    pub demand: watch::Sender<Option<FanDemand>>,
    /// When the task last evaluated the rules and the duty reached the fan
    /// (the DD-26 gate).
    pub alive: watch::Sender<Instant>,
    /// The fan controller chip; `None` = no fan output (preview, tests).
    pub output: Option<Box<dyn FanOutput>>,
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
        let reached = match io.output.as_mut() {
            None => true,
            Some(output) => {
                // A few bytes at 100 kHz: well under a millisecond.
                let (ok, message) = task.on_write(&output.write(demand.duty_pct));
                if let Some(message) = message {
                    eprintln!("{message}");
                }
                ok
            }
        };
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

    #[test]
    fn a_failure_is_logged_once_and_blocks_the_liveness() {
        let mut task = FanTask::new();
        assert_eq!(
            task.on_write(&Ok(Written::Reinitialised)),
            (true, Some("fan_controller: EMC2101 initialised".to_owned()))
        );
        assert_eq!(task.on_write(&Ok(Written::Written)), (true, None));
        let (ok, line) = task.on_write(&bus_error());
        assert!(!ok);
        assert_eq!(
            line.as_deref(),
            Some("fan_controller: fan output failed: I2C: no ACK")
        );
        assert_eq!(task.on_write(&bus_error()), (false, None));
    }

    #[test]
    fn recovery_is_logged() {
        let mut task = FanTask::new();
        let _ = task.on_write(&bus_error());
        assert_eq!(
            task.on_write(&Ok(Written::Written)),
            (
                true,
                Some("fan_controller: fan output works again".to_owned())
            )
        );
        let _ = task.on_write(&bus_error());
        assert_eq!(
            task.on_write(&Ok(Written::Reinitialised)),
            (true, Some("fan_controller: EMC2101 initialised".to_owned()))
        );
        assert_eq!(task.on_write(&Ok(Written::Written)), (true, None));
    }
}
