//! The logic of `uart-probe`, the bring-up tool for the MCU UART
//! (docs/testing/pi-bringup.md).
//!
//! `bess-core` drops every byte that is not a valid UART frame (protocol 0x03), so while
//! the firmware still sends dummy data, or a frame is slightly wrong, the core
//! shows nothing at all. The probe shows what arrives instead: every read as
//! hex and text with its time and the time since the previous read, every
//! valid frame decoded, what the parser rejected (bad CRC, wrong length,
//! skipped bytes), sequence number jumps (DD-66) and silences of 3 s or
//! more, the link timeout after which the core shows "BMS communication
//! lost" (S8.12).
//!
//! It only listens: it never sends HEARTBEAT, `CONFIG_REQUEST` or anything
//! else, so it does not take part in the handshake (S5.8). No I/O here, so
//! it runs in `cargo test`; the `uart-probe` binary feeds it the port.

use protocol::config::{Config, SCHEMA};
use protocol::frame::{Direction, Frame, MessageId};
use protocol::messages::{McuState, ResetAck, Telemetry};
use protocol::parser::{FrameParser, ParserStats};

/// No data for this long is reported as a silence: the link supervisor's
/// timeout, after which the core goes OFFLINE (S8.12).
pub const SILENCE_MS: u64 = 3_000;
/// Before the first byte, a hint about wiring and set-up after this long.
pub const NO_DATA_HINT_MS: u64 = 5_000;
/// TELEMETRY comes every 1 s ± 10 % (S5.8, test-plan.md §2).
pub const TELEMETRY_PERIOD_MS: u64 = 1_000;
/// The allowed deviation from [`TELEMETRY_PERIOD_MS`].
pub const TELEMETRY_TOLERANCE_MS: u64 = 100;
/// Bytes per hex line.
const HEX_WIDTH: usize = 16;

/// What the probe counted since it started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProbeStats {
    /// Bytes received.
    pub bytes: u64,
    /// Reads that returned data.
    pub reads: u64,
    /// TELEMETRY frames.
    pub telemetry: u64,
    /// `FAULT_UPDATE` frames.
    pub fault_updates: u64,
    /// CONFIG frames.
    pub configs: u64,
    /// `RESET_ACK` frames.
    pub reset_acks: u64,
    /// Frames whose sequence number was not the previous one plus 1.
    pub sequence_jumps: u64,
    /// Frames missing according to those jumps (lost, rejected or an MCU
    /// restart).
    pub frames_lost: u64,
    /// Silences of [`SILENCE_MS`] or more after data.
    pub silences: u64,
    /// The longest time between two reads with data, ms.
    pub longest_gap_ms: u64,
    /// Shortest and longest time between two TELEMETRY frames, ms (S5.8).
    pub telemetry_interval_ms: Option<(u64, u64)>,
    /// TELEMETRY intervals outside 1 s ± 10 %.
    pub telemetry_off_period: u64,
}

/// Turns received bytes into the lines `uart-probe` prints.
pub struct Probe {
    show_hex: bool,
    parser: FrameParser,
    /// The parser counters at the last report, to print only what is new.
    reported: ParserStats,
    last_data_ms: Option<u64>,
    last_sequence: Option<u8>,
    last_telemetry_ms: Option<u64>,
    /// A silence was reported and no data has come since.
    silent: bool,
    hinted: bool,
    stats: ProbeStats,
}

impl Probe {
    /// A probe for frames from the MCU; `show_hex` adds the raw bytes of
    /// every read.
    #[must_use]
    pub fn new(show_hex: bool) -> Probe {
        Probe {
            show_hex,
            parser: FrameParser::new(Direction::McuToPi),
            reported: ParserStats::default(),
            last_data_ms: None,
            last_sequence: None,
            last_telemetry_ms: None,
            silent: false,
            hinted: false,
            stats: ProbeStats::default(),
        }
    }

    /// The counters so far.
    #[must_use]
    pub fn stats(&self) -> ProbeStats {
        self.stats
    }

    /// The frame parser's counters.
    #[must_use]
    pub fn parser_stats(&self) -> ParserStats {
        self.parser.stats()
    }

    /// One read of `bytes`, `at_ms` after the probe started. Returns the
    /// lines to print.
    pub fn on_bytes(&mut self, at_ms: u64, bytes: &[u8]) -> Vec<String> {
        let mut out = Vec::new();
        if bytes.is_empty() {
            return out;
        }
        let gap = self.last_data_ms.map(|last| at_ms.saturating_sub(last));
        if let Some(gap) = gap {
            self.stats.longest_gap_ms = self.stats.longest_gap_ms.max(gap);
            if self.silent {
                out.push(format!(
                    "{}  data again after {}",
                    time(at_ms),
                    seconds(gap)
                ));
            }
        }
        self.silent = false;
        self.last_data_ms = Some(at_ms);
        self.stats.bytes += bytes.len() as u64;
        self.stats.reads += 1;

        let head = match gap {
            Some(gap) => format!("{}  {:>4} B  +{gap} ms", time(at_ms), bytes.len()),
            None => format!("{}  {:>4} B", time(at_ms), bytes.len()),
        };
        out.push(head);
        if self.show_hex {
            out.extend(bytes.chunks(HEX_WIDTH).map(hex_line));
        }
        for frame in self.parser.push(bytes) {
            if let Some(line) = self.sequence(frame.sequence) {
                out.push(line);
            }
            out.push(self.describe(&frame));
            if frame.id == MessageId::Telemetry
                && let Some(line) = self.telemetry_interval(at_ms)
            {
                out.push(line);
            }
        }
        if let Some(line) = self.rejected() {
            out.push(line);
        }
        out
    }

    /// A read that returned nothing, `at_ms` after the start. Reports a
    /// silence once when it reaches [`SILENCE_MS`], and a set-up hint once
    /// if nothing has arrived [`NO_DATA_HINT_MS`] after the start.
    pub fn on_idle(&mut self, at_ms: u64) -> Option<String> {
        match self.last_data_ms {
            Some(last) if !self.silent && at_ms.saturating_sub(last) >= SILENCE_MS => {
                self.silent = true;
                self.stats.silences += 1;
                Some(format!(
                    "{}  no data for {}: the core would now show \"BMS communication lost\" (S8.12)",
                    time(at_ms),
                    seconds(at_ms - last)
                ))
            }
            None if !self.hinted && at_ms >= NO_DATA_HINT_MS => {
                self.hinted = true;
                Some(format!(
                    "{}  no data yet: check MCU TX to Pi pin 10 (GPIO15 RXD), GND to GND, \
                     enable_uart=1 and no serial console on the port, 115200 8N1 on the MCU \
                     (docs/testing/pi-bringup.md)",
                    time(at_ms)
                ))
            }
            _ => None,
        }
    }

    /// The totals, printed when the probe stops.
    #[must_use]
    pub fn summary(&self) -> Vec<String> {
        let s = self.stats;
        let p = self.parser.stats();
        vec![
            format!("received   {} bytes in {} reads", s.bytes, s.reads),
            format!(
                "frames     {} valid: {} TELEMETRY, {} FAULT_UPDATE, {} CONFIG, {} RESET_ACK",
                p.frames, s.telemetry, s.fault_updates, s.configs, s.reset_acks
            ),
            format!(
                "rejected   {} CRC, {} length, {} version, {} id; {} bytes skipped",
                p.crc_errors, p.length_errors, p.version_errors, p.unknown_id, p.discarded_bytes
            ),
            format!(
                "sequence   {} jumps, {} frames missing",
                s.sequence_jumps, s.frames_lost
            ),
            format!(
                "silences   {} of {} or more; longest gap {}",
                s.silences,
                seconds(SILENCE_MS),
                seconds(s.longest_gap_ms)
            ),
            match s.telemetry_interval_ms {
                Some((min, max)) => format!(
                    "TELEMETRY  every {min} to {max} ms; {} intervals outside 1 s ± 10 % (S5.8)",
                    s.telemetry_off_period
                ),
                None => "TELEMETRY  fewer than 2 frames, no interval".to_string(),
            },
        ]
    }

    /// Checks the time since the previous TELEMETRY against 1 s ± 10 %
    /// (S5.8). The time is that of the read that completed the frame.
    fn telemetry_interval(&mut self, at_ms: u64) -> Option<String> {
        let previous = self.last_telemetry_ms.replace(at_ms)?;
        let interval = at_ms.saturating_sub(previous);
        let (min, max) = self
            .stats
            .telemetry_interval_ms
            .unwrap_or((interval, interval));
        self.stats.telemetry_interval_ms = Some((min.min(interval), max.max(interval)));
        if interval.abs_diff(TELEMETRY_PERIOD_MS) <= TELEMETRY_TOLERANCE_MS {
            return None;
        }
        self.stats.telemetry_off_period += 1;
        Some(format!(
            "  TELEMETRY interval {interval} ms: outside 1 s ± 10 % (S5.8)"
        ))
    }

    /// Checks the envelope sequence number against the previous frame.
    fn sequence(&mut self, sequence: u8) -> Option<String> {
        let previous = self.last_sequence.replace(sequence)?;
        let expected = previous.wrapping_add(1);
        if sequence == expected {
            return None;
        }
        let missing = sequence.wrapping_sub(expected);
        self.stats.sequence_jumps += 1;
        self.stats.frames_lost += u64::from(missing);
        Some(format!(
            "  sequence {previous} -> {sequence}: {missing} frame(s) missing (lost, rejected, or the MCU restarted)"
        ))
    }

    /// One line for a valid frame.
    fn describe(&mut self, frame: &Frame) -> String {
        let head = format!("  {:<12} #{:<3}", name(frame.id), frame.sequence);
        match frame.id {
            MessageId::Telemetry | MessageId::FaultUpdate => {
                if frame.id == MessageId::Telemetry {
                    self.stats.telemetry += 1;
                } else {
                    self.stats.fault_updates += 1;
                }
                match frame.payload.as_slice().try_into() {
                    Ok(bytes) => format!("{head}  {}", telemetry(&Telemetry::from_bytes(bytes))),
                    Err(_) => head,
                }
            }
            MessageId::Config => {
                self.stats.configs += 1;
                match frame.payload.as_slice().try_into() {
                    Ok(bytes) => format!("{head}  {}", config(&Config::from_bytes(bytes))),
                    Err(_) => head,
                }
            }
            MessageId::ResetAck => {
                self.stats.reset_acks += 1;
                match frame.payload.as_slice().try_into() {
                    Ok(bytes) => {
                        let ack = ResetAck::from_bytes(bytes);
                        format!(
                            "{head}  request {}, result {:?}, boot {} rev {}",
                            ack.request_id, ack.result, ack.boot_counter, ack.config_revision
                        )
                    }
                    Err(_) => head,
                }
            }
            // The parser only passes MCU-to-Pi ids.
            _ => head,
        }
    }

    /// What the parser rejected since the last report, if anything.
    fn rejected(&mut self) -> Option<String> {
        let now = self.parser.stats();
        let was = std::mem::replace(&mut self.reported, now);
        let mut parts = Vec::new();
        for (count, what) in [
            (now.crc_errors - was.crc_errors, "CRC error"),
            (now.length_errors - was.length_errors, "wrong length"),
            (
                now.version_errors - was.version_errors,
                "wrong version (not 0x03)",
            ),
            (now.unknown_id - was.unknown_id, "unknown id"),
        ] {
            if count > 0 {
                parts.push(format!("{count} {what}"));
            }
        }
        let skipped = now.discarded_bytes - was.discarded_bytes;
        if skipped > 0 {
            parts.push(format!(
                "{skipped} bytes skipped (not part of a valid frame)"
            ));
        }
        (!parts.is_empty()).then(|| format!("  rejected: {}", parts.join(", ")))
    }
}

fn name(id: MessageId) -> &'static str {
    match id {
        MessageId::Telemetry => "TELEMETRY",
        MessageId::FaultUpdate => "FAULT_UPDATE",
        MessageId::Heartbeat => "HEARTBEAT",
        MessageId::Config => "CONFIG",
        MessageId::ConfigAck => "CONFIG_ACK",
        MessageId::ConfigRequest => "CONFIG_REQUEST",
        MessageId::FaultReset => "FAULT_RESET",
        MessageId::ResetAck => "RESET_ACK",
    }
}

/// TELEMETRY or `FAULT_UPDATE` as the wire has it: current with the wire
/// sign (negative = charging), invalid fields as N/A (DD-41).
fn telemetry(t: &Telemetry) -> String {
    let na = || "N/A".to_string();
    let state = match t.state {
        McuState::Idle => "IDLE".to_string(),
        McuState::Charging => "CHARGING".to_string(),
        McuState::Discharging => "DISCHARGING".to_string(),
        McuState::Fault => "FAULT".to_string(),
        McuState::EStop => "E-STOP".to_string(),
        McuState::Unknown(b) => format!("state {b}?"),
    };
    let cells: Vec<String> = (0..4)
        .map(|i| t.valid_cell_mv(i).map_or_else(na, milli))
        .collect();
    let ntcs: Vec<String> = (0..4)
        .map(|i| t.valid_temperature_deci_c(i).map_or_else(na, deci))
        .collect();
    let faults: Vec<String> = t.reported_faults.codes().map(|c| c.to_string()).collect();
    format!(
        "{state}  pack {} V  I {} A (wire sign)  cells {} V  NTC {} °C  SoC {} %  faults {}  boot {} rev {}",
        t.valid_pack_mv().map_or_else(na, milli),
        t.valid_pack_current_10ma().map_or_else(na, centi_from_10ma),
        cells.join(" "),
        ntcs.join(" "),
        t.valid_soc_centi_pct().map_or_else(na, centi),
        if faults.is_empty() {
            "none".to_string()
        } else {
            faults.join(" ")
        },
        t.boot_counter,
        t.config_revision,
    )
}

fn config(c: &Config) -> String {
    let content = if c.schema == SCHEMA {
        let broken = c.violations();
        match broken.first() {
            None => "content valid (§7)".to_string(),
            Some(first) => format!("{} rule(s) broken (§7), first: {first}", broken.len()),
        }
    } else {
        format!("schema {} not supported (Pi reads {SCHEMA})", c.schema)
    };
    format!(
        "boot {} rev {}  firmware {}  {}S{}P  {} mAh  {content}",
        c.boot_counter,
        c.config_revision,
        c.firmware,
        c.series_groups,
        c.parallel_cells,
        c.capacity_mah
    )
}

/// `12.345 s` since the start, right-aligned.
fn time(ms: u64) -> String {
    format!("{:>6}.{:03} s", ms / 1000, ms % 1000)
}

/// A duration as `3.0 s`.
fn seconds(ms: u64) -> String {
    format!("{}.{} s", ms / 1000, ms % 1000 / 100)
}

/// mV as `3.300`.
fn milli(mv: u16) -> String {
    format!("{}.{:03}", mv / 1000, mv % 1000)
}

/// 0.1 units as `25.3`, sign kept.
fn deci(v: i16) -> String {
    let sign = if v < 0 { "-" } else { "" };
    let a = v.unsigned_abs();
    format!("{sign}{}.{}", a / 10, a % 10)
}

/// 0.01 units as `75.50`.
fn centi(v: u16) -> String {
    format!("{}.{:02}", v / 100, v % 100)
}

/// A current in 10 mA counts as A with two decimals: -150 is `-1.50`.
fn centi_from_10ma(v: i16) -> String {
    let sign = if v < 0 { "-" } else { "" };
    format!("{sign}{}", centi(v.unsigned_abs()))
}

/// Up to 16 bytes as hex, then the printable ASCII (others as `.`).
fn hex_line(chunk: &[u8]) -> String {
    let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02X}")).collect();
    let text: String = chunk
        .iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                char::from(b)
            } else {
                '.'
            }
        })
        .collect();
    format!("            {:<47}  |{text}|", hex.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use protocol::frame::encode;
    use protocol::messages::{FaultBits, ResetResult, Validity};
    use protocol::reference::{self, CONFIG_PAYLOAD};

    /// The values of the corrected UART draft §10 TELEMETRY frame.
    fn sample() -> Telemetry {
        Telemetry {
            cell_mv: [3300; 4],
            pack_mv: 13_200,
            pack_current_10ma: -150,
            temperature_deci_c: [253, 254, 255, 0],
            state: McuState::Charging,
            reported_faults: FaultBits(0),
            validity: Validity(0x05FF),
            reserved: 0,
            boot_counter: 1,
            config_revision: 1,
            soc_centi_pct: 7550,
        }
    }

    fn telemetry_frame(sequence: u8) -> Vec<u8> {
        encode(MessageId::Telemetry, sequence, &sample().to_bytes()).unwrap()
    }

    fn joined(lines: &[String]) -> String {
        lines.join("\n")
    }

    #[test]
    fn dummy_text_shows_as_hex_and_text_and_is_skipped() {
        let mut probe = Probe::new(true);
        let lines = probe.on_bytes(1_000, b"Hello 1\r\n");
        assert_eq!(lines[0], "     1.000 s     9 B");
        assert!(
            lines[1].contains("48 65 6C 6C 6F 20 31 0D 0A"),
            "{}",
            lines[1]
        );
        assert!(lines[1].ends_with("|Hello 1..|"), "{}", lines[1]);
        assert_eq!(
            lines[2],
            "  rejected: 9 bytes skipped (not part of a valid frame)"
        );
        assert_eq!(lines.len(), 3);
    }

    #[test]
    fn a_long_read_wraps_at_16_bytes_per_hex_line() {
        let mut probe = Probe::new(true);
        let lines = probe.on_bytes(0, &[b'x'; 20]);
        assert!(lines[1].ends_with(&format!("|{}|", "x".repeat(16))));
        assert!(lines[2].ends_with("|xxxx|"));
    }

    #[test]
    fn without_hex_only_the_read_line_and_the_result_show() {
        let mut probe = Probe::new(false);
        let lines = probe.on_bytes(0, &telemetry_frame(0));
        assert_eq!(lines.len(), 2, "{}", joined(&lines));
        assert!(lines[1].starts_with("  TELEMETRY"));
    }

    #[test]
    fn the_time_since_the_previous_read_is_shown() {
        let mut probe = Probe::new(false);
        probe.on_bytes(1_000, b"a");
        let lines = probe.on_bytes(2_003, b"b");
        assert_eq!(lines[0], "     2.003 s     1 B  +1003 ms");
    }

    #[test]
    fn a_valid_telemetry_frame_is_decoded_with_wire_units() {
        let mut probe = Probe::new(true);
        let lines = probe.on_bytes(0, &telemetry_frame(0));
        let frame = lines.iter().find(|l| l.contains("TELEMETRY")).unwrap();
        assert_eq!(
            frame,
            "  TELEMETRY    #0    CHARGING  pack 13.200 V  I -1.50 A (wire sign)  \
             cells 3.300 3.300 3.300 3.300 V  NTC 25.3 25.4 25.5 N/A °C  SoC 75.50 %  \
             faults none  boot 1 rev 1"
        );
        assert!(!joined(&lines).contains("rejected"));
        assert_eq!(probe.stats().telemetry, 1);
    }

    #[test]
    fn invalid_fields_show_na_and_faults_are_listed() {
        let mut t = sample();
        t.state = McuState::EStop;
        t.validity = Validity(0);
        t.reported_faults = FaultBits((1 << 4) | (1 << 16) | (1 << 19)); // E05, E17, E20
        let bytes = encode(MessageId::FaultUpdate, 9, &t.to_bytes()).unwrap();
        let mut probe = Probe::new(false);
        let line = probe.on_bytes(0, &bytes).pop().unwrap();
        assert!(line.starts_with("  FAULT_UPDATE #9"), "{line}");
        assert!(line.contains("E-STOP  pack N/A V  I N/A A"), "{line}");
        assert!(
            line.contains("cells N/A N/A N/A N/A V  NTC N/A N/A N/A N/A °C  SoC N/A %"),
            "{line}"
        );
        assert!(line.contains("faults E05 E17 E20"), "{line}");
        assert_eq!(probe.stats().fault_updates, 1);
    }

    #[test]
    fn an_unknown_state_byte_is_shown() {
        let mut t = sample();
        t.state = McuState::Unknown(5);
        let bytes = encode(MessageId::Telemetry, 0, &t.to_bytes()).unwrap();
        let line = Probe::new(false).on_bytes(0, &bytes).pop().unwrap();
        assert!(line.contains("state 5?"), "{line}");
    }

    #[test]
    fn a_frame_split_over_two_reads_is_decoded_once() {
        let bytes = telemetry_frame(4);
        let mut probe = Probe::new(false);
        let first = probe.on_bytes(0, &bytes[..10]);
        assert_eq!(first.len(), 1, "{}", joined(&first));
        let second = probe.on_bytes(5, &bytes[10..]);
        assert!(
            second[1].starts_with("  TELEMETRY    #4"),
            "{}",
            joined(&second)
        );
        assert_eq!(second.len(), 2);
        assert_eq!(probe.parser_stats().frames, 1);
    }

    #[test]
    fn sequence_numbers_wrap_without_a_jump() {
        let mut probe = Probe::new(false);
        for (at, seq) in [(0, 254), (1_000, 255), (2_000, 0), (3_000, 1)] {
            let lines = probe.on_bytes(at, &telemetry_frame(seq));
            assert!(!joined(&lines).contains("sequence"), "{}", joined(&lines));
        }
        assert_eq!(probe.stats().sequence_jumps, 0);
    }

    #[test]
    fn a_sequence_jump_is_reported_with_the_missing_count() {
        let mut probe = Probe::new(false);
        probe.on_bytes(0, &telemetry_frame(0));
        let lines = probe.on_bytes(1_000, &telemetry_frame(3));
        assert_eq!(
            lines[1],
            "  sequence 0 -> 3: 2 frame(s) missing (lost, rejected, or the MCU restarted)"
        );
        assert!(lines[2].starts_with("  TELEMETRY    #3"));
        assert_eq!(probe.stats().sequence_jumps, 1);
        assert_eq!(probe.stats().frames_lost, 2);
    }

    #[test]
    fn a_crc_error_is_reported_and_no_frame_is_shown() {
        let mut bytes = telemetry_frame(0);
        *bytes.last_mut().unwrap() ^= 0xFF;
        let mut probe = Probe::new(false);
        let text = joined(&probe.on_bytes(0, &bytes));
        assert!(!text.contains("TELEMETRY"), "{text}");
        assert!(text.contains("rejected: 1 CRC error,"), "{text}");
        assert_eq!(probe.parser_stats().crc_errors, 1);
    }

    #[test]
    fn a_wrong_length_and_a_wrong_version_are_reported() {
        let mut probe = Probe::new(false);
        let mut short = telemetry_frame(0);
        short[4] = 37;
        let text = joined(&probe.on_bytes(0, &short));
        assert!(text.contains("1 wrong length"), "{text}");
        let mut old = telemetry_frame(1);
        old[2] = 0x02;
        let text = joined(&probe.on_bytes(10, &old));
        assert!(text.contains("1 wrong version (not 0x03)"), "{text}");
        assert!(!text.contains("wrong length"), "only what is new: {text}");
    }

    #[test]
    fn the_reference_config_is_decoded_and_valid() {
        let bytes = encode(MessageId::Config, 2, &CONFIG_PAYLOAD).unwrap();
        let mut probe = Probe::new(false);
        let line = probe.on_bytes(0, &bytes).pop().unwrap();
        assert_eq!(
            line,
            "  CONFIG       #2    boot 1 rev 1  firmware 0.0.0  4S3P  9600 mAh  content valid (§7)"
        );
        assert_eq!(probe.stats().configs, 1);
    }

    #[test]
    fn a_config_with_broken_rules_says_how_many() {
        let mut config = reference::config();
        config.series_groups = 5;
        let bytes = encode(MessageId::Config, 0, &config.to_bytes()).unwrap();
        let line = Probe::new(false).on_bytes(0, &bytes).pop().unwrap();
        assert!(line.contains("rule(s) broken (§7), first: "), "{line}");
    }

    #[test]
    fn an_unsupported_config_schema_is_named() {
        let mut config = reference::config();
        config.schema = 2;
        let bytes = encode(MessageId::Config, 0, &config.to_bytes()).unwrap();
        let line = Probe::new(false).on_bytes(0, &bytes).pop().unwrap();
        assert!(
            line.ends_with("schema 2 not supported (Pi reads 1)"),
            "{line}"
        );
    }

    #[test]
    fn a_reset_ack_is_decoded() {
        let ack = ResetAck {
            request_id: 7,
            boot_counter: 1,
            config_revision: 1,
            result: ResetResult::Accepted,
        };
        let bytes = encode(MessageId::ResetAck, 0, &ack.to_bytes()).unwrap();
        let mut probe = Probe::new(false);
        let line = probe.on_bytes(0, &bytes).pop().unwrap();
        assert!(
            line.ends_with("request 7, result Accepted, boot 1 rev 1"),
            "{line}"
        );
        assert_eq!(probe.stats().reset_acks, 1);
    }

    #[test]
    fn a_silence_is_reported_once_at_the_link_timeout_then_its_end() {
        let mut probe = Probe::new(false);
        probe.on_bytes(1_000, b"x");
        assert_eq!(probe.on_idle(3_999), None);
        assert_eq!(
            probe.on_idle(4_000).unwrap(),
            "     4.000 s  no data for 3.0 s: the core would now show \"BMS communication lost\" (S8.12)"
        );
        assert_eq!(probe.on_idle(6_000), None, "reported once");
        let lines = probe.on_bytes(8_400, b"y");
        assert_eq!(lines[0], "     8.400 s  data again after 7.4 s");
        assert_eq!(probe.stats().silences, 1);
        assert_eq!(probe.stats().longest_gap_ms, 7_400);
        assert_eq!(probe.on_idle(9_000), None);
        assert!(
            probe.on_idle(11_400).is_some(),
            "a second silence counts again"
        );
        assert_eq!(probe.stats().silences, 2);
    }

    #[test]
    fn no_data_at_all_gives_one_set_up_hint() {
        let mut probe = Probe::new(false);
        assert_eq!(probe.on_idle(NO_DATA_HINT_MS - 1), None);
        let hint = probe.on_idle(NO_DATA_HINT_MS).unwrap();
        assert!(
            hint.contains("no data yet: check MCU TX to Pi pin 10"),
            "{hint}"
        );
        assert_eq!(probe.on_idle(60_000), None);
    }

    #[test]
    fn an_empty_read_changes_nothing() {
        let mut probe = Probe::new(true);
        assert!(probe.on_bytes(0, &[]).is_empty());
        assert_eq!(probe.stats(), ProbeStats::default());
    }

    #[test]
    fn the_summary_adds_everything_up() {
        let mut probe = Probe::new(false);
        probe.on_bytes(0, b"junk");
        probe.on_bytes(1_000, &telemetry_frame(0));
        probe.on_bytes(2_000, &telemetry_frame(2));
        probe.on_idle(5_000);
        assert_eq!(
            probe.summary(),
            [
                "received   96 bytes in 3 reads",
                "frames     2 valid: 2 TELEMETRY, 0 FAULT_UPDATE, 0 CONFIG, 0 RESET_ACK",
                "rejected   0 CRC, 0 length, 0 version, 0 id; 4 bytes skipped",
                "sequence   1 jumps, 1 frames missing",
                "silences   1 of 3.0 s or more; longest gap 1.0 s",
                "TELEMETRY  every 1000 to 1000 ms; 0 intervals outside 1 s ± 10 % (S5.8)",
            ]
        );
    }

    #[test]
    fn telemetry_intervals_outside_1_s_plus_minus_10_percent_are_flagged() {
        let mut probe = Probe::new(false);
        let mut flagged = Vec::new();
        for (seq, at) in [(0, 0), (1, 1_000), (2, 2_100), (3, 2_999), (4, 4_250)] {
            let lines = probe.on_bytes(at, &telemetry_frame(seq));
            flagged.extend(lines.into_iter().filter(|l| l.contains("interval")));
        }
        // 1000 and 1100 ms are inside (1100 is the edge), 899 and 1251 outside.
        assert_eq!(
            flagged,
            [
                "  TELEMETRY interval 899 ms: outside 1 s ± 10 % (S5.8)",
                "  TELEMETRY interval 1251 ms: outside 1 s ± 10 % (S5.8)",
            ]
        );
        let s = probe.stats();
        assert_eq!(s.telemetry_interval_ms, Some((899, 1_251)));
        assert_eq!(s.telemetry_off_period, 2);
    }

    #[test]
    fn other_frames_do_not_count_as_telemetry_intervals() {
        let mut probe = Probe::new(false);
        probe.on_bytes(0, &telemetry_frame(0));
        let config = encode(MessageId::Config, 1, &CONFIG_PAYLOAD).unwrap();
        probe.on_bytes(300, &config);
        probe.on_bytes(1_000, &telemetry_frame(2));
        assert_eq!(probe.stats().telemetry_interval_ms, Some((1_000, 1_000)));
        assert_eq!(
            probe.summary().last().unwrap(),
            "TELEMETRY  every 1000 to 1000 ms; 0 intervals outside 1 s ± 10 % (S5.8)"
        );
        assert_eq!(
            Probe::new(false).summary().last().unwrap(),
            "TELEMETRY  fewer than 2 frames, no interval"
        );
    }

    #[test]
    fn number_formats_keep_the_sign_and_the_decimals() {
        assert_eq!(deci(-5), "-0.5");
        assert_eq!(deci(-123), "-12.3");
        assert_eq!(centi_from_10ma(-1), "-0.01");
        assert_eq!(centi_from_10ma(250), "2.50");
        assert_eq!(milli(3_005), "3.005");
        assert_eq!(seconds(12_345), "12.3 s");
        assert_eq!(time(61_005), "    61.005 s");
    }
}
