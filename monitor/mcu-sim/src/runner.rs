//! Runs a [`Scenario`]: the scripted MCU on a byte port, the core it talks
//! to, and the checks. One thread, real time: between steps the runner
//! keeps the MCU going (TELEMETRY, answers to the Pi) every [`POLL`].
//!
//! The port and the core are traits, so the unit tests run the same loop
//! on a port in memory without a core; the L3 run uses the pty and the
//! `bess-core` process of [`crate::platform`].

use crate::checks;
use crate::mcu::ScriptedMcu;
use crate::script::{Check, CoreAction, Heard, Line, McuAction, Scenario, Setting, Step};
use protocol::messages::{AckStatus, Heartbeat, Message};
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How often the loop moves bytes and checks the TELEMETRY timer.
pub const POLL: Duration = Duration::from_millis(10);

/// How often an `expect` that reads the database or the log looks again.
const RECHECK: Duration = Duration::from_millis(100);

/// How long `core stop` waits for the core to exit after SIGTERM.
pub const STOP_TIMEOUT: Duration = Duration::from_secs(15);

/// The MCU end of the virtual serial port. Both calls return at once.
pub trait Port {
    /// Writes what fits; the rest is lost, as on a UART nobody reads.
    ///
    /// # Errors
    ///
    /// The port failed.
    fn send(&mut self, bytes: &[u8]) -> io::Result<()>;

    /// Appends whatever the Pi has sent since the last call.
    ///
    /// # Errors
    ///
    /// The port failed.
    fn receive(&mut self, into: &mut Vec<u8>) -> io::Result<()>;
}

/// The core under test.
pub trait Core {
    /// Starts it (a fresh process on the same database and port).
    ///
    /// # Errors
    ///
    /// It is running already, or cannot be started.
    fn start(&mut self) -> Result<(), String>;

    /// Sends SIGTERM (`kill = false`) or SIGKILL.
    ///
    /// # Errors
    ///
    /// It is not running, or the signal cannot be sent.
    fn signal(&mut self, kill: bool) -> Result<(), String>;

    /// `None` while it runs; `Some(true)` after a clean exit (status 0),
    /// `Some(false)` after any other end. `Some(true)` before the first
    /// start too.
    ///
    /// # Errors
    ///
    /// The process state cannot be read.
    fn exited(&mut self) -> Result<Option<bool>, String>;

    /// Its database file.
    fn db(&self) -> PathBuf;

    /// What it wrote to stderr and stdout so far.
    fn log(&self) -> String;
}

/// A step that failed, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub line: usize,
    pub text: String,
    pub reason: String,
}

/// Runs scenarios against one port and, if given, one core.
pub struct Runner<'c, 's, P: Port> {
    port: P,
    core: Option<&'c mut dyn Core>,
    pub mcu: ScriptedMcu,
    /// When the last action step began: `expect heard` and `expect
    /// heartbeat` look at what the Pi sent from then on.
    mark: Instant,
    /// Progress lines.
    say: &'s mut dyn FnMut(&str),
}

impl<'c, 's, P: Port> Runner<'c, 's, P> {
    pub fn new(port: P, core: Option<&'c mut dyn Core>, say: &'s mut dyn FnMut(&str)) -> Self {
        Runner {
            port,
            core,
            mcu: ScriptedMcu::new(),
            mark: Instant::now(),
            say,
        }
    }

    /// Runs every step, stops at the first that fails, then stops the
    /// core. A running core must stop cleanly at the end too, or the
    /// scenario fails on its last line.
    ///
    /// # Errors
    ///
    /// The failing step.
    pub fn run(&mut self, scenario: &Scenario) -> Result<(), Failure> {
        let result = scenario.steps.iter().try_for_each(|line| {
            (self.say)(&format!("{:>4}  {}", line.number, line.text));
            self.step(line).map_err(|reason| Failure {
                line: line.number,
                text: line.text.clone(),
                reason,
            })
        });
        let end = self.finish();
        match (result, end) {
            (Err(f), _) => Err(f),
            (Ok(()), Err(reason)) => Err(Failure {
                line: scenario.steps.last().map_or(0, |l| l.number),
                text: "(end of scenario: the core must stop cleanly)".into(),
                reason,
            }),
            (Ok(()), Ok(())) => Ok(()),
        }
    }

    /// Keeps the MCU going for `d` (no steps), for `serve`.
    ///
    /// # Errors
    ///
    /// The port failed.
    pub fn idle(&mut self, d: Duration) -> Result<(), String> {
        self.pump_for(d)
    }

    /// Stops a core that still runs: SIGTERM, then SIGKILL after
    /// [`STOP_TIMEOUT`]. `Err` if it did not exit cleanly.
    fn finish(&mut self) -> Result<(), String> {
        let Some(core) = self.core.as_deref_mut() else {
            return Ok(());
        };
        if core.exited()?.is_some() {
            return Ok(());
        }
        core.signal(false)?;
        match self.wait_exit() {
            Ok(true) => Ok(()),
            Ok(false) => Err("the core did not exit cleanly on SIGTERM".into()),
            Err(e) => {
                if let Some(core) = self.core.as_deref_mut() {
                    let _ = core.signal(true);
                }
                let _ = self.wait_exit();
                Err(e)
            }
        }
    }

    fn step(&mut self, line: &Line) -> Result<(), String> {
        let now = Instant::now();
        if !matches!(line.step, Step::Wait(_) | Step::Expect { .. }) {
            self.mark = now;
        }
        match &line.step {
            Step::Core(action) => self.core_action(*action),
            Step::Mcu(action) => {
                let bytes = match action {
                    McuAction::Boot => self.mcu.boot(),
                    McuAction::Restart => self.mcu.restart(),
                    McuAction::Revision => {
                        self.mcu.next_revision();
                        Vec::new()
                    }
                    McuAction::ConfigValid(valid) => {
                        self.mcu.set_config_valid(*valid);
                        Vec::new()
                    }
                };
                self.send(&bytes)
            }
            Step::Telemetry(on) => {
                self.mcu.set_telemetry(*on, now);
                self.pump()
            }
            Step::Link(connected) => {
                self.mcu.set_connected(*connected);
                Ok(())
            }
            Step::Garbage(n) => {
                let bytes = self.mcu.garbage(*n);
                self.send(&bytes)
            }
            Step::BadCrc => {
                let bytes = self.mcu.bad_crc();
                self.send(&bytes)
            }
            Step::Set(setting) => {
                let b = &mut self.mcu.battery;
                match setting {
                    Setting::State(s) => b.state = *s,
                    Setting::CurrentA(a) => b.current_a = *a,
                    Setting::CellsMv(c) => b.cells_mv = *c,
                    Setting::Ntc { index, deci_c } => b.ntc_deci_c[*index] = *deci_c,
                    Setting::SocPct(p) => b.soc_pct = *p,
                }
                Ok(())
            }
            Step::Fault { code, on } => {
                let bytes = self.mcu.set_fault(*code, *on);
                self.send(&bytes)
            }
            Step::Wait(d) => self.pump_for(*d),
            Step::Expect { check, within } => self.expect(check, *within),
        }
    }

    fn core_action(&mut self, action: CoreAction) -> Result<(), String> {
        let core = self.core()?;
        match action {
            CoreAction::Start => core.start(),
            CoreAction::Stop | CoreAction::Kill => {
                let kill = action == CoreAction::Kill;
                core.signal(kill)?;
                match self.wait_exit()? {
                    true if kill => Err("the core exited with status 0 after SIGKILL".into()),
                    false if !kill => Err(format!(
                        "the core did not exit cleanly on SIGTERM; log:\n{}",
                        self.log_tail()
                    )),
                    _ => Ok(()),
                }
            }
        }
    }

    fn core(&mut self) -> Result<&mut dyn Core, String> {
        match self.core.as_deref_mut() {
            Some(core) => Ok(core),
            None => Err("no core here: `serve` runs the MCU end only".into()),
        }
    }

    /// Waits up to [`STOP_TIMEOUT`] for the core to exit, keeping the port
    /// read so its last writes do not block. `Ok(clean)`.
    fn wait_exit(&mut self) -> Result<bool, String> {
        let end = Instant::now() + STOP_TIMEOUT;
        loop {
            if let Some(clean) = self.core()?.exited()? {
                return Ok(clean);
            }
            if Instant::now() >= end {
                return Err(format!(
                    "the core did not exit within {} s",
                    STOP_TIMEOUT.as_secs()
                ));
            }
            self.pump()?;
            std::thread::sleep(POLL);
        }
    }

    fn expect(&mut self, check: &Check, within: Duration) -> Result<(), String> {
        match check {
            Check::Heartbeat { accepted } => {
                let want = if *accepted {
                    let id = self.mcu.identity();
                    Heartbeat {
                        accepted_boot_counter: id.boot_counter,
                        accepted_config_revision: id.config_revision,
                    }
                } else {
                    Heartbeat::WAITING
                };
                let mark = self.mark;
                self.until(within, POLL, |r| {
                    let newest = r.mcu.heard_since(mark).rev().find_map(|m| match m {
                        Message::Heartbeat(h) => Some(*h),
                        _ => None,
                    });
                    match newest {
                        Some(h) if h == want => Ok(()),
                        Some(h) => Err(format!("newest HEARTBEAT is {h:?}, want {want:?}")),
                        None => Err("no HEARTBEAT heard".into()),
                    }
                })
            }
            Check::Heard(what) => {
                let mark = self.mark;
                let what = *what;
                self.until(within, POLL, |r| {
                    if r.mcu.heard_since(mark).any(|m| heard_is(m, what)) {
                        Ok(())
                    } else {
                        let names: Vec<String> = r.mcu.heard_since(mark).map(name).collect();
                        Err(format!(
                            "not heard; heard since the last action: {}",
                            summary(&names)
                        ))
                    }
                })
            }
            Check::Silent(d) => {
                let start = Instant::now();
                self.pump_for(*d)?;
                let names: Vec<String> = self.mcu.heard_since(start).map(name).collect();
                if names.is_empty() {
                    Ok(())
                } else {
                    Err(format!("heard {}", summary(&names)))
                }
            }
            Check::Event(m) => {
                self.until_db(within, |store| checks::event(&checks::events(store)?, m))
            }
            Check::NoEvent(m) => {
                let store = checks::open(&self.core()?.db())?;
                checks::no_event(&checks::events(&store)?, m)
            }
            Check::Snapshot {
                code,
                before,
                after,
            } => self.until_db(within, |store| {
                checks::snapshot(store, &checks::events(store)?, *code, *before, *after)
            }),
            Check::Integrity => checks::integrity(&checks::open(&self.core()?.db())?),
            Check::Log(text) => self.until(within, RECHECK, |r| {
                if r.core()?.log().contains(text.as_str()) {
                    Ok(())
                } else {
                    Err(format!("\"{text}\" not in the core's log"))
                }
            }),
        }
    }

    /// Runs `check` every `every` while the MCU keeps going, until it
    /// passes or `within` is over; then its last error.
    fn until(
        &mut self,
        within: Duration,
        every: Duration,
        mut check: impl FnMut(&mut Self) -> Result<(), String>,
    ) -> Result<(), String> {
        let end = Instant::now() + within;
        loop {
            self.pump()?;
            let result = check(self);
            if result.is_ok() || Instant::now() >= end {
                return result;
            }
            self.pump_for(every.min(end.saturating_duration_since(Instant::now())))?;
        }
    }

    /// [`Runner::until`] for a check on the core's database, opened afresh
    /// each time.
    fn until_db(
        &mut self,
        within: Duration,
        check: impl Fn(&bess_core::db::Store) -> Result<(), String>,
    ) -> Result<(), String> {
        let db = self.core()?.db();
        self.until(within, RECHECK, |_| check(&checks::open(&db)?))
    }

    fn pump_for(&mut self, d: Duration) -> Result<(), String> {
        let end = Instant::now() + d;
        loop {
            self.pump()?;
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(POLL.min(left));
        }
    }

    /// Bytes from the Pi to the MCU and its answers back, then the
    /// TELEMETRY that is due.
    fn pump(&mut self) -> Result<(), String> {
        let now = Instant::now();
        let mut bytes = Vec::new();
        self.port
            .receive(&mut bytes)
            .map_err(|e| format!("port: {e}"))?;
        if !bytes.is_empty() {
            let reply = self.mcu.receive(&bytes, now);
            self.send(&reply)?;
        }
        let telemetry = self.mcu.tick(now);
        self.send(&telemetry)
    }

    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.port.send(bytes).map_err(|e| format!("port: {e}"))
    }

    fn log_tail(&self) -> String {
        self.core
            .as_deref()
            .map(|c| tail(&c.log(), 20))
            .unwrap_or_default()
    }
}

/// The last `n` lines of `text`.
pub fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn heard_is(m: &Message, what: Heard) -> bool {
    match (m, what) {
        (Message::ConfigRequest, Heard::ConfigRequest)
        | (Message::Heartbeat(_), Heard::Heartbeat) => true,
        (Message::ConfigAck(a), Heard::ConfigAck { accepted }) => {
            (a.status == AckStatus::Accepted) == accepted
        }
        _ => false,
    }
}

fn name(m: &Message) -> String {
    match m {
        Message::ConfigAck(a) => format!("CONFIG_ACK {:?}", a.status),
        other => format!("{:?}", other.id()),
    }
}

/// `A x3, B` for a report.
fn summary(names: &[String]) -> String {
    if names.is_empty() {
        return "nothing".into();
    }
    let mut out: Vec<(String, usize)> = Vec::new();
    for n in names {
        match out.last_mut() {
            Some((last, count)) if last == n => *count += 1,
            _ => out.push((n.clone(), 1)),
        }
    }
    out.iter()
        .map(|(n, c)| {
            if *c > 1 {
                format!("{n} x{c}")
            } else {
                n.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::parse;
    use protocol::frame::Direction;
    use protocol::messages::{ConfigAck, Identity};
    use protocol::parser::FrameParser;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A port in memory: what the MCU sent, and what the "Pi" will send.
    #[derive(Clone, Default)]
    struct MemPort {
        sent: Rc<RefCell<Vec<u8>>>,
        inbox: Rc<RefCell<Vec<u8>>>,
    }

    impl Port for MemPort {
        fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
            self.sent.borrow_mut().extend_from_slice(bytes);
            Ok(())
        }
        fn receive(&mut self, into: &mut Vec<u8>) -> io::Result<()> {
            into.append(&mut self.inbox.borrow_mut());
            Ok(())
        }
    }

    impl MemPort {
        fn sent(&self) -> Vec<Message> {
            FrameParser::new(Direction::McuToPi)
                .push(&self.sent.borrow())
                .iter()
                .map(|f| Message::try_from(f).unwrap())
                .collect()
        }
        fn pi_sends(&self, m: &Message) {
            self.inbox.borrow_mut().extend(m.encode(0));
        }
    }

    /// A core that only records the signals.
    #[derive(Default)]
    struct FakeCore {
        running: bool,
        signals: Vec<bool>,
        /// Exit status 0 on SIGTERM.
        clean: bool,
    }

    impl Core for FakeCore {
        fn start(&mut self) -> Result<(), String> {
            self.running = true;
            Ok(())
        }
        fn signal(&mut self, kill: bool) -> Result<(), String> {
            self.signals.push(kill);
            self.running = false;
            Ok(())
        }
        fn exited(&mut self) -> Result<Option<bool>, String> {
            Ok((!self.running).then_some(self.clean && self.signals.last() != Some(&true)))
        }
        fn db(&self) -> PathBuf {
            PathBuf::from("no/such/bess.db")
        }
        fn log(&self) -> String {
            "bess-core: stopped; link ONLINE".into()
        }
    }

    fn run(port: &MemPort, core: Option<&mut dyn Core>, text: &str) -> Result<(), Failure> {
        let scenario = parse(&format!("scenario t\n{text}")).unwrap();
        let mut say = |_: &str| {};
        Runner::new(port.clone(), core, &mut say).run(&scenario)
    }

    fn accepted(id: Identity) -> Message {
        Message::Heartbeat(Heartbeat {
            accepted_boot_counter: id.boot_counter,
            accepted_config_revision: id.config_revision,
        })
    }

    #[test]
    fn boot_then_telemetry_every_second() {
        let port = MemPort::default();
        run(&port, None, "mcu boot\ntelemetry on\nwait 1500ms").unwrap();
        let sent = port.sent();
        assert!(matches!(sent[0], Message::Config(_)));
        let telemetry = sent[1..]
            .iter()
            .filter(|m| matches!(m, Message::Telemetry(_)))
            .count();
        assert_eq!(telemetry, 2, "{sent:?}");
    }

    #[test]
    fn answers_a_config_request_and_checks_the_heartbeat() {
        let port = MemPort::default();
        let id = ScriptedMcu::new().identity();
        port.pi_sends(&Message::ConfigRequest);
        port.pi_sends(&accepted(id));
        run(
            &port,
            None,
            "telemetry off\nexpect heard config-request within 200ms\n\
             expect heartbeat accepted within 200ms",
        )
        .unwrap();
        assert!(matches!(port.sent()[..], [Message::Config(_)]));
    }

    #[test]
    fn a_heartbeat_check_fails_with_what_was_heard() {
        let port = MemPort::default();
        port.pi_sends(&Message::Heartbeat(Heartbeat::WAITING));
        let f = run(
            &port,
            None,
            "telemetry off\nexpect heartbeat accepted within 100ms",
        )
        .unwrap_err();
        assert_eq!(f.line, 3);
        assert!(f.reason.contains("newest HEARTBEAT"), "{}", f.reason);
    }

    #[test]
    fn heard_looks_only_after_the_last_action() {
        let port = MemPort::default();
        port.pi_sends(&Message::ConfigRequest);
        // The request arrives during `wait`, after the action `telemetry off`.
        run(
            &port,
            None,
            "telemetry off\nwait 50ms\nexpect heard config-request within 0ms",
        )
        .unwrap();
        // Here it was heard before the last action, so it does not count.
        port.pi_sends(&Message::ConfigRequest);
        let f = run(
            &port,
            None,
            "wait 50ms\ntelemetry off\nexpect heard config-request within 100ms",
        )
        .unwrap_err();
        assert!(
            f.reason.contains("heard since the last action: nothing"),
            "{}",
            f.reason
        );
    }

    #[test]
    fn config_ack_accepted_or_rejected() {
        let port = MemPort::default();
        let ack = |status| {
            Message::ConfigAck(ConfigAck {
                boot_counter: 1,
                config_revision: 1,
                status,
            })
        };
        port.pi_sends(&ack(AckStatus::InvalidContent));
        run(
            &port,
            None,
            "telemetry off\nexpect heard config-ack rejected within 100ms",
        )
        .unwrap();
        port.pi_sends(&ack(AckStatus::InvalidContent));
        let f = run(
            &port,
            None,
            "telemetry off\nexpect heard config-ack accepted within 100ms",
        )
        .unwrap_err();
        assert!(
            f.reason.contains("CONFIG_ACK InvalidContent"),
            "{}",
            f.reason
        );
    }

    #[test]
    fn silent_fails_on_any_frame() {
        let port = MemPort::default();
        run(&port, None, "expect silent 50ms").unwrap();
        port.pi_sends(&Message::ConfigRequest);
        port.pi_sends(&Message::ConfigRequest);
        let f = run(&port, None, "expect silent 50ms").unwrap_err();
        assert!(f.reason.contains("ConfigRequest x2"), "{}", f.reason);
    }

    #[test]
    fn faults_and_settings_reach_the_wire() {
        let port = MemPort::default();
        run(
            &port,
            None,
            "set state estop\nset current -3.5\nfault on E08\nsend bad-crc\nsend garbage 20",
        )
        .unwrap();
        let [Message::FaultUpdate(t)] = port.sent()[..] else {
            panic!("{:?}", port.sent())
        };
        assert_eq!(t.state, protocol::messages::McuState::EStop);
        assert_eq!(t.pack_current_10ma, 350);
        assert_eq!(t.reported_faults.0, 1 << 7);
    }

    #[test]
    fn core_steps_need_a_core() {
        let port = MemPort::default();
        let f = run(&port, None, "core start").unwrap_err();
        assert!(f.reason.contains("serve"), "{}", f.reason);
        let f = run(&port, None, "expect event STARTUP").unwrap_err();
        assert!(f.reason.contains("no core"), "{}", f.reason);
    }

    #[test]
    fn stop_and_kill_check_the_exit() {
        let port = MemPort::default();
        let mut core = FakeCore {
            clean: true,
            ..FakeCore::default()
        };
        run(
            &port,
            Some(&mut core),
            "core start\ncore stop\ncore start\ncore kill",
        )
        .unwrap();
        assert_eq!(core.signals, [false, true]);

        let mut dirty = FakeCore::default();
        let f = run(&port, Some(&mut dirty), "core start\ncore stop").unwrap_err();
        assert!(f.reason.contains("did not exit cleanly"), "{}", f.reason);
    }

    #[test]
    fn a_core_still_running_is_stopped_at_the_end() {
        let port = MemPort::default();
        let mut core = FakeCore {
            clean: true,
            ..FakeCore::default()
        };
        run(&port, Some(&mut core), "core start\nwait 10ms").unwrap();
        assert_eq!(core.signals, [false]);

        let mut dirty = FakeCore::default();
        let f = run(&port, Some(&mut dirty), "core start\nwait 10ms").unwrap_err();
        assert!(f.text.contains("end of scenario"), "{f:?}");
    }

    #[test]
    fn the_log_check_reads_the_core_output() {
        let port = MemPort::default();
        let mut core = FakeCore {
            clean: true,
            ..FakeCore::default()
        };
        run(
            &port,
            Some(&mut core),
            "core start\nexpect log \"link ONLINE\" within 0ms",
        )
        .unwrap();
        let f = run(
            &port,
            Some(&mut core),
            "core start\nexpect log \"panicked\" within 150ms",
        )
        .unwrap_err();
        assert!(f.reason.contains("not in the core's log"), "{}", f.reason);
    }

    #[test]
    fn database_checks_wait_for_the_file() {
        let port = MemPort::default();
        let mut core = FakeCore {
            clean: true,
            ..FakeCore::default()
        };
        let f = run(
            &port,
            Some(&mut core),
            "core start\nexpect event STARTUP within 150ms",
        )
        .unwrap_err();
        assert!(f.reason.contains("does not exist"), "{}", f.reason);
    }

    #[test]
    fn summaries_and_tails() {
        let names: Vec<String> = ["A", "A", "B", "A"].map(String::from).to_vec();
        assert_eq!(summary(&names), "A x2, B, A");
        assert_eq!(summary(&[]), "nothing");
        assert_eq!(tail("1\n2\n3", 2), "2\n3");
        assert_eq!(tail("1", 5), "1");
    }
}
