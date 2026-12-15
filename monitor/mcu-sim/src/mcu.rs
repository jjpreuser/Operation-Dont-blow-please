//! The scripted MCU: [`SimMcu`] (the MCU end of the UART protocol) with
//! the battery values a scenario sets, the TELEMETRY timer, a link that can
//! be cut and a log of what it heard from the Pi. It is not a model of the
//! BMS firmware: a scenario says what the MCU reports.
//!
//! Every method returns the bytes for the Pi. While the link is cut those
//! are empty, but the frames were still made, so their sequence numbers are
//! used up as on a real cable fault (the Pi counts them as lost, DD-66).

use protocol::messages::{
    FaultBits, FaultCode, Identity, McuState, Message, TELEMETRY_LEN, Telemetry, Validity,
};
use protocol::reference;
use protocol::sim::SimMcu;
use std::time::{Duration, Instant};

/// TELEMETRY period of the reference CONFIG (§4).
pub const TELEMETRY_PERIOD: Duration = Duration::from_secs(1);

/// What the MCU reports, as a scenario sets it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Battery {
    pub state: McuState,
    /// Positive = charging.
    pub current_a: f64,
    pub cells_mv: [u16; 4],
    /// NTC1–4 in 0.1 °C; `None` = not valid.
    pub ntc_deci_c: [Option<i16>; 4],
    pub soc_pct: f64,
    pub faults: FaultBits,
}

impl Default for Battery {
    /// Idle at 50 %, 3.3 V per group, 25 °C; NTC4 not fitted.
    fn default() -> Battery {
        Battery {
            state: McuState::Idle,
            current_a: 0.0,
            cells_mv: [3300; 4],
            ntc_deci_c: [Some(250), Some(260), Some(240), None],
            soc_pct: 50.0,
            faults: FaultBits(0),
        }
    }
}

impl Battery {
    /// The TELEMETRY payload, without the identity ([`SimMcu`] stamps it).
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "values are clamped to the field range first"
    )]
    pub fn telemetry(&self) -> Telemetry {
        let mut t = Telemetry::from_bytes(&[0; TELEMETRY_LEN]);
        let mut validity = Validity::DEFINED;
        t.cell_mv = self.cells_mv;
        let pack: u32 = self.cells_mv.iter().map(|&v| u32::from(v)).sum();
        t.pack_mv = u16::try_from(pack).unwrap_or(u16::MAX);
        // Wire: 10 mA per count, negative = charging (E5.8).
        t.pack_current_10ma = (-self.current_a * 100.0)
            .round()
            .clamp(f64::from(i16::MIN), f64::from(i16::MAX)) as i16;
        for (i, ntc) in self.ntc_deci_c.iter().enumerate() {
            match ntc {
                Some(d) => t.temperature_deci_c[i] = *d,
                None => validity &= !(1 << (6 + i)),
            }
        }
        t.state = self.state;
        t.reported_faults = self.faults;
        t.validity = Validity(validity);
        t.soc_centi_pct = (self.soc_pct * 100.0).round().clamp(0.0, 10_000.0) as u16;
        t
    }
}

/// The scripted MCU.
pub struct ScriptedMcu {
    sim: SimMcu,
    pub battery: Battery,
    /// When the next TELEMETRY is due; `None` = TELEMETRY off.
    next_telemetry: Option<Instant>,
    connected: bool,
    /// Every message heard from the Pi, with when.
    heard: Vec<(Instant, Message)>,
}

impl Default for ScriptedMcu {
    fn default() -> ScriptedMcu {
        ScriptedMcu::new()
    }
}

impl ScriptedMcu {
    /// Boot 1 with the UART draft's reference CONFIG; silent until a
    /// script says `mcu boot` or `telemetry on`.
    pub fn new() -> ScriptedMcu {
        ScriptedMcu {
            sim: SimMcu::new(reference::config()),
            battery: Battery::default(),
            next_telemetry: None,
            connected: true,
            heard: Vec::new(),
        }
    }

    pub fn identity(&self) -> Identity {
        self.sim.identity()
    }

    #[cfg(test)]
    pub fn config(&self) -> &protocol::config::Config {
        self.sim.config()
    }

    /// The CONFIG sent once after a reset (§8).
    pub fn boot(&mut self) -> Vec<u8> {
        let frame = self.sim.config_frame();
        self.emit(frame)
    }

    /// A reset: next `boot_counter`, then the boot CONFIG.
    pub fn restart(&mut self) -> Vec<u8> {
        self.sim.restart();
        self.boot()
    }

    /// Next `config_revision`; the next TELEMETRY shows it.
    pub fn next_revision(&mut self) {
        self.sim.config_mut().config_revision += 1;
    }

    /// `false` gives the CONFIG five series groups, which the Pi rejects
    /// (`InvalidContent`); `true` puts the reference value back.
    pub fn set_config_valid(&mut self, valid: bool) {
        let groups = reference::config().series_groups;
        self.sim.config_mut().series_groups = if valid { groups } else { groups + 1 };
    }

    /// TELEMETRY every [`TELEMETRY_PERIOD`] from `now` on, or none.
    pub fn set_telemetry(&mut self, on: bool, now: Instant) {
        self.next_telemetry = on.then_some(now);
    }

    pub fn set_connected(&mut self, connected: bool) {
        self.connected = connected;
    }

    /// The TELEMETRY due at `now`, if any.
    pub fn tick(&mut self, now: Instant) -> Vec<u8> {
        match self.next_telemetry {
            Some(due) if now >= due => {
                // Far behind (a stalled harness): start again from now
                // rather than send a burst.
                let next = due + TELEMETRY_PERIOD;
                self.next_telemetry = Some(if next < now {
                    now + TELEMETRY_PERIOD
                } else {
                    next
                });
                let frame = self.sim.telemetry(self.battery.telemetry());
                self.emit(frame)
            }
            _ => Vec::new(),
        }
    }

    /// Sets or clears a reported fault bit. A change goes out at once as a
    /// `FAULT_UPDATE`, as the MCU does.
    pub fn set_fault(&mut self, code: u8, on: bool) -> Vec<u8> {
        let Some(code) = FaultCode::new(code) else {
            return Vec::new();
        };
        let before = self.battery.faults;
        let bits = if on {
            before.0 | code.mask()
        } else {
            before.0 & !code.mask()
        };
        self.battery.faults = FaultBits(bits);
        if self.battery.faults == before {
            return Vec::new();
        }
        let frame = self.sim.fault_update(self.battery.telemetry());
        self.emit(frame)
    }

    /// A TELEMETRY frame with its CRC broken (it uses a sequence number).
    pub fn bad_crc(&mut self) -> Vec<u8> {
        let mut frame = self.sim.telemetry(self.battery.telemetry());
        if let Some(last) = frame.last_mut() {
            *last ^= 0xFF;
        }
        self.emit(frame)
    }

    /// `n` bytes of line noise (fixed, so a run can be repeated).
    pub fn garbage(&self, n: usize) -> Vec<u8> {
        if !self.connected {
            return Vec::new();
        }
        let mut x: u32 = 0x2545_F491;
        (0..n)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x.to_le_bytes()[0]
            })
            .collect()
    }

    /// Bytes from the Pi: logs what they hold and returns the CONFIG
    /// replies. A cut link hears nothing.
    pub fn receive(&mut self, bytes: &[u8], now: Instant) -> Vec<u8> {
        if !self.connected {
            return Vec::new();
        }
        let heard = self.sim.receive(bytes);
        self.heard
            .extend(heard.messages.into_iter().map(|m| (now, m)));
        heard.reply
    }

    /// The messages heard at or after `since`, oldest first.
    pub fn heard_since(&self, since: Instant) -> impl DoubleEndedIterator<Item = &Message> {
        self.heard
            .iter()
            .filter(move |(t, _)| *t >= since)
            .map(|(_, m)| m)
    }

    fn emit(&self, frame: Vec<u8>) -> Vec<u8> {
        if self.connected { frame } else { Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::frame::Direction;
    use protocol::messages::{AckStatus, ConfigAck, Heartbeat};
    use protocol::parser::FrameParser;

    fn decode(bytes: &[u8]) -> Vec<(u8, Message)> {
        FrameParser::new(Direction::McuToPi)
            .push(bytes)
            .iter()
            .map(|f| (f.sequence, Message::try_from(f).unwrap()))
            .collect()
    }

    fn telemetry(bytes: &[u8]) -> Telemetry {
        match decode(bytes).as_slice() {
            [(_, Message::Telemetry(t) | Message::FaultUpdate(t))] => *t,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn telemetry_carries_the_battery_on_the_wire() {
        let mut mcu = ScriptedMcu::new();
        mcu.battery = Battery {
            state: McuState::Charging,
            current_a: 8.0,
            cells_mv: [3300, 3310, 3290, 3305],
            ntc_deci_c: [Some(312), None, Some(-55), None],
            soc_pct: 42.37,
            faults: FaultBits(0),
        };
        let t0 = Instant::now();
        mcu.set_telemetry(true, t0);
        let t = telemetry(&mcu.tick(t0));
        assert_eq!(t.identity(), mcu.identity());
        assert_eq!(t.cell_mv, [3300, 3310, 3290, 3305]);
        assert_eq!(t.pack_mv, 13_205);
        assert_eq!(
            t.pack_current_10ma, -800,
            "charging is negative on the wire"
        );
        assert_eq!(t.valid_temperature_deci_c(0), Some(312));
        assert_eq!(t.valid_temperature_deci_c(1), None);
        assert_eq!(t.valid_temperature_deci_c(2), Some(-55));
        assert_eq!(t.valid_temperature_deci_c(3), None);
        assert_eq!(t.state, McuState::Charging);
        assert_eq!(t.soc_centi_pct, 4237);
        assert!(t.validity.pack_voltage() && t.validity.current() && t.validity.soc());
    }

    #[test]
    fn telemetry_once_a_second_while_on() {
        let mut mcu = ScriptedMcu::new();
        let t0 = Instant::now();
        assert!(mcu.tick(t0).is_empty(), "off until a script turns it on");
        mcu.set_telemetry(true, t0);
        assert!(!mcu.tick(t0).is_empty());
        assert!(mcu.tick(t0 + Duration::from_millis(999)).is_empty());
        assert!(!mcu.tick(t0 + Duration::from_secs(1)).is_empty());
        // After a 10 s stall: one frame, then the next a period later.
        assert!(!mcu.tick(t0 + Duration::from_secs(11)).is_empty());
        assert!(mcu.tick(t0 + Duration::from_millis(11_500)).is_empty());
        assert!(!mcu.tick(t0 + Duration::from_secs(12)).is_empty());
        mcu.set_telemetry(false, t0);
        assert!(mcu.tick(t0 + Duration::from_secs(20)).is_empty());
    }

    #[test]
    fn a_fault_change_sends_a_fault_update_at_once() {
        let mut mcu = ScriptedMcu::new();
        let bytes = mcu.set_fault(5, true);
        let [(_, Message::FaultUpdate(t))] = decode(&bytes)[..] else {
            panic!()
        };
        assert_eq!(t.reported_faults, FaultBits(1 << 4));
        assert!(mcu.set_fault(5, true).is_empty(), "no change, no frame");
        let t = telemetry(&mcu.set_fault(5, false));
        assert!(t.reported_faults.is_empty());
        assert!(mcu.set_fault(33, true).is_empty());
    }

    #[test]
    fn restart_revision_and_an_invalid_config() {
        let mut mcu = ScriptedMcu::new();
        let first = mcu.identity();
        let [(_, Message::Config(_))] = decode(&mcu.boot())[..] else {
            panic!()
        };
        decode(&mcu.restart());
        assert_eq!(mcu.identity().boot_counter, first.boot_counter + 1);
        mcu.next_revision();
        assert_eq!(mcu.identity().config_revision, first.config_revision + 1);
        mcu.set_config_valid(false);
        assert!(mcu.config().check(mcu.identity()).is_err());
        mcu.set_config_valid(true);
        assert!(mcu.config().check(mcu.identity()).is_ok());
    }

    #[test]
    fn a_cut_link_loses_frames_but_uses_their_numbers() {
        let mut mcu = ScriptedMcu::new();
        let t0 = Instant::now();
        let [(first, _)] = decode(&mcu.boot())[..] else {
            panic!()
        };
        mcu.set_connected(false);
        assert!(mcu.boot().is_empty());
        assert!(mcu.set_fault(8, true).is_empty());
        assert!(mcu.bad_crc().is_empty());
        assert!(mcu.garbage(10).is_empty());
        let request = Message::ConfigRequest.encode(0);
        assert!(mcu.receive(&request, t0).is_empty());
        assert_eq!(mcu.heard_since(t0).count(), 0, "nothing heard while cut");
        mcu.set_connected(true);
        let [(next, _)] = decode(&mcu.boot())[..] else {
            panic!()
        };
        assert_eq!(next, first.wrapping_add(4), "three frames lost on the way");
    }

    #[test]
    fn hears_the_pi_and_answers_a_config_request() {
        let mut mcu = ScriptedMcu::new();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        let mut bytes = Message::Heartbeat(Heartbeat::WAITING).encode(0);
        bytes.extend(Message::ConfigRequest.encode(1));
        let reply = mcu.receive(&bytes, t0);
        assert!(matches!(decode(&reply)[..], [(_, Message::Config(_))]));
        let ack = ConfigAck {
            boot_counter: 1,
            config_revision: 1,
            status: AckStatus::Accepted,
        };
        assert!(
            mcu.receive(&Message::ConfigAck(ack).encode(2), t1)
                .is_empty()
        );
        assert_eq!(mcu.heard_since(t0).count(), 3);
        assert!(matches!(
            mcu.heard_since(t1).collect::<Vec<_>>()[..],
            [Message::ConfigAck(_)]
        ));
    }

    #[test]
    fn bad_crc_and_garbage_decode_to_nothing() {
        let mut mcu = ScriptedMcu::new();
        assert!(decode(&mcu.bad_crc()).is_empty());
        let noise = mcu.garbage(64);
        assert_eq!(noise.len(), 64);
        assert_eq!(noise, mcu.garbage(64), "the same noise every run");
        assert!(decode(&noise).is_empty());
    }
}
