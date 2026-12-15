//! The `link_supervisor` task (docs/design/architecture.md §2,
//! lifecycle.md §2–3; DD-26, DD-27, DD-70, DD-80, DD-90).
//!
//! It runs the [`LinkSupervisor`] on every frame from `uart_rx` and on its
//! timers, and then publishes, in this order:
//! 1. the link as a [`LinkView`] on its `watch` ("mcu config"), if it
//!    changed;
//! 2. `CONFIG_REQUEST`, `CONFIG_ACK` and HEARTBEAT to `uart_tx`;
//! 3. the link events and CONFIG rows to `db_writer` (with a valid clock,
//!    DD-11);
//! 4. for a TELEMETRY while ONLINE, the 1 s sample: into the ring buffer,
//!    then on the sample stream;
//! 5. the frame on the fault-frame broadcast, stamped with the link after
//!    it.
//!
//! So a task that gets a frame finds the link watch and the ring buffer at
//! least as new as that frame.

use super::hub::{Clock, FrameKind, McuFrame, RxFrame, Sampled, SharedRing, now, send_db};
use crate::db::{NewEvent, SystemType};
use crate::deadfan::FanStatus;
use crate::fan::{FanDemand, FanSpeeds};
use crate::link::{LinkEvent, LinkState, LinkSupervisor, LinkView, Output};
use crate::sample::Sample;
use crate::signals::Signals;
use crate::writer::DbCommand;
use jiff::Timestamp;
use protocol::config::{Config, FirmwareVersion};
use protocol::messages::{AckStatus, Message, Telemetry};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch};

/// What one step of the link task produced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LinkStep {
    /// For `uart_tx`, in order.
    pub to_mcu: Vec<Message>,
    /// For `db_writer`, in order.
    pub db: Vec<DbCommand>,
    /// The 1 s sample of this frame, if any.
    pub sample: Option<Sampled>,
    /// The frame for the fault-frame broadcast.
    pub frame: Option<McuFrame>,
}

/// The `link_supervisor` task's logic around [`LinkSupervisor`].
#[derive(Debug, Clone)]
pub struct LinkTask {
    sup: LinkSupervisor,
}

impl LinkTask {
    /// At core start; `last_firmware` from the newest accepted CONFIG in the
    /// database, so a firmware update made while the Pi was off is logged
    /// (DD-90).
    #[must_use]
    pub fn new(now: Instant, last_firmware: Option<FirmwareVersion>) -> LinkTask {
        LinkTask {
            sup: LinkSupervisor::new(now).with_last_firmware(last_firmware),
        }
    }

    /// Expo 3 only (DD-109): see [`LinkSupervisor::with_fallback_config`].
    #[must_use]
    pub fn with_fallback_config(mut self, config: Config, after: Duration) -> LinkTask {
        self.sup = self.sup.with_fallback_config(config, after);
        self
    }

    /// The link supervisor inside.
    #[must_use]
    pub fn supervisor(&self) -> &LinkSupervisor {
        &self.sup
    }

    /// The link as the other tasks see it.
    #[must_use]
    pub fn view(&self) -> LinkView {
        self.sup.view()
    }

    /// When the link timeout runs out next.
    #[must_use]
    pub fn next_deadline(&self) -> Instant {
        self.sup.next_deadline()
    }

    /// One frame from `uart_rx`. `fan` is the duty now and `rpm` the
    /// measured fan speed, both stored with the sample (S10.3, DD-58).
    pub fn on_frame(
        &mut self,
        rx: &RxFrame,
        fan: Option<FanDemand>,
        status: FanStatus,
    ) -> LinkStep {
        let mut step = LinkStep::default();
        if let Some(message) = &rx.message {
            let outputs = self.sup.on_message(rx.at, message);
            self.outputs(rx.utc, outputs, &mut step);
        }
        let kind = match &rx.message {
            Some(Message::Telemetry(t)) => FrameKind::Telemetry {
                telemetry: *t,
                signals: self.signals(t, fan, status.rpm),
            },
            Some(Message::FaultUpdate(t)) => FrameKind::FaultUpdate {
                telemetry: *t,
                signals: self.signals(t, fan, status.rpm),
            },
            _ => FrameKind::Other,
        };
        let frame = McuFrame {
            at: rx.at,
            utc: rx.utc,
            sequence: rx.sequence,
            link: self.sup.view(),
            kind,
        };
        step.sample = frame
            .sample()
            .zip(self.period())
            .map(|(entry, period)| Sampled { entry, period });
        step.frame = Some(frame);
        step
    }

    /// The timers: link timeout, `CONFIG_REQUEST`, HEARTBEAT, the DD-80 rate
    /// limit.
    pub fn poll(&mut self, now: Instant, utc: Option<Timestamp>) -> LinkStep {
        let mut step = LinkStep::default();
        let outputs = self.sup.poll(now);
        self.outputs(utc, outputs, &mut step);
        step
    }

    /// Measurements only with the installed CONFIG, only ONLINE (S2.4,
    /// DD-69).
    fn signals(&self, t: &Telemetry, fan: Option<FanDemand>, rpm: FanSpeeds) -> Option<Signals> {
        let config = self.sup.config().filter(|_| self.sup.shows_values())?;
        Some(Signals {
            sample: Sample::from_telemetry(t, config.ntc_present_mask),
            fan_duty_pct: fan.map(|f| f64::from(f.duty_pct)),
            fan1_rpm: rpm[0].map(f64::from),
            fan2_rpm: rpm[1].map(f64::from),
        })
    }

    fn period(&self) -> Option<Duration> {
        self.sup
            .config()
            .map(|c| Duration::from_millis(u64::from(c.telemetry_ms)))
    }

    fn outputs(&self, utc: Option<Timestamp>, outputs: Vec<Output>, step: &mut LinkStep) {
        for output in outputs {
            match output {
                Output::Send(message) => step.to_mcu.push(message),
                // Events need a valid clock (DD-11); the DD-31 queue is still
                // to do.
                Output::Event(event) => {
                    if let Some(utc) = utc {
                        step.db.extend(self.link_event(utc, event));
                    }
                }
            }
        }
    }

    fn link_event(&self, utc: Timestamp, event: LinkEvent) -> Vec<DbCommand> {
        let identity = self.sup.identity();
        let firmware = self.sup.config().map(|c| c.firmware);
        let system = |ty, detail: String| {
            DbCommand::Event(NewEvent {
                firmware,
                identity,
                ..NewEvent::system(utc, ty, Some(detail))
            })
        };
        match event {
            LinkEvent::StateChange { from, to } => {
                vec![system(
                    SystemType::StateChange,
                    format!("link {from} -> {to}"),
                )]
            }
            LinkEvent::Repeated { from, to, count } => vec![system(
                SystemType::StateChange,
                format!("link {from} -> {to} repeated {count} times within 10 s"),
            )],
            LinkEvent::McuRestart { previous, current } => vec![system(
                SystemType::McuRestart,
                format!("boot {} -> {}", previous.boot_counter, current.boot_counter),
            )],
            LinkEvent::ConfigChange { previous, current } => vec![system(
                SystemType::ConfigChange,
                format!(
                    "revision {} -> {}",
                    previous.config_revision, current.config_revision
                ),
            )],
            LinkEvent::ConfigAccepted(config) => {
                let event = DbCommand::Event(NewEvent {
                    firmware: Some(config.firmware),
                    identity: Some(config.identity()),
                    ..NewEvent::system(
                        utc,
                        SystemType::ConfigAccepted,
                        Some(format!(
                            "boot {} revision {}, firmware {}",
                            config.boot_counter, config.config_revision, config.firmware
                        )),
                    )
                });
                vec![
                    DbCommand::McuConfig {
                        received: utc,
                        config,
                        status: AckStatus::Accepted,
                    },
                    event,
                ]
            }
            LinkEvent::ConfigFallback(config) => vec![DbCommand::Event(NewEvent {
                identity: Some(config.identity()),
                ..NewEvent::system(
                    utc,
                    SystemType::ConfigAccepted,
                    Some(format!(
                        "FALLBACK: no CONFIG from the MCU; built-in V3 example for boot {} \
                         revision {} (Expo 3, DD-109)",
                        config.boot_counter, config.config_revision
                    )),
                )
            })],
            LinkEvent::ConfigRejected { config, rejection } => {
                let event = DbCommand::Event(NewEvent {
                    firmware: Some(config.firmware),
                    identity: Some(config.identity()),
                    ..NewEvent::system(utc, SystemType::ConfigRejected, Some(rejection.to_string()))
                });
                vec![
                    DbCommand::McuConfig {
                        received: utc,
                        config,
                        status: rejection.status(),
                    },
                    event,
                ]
            }
            LinkEvent::FirmwareChange { previous, current } => vec![system(
                SystemType::FwChange,
                format!("{previous} -> {current}"),
            )],
        }
    }
}

/// The channels of the `link_supervisor` task.
#[derive(Debug)]
pub struct LinkIo {
    /// Frames from `uart_rx`; closed when `uart_rx` stops.
    pub from_rx: mpsc::Receiver<RxFrame>,
    /// Messages for `uart_tx`.
    pub to_tx: mpsc::Sender<Message>,
    /// The link view for the other tasks.
    pub view: watch::Sender<LinkView>,
    /// Every MCU frame, for the other tasks.
    pub frames: broadcast::Sender<McuFrame>,
    /// The 1 s samples.
    pub samples: broadcast::Sender<Sampled>,
    /// The ring buffer it fills.
    pub ring: SharedRing,
    /// The fan duty from `fan_controller`.
    pub fan: watch::Receiver<Option<FanDemand>>,
    /// The measured fan speeds from `fan_controller`.
    pub rpm: watch::Receiver<FanStatus>,
    /// To `db_writer`.
    pub db: std::sync::mpsc::Sender<DbCommand>,
}

/// Runs the task until `uart_rx` stops; returns the last link state.
/// Returning drops the link watch, both broadcasts and the queue to
/// `uart_tx`, which ends the tasks that read them.
pub async fn run(mut task: LinkTask, mut io: LinkIo, clock: Clock) -> LinkState {
    loop {
        let deadline = tokio::time::Instant::from_std(task.next_deadline());
        let step = tokio::select! {
            rx = io.from_rx.recv() => {
                let Some(rx) = rx else { break };
                let (fan, rpm) = (*io.fan.borrow(), *io.rpm.borrow());
                task.on_frame(&rx, fan, rpm)
            }
            () = tokio::time::sleep_until(deadline) => task.poll(now(), clock()),
        };
        publish(&task, step, &io).await;
    }
    task.view().state
}

async fn publish(task: &LinkTask, step: LinkStep, io: &LinkIo) {
    let view = task.view();
    io.view.send_if_modified(|v| {
        let changed = *v != view;
        if changed {
            *v = view;
        }
        changed
    });
    for message in step.to_mcu {
        // `uart_tx` only stops after this task.
        let _ = io.to_tx.send(message).await;
    }
    for command in step.db {
        send_db(&io.db, command);
    }
    if let Some(sample) = step.sample {
        io.ring.lock().push(sample.entry);
        // No receiver is not an error: at shutdown the readers go first.
        let _ = io.samples.send(sample);
    }
    if let Some(frame) = step.frame {
        let _ = io.frames.send(frame);
    }
}

#[cfg(test)]
mod tests {
    use super::{LinkTask, RxFrame};
    use crate::db::SystemType;
    use crate::link::{LinkState, expo_fallback_config};
    use crate::writer::DbCommand;
    use jiff::Timestamp;
    use protocol::messages::{Message, TELEMETRY_LEN, Telemetry};
    use std::time::{Duration, Instant};

    fn telemetry(at: Instant, utc: Timestamp) -> RxFrame {
        let mut t = Telemetry::from_bytes(&[0; TELEMETRY_LEN]);
        t.boot_counter = 1;
        t.config_revision = 2;
        RxFrame {
            at,
            utc: Some(utc),
            sequence: 0,
            message: Some(Message::Telemetry(t)),
        }
    }

    /// Expo 3 (DD-109): the fallback is logged as `CONFIG_ACCEPTED` with a
    /// FALLBACK detail and is not stored in `mcu_config`, since the MCU
    /// never sent it.
    #[test]
    fn fallback_logs_one_marked_event_and_no_mcu_config_row() {
        let t0 = Instant::now();
        let utc = Timestamp::from_second(1_800_000_000).unwrap();
        let mut task = LinkTask::new(t0, None)
            .with_fallback_config(expo_fallback_config(), Duration::from_secs(5));
        let mut db = Vec::new();
        for s in 0..=5 {
            let at = t0 + Duration::from_secs(s);
            db.extend(
                task.on_frame(
                    &telemetry(at, utc),
                    None,
                    crate::deadfan::FanStatus::default(),
                )
                .db,
            );
            db.extend(task.poll(at, Some(utc)).db);
        }
        assert_eq!(task.view().state, LinkState::Online);
        assert!(!db.iter().any(|c| matches!(c, DbCommand::McuConfig { .. })));
        let accepted: Vec<_> = db
            .iter()
            .filter_map(|c| match c {
                DbCommand::Event(e) if e.system_type == Some(SystemType::ConfigAccepted) => {
                    e.detail.as_deref()
                }
                _ => None,
            })
            .collect();
        assert_eq!(accepted.len(), 1);
        assert!(accepted[0].starts_with("FALLBACK"), "{}", accepted[0]);
        assert!(accepted[0].contains("boot 1 revision 2"), "{}", accepted[0]);
    }
}
