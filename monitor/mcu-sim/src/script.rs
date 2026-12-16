//! The scenario language: one step per line, `#` starts a comment. The
//! reference is in `mcu-sim/README.md`; [`parse`] turns a file into a
//! [`Scenario`].

use protocol::messages::McuState;
use std::fmt;
use std::time::Duration;

/// How long an `expect` waits for its condition when the line gives no
/// `within`.
pub const DEFAULT_WITHIN: Duration = Duration::from_secs(3);

/// A parsed scenario file.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    pub title: String,
    /// The requirement ids the scenario checks (`covers S2.4 S8.12`).
    pub covers: Vec<String>,
    pub steps: Vec<Line>,
}

impl Scenario {
    /// Raises every check's wait that is shorter than `floor` to `floor`,
    /// for a slow SD card (`run --min-within`). A check still passes as soon
    /// as its condition holds, so only a deadline that would fail changes.
    /// Returns how many waits were raised.
    pub fn min_within(&mut self, floor: Duration) -> usize {
        let mut raised = 0;
        for line in &mut self.steps {
            if let Step::Expect { within, .. } = &mut line.step
                && *within < floor
            {
                *within = floor;
                raised += 1;
            }
        }
        raised
    }

    /// Whether any step starts, stops or kills the core.
    pub fn controls_core(&self) -> bool {
        self.steps.iter().any(|l| matches!(l.step, Step::Core(_)))
    }

    /// Whether any step reads the core's database or log.
    pub fn reads_core(&self) -> bool {
        self.steps.iter().any(|l| {
            matches!(
                l.step,
                Step::Expect {
                    check: Check::Event(_)
                        | Check::NoEvent(_)
                        | Check::Snapshot { .. }
                        | Check::Integrity
                        | Check::Log(_),
                    ..
                }
            )
        })
    }
}

/// One step with where it came from, for the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub number: usize,
    pub text: String,
    pub step: Step,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Core(CoreAction),
    Mcu(McuAction),
    /// TELEMETRY every second on or off.
    Telemetry(bool),
    /// `true` = connected; a cut link loses every frame both ways.
    Link(bool),
    /// Bytes of line noise.
    Garbage(usize),
    /// One TELEMETRY with a broken CRC.
    BadCrc,
    Set(Setting),
    /// Sets or clears a reported fault bit; a change sends `FAULT_UPDATE`.
    Fault {
        code: u8,
        on: bool,
    },
    Wait(Duration),
    Expect {
        check: Check,
        within: Duration,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreAction {
    Start,
    /// SIGTERM, then a clean exit.
    Stop,
    /// SIGKILL: a crash.
    Kill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McuAction {
    /// The CONFIG the MCU sends once after a reset (UART draft §8).
    Boot,
    /// Next `boot_counter`, then as `Boot`.
    Restart,
    /// Next `config_revision`: TELEMETRY carries the new identity.
    Revision,
    /// `false` makes the CONFIG break a content rule (five series groups).
    ConfigValid(bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    State(McuState),
    /// Positive = charging (the wire sign is the other way, E5.8).
    CurrentA(f64),
    CellsMv([u16; 4]),
    /// NTC 1–4 (index 0–3); `None` = not valid.
    Ntc {
        index: usize,
        deci_c: Option<i16>,
    },
    SocPct(f64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    /// The newest HEARTBEAT since the last action carries the MCU identity
    /// (`true`) or identity zero (`false`).
    Heartbeat {
        accepted: bool,
    },
    /// A message from the Pi since the last action.
    Heard(Heard),
    /// No frame from the Pi for this long.
    Silent(Duration),
    Event(EventMatch),
    /// No stored event matches, checked once.
    NoEvent(EventMatch),
    /// The newest snapshot of this fault reaches `before` back from the
    /// raise and has 1 s rows to `after` past it.
    Snapshot {
        code: u8,
        before: Before,
        after: Duration,
    },
    /// `PRAGMA integrity_check` of the core's database.
    Integrity,
    /// The core's stderr contains this text.
    Log(String),
}

/// How far a fault snapshot reaches back before the raise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Before {
    /// Its first row is at least this long before the raise: the full
    /// window from the ring buffer (`before 55s`).
    AtLeast(Duration),
    /// Its first row is at most this long before the raise: all that a
    /// ring buffer filled since start-up holds (`before at most 15s`).
    AtMost(Duration),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Heard {
    ConfigRequest,
    ConfigAck { accepted: bool },
    Heartbeat,
}

/// Which stored events an `expect event` line means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventMatch {
    pub name: EventName,
    /// `Some(true)` = not cleared yet, `Some(false)` = cleared.
    pub open: Option<bool>,
    /// As stored: CRITICAL, PROTECTION, LATCHED, WARNING, INFO.
    pub severity: Option<String>,
    /// Text the detail must contain.
    pub detail: Option<String>,
    /// Has a fault snapshot.
    pub snapshot: bool,
    /// Exactly this many; without it, at least one.
    pub count: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventName {
    /// A fault code, E01–E32.
    Code(u8),
    /// A system event type as stored (`STARTUP`, `LOG_GAP`, …).
    System(String),
}

impl fmt::Display for EventName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EventName::Code(n) => write!(f, "E{n:02}"),
            EventName::System(s) => f.write_str(s),
        }
    }
}

/// The system event types `bess-core` stores (`SystemType`), so a typo in
/// a script is caught when it is parsed, not after a timeout.
const SYSTEM_TYPES: [&str; 18] = [
    "STARTUP",
    "SHUTDOWN",
    "LOG_GAP",
    "STATE_CHANGE",
    "MCU_RESTART",
    "CONFIG_CHANGE",
    "CONFIG_ACCEPTED",
    "CONFIG_REJECTED",
    "FW_CHANGE",
    "FAULT_RESET",
    "TIME_INVALID",
    "TIME_ADJUSTED",
    "PIN_LOCK",
    "SNAPSHOT_DELETED",
    "BACKUP_FAILED",
    "FAN_CTRL_RESET",
    "FRAMES_LOST",
    "FAN_REENABLED",
];

const SEVERITIES: [&str; 5] = ["CRITICAL", "PROTECTION", "LATCHED", "WARNING", "INFO"];

/// A line that does not parse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub line: usize,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for ParseError {}

/// Parses a scenario file. The first statement must be `scenario <title>`.
///
/// # Errors
///
/// The first line that does not parse.
pub fn parse(text: &str) -> Result<Scenario, ParseError> {
    let mut title = None;
    let mut covers = Vec::new();
    let mut steps = Vec::new();
    for (i, raw) in text.lines().enumerate() {
        let number = i + 1;
        let err = |message: String| ParseError {
            line: number,
            message,
        };
        let code = strip_comment(raw).trim();
        if code.is_empty() {
            continue;
        }
        let words = tokens(code).map_err(err)?;
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        match words[0] {
            "scenario" => {
                if title.is_some() {
                    return Err(err("a second `scenario` line".into()));
                }
                let rest = code["scenario".len()..].trim();
                if rest.is_empty() {
                    return Err(err("`scenario` needs a title".into()));
                }
                title = Some(rest.to_owned());
            }
            _ if title.is_none() => {
                return Err(err("the first line must be `scenario <title>`".into()));
            }
            "covers" => covers.extend(words[1..].iter().map(|s| (*s).to_owned())),
            _ => steps.push(Line {
                number,
                text: code.to_owned(),
                step: step(&words).map_err(err)?,
            }),
        }
    }
    let title = title.ok_or_else(|| ParseError {
        line: 0,
        message: "no `scenario <title>` line".into(),
    })?;
    Ok(Scenario {
        title,
        covers,
        steps,
    })
}

/// The line without a `#` comment; a `#` inside double quotes is text.
fn strip_comment(line: &str) -> &str {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &line[..i],
            _ => {}
        }
    }
    line
}

/// Words split at spaces; `"a b"` is one word without its quotes.
fn tokens(line: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut quoted = false;
    let mut in_word = false;
    for c in line.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                in_word = true;
            }
            c if c.is_whitespace() && !quoted => {
                if in_word {
                    out.push(std::mem::take(&mut word));
                    in_word = false;
                }
            }
            c => {
                word.push(c);
                in_word = true;
            }
        }
    }
    if quoted {
        return Err("unclosed quote".into());
    }
    if in_word {
        out.push(word);
    }
    Ok(out)
}

fn step(words: &[&str]) -> Result<Step, String> {
    match words {
        ["core", "start"] => Ok(Step::Core(CoreAction::Start)),
        ["core", "stop"] => Ok(Step::Core(CoreAction::Stop)),
        ["core", "kill"] => Ok(Step::Core(CoreAction::Kill)),
        ["mcu", "boot"] => Ok(Step::Mcu(McuAction::Boot)),
        ["mcu", "restart"] => Ok(Step::Mcu(McuAction::Restart)),
        ["mcu", "revision"] => Ok(Step::Mcu(McuAction::Revision)),
        ["mcu", "config", "valid"] => Ok(Step::Mcu(McuAction::ConfigValid(true))),
        ["mcu", "config", "invalid"] => Ok(Step::Mcu(McuAction::ConfigValid(false))),
        ["telemetry", on] => on_off(on).map(Step::Telemetry),
        ["link", "cut"] => Ok(Step::Link(false)),
        ["link", "restore"] => Ok(Step::Link(true)),
        ["send", "garbage", n] => number::<usize>(n).map(Step::Garbage),
        ["send", "bad-crc"] => Ok(Step::BadCrc),
        ["set", rest @ ..] => setting(rest).map(Step::Set),
        ["fault", on, code] => Ok(Step::Fault {
            code: fault_code(code)?,
            on: on_off(on)?,
        }),
        ["wait", d] => duration(d).map(Step::Wait),
        ["expect", rest @ ..] => expect(rest),
        _ => Err(format!("unknown step `{}`", words.join(" "))),
    }
}

fn on_off(word: &str) -> Result<bool, String> {
    match word {
        "on" => Ok(true),
        "off" => Ok(false),
        other => Err(format!("`on` or `off`, not `{other}`")),
    }
}

fn setting(words: &[&str]) -> Result<Setting, String> {
    match words {
        ["state", s] => Ok(Setting::State(match *s {
            "idle" => McuState::Idle,
            "charging" => McuState::Charging,
            "discharging" => McuState::Discharging,
            "fault" => McuState::Fault,
            "estop" => McuState::EStop,
            other => return Err(format!("unknown state `{other}`")),
        })),
        ["current", a] => number(a).map(Setting::CurrentA),
        ["cells", a, b, c, d] => Ok(Setting::CellsMv([
            number(a)?,
            number(b)?,
            number(c)?,
            number(d)?,
        ])),
        ["ntc", n, value] => {
            let index = match number::<usize>(n)? {
                n @ 1..=4 => n - 1,
                n => return Err(format!("NTC 1-4, not {n}")),
            };
            let deci_c = if *value == "invalid" {
                None
            } else {
                Some(deci(number(value)?)?)
            };
            Ok(Setting::Ntc { index, deci_c })
        }
        ["soc", pct] => match number::<f64>(pct)? {
            p if (0.0..=100.0).contains(&p) => Ok(Setting::SocPct(p)),
            p => Err(format!("SoC 0-100 %, not {p}")),
        },
        _ => Err(format!("unknown setting `set {}`", words.join(" "))),
    }
}

/// °C to the wire's 0.1 °C.
fn deci(celsius: f64) -> Result<i16, String> {
    let d = (celsius * 10.0).round();
    if (f64::from(i16::MIN)..=f64::from(i16::MAX)).contains(&d) {
        #[expect(clippy::cast_possible_truncation, reason = "range checked above")]
        let d = d as i16;
        Ok(d)
    } else {
        Err(format!("{celsius} °C is out of range"))
    }
}

fn expect(words: &[&str]) -> Result<Step, String> {
    // A trailing `within <duration>` sets the wait.
    let (words, within) = match words {
        [rest @ .., "within", d] => (rest, duration(d)?),
        _ => (words, DEFAULT_WITHIN),
    };
    let check = match words {
        ["heartbeat", "accepted"] => Check::Heartbeat { accepted: true },
        ["heartbeat", "waiting"] => Check::Heartbeat { accepted: false },
        ["heard", "config-request"] => Check::Heard(Heard::ConfigRequest),
        ["heard", "heartbeat"] => Check::Heard(Heard::Heartbeat),
        ["heard", "config-ack", "accepted"] => Check::Heard(Heard::ConfigAck { accepted: true }),
        ["heard", "config-ack", "rejected"] => Check::Heard(Heard::ConfigAck { accepted: false }),
        ["silent", d] => Check::Silent(duration(d)?),
        ["event", rest @ ..] => Check::Event(event_match(rest)?),
        ["no", "event", rest @ ..] => {
            let m = event_match(rest)?;
            if m.count.is_some() {
                return Err("`expect no event` takes no `count`".into());
            }
            Check::NoEvent(m)
        }
        ["snapshot", code, "before", "at", "most", b, "after", a] => Check::Snapshot {
            code: fault_code(code)?,
            before: Before::AtMost(duration(b)?),
            after: duration(a)?,
        },
        ["snapshot", code, "before", b, "after", a] => Check::Snapshot {
            code: fault_code(code)?,
            before: Before::AtLeast(duration(b)?),
            after: duration(a)?,
        },
        ["integrity"] => Check::Integrity,
        ["log", text] => Check::Log((*text).to_owned()),
        _ => return Err(format!("unknown check `expect {}`", words.join(" "))),
    };
    Ok(Step::Expect { check, within })
}

fn event_match(words: &[&str]) -> Result<EventMatch, String> {
    let Some((name, mut rest)) = words.split_first() else {
        return Err("`expect event` needs a code (E05) or a system type (STARTUP)".into());
    };
    let name = if name.starts_with('E') && name[1..].chars().all(|c| c.is_ascii_digit()) {
        EventName::Code(fault_code(name)?)
    } else if SYSTEM_TYPES.contains(name) {
        EventName::System((*name).to_owned())
    } else {
        return Err(format!("unknown event `{name}`"));
    };
    let mut m = EventMatch {
        name,
        open: None,
        severity: None,
        detail: None,
        snapshot: false,
        count: None,
    };
    while let Some((word, tail)) = rest.split_first() {
        rest = tail;
        let mut value = || -> Result<&str, String> {
            let (v, tail) = rest
                .split_first()
                .ok_or_else(|| format!("`{word}` needs a value"))?;
            rest = tail;
            Ok(v)
        };
        match *word {
            "open" => m.open = Some(true),
            "cleared" => m.open = Some(false),
            "snapshot" => m.snapshot = true,
            "severity" => {
                let s = value()?;
                if !SEVERITIES.contains(&s) {
                    return Err(format!("unknown severity `{s}`"));
                }
                m.severity = Some(s.to_owned());
            }
            "detail" => m.detail = Some(value()?.to_owned()),
            "count" => m.count = Some(number(value()?)?),
            other => return Err(format!("unknown event option `{other}`")),
        }
    }
    Ok(m)
}

/// `E05` or `E5`: a fault bit, 1–32.
fn fault_code(word: &str) -> Result<u8, String> {
    let n = word
        .strip_prefix('E')
        .and_then(|d| d.parse::<u8>().ok())
        .ok_or_else(|| format!("a fault code like E05, not `{word}`"))?;
    if (1..=32).contains(&n) {
        Ok(n)
    } else {
        Err(format!("fault codes are E01-E32, not `{word}`"))
    }
}

/// `250ms`, `5s` or `2m`.
pub fn duration(word: &str) -> Result<Duration, String> {
    let bad = || format!("a duration like 500ms, 5s or 2m, not `{word}`");
    let (digits, unit): (String, String) = word.chars().partition(char::is_ascii_digit);
    if digits.is_empty() || !word.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(bad());
    }
    let n: u64 = digits.parse().map_err(|_| bad())?;
    if !word.ends_with(unit.as_str()) {
        return Err(bad());
    }
    match unit.as_str() {
        "ms" => Ok(Duration::from_millis(n)),
        "s" => Ok(Duration::from_secs(n)),
        "m" => Ok(Duration::from_secs(n * 60)),
        _ => Err(bad()),
    }
}

fn number<T: std::str::FromStr>(word: &str) -> Result<T, String> {
    word.parse().map_err(|_| format!("not a number: `{word}`"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn steps(text: &str) -> Vec<Step> {
        parse(&format!("scenario t\n{text}"))
            .unwrap()
            .steps
            .into_iter()
            .map(|l| l.step)
            .collect()
    }

    fn error(text: &str) -> String {
        parse(&format!("scenario t\n{text}")).unwrap_err().message
    }

    #[test]
    fn header_title_covers_and_comments() {
        let s = parse(
            "# comment\n\nscenario Link loss # and back\ncovers S8.12 S5.8\ncovers S10.17\nwait 1s\n",
        )
        .unwrap();
        assert_eq!(s.title, "Link loss");
        assert_eq!(s.covers, ["S8.12", "S5.8", "S10.17"]);
        assert_eq!(s.steps.len(), 1);
        assert_eq!(s.steps[0].number, 6);
        assert_eq!(s.steps[0].text, "wait 1s");
    }

    #[test]
    fn scenario_line_comes_first_and_once() {
        assert_eq!(parse("wait 1s").unwrap_err().line, 1);
        assert_eq!(parse("").unwrap_err().line, 0);
        assert!(
            parse("scenario a\nscenario b")
                .unwrap_err()
                .message
                .contains("second")
        );
        assert!(parse("scenario").is_err());
    }

    #[test]
    fn actions() {
        assert_eq!(
            steps(
                "core start\ncore stop\ncore kill\nmcu boot\nmcu restart\nmcu revision\n\
                 mcu config invalid\nmcu config valid\ntelemetry on\ntelemetry off\nlink cut\n\
                 link restore\nsend garbage 40\nsend bad-crc\nfault on E05\nfault off E8\nwait 250ms"
            ),
            [
                Step::Core(CoreAction::Start),
                Step::Core(CoreAction::Stop),
                Step::Core(CoreAction::Kill),
                Step::Mcu(McuAction::Boot),
                Step::Mcu(McuAction::Restart),
                Step::Mcu(McuAction::Revision),
                Step::Mcu(McuAction::ConfigValid(false)),
                Step::Mcu(McuAction::ConfigValid(true)),
                Step::Telemetry(true),
                Step::Telemetry(false),
                Step::Link(false),
                Step::Link(true),
                Step::Garbage(40),
                Step::BadCrc,
                Step::Fault { code: 5, on: true },
                Step::Fault { code: 8, on: false },
                Step::Wait(Duration::from_millis(250)),
            ]
        );
    }

    #[test]
    fn settings() {
        assert_eq!(
            steps(
                "set state estop\nset current -8.5\nset cells 3300 3310 3290 3305\n\
                 set ntc 1 25.4\nset ntc 4 invalid\nset soc 42.5"
            ),
            [
                Step::Set(Setting::State(McuState::EStop)),
                Step::Set(Setting::CurrentA(-8.5)),
                Step::Set(Setting::CellsMv([3300, 3310, 3290, 3305])),
                Step::Set(Setting::Ntc {
                    index: 0,
                    deci_c: Some(254)
                }),
                Step::Set(Setting::Ntc {
                    index: 3,
                    deci_c: None
                }),
                Step::Set(Setting::SocPct(42.5)),
            ]
        );
        assert!(error("set ntc 5 20").contains("NTC 1-4"));
        assert!(error("set soc 101").contains("0-100"));
        assert!(error("set state sleeping").contains("sleeping"));
        assert!(error("set cells 1 2 3").contains("unknown setting"));
        assert!(error("set ntc 1 9999").contains("out of range"));
    }

    #[test]
    fn expectations() {
        assert_eq!(
            steps(
                "expect heartbeat accepted\nexpect heartbeat waiting within 5s\n\
                 expect heard config-request\nexpect heard config-ack rejected within 2s\n\
                 expect silent 4s\nexpect integrity\nexpect log \"frames lost\"\n\
                 expect snapshot E05 before 55s after 55s within 20s\n\
                 expect snapshot E07 before at most 15s after 0s"
            ),
            [
                Step::Expect {
                    check: Check::Heartbeat { accepted: true },
                    within: DEFAULT_WITHIN
                },
                Step::Expect {
                    check: Check::Heartbeat { accepted: false },
                    within: Duration::from_secs(5)
                },
                Step::Expect {
                    check: Check::Heard(Heard::ConfigRequest),
                    within: DEFAULT_WITHIN
                },
                Step::Expect {
                    check: Check::Heard(Heard::ConfigAck { accepted: false }),
                    within: Duration::from_secs(2)
                },
                Step::Expect {
                    check: Check::Silent(Duration::from_secs(4)),
                    within: DEFAULT_WITHIN
                },
                Step::Expect {
                    check: Check::Integrity,
                    within: DEFAULT_WITHIN
                },
                Step::Expect {
                    check: Check::Log("frames lost".into()),
                    within: DEFAULT_WITHIN
                },
                Step::Expect {
                    check: Check::Snapshot {
                        code: 5,
                        before: Before::AtLeast(Duration::from_secs(55)),
                        after: Duration::from_secs(55)
                    },
                    within: Duration::from_secs(20)
                },
                Step::Expect {
                    check: Check::Snapshot {
                        code: 7,
                        before: Before::AtMost(Duration::from_secs(15)),
                        after: Duration::ZERO
                    },
                    within: DEFAULT_WITHIN
                },
            ]
        );
    }

    #[test]
    fn event_matches() {
        let parsed = steps(
            "expect event LOG_GAP open severity INFO detail \"clean: # not a comment\" \
             snapshot count 2 within 1s",
        );
        let [
            Step::Expect {
                check: Check::Event(m),
                within,
            },
        ] = &parsed[..]
        else {
            panic!()
        };
        assert_eq!(*within, Duration::from_secs(1));
        assert_eq!(
            *m,
            EventMatch {
                name: EventName::System("LOG_GAP".into()),
                open: Some(true),
                severity: Some("INFO".into()),
                detail: Some("clean: # not a comment".into()),
                snapshot: true,
                count: Some(2),
            }
        );
        let parsed = steps("expect no event E13 cleared");
        let [
            Step::Expect {
                check: Check::NoEvent(m),
                ..
            },
        ] = &parsed[..]
        else {
            panic!()
        };
        assert_eq!(m.name, EventName::Code(13));
        assert_eq!(m.open, Some(false));
        assert!(error("expect event STARTED").contains("unknown event"));
        assert!(error("expect event E05 severity HIGH").contains("severity"));
        assert!(error("expect event E05 count").contains("needs a value"));
        assert!(error("expect no event E05 count 1").contains("count"));
        assert!(error("expect event E33").contains("E01-E32"));
        assert!(error("expect event E05 loudly").contains("loudly"));
    }

    #[test]
    fn durations() {
        assert_eq!(duration("500ms"), Ok(Duration::from_millis(500)));
        assert_eq!(duration("5s"), Ok(Duration::from_secs(5)));
        assert_eq!(duration("2m"), Ok(Duration::from_secs(120)));
        for bad in ["5", "s", "1.5s", "5h", "s5", "5s5", ""] {
            assert!(duration(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn errors_name_the_line() {
        let e = parse("scenario t\nwait 1s\nfly away\n").unwrap_err();
        assert_eq!(e.line, 3);
        assert!(e.to_string().starts_with("line 3: unknown step"));
        assert!(error("expect heard \"unclosed").contains("unclosed"));
        assert!(error("telemetry maybe").contains("`on` or `off`"));
    }

    #[test]
    fn min_within_raises_only_shorter_waits() {
        let mut s = parse(
            "scenario t\nexpect event E05 within 1s\nexpect event E06\n\
             expect event STARTUP within 5s\nexpect silent 2s\nwait 1s",
        )
        .unwrap();
        assert_eq!(s.min_within(Duration::from_secs(3)), 1);
        let waits: Vec<Option<Duration>> = s
            .steps
            .iter()
            .map(|l| match l.step {
                Step::Expect { within, .. } => Some(within),
                _ => None,
            })
            .collect();
        assert_eq!(
            waits,
            [
                Some(Duration::from_secs(3)),
                Some(DEFAULT_WITHIN),
                Some(Duration::from_secs(5)),
                Some(DEFAULT_WITHIN),
                None,
            ]
        );
    }

    #[test]
    fn what_a_scenario_needs() {
        let s = parse("scenario t\nmcu boot\nexpect heartbeat accepted").unwrap();
        assert!(!s.controls_core());
        assert!(!s.reads_core());
        let s = parse("scenario t\ncore start\nexpect event STARTUP").unwrap();
        assert!(s.controls_core());
        assert!(s.reads_core());
    }
}
