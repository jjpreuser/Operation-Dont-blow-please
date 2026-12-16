//! Admin (D14 §3.6; DD-103, DD-105): a PIN keypad (4–6 digits, 5 tries,
//! then locked for 5 minutes, S9.12), then a session with the actions,
//! each confirmed in a dialog, and the Service sub-page. The session ends
//! on Lock, on leaving the page and after 2 minutes without a touch.
//!
//! The PIN check, the session and the actions belong to `api_server`
//! (D14 §5), which is not written yet. Until then this preview keeps the
//! PIN in memory (first PIN 0000, DD-105) and the actions that need the API
//! say so instead of acting. "Export CSV to USB" works: it writes to the
//! preview's exports folder, which stands in for the stick. "Close
//! application" works too (DD-113): it closes the window, and the app stops
//! the core as SIGTERM does.

#![expect(
    clippy::many_single_char_names,
    reason = "drawing code: k is the kit; x, y, w, h are geometry; s and l the sample and its levels"
)]

use super::kit::{self, Btn, Icon, Kit};
use super::{Ctx, at};
use crate::export::{self, Sources};
use bess_core::csv::Format;
use bess_core::faults::Severity;
use bess_core::history::Tier;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Id, Order, Pos2, Rect, Sense, Shape, Stroke, Ui,
    Vec2, pos2, vec2,
};
use std::time::{Duration, Instant};

/// The session ends after this long without a touch (DD-103).
pub const SESSION_IDLE: Duration = Duration::from_mins(2);
/// Locked for this long after [`TRIES`] wrong PINs (S9.12).
const LOCK_FOR: Duration = Duration::from_mins(5);
const TRIES: u8 = 5;
/// The first PIN (DD-105).
const FIRST_PIN: &str = "0000";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    FaultReset,
    SohReset,
    Shutdown,
    /// Closes the app; the Pi stays on (DD-113).
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Modal {
    Confirm(Action),
    /// Change PIN: step 0 current, 1 new, 2 new again.
    Pin {
        step: u8,
        entered: String,
        first: String,
        note: String,
    },
    Export {
        span: usize,
        tier: usize,
        dutch: bool,
    },
}

/// The Admin state: the PIN, tries and lock, and the session.
pub struct State {
    pin: String,
    entered: String,
    tries_left: u8,
    /// Wrong tries since the last login, for the Change PIN row.
    wrong_since_login: u8,
    locked_until: Option<Instant>,
    pub open: bool,
    pub service: bool,
    modal: Option<Modal>,
    /// "Close application" was confirmed; the screen closes the window.
    quit: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            pin: FIRST_PIN.to_owned(),
            entered: String::new(),
            tries_left: TRIES,
            wrong_since_login: 0,
            locked_until: None,
            open: false,
            service: false,
            modal: None,
            quit: false,
        }
    }
}

impl State {
    /// Whether "Close application" was confirmed since the last call.
    pub fn take_quit(&mut self) -> bool {
        std::mem::take(&mut self.quit)
    }

    /// A confirmed action: closes the dialog; Close also asks the screen
    /// to close the window.
    fn confirmed(&mut self, action: Action) {
        self.modal = None;
        if action == Action::Close {
            self.quit = true;
        }
    }

    /// Ends the session; returns whether one was open.
    pub fn close(&mut self) -> bool {
        let was = self.open;
        self.open = false;
        self.service = false;
        self.modal = None;
        self.entered.clear();
        was
    }

    /// Demo panel: clears the PIN lock and the tries.
    pub fn clear_lock(&mut self) {
        self.locked_until = None;
        self.tries_left = TRIES;
    }

    fn lock_left(&self) -> Option<Duration> {
        self.locked_until
            .and_then(|t| t.checked_duration_since(Instant::now()))
            .filter(|d| !d.is_zero())
    }
}

/// A keypad key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Digit(char),
    Back,
    Ok,
}

/// m:ss.
fn mm_ss(d: Duration) -> String {
    let s = d.as_secs() + u64::from(d.subsec_nanos() > 0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// The keypad block (mockup `keypad`): title, dots and note on the left,
/// 3 × 4 keys of 140 × 108 on the right; returns the tapped key.
fn keypad(
    k: &mut Kit,
    area: Rect,
    title: &str,
    entered: usize,
    note: &str,
    lock_left: Option<Duration>,
    salt: &str,
) -> Option<Key> {
    let pad = Rect::from_min_size(
        pos2(area.right() - 30.0 - 448.0, area.center().y - 237.0),
        vec2(448.0, 474.0),
    );
    let x = area.left() + 30.0;
    let mut y = area.center().y - 90.0;
    k.text(pos2(x, y), Align2::LEFT_TOP, title, 36.0, kit::TEXT);
    y += 64.0;
    for i in 0..6 {
        let c = pos2(x + 14.0 + 48.0 * kit::len_f32(i), y + 14.0);
        if i < entered {
            k.painter().circle_filled(c, 14.0, kit::TEXT);
        } else {
            k.painter()
                .circle_stroke(c, 12.5, Stroke::new(3.0, kit::DIM));
        }
    }
    y += 52.0;
    if let Some(left) = lock_left {
        k.text(
            pos2(x, y),
            Align2::LEFT_TOP,
            "Locked after 5 wrong PINs",
            32.0,
            kit::RED,
        );
        k.text(
            pos2(x, y + 44.0),
            Align2::LEFT_TOP,
            &mm_ss(left),
            72.0,
            kit::TEXT,
        );
        y += 140.0;
    }
    k.text_wrap(pos2(x, y), note, 26.0, kit::DIM, pad.left() - x - 30.0);

    let keys = ['1', '2', '3', '4', '5', '6', '7', '8', '9', '<', '0', '>'];
    let mut tapped = None;
    for (i, c) in keys.into_iter().enumerate() {
        let r = Rect::from_min_size(
            pad.min + vec2(154.0 * kit::len_f32(i % 3), 122.0 * kit::len_f32(i / 3)),
            vec2(140.0, 108.0),
        );
        let key = match c {
            '<' => Key::Back,
            '>' => Key::Ok,
            d => Key::Digit(d),
        };
        let response = k.tap(r, (salt, i));
        let locked = lock_left.is_some();
        let mut fill = if key == Key::Ok { kit::BLUE } else { kit::TILE };
        if response.is_pointer_button_down_on() && !locked {
            fill = fill.linear_multiply(1.3);
        }
        let a = if locked { 0.25 } else { 1.0 };
        k.rect(r, 18, kit::alpha(fill, a));
        let colour = kit::alpha(kit::TEXT, a);
        match key {
            Key::Digit(d) => {
                k.text(
                    r.center(),
                    Align2::CENTER_CENTER,
                    &d.to_string(),
                    46.0,
                    colour,
                );
            }
            Key::Back => backspace(k.painter(), r.center(), colour),
            Key::Ok => {
                k.painter().add(Shape::line(
                    vec![
                        r.center() + vec2(-18.0, 0.0),
                        r.center() + vec2(-5.0, 14.0),
                        r.center() + vec2(20.0, -14.0),
                    ],
                    Stroke::new(5.0, kit::alpha(Color32::WHITE, a)),
                ));
            }
        }
        if response.clicked() && !locked {
            tapped = Some(key);
        }
    }
    tapped
}

/// The ⌫ symbol, drawn.
fn backspace(p: &egui::Painter, c: Pos2, colour: Color32) {
    let s = Stroke::new(3.5, colour);
    let pts = vec![
        c + vec2(-26.0, 0.0),
        c + vec2(-12.0, -16.0),
        c + vec2(24.0, -16.0),
        c + vec2(24.0, 16.0),
        c + vec2(-12.0, 16.0),
        c + vec2(-26.0, 0.0),
    ];
    p.add(Shape::line(pts, s));
    p.line_segment([c + vec2(-3.0, -7.0), c + vec2(11.0, 7.0)], s);
    p.line_segment([c + vec2(11.0, -7.0), c + vec2(-3.0, 7.0)], s);
}

/// Draws the page; returns its height.
#[expect(
    clippy::too_many_lines,
    reason = "one page, drawn top to bottom in screen order"
)]
#[expect(clippy::too_many_arguments, reason = "the page's inputs and outputs")]
pub fn show(
    k: &mut Kit,
    origin: Pos2,
    size: Vec2,
    ctx: &mut Ctx<'_>,
    st: &mut State,
    brightness: &mut u8,
    toast: &mut Option<String>,
    idle: Duration,
) -> f32 {
    if !st.open {
        login(k, Rect::from_min_size(origin, size), st, toast);
        return size.y;
    }
    // Header: title, the idle countdown, Lock (and back from Service).
    let left = SESSION_IDLE.saturating_sub(idle);
    let title = if st.service {
        "Admin › Service"
    } else {
        "Admin"
    };
    let t = k.text(
        at(origin, 0.0, 38.0),
        Align2::LEFT_CENTER,
        title,
        36.0,
        kit::TEXT,
    );
    k.text(
        pos2(t.right() + 20.0, origin.y + 42.0),
        Align2::LEFT_CENTER,
        &format!("locks in {} without a touch", mm_ss(left)),
        22.0,
        kit::DIM,
    );
    let lock = Rect::from_min_size(at(origin, size.x - 180.0, 0.0), vec2(180.0, 76.0));
    if k.button(lock, "", Btn::Normal, "lock") {
        st.close();
        *toast = Some("Admin locked".to_owned());
        return size.y;
    }
    kit::icon(
        k.painter(),
        Icon::Lock,
        lock.center() - vec2(40.0, 0.0),
        34.0,
        Color32::WHITE,
    );
    k.text(
        lock.center() + vec2(-14.0, 0.0),
        Align2::LEFT_CENTER,
        "Lock",
        28.0,
        Color32::WHITE,
    );
    if st.service {
        let back = Rect::from_min_size(
            at(origin, size.x - 180.0 - 12.0 - 180.0, 0.0),
            vec2(180.0, 76.0),
        );
        if k.button(back, "‹ Admin", Btn::Normal, "service-back") {
            st.service = false;
        }
        return 90.0 + service(k, at(origin, 0.0, 90.0), size.x, ctx, brightness);
    }

    let cw = (size.x - 24.0) / 2.0;
    let mut y = origin.y + 90.0;
    let row = |k: &mut Kit,
               y: &mut f32,
               x: f32,
               label: &str,
               style: Btn,
               why: &str,
               salt: &str|
     -> bool {
        let b = Rect::from_min_size(pos2(x, *y), vec2(290.0, 88.0));
        let clicked = k.button(b, label, style, salt);
        k.text_wrap(
            pos2(b.right() + 16.0, b.center().y - 14.0),
            why,
            22.0,
            kit::DIM,
            cw - 306.0,
        );
        *y += 98.0;
        clicked
    };
    k.heading(pos2(origin.x, y), "Actions");
    y += 34.0;
    let latched: Vec<String> = ctx
        .live
        .faults
        .iter()
        .filter(|f| f.severity == Some(Severity::LatchedProtection))
        .map(|f| f.code.to_string())
        .collect();
    let (style, why) = if latched.is_empty() {
        (Btn::Off, "no latched fault active".to_owned())
    } else {
        (
            Btn::Normal,
            format!("{} latched – asks the MCU to reset", latched.join(", ")),
        )
    };
    if row(k, &mut y, origin.x, "Fault reset", style, &why, "reset") {
        st.modal = Some(Modal::Confirm(Action::FaultReset));
    }
    if row(
        k,
        &mut y,
        origin.x,
        "Reset SoH baseline",
        Btn::Normal,
        "after a battery replacement",
        "soh",
    ) {
        st.modal = Some(Modal::Confirm(Action::SohReset));
    }
    if row(
        k,
        &mut y,
        origin.x,
        "Shut down Pi",
        Btn::Danger,
        "BMS keeps running; fans 100 %",
        "shutdown",
    ) {
        st.modal = Some(Modal::Confirm(Action::Shutdown));
    }
    if row(
        k,
        &mut y,
        origin.x,
        "Close application",
        Btn::Normal,
        "monitor stops; Pi and BMS keep running",
        "close-app",
    ) {
        st.modal = Some(Modal::Confirm(Action::Close));
    }
    let left_h = y - origin.y;

    let x = origin.x + cw + 24.0;
    let mut y = origin.y + 90.0;
    k.heading(pos2(x, y), "PIN");
    y += 34.0;
    let tries = format!("{} wrong tries since the last login", st.wrong_since_login);
    if row(k, &mut y, x, "Change PIN", Btn::Normal, &tries, "pin") {
        st.modal = Some(Modal::Pin {
            step: 0,
            entered: String::new(),
            first: String::new(),
            note: String::new(),
        });
    }
    k.heading(pos2(x, y), "Data and backup");
    y += 34.0;
    row(
        k,
        &mut y,
        x,
        "Back up to USB",
        Btn::Off,
        "on request with api_server; daily backup runs (DD-48)",
        "backup",
    );
    if row(
        k,
        &mut y,
        x,
        "Export CSV to USB",
        Btn::Normal,
        "range, resolution, Excel format",
        "export",
    ) {
        st.modal = Some(Modal::Export {
            span: 1,
            tier: 0,
            dutch: ctx.export.format == Format::Dutch,
        });
    }
    k.heading(pos2(x, y), "Service");
    y += 34.0;
    let service_r = Rect::from_min_size(pos2(x, y), vec2(cw, 88.0));
    if k.button(service_r, "", Btn::Normal, "service") {
        st.service = true;
    }
    let s = k.text(
        pos2(service_r.left() + 24.0, service_r.center().y),
        Align2::LEFT_CENTER,
        "Service",
        28.0,
        Color32::WHITE,
    );
    k.text_fit(
        pos2(s.right() + 12.0, service_r.center().y + 2.0),
        Align2::LEFT_CENTER,
        "link, CONFIG, fans, clock, network, screen",
        22.0,
        kit::DIM,
        service_r.right() - s.right() - 60.0,
    );
    k.text(
        pos2(service_r.right() - 24.0, service_r.center().y),
        Align2::RIGHT_CENTER,
        "›",
        32.0,
        Color32::WHITE,
    );
    left_h.max(y + 98.0 - origin.y)
}

fn login(k: &mut Kit, area: Rect, st: &mut State, toast: &mut Option<String>) {
    let lock_left = st.lock_left();
    if lock_left.is_none() && st.locked_until.is_some() {
        st.locked_until = None;
    }
    let note = if st.tries_left < TRIES {
        format!("Wrong PIN · {} of {TRIES} tries left", st.tries_left)
    } else {
        "4–6 digits".to_owned()
    };
    let Some(key) = keypad(
        k,
        area,
        "Admin – enter PIN",
        st.entered.len(),
        &note,
        lock_left,
        "login",
    ) else {
        return;
    };
    match key {
        Key::Digit(d) if st.entered.len() < 6 => st.entered.push(d),
        Key::Digit(_) => {}
        Key::Back => {
            st.entered.pop();
        }
        Key::Ok if st.entered.len() < 4 => {}
        Key::Ok => {
            if st.entered == st.pin {
                st.open = true;
                st.service = false;
                st.tries_left = TRIES;
                *toast =
                    Some("Admin open (ADMIN_LOGIN is logged once api_server exists)".to_owned());
            } else {
                st.tries_left -= 1;
                st.wrong_since_login += 1;
                if st.tries_left == 0 {
                    st.locked_until = Some(Instant::now() + LOCK_FOR);
                    st.tries_left = TRIES;
                    *toast = Some("PIN locked for 5 min (PIN_LOCK)".to_owned());
                }
            }
            st.entered.clear();
        }
    }
}

/// The Service sub-page (read-only, D14 §3.6) with the screen brightness.
#[expect(
    clippy::too_many_lines,
    reason = "one page, drawn top to bottom in screen order"
)]
fn service(k: &mut Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>, brightness: &mut u8) -> f32 {
    let cw = (w - 14.0) / 2.0;
    let kv = |a: &str, b: String| (a.to_owned(), b);
    let speed = |fan: usize| {
        let rpm = ctx.live.fan_rpm[fan].map_or_else(|| "--".to_owned(), |r| format!("{r} rpm"));
        if ctx.live.fan_stopped[fan] {
            format!("{rpm} · stopped (E12)")
        } else {
            rpm
        }
    };
    let identity = ctx.link.identity.map_or_else(
        || "--".to_owned(),
        |i| format!("boot {} · revision {}", i.boot_counter, i.config_revision),
    );
    let p = ctx.status.parser;
    let link = [
        kv("State", ctx.live.link.to_string()),
        kv("Outages since start", ctx.link.outages.to_string()),
        kv("CONFIG identity", identity.clone()),
        kv(
            "Frames received · lost",
            format!("{} · {}", p.frames, ctx.status.frames_lost),
        ),
        kv(
            "Errors CRC · length · version · id",
            format!(
                "{} · {} · {} · {}",
                p.crc_errors, p.length_errors, p.version_errors, p.unknown_id
            ),
        ),
        kv("Bytes skipped (resync)", p.discarded_bytes.to_string()),
    ];
    let fan = ctx.live.fan;
    let fans = [
        kv(
            "Commanded duty",
            fan.map_or_else(|| "--".to_owned(), |f| format!("{} %", f.duty_pct)),
        ),
        kv(
            "Control reason",
            fan.map_or_else(|| "--".to_owned(), |f| f.reason.to_string()),
        ),
        kv("Fan 1", speed(0)),
        kv("Fan 2", speed(1)),
        kv("Curve", "battery only (Expo 3)".to_owned()),
    ];
    let c = &ctx.status.clock;
    let ntp = match &c.reading.ntp {
        _ if c.checked.is_none() => "--".to_owned(),
        None => "no sync (chrony, timesyncd)".to_owned(),
        Some(n) => {
            let last = n.last_sync.map_or_else(String::new, |t| {
                format!(" · last {}", ctx.local(t, "%-d %b %H:%M"))
            });
            let offset = n
                .offset_s
                .map_or_else(String::new, |o| format!(" · offset {:.1} ms", o * 1000.0));
            if n.synced {
                format!("{}{last}{offset}", n.source_or_client())
            } else {
                format!("{}: not synced{last}", n.client)
            }
        }
    };
    let clock = [
        kv("System time", ctx.local(ctx.now, "%a %-d %b %H:%M:%S")),
        kv("Clock", ctx.clock_line()),
        kv("NTP", ntp),
        kv(
            "RTC",
            match c.reading.rtc {
                _ if c.checked.is_none() => "--".to_owned(),
                None => "not readable".to_owned(),
                Some(t) => ctx.local(t, "%a %-d %b %H:%M:%S"),
            },
        ),
        // DD-107: the status does not gate the timestamps yet.
        kv(
            "Timestamps",
            "system clock (interim rule, DD-99)".to_owned(),
        ),
    ];
    let network = match &ctx.status.network {
        Some(Ok(a)) if !a.is_empty() => bess_core::net::per_interface(a),
        _ => vec![kv("Interfaces", ctx.network_line())],
    };
    let mut left = 0.0;
    for (title, rows) in [
        ("Link", &link[..]),
        ("Fans", &fans[..]),
        ("Clock", &clock[..]),
        ("Network", &network[..]),
    ] {
        left += k.section(pos2(origin.x, origin.y + left), cw, title, rows);
    }

    let x = origin.x + cw + 14.0;
    let config = ctx.link.config();
    let rows = [
        kv("Identity", identity),
        kv(
            "Schema · telemetry · heartbeat",
            config.map_or_else(
                || "--".to_owned(),
                |c| {
                    format!(
                        "{} · {} ms · {} ms",
                        c.schema, c.telemetry_ms, c.heartbeat_ms
                    )
                },
            ),
        ),
        kv("Last rejected", "not kept yet".to_owned()),
    ];
    let mut right = k.section(pos2(x, origin.y), cw, "CONFIG (installed)", &rows);
    if let Some(c) = config {
        // The 190 raw bytes (DD-43).
        let hex: Vec<String> = c.to_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let galley = k.painter().layout(
            hex.join(" "),
            FontId::monospace(18.0),
            Color32::from_rgb(0x99, 0xaa, 0xaa),
            cw - 32.0,
        );
        let tile = Rect::from_min_size(
            pos2(x, origin.y + right - 4.0),
            vec2(cw, galley.size().y + 24.0),
        );
        k.rect(tile, 14, kit::TILE);
        k.painter()
            .galley(tile.min + vec2(16.0, 12.0), galley, kit::DIM);
        right += tile.height() + 8.0;
    }
    k.heading(pos2(x, origin.y + right), "Screen");
    let tile = Rect::from_min_size(pos2(x, origin.y + right + 34.0), vec2(cw, 140.0));
    k.rect(tile, 14, kit::TILE);
    k.text(
        tile.min + vec2(16.0, 28.0),
        Align2::LEFT_CENTER,
        "Brightness",
        26.0,
        kit::DIM,
    );
    k.text(
        pos2(tile.right() - 16.0, tile.top() + 28.0),
        Align2::RIGHT_CENTER,
        &format!("{brightness} %"),
        26.0,
        kit::TEXT,
    );
    let bw = (cw - 32.0 - 36.0) / 4.0;
    for (i, b) in [40u8, 60, 80, 100].into_iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(
                tile.left() + 16.0 + (bw + 12.0) * kit::len_f32(i),
                tile.top() + 52.0,
            ),
            vec2(bw, 76.0),
        );
        let style = if *brightness == b {
            Btn::Primary
        } else {
            Btn::Normal
        };
        if k.button(r, &format!("{b} %"), style, ("bright", i)) {
            *brightness = b;
        }
    }
    right += 34.0 + 140.0;
    f32::max(left, right)
}

/// The dialog on top of the screen, if one is open.
pub fn modal(ui: &mut Ui, screen: Rect, ctx: &Ctx<'_>, st: &mut State, toast: &mut Option<String>) {
    let Some(m) = st.modal.clone() else { return };
    egui::Area::new(Id::unique("admin-modal"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .show(ui.ctx(), |ui| {
            ui.set_min_size(screen.size());
            ui.painter().rect_filled(
                screen,
                CornerRadius::same(4),
                Color32::from_black_alpha(153),
            );
            // Swallow taps outside the dialog.
            ui.interact(screen, Id::unique("modal-backdrop"), Sense::click());
            let mut k = Kit { ui };
            match m {
                Modal::Confirm(action) => confirm(&mut k, screen, ctx, st, action, toast),
                Modal::Pin {
                    step,
                    entered,
                    first,
                    note,
                } => {
                    change_pin(&mut k, screen, st, step, entered, first, note, toast);
                }
                Modal::Export { span, tier, dutch } => {
                    export_dialog(&mut k, screen, ctx, st, (span, tier, dutch), toast);
                }
            }
        });
}

/// A dialog box of width `w` and height `h`, centred.
fn dialog(k: &Kit, screen: Rect, w: f32, h: f32) -> Rect {
    let r = Rect::from_center_size(screen.center(), vec2(w, h));
    k.rect(r, 20, kit::DIALOG);
    r
}

/// Cancel and the confirm button along the bottom; returns (cancel, ok).
fn dialog_buttons(k: &mut Kit, d: Rect, ok: &str, style: Btn) -> (bool, bool) {
    let bw = (d.width() - 52.0 - 16.0) / 2.0;
    let y = d.bottom() - 26.0 - 96.0;
    let cancel = k.button(
        Rect::from_min_size(pos2(d.left() + 26.0, y), vec2(bw, 96.0)),
        "Cancel",
        Btn::Normal,
        "m-cancel",
    );
    let confirm = k.button(
        Rect::from_min_size(pos2(d.left() + 26.0 + bw + 16.0, y), vec2(bw, 96.0)),
        ok,
        style,
        "m-ok",
    );
    (cancel, confirm)
}

fn confirm(
    k: &mut Kit,
    screen: Rect,
    ctx: &Ctx<'_>,
    st: &mut State,
    action: Action,
    toast: &mut Option<String>,
) {
    let latched: Vec<String> = ctx
        .live
        .faults
        .iter()
        .filter(|f| f.severity == Some(Severity::LatchedProtection))
        .map(|f| f.code.to_string())
        .collect();
    let (title, body, note, ok, style, result) = match action {
        Action::FaultReset => (
            "Fault reset",
            format!("Send FAULT_RESET to the MCU for the latched fault {}?", latched.join(", ")),
            "The MCU checks it; the fault list shows the result within a second.",
            "Send reset",
            Btn::Primary,
            "Preview: FAULT_RESET not sent – the request to the MCU comes with api_server (D6 §5)",
        ),
        Action::SohReset => (
            "Reset SoH baseline",
            "Only after a battery replacement. SoH shows “being measured” until new charges give a baseline.".to_owned(),
            "The SoH history is kept.",
            "Reset baseline",
            Btn::Danger,
            "Preview: nothing reset – SoH (D11) is not written yet",
        ),
        Action::Shutdown => (
            "Shut down Pi",
            "The monitor stops cleanly and the Pi switches off. The BMS keeps running. The fans run at 100 % until the Pi is started again.".to_owned(),
            "",
            "Shut down",
            Btn::Danger,
            "Preview: the Pi is not shut down (the power-off, DD-78, comes with api_server)",
        ),
        Action::Close => (
            "Close application",
            "The monitor stops cleanly and the window closes. The Pi stays on, and the BMS keeps running and keeps the battery safe.".to_owned(),
            "The fans keep their last speed until the monitor starts again (100 % on exit, DD-59, is not built yet).",
            "Close",
            Btn::Danger,
            "Closing the monitor",
        ),
    };
    let w = 760.0;
    let body_h = k
        .painter()
        .layout(body.clone(), kit::font(27.0), kit::TEXT, w - 52.0)
        .size()
        .y;
    let note_h = if note.is_empty() { 0.0 } else { 44.0 };
    let d = dialog(
        k,
        screen,
        w,
        26.0 + 48.0 + body_h + note_h + 20.0 + 96.0 + 26.0,
    );
    k.text(
        d.min + vec2(26.0, 26.0),
        Align2::LEFT_TOP,
        title,
        34.0,
        kit::TEXT,
    );
    k.text_wrap(
        d.min + vec2(26.0, 80.0),
        &body,
        27.0,
        Color32::from_gray(0xd8),
        w - 52.0,
    );
    if !note.is_empty() {
        k.text_wrap(
            d.min + vec2(26.0, 88.0 + body_h),
            note,
            24.0,
            kit::DIM,
            w - 52.0,
        );
    }
    let (cancel, ok) = dialog_buttons(k, d, ok, style);
    if cancel {
        st.modal = None;
    }
    if ok {
        st.confirmed(action);
        *toast = Some(result.to_owned());
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the dialog's state, passed by value"
)]
fn change_pin(
    k: &mut Kit,
    screen: Rect,
    st: &mut State,
    step: u8,
    mut entered: String,
    mut first: String,
    mut note: String,
    toast: &mut Option<String>,
) {
    let d = dialog(k, screen, 1000.0, 600.0);
    let title = match step {
        0 => "Current PIN",
        1 => "New PIN",
        _ => "New PIN again",
    };
    let area = d.shrink(10.0);
    let key = keypad(k, area, title, entered.len(), &note, None, "pin");
    if k.button(
        Rect::from_min_size(
            pos2(area.left() + 30.0, area.bottom() - 96.0 - 20.0),
            vec2(240.0, 96.0),
        ),
        "Cancel",
        Btn::Normal,
        "pin-cancel",
    ) {
        st.modal = None;
        return;
    }
    let mut step = step;
    match key {
        None => return,
        Some(Key::Digit(c)) if entered.len() < 6 => entered.push(c),
        Some(Key::Digit(_)) => {}
        Some(Key::Back) => {
            entered.pop();
        }
        Some(Key::Ok) if entered.len() < 4 => "4–6 digits".clone_into(&mut note),
        Some(Key::Ok) => match step {
            0 if entered != st.pin => {
                "Wrong PIN".clone_into(&mut note);
                entered.clear();
            }
            0 => {
                step = 1;
                note.clear();
                entered.clear();
            }
            1 => {
                first = std::mem::take(&mut entered);
                step = 2;
                note.clear();
            }
            _ if entered != first => {
                step = 1;
                "The two PINs differ – try again".clone_into(&mut note);
                entered.clear();
            }
            _ => {
                st.pin = entered;
                st.modal = None;
                *toast = Some(
                    "PIN changed (kept in memory; stored hashed once api_server exists)".to_owned(),
                );
                return;
            }
        },
    }
    st.modal = Some(Modal::Pin {
        step,
        entered,
        first,
        note,
    });
}

/// Export CSV to USB (D14 §3.6): range, resolution and Excel format.
fn export_dialog(
    k: &mut Kit,
    screen: Rect,
    ctx: &Ctx<'_>,
    st: &mut State,
    (mut span, mut tier, mut dutch): (usize, usize, bool),
    toast: &mut Option<String>,
) {
    const SPANS: [(&str, Option<i64>); 4] = [
        ("24 h", Some(86_400_000)),
        ("7 d", Some(7 * 86_400_000)),
        ("30 d", Some(30 * 86_400_000)),
        ("All", None),
    ];
    let d = dialog(k, screen, 760.0, 600.0);
    k.text(
        d.min + vec2(26.0, 26.0),
        Align2::LEFT_TOP,
        "Export CSV to USB",
        34.0,
        kit::TEXT,
    );
    let x = d.left() + 26.0;
    let mut y = d.top() + 84.0;
    k.text(pos2(x, y), Align2::LEFT_TOP, "Range", 22.0, kit::DIM);
    let labels: Vec<&str> = SPANS.iter().map(|s| s.0).collect();
    if let Some(i) = k.chips(pos2(x, y + 32.0), 64.0, &labels, span, "x-span") {
        span = i;
    }
    y += 110.0;
    k.text(pos2(x, y), Align2::LEFT_TOP, "Resolution", 22.0, kit::DIM);
    if let Some(i) = k.chips(
        pos2(x, y + 32.0),
        64.0,
        &["Auto (tier)", "10-min", "Daily"],
        tier,
        "x-tier",
    ) {
        tier = i;
    }
    y += 110.0;
    k.text(pos2(x, y), Align2::LEFT_TOP, "Excel format", 22.0, kit::DIM);
    if let Some(i) = k.chips(
        pos2(x, y + 32.0),
        64.0,
        &["English , .", "Dutch ; ,"],
        usize::from(dutch),
        "x-fmt",
    ) {
        dutch = i == 1;
    }
    let (cancel, ok) = dialog_buttons(k, d, "Export", Btn::Primary);
    if cancel {
        st.modal = None;
        return;
    }
    if ok {
        st.modal = None;
        let coarser = match tier {
            1 => Some(Tier::TenMin),
            2 => Some(Tier::Daily),
            _ => None,
        };
        let sources = Sources {
            format: if dutch {
                Format::Dutch
            } else {
                Format::English
            },
            ..ctx.export.clone()
        };
        *toast = Some(match sources.export(SPANS[span].1, coarser, ctx.now) {
            Ok(export::Exported {
                rows,
                path: Some(path),
                ..
            }) => format!(
                "Wrote {rows} rows to {} (the exports folder stands in for the USB stick)",
                path.file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
            ),
            Ok(export::Exported { tier, .. }) => format!(
                "Nothing stored in that range yet: {}",
                tier.map_or("", export::empty_hint)
            ),
            Err(e) => format!("Export failed: {e}"),
        });
        return;
    }
    st.modal = Some(Modal::Export { span, tier, dutch });
}

#[cfg(test)]
mod tests {
    use super::{Action, Modal, State};

    #[test]
    fn confirming_close_asks_once_to_close_the_window() {
        let mut st = State::default();
        assert!(!st.take_quit(), "nothing asked at start");
        st = State {
            modal: Some(Modal::Confirm(Action::Close)),
            ..st
        };
        st.confirmed(Action::Close);
        assert_eq!(st.modal, None, "the dialog closes");
        assert!(st.take_quit());
        assert!(!st.take_quit(), "taken once");
    }

    #[test]
    fn the_other_actions_do_not_close_the_window() {
        for action in [Action::FaultReset, Action::SohReset, Action::Shutdown] {
            let mut st = State {
                modal: Some(Modal::Confirm(action)),
                ..State::default()
            };
            st.confirmed(action);
            assert_eq!(st.modal, None);
            assert!(!st.take_quit(), "{action:?}");
        }
    }
}
