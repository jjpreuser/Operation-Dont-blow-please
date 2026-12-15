//! Faults (D14 §3.4; S8.10, S9.9, S9.10): three tabs. Active: the live
//! fault list as cards. Fault log: the FAULT and WARNING events with
//! severity and date filters, sortable, a row opens the detail with the
//! values at report (DD-22, DD-35) and the ±60 s snapshot (DD-21). Event
//! log: the SYSTEM events with a type filter.

#![expect(
    clippy::many_single_char_names,
    reason = "drawing code: k is the kit; x, y, w, h are geometry; s and l the sample and its levels"
)]

use super::kit::{self, Btn, Kit};
use super::{Ctx, at};
use bess_core::db::{EventKind, EventLog, EventSeverity, StoredEvent};
use bess_core::faults::{self, Severity};
use bess_core::signals::SIGNAL_COUNT;
use eframe::egui::{Align2, Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};
use jiff::Timestamp;
use protocol::messages::FaultCode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Active,
    Log,
    Events,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Sort {
    #[default]
    Time,
    Code,
    Severity,
}

/// The page's state.
pub struct State {
    tab: Tab,
    /// Index into [`SEVERITIES`].
    severity: usize,
    /// Index into [`DATES`].
    date: usize,
    sort: Sort,
    /// Index into [`EVENT_TYPES`].
    event_type: usize,
    /// The event shown in detail.
    pub detail: Option<i64>,
}

impl Default for State {
    fn default() -> Self {
        State {
            tab: Tab::Active,
            severity: 0,
            date: 2,
            sort: Sort::Time,
            event_type: 0,
            detail: None,
        }
    }
}

impl State {
    /// Each tab and the detail scroll on their own.
    #[must_use]
    pub fn scroll_key(&self) -> (u8, Option<i64>) {
        (self.tab as u8, self.detail)
    }

    /// Opens a tab: 0 Active, 1 Fault log, 2 Event log (`--screenshots`).
    pub fn open_tab(&mut self, tab: u8) {
        self.tab = match tab {
            1 => Tab::Log,
            2 => Tab::Events,
            _ => Tab::Active,
        };
        self.detail = None;
    }
}

const SEVERITIES: [&str; 4] = ["All", "Critical", "Protection", "Warning"];
const DATES: [(&str, Option<i64>); 4] = [
    ("Today", Some(0)),
    ("7 d", Some(7)),
    ("30 d", Some(30)),
    ("All", None),
];
const EVENT_TYPES: [&str; 6] = [
    "All",
    "STARTUP",
    "SHUTDOWN",
    "STATE_CHANGE",
    "CONFIG_ACCEPTED",
    "FRAMES_LOST",
];

/// Columns of the fault log (mockup `.tbl .tr`); the name takes the rest.
const COLS: [f32; 6] = [160.0, 70.0, 0.0, 140.0, 210.0, 160.0];
const ROW_H: f32 = 76.0;

/// Draws the page; returns its height.
pub fn show(k: &mut Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>, st: &mut State) -> f32 {
    if let Some(id) = st.detail {
        return detail(k, origin, w, ctx, st, id);
    }
    let tabs = [
        (Tab::Active, format!("Active ({})", ctx.live.faults.len())),
        (Tab::Log, "Fault log".to_owned()),
        (Tab::Events, "Event log".to_owned()),
    ];
    for (i, (tab, label)) in tabs.iter().enumerate() {
        let r = Rect::from_min_size(at(origin, 250.0 * kit::len_f32(i), 0.0), vec2(240.0, 76.0));
        let style = if st.tab == *tab {
            Btn::Primary
        } else {
            Btn::Normal
        };
        if k.button(r, label, style, ("ftab", i)) {
            st.tab = *tab;
        }
    }
    let top = at(origin, 0.0, 86.0);
    86.0 + match st.tab {
        Tab::Active => active(k, top, w, ctx),
        Tab::Log => log(k, top, w, ctx, st),
        Tab::Events => events(k, top, w, ctx, st),
    }
}

/// The live faults as cards in two columns (S8.10).
fn active(k: &Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>) -> f32 {
    let list = &ctx.live.faults;
    if list.is_empty() {
        let r = Rect::from_min_size(origin, vec2(w, 90.0));
        k.rect(r, 14, kit::TILE);
        k.text(
            pos2(r.left() + 28.0, r.center().y),
            Align2::LEFT_CENTER,
            "No active faults.",
            28.0,
            kit::DIM,
        );
        return r.height();
    }
    let stale = ctx.live.faults_stale;
    let times = ctx
        .stored
        .open_faults()
        .map(<[_]>::to_vec)
        .unwrap_or_default();
    let cw = (w - 12.0) / 2.0;
    let mut heights = [0.0f32; 2];
    for (i, f) in list.iter().enumerate() {
        let col = i % 2;
        let pos = origin + vec2((cw + 12.0) * kit::len_f32(col), heights[col]);
        // Measure the description first, then draw the card behind it.
        let desc_h = k
            .painter()
            .layout(
                f.description.to_owned(),
                kit::font(26.0),
                kit::TEXT,
                cw - 52.0,
            )
            .size()
            .y;
        let h = 16.0 + 40.0 + desc_h + 12.0 + 30.0 + 14.0;
        let card = Rect::from_min_size(pos, vec2(cw, h));
        k.rect(card, 14, kit::TILE);
        k.fault_edge(card, f.severity, stale);
        let colour = if stale { kit::GREY } else { kit::TEXT };
        let badge = k.severity(
            pos2(card.right() - 16.0, card.top() + 36.0),
            Align2::RIGHT_CENTER,
            f.severity,
            false,
        );
        k.text_fit(
            pos2(card.left() + 26.0, card.top() + 36.0),
            Align2::LEFT_CENTER,
            &format!("{} {}", f.code, f.name),
            30.0,
            colour,
            badge.left() - card.left() - 36.0,
        );
        k.text_wrap(
            pos2(card.left() + 26.0, card.top() + 56.0),
            f.description,
            26.0,
            colour,
            cw - 52.0,
        );
        let since = times
            .iter()
            .find(|(c, _)| *c == f.code.number())
            .map_or_else(
                || "since --".to_owned(),
                |(_, ts)| format!("since {}", ctx.local(*ts, "%a %-d %b %H:%M:%S")),
            );
        let since = if stale {
            format!("{since} · last known (link down)")
        } else {
            since
        };
        k.text(
            pos2(card.left() + 26.0, card.bottom() - 14.0),
            Align2::LEFT_BOTTOM,
            &since,
            22.0,
            kit::DIM,
        );
        heights[col] += h + 12.0;
    }
    heights[0].max(heights[1])
}

/// The Table A severity of a stored event, for the badge.
fn severity(e: &StoredEvent) -> Option<Severity> {
    match e.severity {
        EventSeverity::Critical => Some(Severity::Critical),
        EventSeverity::Protection => Some(Severity::Protection),
        EventSeverity::Latched => Some(Severity::LatchedProtection),
        EventSeverity::Warning => Some(Severity::Warning),
        EventSeverity::Info => None,
    }
}

fn name(code: Option<u8>) -> &'static str {
    code.and_then(FaultCode::new)
        .map_or("?", |c| faults::info(c).name)
}

fn code_text(code: Option<u8>) -> String {
    code.and_then(FaultCode::new)
        .map_or_else(|| "?".to_owned(), |c| c.to_string())
}

/// The value the fault is about, from the raising frame (DD-35), labelled.
fn at_report(e: &StoredEvent) -> String {
    let v = &e.values;
    let cells: Vec<(usize, f64)> = (0..4).filter_map(|i| v[3 + i].map(|x| (i, x))).collect();
    let temp = |label: &str, i: usize| v[i].map(|t| format!("{label} {t:.1} °C"));
    let text = match e.code {
        Some(1) => cells
            .iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, x)| format!("CG{} {x:.3} V", i + 1)),
        Some(2) => cells
            .iter()
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, x)| format!("CG{} {x:.3} V", i + 1)),
        Some(3 | 4) => v[1].map(|i| format!("Current {} A", kit::signed(i, 2))),
        Some(5 | 6 | 18 | 19) => temp("Cell", 7),
        Some(16) => temp("Terminal", 8),
        Some(17) => temp("Air out", 9),
        Some(13) if cells.len() > 1 => {
            let lo = cells.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
            let hi = cells.iter().map(|c| c.1).fold(f64::NEG_INFINITY, f64::max);
            Some(format!("ΔV {:.0} mV", (hi - lo) * 1000.0))
        }
        _ => None,
    };
    text.unwrap_or_else(|| "–".to_owned())
}

/// The fault log (S9.9).
#[expect(
    clippy::too_many_lines,
    reason = "one page, drawn top to bottom in screen order"
)]
fn log(k: &mut Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>, st: &mut State) -> f32 {
    let mut x = origin.x;
    for (i, label) in SEVERITIES.iter().enumerate() {
        let (r, tapped) = k.chip(pos2(x, origin.y), 58.0, label, st.severity == i, ("sev", i));
        if tapped {
            st.severity = i;
        }
        x = r.right() + 6.0;
    }
    x += 18.0;
    for (i, (label, _)) in DATES.iter().enumerate() {
        let (r, tapped) = k.chip(pos2(x, origin.y), 58.0, label, st.date == i, ("date", i));
        if tapped {
            st.date = i;
        }
        x = r.right() + 6.0;
    }
    let now = ctx.now;
    let from = match DATES[st.date].1 {
        Some(0) => Some(crate::data::local_midnight(now, &ctx.tz())),
        Some(days) => Some(bess_core::wallclock::add_ms(now, -days * 86_400_000)),
        None => None,
    };
    let rows = match ctx.stored.log(EventLog::Faults) {
        Ok(rows) => rows.to_vec(),
        Err(e) => {
            return message(
                k,
                origin + vec2(0.0, 70.0),
                w,
                &format!("No fault log: {e}"),
            ) + 70.0;
        }
    };
    let mut rows: Vec<StoredEvent> = rows
        .into_iter()
        .filter(|e| from.is_none_or(|f| e.ts >= f))
        .filter(|e| match st.severity {
            1 => e.severity == EventSeverity::Critical,
            2 => matches!(
                e.severity,
                EventSeverity::Protection | EventSeverity::Latched
            ),
            3 => e.severity == EventSeverity::Warning,
            _ => true,
        })
        .collect();
    let rank = |e: &StoredEvent| match e.severity {
        EventSeverity::Critical => 0,
        EventSeverity::Latched | EventSeverity::Protection => 1,
        EventSeverity::Warning => 2,
        EventSeverity::Info => 3,
    };
    match st.sort {
        Sort::Time => rows.sort_by_key(|e| std::cmp::Reverse(e.ts)),
        Sort::Code => rows.sort_by(|a, b| a.code.cmp(&b.code).then(b.ts.cmp(&a.ts))),
        Sort::Severity => rows.sort_by(|a, b| rank(a).cmp(&rank(b)).then(b.ts.cmp(&a.ts))),
    }

    let top = origin.y + 70.0;
    let n = rows.len().max(1);
    let table = Rect::from_min_size(pos2(origin.x, top), vec2(w, 48.0 + ROW_H * kit::len_f32(n)));
    k.rect(table, 14, kit::TILE);
    let name_w = w - 28.0 - COLS.iter().sum::<f32>() - 50.0;
    let col_x = |c: usize| -> f32 {
        let widths = cols(name_w);
        origin.x + 14.0 + widths[..c].iter().sum::<f32>() + 10.0 * kit::len_f32(c)
    };
    let widths = cols(name_w);
    let current = st.sort;
    for (c, (label, sort)) in [
        ("TIME", Some(Sort::Time)),
        ("CODE", Some(Sort::Code)),
        ("NAME", None),
        ("SEVERITY", Some(Sort::Severity)),
        ("AT REPORT", None),
        ("CLEARED", None),
    ]
    .into_iter()
    .enumerate()
    {
        let r = Rect::from_min_size(pos2(col_x(c), top), vec2(widths[c], 48.0));
        let t = k.text_fit(
            r.left_center(),
            Align2::LEFT_CENTER,
            label,
            21.0,
            kit::DIM,
            widths[c],
        );
        // The sort column carries a down arrow (drawn: not in the built-in font).
        if sort == Some(current) {
            k.triangle(pos2(t.right() + 14.0, r.center().y), false, 14.0, kit::DIM);
        }
        if let Some(s) = sort
            && k.tap(r, ("sort", c)).clicked()
        {
            st.sort = s;
        }
    }
    if rows.is_empty() {
        k.text(
            pos2(origin.x + 28.0, top + 48.0 + ROW_H / 2.0),
            Align2::LEFT_CENTER,
            "Nothing in this filter.",
            24.0,
            kit::DIM,
        );
    }
    for (i, e) in rows.iter().enumerate() {
        let y = top + 48.0 + ROW_H * kit::len_f32(i);
        let r = Rect::from_min_size(pos2(origin.x, y), vec2(w, ROW_H));
        k.painter()
            .hline(r.x_range(), y, Stroke::new(1.0, kit::LINE));
        if k.tap(r, ("row", e.id)).clicked() {
            st.detail = Some(e.id);
        }
        let mid = r.center().y;
        let cell = |c: usize, text: &str, colour: Color32| {
            k.text_fit(
                pos2(col_x(c), mid),
                Align2::LEFT_CENTER,
                text,
                24.0,
                colour,
                widths[c],
            );
        };
        cell(0, &ctx.local(e.ts, "%-d %b %H:%M"), kit::TEXT);
        cell(1, &code_text(e.code), Color32::WHITE);
        cell(2, name(e.code), kit::TEXT);
        k.severity(pos2(col_x(3), mid), Align2::LEFT_CENTER, severity(e), true);
        cell(4, &at_report(e), kit::TEXT);
        match e.cleared {
            None => cell(5, "active", kit::YELLOW),
            Some(c) => cell(5, &ctx.local(c, "%-d %b %H:%M"), kit::TEXT),
        }
    }
    let note_y = table.bottom() + 10.0;
    k.text(
        pos2(origin.x + 4.0, note_y),
        Align2::LEFT_TOP,
        "Tap a column title to sort, a row for its values and snapshot.",
        22.0,
        kit::DIM,
    );
    note_y + 36.0 - origin.y
}

fn cols(name_w: f32) -> [f32; 6] {
    let mut c = COLS;
    c[2] = name_w;
    c
}

fn message(k: &Kit, origin: Pos2, w: f32, text: &str) -> f32 {
    let r = Rect::from_min_size(origin, vec2(w, 90.0));
    k.rect(r, 14, kit::TILE);
    k.text_fit(
        pos2(r.left() + 28.0, r.center().y),
        Align2::LEFT_CENTER,
        text,
        24.0,
        kit::DIM,
        w - 56.0,
    );
    r.height()
}

/// One fault: values at report and the ±60 s snapshot (DD-21, DD-22).
#[expect(
    clippy::too_many_lines,
    reason = "one page, drawn top to bottom in screen order"
)]
fn detail(k: &mut Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>, st: &mut State, id: i64) -> f32 {
    if k.button(
        Rect::from_min_size(origin, vec2(220.0, 76.0)),
        "‹ Fault log",
        Btn::Normal,
        "back",
    ) {
        st.detail = None;
    }
    let event = ctx
        .stored
        .log(EventLog::Faults)
        .ok()
        .and_then(|rows| rows.iter().find(|e| e.id == id).cloned());
    let Some(e) = event else {
        return 86.0
            + message(
                k,
                origin + vec2(0.0, 86.0),
                w,
                "This event is no longer in the log.",
            );
    };
    let head = Rect::from_min_max(origin + vec2(234.0, 0.0), origin + vec2(w, 76.0));
    k.rect(head, 14, kit::TILE);
    k.fault_edge(head, severity(&e), false);
    let badge = k.severity(
        pos2(head.right() - 16.0, head.top() + 22.0),
        Align2::RIGHT_CENTER,
        severity(&e),
        false,
    );
    k.text_fit(
        pos2(head.left() + 26.0, head.top() + 22.0),
        Align2::LEFT_CENTER,
        &format!("{} {}", code_text(e.code), name(e.code)),
        28.0,
        kit::TEXT,
        badge.left() - head.left() - 36.0,
    );
    let description = e
        .code
        .and_then(FaultCode::new)
        .map_or("", |c| faults::info(c).description);
    let cleared = e.cleared.map_or_else(
        || "active".to_owned(),
        |c| ctx.local(c, "%a %-d %b %H:%M:%S"),
    );
    k.text_fit(
        pos2(head.left() + 26.0, head.bottom() - 18.0),
        Align2::LEFT_CENTER,
        &format!(
            "{description} · raised {} · cleared {cleared}",
            ctx.local(e.ts, "%a %-d %b %H:%M:%S")
        ),
        20.0,
        kit::DIM,
        head.width() - 42.0,
    );

    // Values at report (the raising frame).
    let sw = 600.0;
    let lw = w - sw - 14.0;
    let top = origin.y + 90.0;
    let v = &e.values;
    let f = |i: usize, d: usize, unit: &str| {
        v[i].map_or_else(|| "N/A".to_owned(), |x| format!("{x:.d$} {unit}"))
    };
    let cells: Vec<String> = (3..7)
        .map(|i| v[i].map_or_else(|| "N/A".to_owned(), |x| format!("{:.0}", x * 1000.0)))
        .collect();
    let rows = [
        ("State", e.state.clone().unwrap_or_else(|| "–".to_owned())),
        ("Pack", f(0, 2, "V")),
        (
            "Current",
            v[1].map_or_else(|| "N/A".to_owned(), |x| format!("{} A", kit::signed(x, 2))),
        ),
        ("SoC", f(11, 1, "%")),
        ("Cell temp", f(7, 1, "°C")),
        ("Terminal", f(8, 1, "°C")),
        ("Air out", f(9, 1, "°C")),
        ("CG1–CG4", format!("{} mV", cells.join(" / "))),
        ("Fans", f(12, 0, "%")),
    ];
    k.heading(pos2(origin.x, top), "Values at report (raising frame)");
    let tile = Rect::from_min_size(
        pos2(origin.x, top + 34.0),
        vec2(lw, 42.0 * kit::len_f32(rows.len())),
    );
    k.rect(tile, 14, kit::TILE);
    let no_values = *v == [None; SIGNAL_COUNT];
    for (i, (key, value)) in rows.iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(tile.left() + 16.0, tile.top() + 42.0 * kit::len_f32(i)),
            vec2(lw - 32.0, 42.0),
        );
        k.kv(r, key, value, 23.0, i + 1 == rows.len());
    }

    // The snapshot (DD-21): faults only, not warnings.
    let sx = origin.x + lw + 14.0;
    let warning = e.kind == EventKind::Warning;
    k.heading(
        pos2(sx, top),
        if warning {
            "Snapshot ±60 s"
        } else {
            "Snapshot ±60 s (cell temperature)"
        },
    );
    let plot = Rect::from_min_size(pos2(sx, top + 34.0), vec2(sw, 330.0));
    if warning {
        message(k, plot.min, sw, "Warnings get no snapshot (DD-21).");
    } else if let Some(sid) = e.snapshot_id {
        k.rect(plot, 14, kit::TILE);
        let rows = ctx
            .stored
            .snapshot(sid)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        snapshot(k, plot, e.ts, &rows);
        k.text_wrap(
            pos2(sx + 4.0, plot.bottom() + 10.0),
            "The CSV of the newest snapshot is in the demo panel's export.",
            20.0,
            kit::DIM,
            sw - 8.0,
        );
    } else {
        message(
            k,
            plot.min,
            sw,
            "No snapshot: deleted by the size guard, or not written.",
        );
    }
    let bottom = tile.bottom().max(plot.bottom() + 40.0);
    if no_values {
        k.text(
            pos2(origin.x + 4.0, tile.bottom() + 10.0),
            Align2::LEFT_TOP,
            "No values: raised while waiting for CONFIG (DD-69).",
            20.0,
            kit::DIM,
        );
    }
    bottom - origin.y + 10.0
}

/// The cell temperature of a snapshot, −60 s to +60 s around the raise.
fn snapshot(k: &Kit, rect: Rect, raised: Timestamp, rows: &[bess_core::history::SampleRow]) {
    let area = Rect::from_min_max(rect.min + vec2(64.0, 16.0), rect.max - vec2(16.0, 44.0));
    #[expect(clippy::cast_precision_loss, reason = "seconds within ±60")]
    let pts: Vec<(f32, f64)> = rows
        .iter()
        .filter_map(|r| {
            let s = (r.ts.as_millisecond() - raised.as_millisecond()) as f32 / 1000.0;
            r.values[7].map(|t| (s, t))
        })
        .collect();
    if pts.is_empty() {
        k.text(
            area.center(),
            Align2::CENTER_CENTER,
            "Snapshot still being written, or empty",
            22.0,
            kit::DIM,
        );
        return;
    }
    let lo = pts.iter().map(|p| p.1).fold(f64::INFINITY, f64::min) - 0.5;
    let hi = pts.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max) + 0.5;
    let x = |s: f32| area.left() + area.width() * (s + 60.0) / 120.0;
    #[expect(clippy::cast_possible_truncation, reason = "screen coordinates")]
    let y = |t: f64| area.bottom() - area.height() * ((t - lo) / (hi - lo)) as f32;
    for t in super::cells::nice_ticks(lo, hi, 4) {
        k.painter()
            .hline(area.x_range(), y(t), Stroke::new(1.0, kit::GRID));
        k.text(
            pos2(area.left() - 8.0, y(t)),
            Align2::RIGHT_CENTER,
            &format!("{t:.1}"),
            20.0,
            kit::DIM,
        );
    }
    for s in [-60.0f32, -30.0, 0.0, 30.0, 60.0] {
        let label = if s > 0.0 {
            format!("+{s:.0} s")
        } else {
            format!("{s:.0} s")
        };
        k.text(
            pos2(x(s), rect.bottom() - 18.0),
            Align2::CENTER_CENTER,
            &label,
            20.0,
            kit::DIM,
        );
    }
    k.painter().extend(Shape::dashed_line(
        &[pos2(x(0.0), area.top()), pos2(x(0.0), area.bottom())],
        Stroke::new(2.0, kit::RED),
        6.0,
        5.0,
    ));
    let line: Vec<Pos2> = pts
        .iter()
        .map(|&(s, t)| pos2(x(s.clamp(-60.0, 60.0)), y(t)))
        .collect();
    k.painter()
        .add(Shape::line(line, Stroke::new(3.0, kit::SERIES[1])));
}

/// The event log (S9.10).
fn events(k: &mut Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>, st: &mut State) -> f32 {
    if let Some(i) = k.chips(origin, 58.0, &EVENT_TYPES, st.event_type, "evtype") {
        st.event_type = i;
    }
    let rows = match ctx.stored.log(EventLog::System) {
        Ok(rows) => rows.to_vec(),
        Err(e) => {
            return 70.0
                + message(
                    k,
                    origin + vec2(0.0, 70.0),
                    w,
                    &format!("No event log: {e}"),
                );
        }
    };
    let wanted = EVENT_TYPES[st.event_type];
    let rows: Vec<&StoredEvent> = rows
        .iter()
        .filter(|e| st.event_type == 0 || e.system_type.as_deref() == Some(wanted))
        .collect();
    let top = origin.y + 70.0;
    let n = rows.len().max(1);
    let table = Rect::from_min_size(pos2(origin.x, top), vec2(w, 48.0 + ROW_H * kit::len_f32(n)));
    k.rect(table, 14, kit::TILE);
    let xs = [origin.x + 14.0, origin.x + 244.0, origin.x + 514.0];
    for (x, label) in xs.iter().zip(["TIME", "TYPE", "DETAIL"]) {
        k.text(
            pos2(*x, top + 24.0),
            Align2::LEFT_CENTER,
            label,
            21.0,
            kit::DIM,
        );
    }
    if rows.is_empty() {
        k.text(
            pos2(origin.x + 28.0, top + 48.0 + ROW_H / 2.0),
            Align2::LEFT_CENTER,
            "Nothing in this filter.",
            24.0,
            kit::DIM,
        );
    }
    for (i, e) in rows.iter().enumerate() {
        let y = top + 48.0 + ROW_H * kit::len_f32(i);
        k.painter()
            .hline(origin.x..=origin.x + w, y, Stroke::new(1.0, kit::LINE));
        let mid = y + ROW_H / 2.0;
        k.text(
            pos2(xs[0], mid),
            Align2::LEFT_CENTER,
            &ctx.local(e.ts, "%-d %b %H:%M:%S"),
            24.0,
            kit::TEXT,
        );
        k.text_fit(
            pos2(xs[1], mid),
            Align2::LEFT_CENTER,
            e.system_type.as_deref().unwrap_or("?"),
            24.0,
            Color32::WHITE,
            260.0,
        );
        k.text_fit(
            pos2(xs[2], mid),
            Align2::LEFT_CENTER,
            e.detail.as_deref().unwrap_or(""),
            24.0,
            kit::DIM,
            w - (xs[2] - origin.x) - 14.0,
        );
    }
    table.bottom() - origin.y
}
