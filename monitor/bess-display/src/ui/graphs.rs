//! Graphs (D14 §3.3; S9.6–S9.8, DD-101, DD-104): one plot per signal
//! group, ranges 1 h to All, the tier picked as DD-49 says, a min–max band
//! with the average line for 10-min and daily data, a gap in the line where
//! the data has one (DD-10), and a tap for the exact time and values.

#![expect(
    clippy::many_single_char_names,
    reason = "drawing code: k is the kit; x, y, w, h are geometry; s and l the sample and its levels"
)]

use super::kit::{self, Btn, Kit};
use super::{Ctx, at};
use crate::data::GraphData;
use crate::export;
use bess_core::history::{Point, Tier};
use bess_core::signals::SIGNAL_COUNT;
use eframe::egui::{Align2, Color32, Mesh, Pos2, Rect, Shape, Stroke, pos2, vec2};
use jiff::Timestamp;

const HOUR_MS: i64 = 3_600_000;
const DAY_MS: i64 = 24 * HOUR_MS;

/// The ranges (S9.7, DD-104): label and length; `None` = everything.
const RANGES: [(&str, Option<i64>); 5] = [
    ("1 h", Some(HOUR_MS)),
    ("24 h", Some(DAY_MS)),
    ("7 d", Some(7 * DAY_MS)),
    ("30 d", Some(30 * DAY_MS)),
    ("All", None),
];

const PLOT: eframe::egui::Vec2 = vec2(790.0, 528.0);
const L: f32 = 80.0;
const T: f32 = 24.0;
const B: f32 = 52.0;

/// One line: a signal index into `SIGNAL_COLUMNS`.
#[derive(Clone, Copy)]
struct Line {
    signal: usize,
    name: &'static str,
    unit: &'static str,
    decimals: usize,
    colour: usize,
    right: bool,
}

const fn line(
    signal: usize,
    name: &'static str,
    unit: &'static str,
    decimals: usize,
    colour: usize,
    right: bool,
) -> Line {
    Line {
        signal,
        name,
        unit,
        decimals,
        colour,
        right,
    }
}

struct Group {
    label: &'static str,
    lines: &'static [Line],
    /// A fixed left axis.
    fixed: Option<(f64, f64)>,
    /// `SoH` results as dots (D11; none stored yet).
    soh: bool,
}

/// The groups of D14 §3.3; signal indices as in `SIGNAL_COLUMNS`.
const GROUPS: [Group; 6] = [
    Group {
        label: "Temps",
        lines: &[
            line(7, "Cell", "°C", 1, 1, false),
            line(8, "Terminal", "°C", 1, 2, false),
            line(9, "Air out", "°C", 1, 0, false),
            line(10, "Air in", "°C", 1, 3, false),
        ],
        fixed: None,
        soh: false,
    },
    Group {
        label: "SoC · SoH",
        lines: &[line(11, "SoC", "%", 1, 0, false)],
        fixed: Some((0.0, 100.0)),
        soh: true,
    },
    Group {
        label: "Voltage",
        lines: &[line(0, "Pack", "V", 2, 0, false)],
        fixed: None,
        soh: false,
    },
    Group {
        label: "Current · Power",
        lines: &[
            line(1, "Current", "A", 2, 0, false),
            line(2, "Power", "W", 1, 1, true),
        ],
        fixed: None,
        soh: false,
    },
    Group {
        label: "Cells",
        lines: &[
            line(3, "CG1", "V", 3, 0, false),
            line(4, "CG2", "V", 3, 1, false),
            line(5, "CG3", "V", 3, 2, false),
            line(6, "CG4", "V", 3, 3, false),
        ],
        fixed: None,
        soh: false,
    },
    Group {
        // Expo 3 (DD-109): each fan's speed from its EMC2101 tach.
        label: "Fans",
        lines: &[
            line(12, "Duty", "%", 0, 0, false),
            line(13, "Fan 1", "rpm", 0, 1, true),
            line(14, "Fan 2", "rpm", 0, 2, true),
        ],
        fixed: None,
        soh: false,
    },
];

/// The page's state.
pub struct State {
    group: usize,
    range: usize,
    hidden: [bool; SIGNAL_COUNT],
    /// The tapped point's time.
    pub tap: Option<Timestamp>,
}

impl Default for State {
    fn default() -> Self {
        State {
            group: 0,
            range: 1,
            hidden: [false; SIGNAL_COUNT],
            tap: None,
        }
    }
}

impl State {
    /// Picks a range: 0 = 1 h … 4 = All (`--screenshots`).
    pub fn show_range(&mut self, range: usize) {
        self.range = range.min(RANGES.len() - 1);
        self.tap = None;
    }
}

/// Draws the page; returns its height.
#[expect(
    clippy::too_many_lines,
    reason = "one page, drawn top to bottom in screen order"
)]
pub fn show(k: &mut Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>, st: &mut State) -> f32 {
    let labels: Vec<&str> = GROUPS.iter().map(|g| g.label).collect();
    if let Some(i) = k.chips(origin, 64.0, &labels, st.group, "group") {
        st.group = i;
        st.tap = None;
    }
    let group = &GROUPS[st.group];
    let ntc4 = ctx.ntc4();
    let lines: Vec<Line> = group
        .lines
        .iter()
        .copied()
        .filter(|l| l.signal != 10 || ntc4)
        .collect();

    // Range buttons, 3 per row (D14 §3.3).
    let rx = PLOT.x + 12.0;
    let rw = w - rx;
    let bw = (rw - 16.0) / 3.0;
    for (i, (label, _)) in RANGES.iter().enumerate() {
        let r = Rect::from_min_size(
            at(
                origin,
                rx + (bw + 8.0) * kit::len_f32(i % 3),
                70.0 + 92.0 * kit::len_f32(i / 3),
            ),
            vec2(bw, 84.0),
        );
        let style = if i == st.range {
            Btn::Primary
        } else {
            Btn::Normal
        };
        if k.button(r, label, style, ("range", i)) {
            st.range = i;
            st.tap = None;
        }
    }

    let tile = Rect::from_min_size(at(origin, 0.0, 70.0), PLOT);
    k.rect(tile, 14, kit::TILE);
    let now = ctx.now;
    let tz = ctx.tz();
    let data = match ctx.stored.graph(RANGES[st.range].1, now) {
        Ok(d) => Some(d),
        Err(e) => {
            k.text_wrap(
                tile.min + vec2(30.0, 30.0),
                &format!("No graph data: {e}"),
                24.0,
                kit::DIM,
                PLOT.x - 60.0,
            );
            None
        }
    };
    let Some(data) = data else {
        return 70.0 + PLOT.y;
    };
    let tier_text = match data.tier {
        Tier::Ring => "ring buffer, 1 s data",
        Tier::TenMin => "agg_10min, min–max band + average",
        Tier::Daily => "agg_daily, min–max band + average",
    };
    k.text_wrap(
        at(origin, rx + 2.0, 70.0 + 184.0 + 4.0),
        &format!("{tier_text} · {} points", data.points.len()),
        19.0,
        kit::DIM,
        rw - 4.0,
    );

    let plot = Plot::new(tile, data, &lines, group, &st.hidden, now);
    let response = k.tap(tile, "plot");
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        let nearest = if p.x >= plot.area.left() && p.x <= plot.area.right() {
            plot.nearest(p.x)
        } else {
            None
        };
        st.tap = match (nearest, st.tap) {
            (Some(i), Some(old)) if data.points[i].ts == old => None,
            (Some(i), _) => Some(data.points[i].ts),
            (None, _) => None,
        };
    }
    let tapped = st
        .tap
        .and_then(|ts| data.points.iter().position(|p| p.ts == ts));
    if data.points.is_empty() {
        k.text(
            plot.area.center() - vec2(0.0, 20.0),
            Align2::CENTER_CENTER,
            "No data in this range yet",
            28.0,
            kit::DIM,
        );
        k.text_wrap(
            pos2(plot.area.left() + 20.0, plot.area.center().y + 10.0),
            &format!(
                "The {}: {}.",
                export::tier_name(data.tier),
                export::empty_hint(data.tier)
            ),
            21.0,
            kit::DIM,
            plot.area.width() - 40.0,
        );
    } else {
        plot.draw(k, &tz, st.range, tapped);
    }

    // Readout of the tapped point (S9.7, S9.8).
    let readout = Rect::from_min_size(at(origin, rx, 70.0 + 240.0), vec2(rw, 150.0));
    k.rect(readout, 14, kit::TILE);
    let mut y = readout.top() + 14.0;
    match tapped {
        None => {
            k.text_wrap(
                pos2(readout.left() + 16.0, y),
                "Tap the graph for the exact time and value.",
                22.0,
                kit::DIM,
                rw - 32.0,
            );
        }
        Some(i) => {
            let p = &data.points[i];
            let when = match data.tier {
                Tier::Ring => super::local(&tz, p.ts, "%a %-d %b %H:%M:%S"),
                Tier::TenMin => format!(
                    "{}–{}",
                    super::local(&tz, p.ts, "%a %-d %b %H:%M"),
                    super::local(&tz, bess_core::wallclock::add_ms(p.ts, 600_000), "%H:%M")
                ),
                Tier::Daily => format!("{} (whole day)", super::local(&tz, p.ts, "%a %-d %b")),
            };
            k.text(
                pos2(readout.left() + 16.0, y),
                Align2::LEFT_TOP,
                &when,
                22.0,
                kit::TEXT,
            );
            y += 30.0;
            for l in lines.iter().filter(|l| !st.hidden[l.signal]) {
                let s = p.stats[l.signal];
                let d = l.decimals;
                let text = match (s.avg, data.tier) {
                    (None, _) => format!("{} –", l.name),
                    (Some(a), Tier::Ring) => format!("{} {a:.d$} {}", l.name, l.unit),
                    (Some(a), _) => format!(
                        "{} {a:.d$} {} ({:.d$} to {:.d$})",
                        l.name,
                        l.unit,
                        s.min.unwrap_or(a),
                        s.max.unwrap_or(a)
                    ),
                };
                swatch(
                    k,
                    pos2(readout.left() + 16.0, y + 11.0),
                    kit::SERIES[l.colour],
                );
                k.text_fit(
                    pos2(readout.left() + 38.0, y),
                    Align2::LEFT_TOP,
                    &text,
                    21.0,
                    kit::TEXT,
                    rw - 54.0,
                );
                y += 28.0;
            }
        }
    }

    // Legend: tap a row to hide its line; min to max over the range.
    let mut rows: Vec<(Option<Line>, String)> = lines
        .iter()
        .map(|l| {
            let (lo, hi) = data
                .points
                .iter()
                .fold((None::<f64>, None::<f64>), |(lo, hi), p| {
                    let s = p.stats[l.signal];
                    (opt_min(lo, s.min), opt_max(hi, s.max))
                });
            let d = l.decimals;
            let stats = match (lo, hi) {
                (Some(a), Some(b)) => format!("{a:.d$} to {b:.d$} {}", l.unit),
                _ => "no data".to_owned(),
            };
            (Some(*l), stats)
        })
        .collect();
    if group.soh {
        rows.push((None, "no results yet (D11)".to_owned()));
    }
    let legend = Rect::from_min_size(
        at(origin, rx, 70.0 + 398.0),
        vec2(rw, 42.0 * kit::len_f32(rows.len())),
    );
    k.rect(legend, 14, kit::TILE);
    let n = rows.len();
    for (i, (l, stats)) in rows.into_iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(legend.left() + 14.0, legend.top() + 42.0 * kit::len_f32(i)),
            vec2(rw - 28.0, 42.0),
        );
        let (name, colour, off) = match l {
            Some(l) => {
                if k.tap(r, ("legend", l.signal)).clicked() {
                    st.hidden[l.signal] = !st.hidden[l.signal];
                }
                (l.name, kit::SERIES[l.colour], st.hidden[l.signal])
            }
            None => ("SoH", kit::SERIES[3], false),
        };
        let a = if off { 0.4 } else { 1.0 };
        swatch(k, pos2(r.left(), r.center().y), kit::alpha(colour, a));
        k.text(
            pos2(r.left() + 22.0, r.center().y),
            Align2::LEFT_CENTER,
            name,
            23.0,
            kit::alpha(kit::DIM, a),
        );
        k.text_fit(
            r.right_center(),
            Align2::RIGHT_CENTER,
            if off { "hidden" } else { &stats },
            23.0,
            kit::alpha(kit::TEXT, a),
            r.width() - 110.0,
        );
        if i + 1 < n {
            k.painter()
                .hline(r.x_range(), r.bottom(), Stroke::new(1.0, kit::LINE));
        }
    }
    (70.0 + PLOT.y).max(legend.bottom() - origin.y)
}

fn swatch(k: &Kit, left_center: Pos2, colour: Color32) {
    k.rect(
        Rect::from_center_size(left_center + vec2(7.0, 0.0), vec2(14.0, 14.0)),
        2,
        colour,
    );
}

fn opt_min(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn opt_max(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    }
}

/// The axes of one plot.
struct Plot<'a> {
    area: Rect,
    data: &'a GraphData,
    lines: Vec<Line>,
    from_ms: i64,
    to_ms: i64,
    left: (f64, f64),
    right: Option<(f64, f64)>,
    /// Two points further apart than this are not joined (DD-10).
    gap_ms: i64,
}

impl<'a> Plot<'a> {
    fn new(
        tile: Rect,
        data: &'a GraphData,
        lines: &[Line],
        group: &Group,
        hidden: &[bool; SIGNAL_COUNT],
        now: Timestamp,
    ) -> Plot<'a> {
        let has_right = lines.iter().any(|l| l.right);
        let area = Rect::from_min_max(
            tile.min + vec2(L, T),
            tile.max - vec2(if has_right { 88.0 } else { 20.0 }, B),
        );
        let visible: Vec<Line> = lines
            .iter()
            .copied()
            .filter(|l| !hidden[l.signal])
            .collect();
        let span = |right: bool| -> Option<(f64, f64)> {
            let (lo, hi) = data
                .points
                .iter()
                .flat_map(|p| {
                    visible
                        .iter()
                        .filter(|l| l.right == right)
                        .map(move |l| p.stats[l.signal])
                })
                .fold((None, None), |(lo, hi), s| {
                    (opt_min(lo, s.min), opt_max(hi, s.max))
                });
            let (lo, hi) = (lo?, hi?);
            let pad = if hi > lo { (hi - lo) * 0.08 } else { 1.0 };
            Some((lo - pad, hi + pad))
        };
        let left = group.fixed.or_else(|| span(false)).unwrap_or((0.0, 1.0));
        let right = if has_right {
            Some(span(true).unwrap_or((0.0, 1.0)))
        } else {
            None
        };
        let to_ms = now.as_millisecond();
        // "All" starts at the first stored day, not at the year 2000.
        let from_ms = if data.range.from.as_millisecond() < to_ms - 400 * DAY_MS {
            data.points
                .first()
                .map_or(to_ms - DAY_MS, |p| p.ts.as_millisecond())
        } else {
            data.range.from.as_millisecond()
        };
        let gap_ms = match data.tier {
            Tier::Ring => 3_000,
            Tier::TenMin => 15 * 60_000,
            Tier::Daily => 36 * HOUR_MS,
        };
        Plot {
            area,
            data,
            lines: visible,
            from_ms,
            to_ms: to_ms.max(from_ms + 1),
            left,
            right,
            gap_ms,
        }
    }

    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "screen coordinates"
    )]
    fn x(&self, ts: Timestamp) -> f32 {
        let f = (ts.as_millisecond() - self.from_ms) as f64 / (self.to_ms - self.from_ms) as f64;
        self.area.left() + self.area.width() * f as f32
    }

    #[expect(clippy::cast_possible_truncation, reason = "screen coordinates")]
    fn y(&self, v: f64, right: bool) -> f32 {
        let (lo, hi) = if right {
            self.right.unwrap_or(self.left)
        } else {
            self.left
        };
        self.area.bottom() - self.area.height() * ((v - lo) / (hi - lo)) as f32
    }

    /// The point nearest to screen `x`.
    fn nearest(&self, x: f32) -> Option<usize> {
        self.data
            .points
            .iter()
            .enumerate()
            .min_by(|a, b| {
                (self.x(a.1.ts) - x)
                    .abs()
                    .total_cmp(&(self.x(b.1.ts) - x).abs())
            })
            .map(|(i, _)| i)
    }

    fn joined(&self, a: &Point, b: &Point) -> bool {
        b.ts.as_millisecond() - a.ts.as_millisecond() <= self.gap_ms
    }

    #[expect(
        clippy::too_many_lines,
        reason = "grid, axes, bands, lines and the crosshair of one plot"
    )]
    fn draw(&self, k: &Kit, tz: &jiff::tz::TimeZone, range: usize, tapped: Option<usize>) {
        let painter = k.painter().with_clip_rect(self.area.expand(2.0));
        let full = k.painter();
        // Grid and the left / right axis labels.
        for t in super::cells::nice_ticks(self.left.0, self.left.1, 6) {
            let y = self.y(t, false);
            full.hline(self.area.x_range(), y, Stroke::new(1.0, kit::GRID));
            k.text(
                pos2(self.area.left() - 10.0, y),
                Align2::RIGHT_CENTER,
                &tick_text(t, self.left),
                21.0,
                kit::DIM,
            );
        }
        if let Some(r) = self.right {
            for t in super::cells::nice_ticks(r.0, r.1, 6) {
                k.text(
                    pos2(self.area.right() + 10.0, self.y(t, true)),
                    Align2::LEFT_CENTER,
                    &tick_text(t, r),
                    21.0,
                    kit::DIM,
                );
            }
        }
        let unit = |right: bool| self.lines.iter().find(|l| l.right == right).map(|l| l.unit);
        let top = self.area.top() - T;
        if let Some(u) = unit(false) {
            k.text(
                pos2(self.area.left() - L + 6.0, top + 10.0),
                Align2::LEFT_CENTER,
                u,
                20.0,
                kit::DIM,
            );
        }
        if let (Some(u), Some(_)) = (unit(true), self.right) {
            k.text(
                pos2(self.area.right() + 82.0, top + 10.0),
                Align2::RIGHT_CENTER,
                u,
                20.0,
                kit::DIM,
            );
        }
        for (ts, label) in time_ticks(self.from_ms, self.to_ms, range, tz) {
            let x = self.x(ts);
            full.vline(
                x,
                self.area.y_range(),
                Stroke::new(1.0, Color32::from_rgb(0x22, 0x26, 0x2e)),
            );
            k.text(
                pos2(x, self.area.bottom() + 26.0),
                Align2::CENTER_CENTER,
                &label,
                21.0,
                kit::DIM,
            );
        }

        let points = &self.data.points;
        for l in &self.lines {
            let colour = kit::SERIES[l.colour];
            // The min–max band for aggregate data (S9.8).
            if self.data.tier != Tier::Ring {
                let mut mesh = Mesh::default();
                let band = kit::alpha(colour, 0.22);
                for pair in points.windows(2) {
                    let (a, b) = (&pair[0], &pair[1]);
                    let (sa, sb) = (a.stats[l.signal], b.stats[l.signal]);
                    let (Some(a_lo), Some(a_hi), Some(b_lo), Some(b_hi)) =
                        (sa.min, sa.max, sb.min, sb.max)
                    else {
                        continue;
                    };
                    if !self.joined(a, b) {
                        continue;
                    }
                    let base = u32::try_from(mesh.vertices.len()).unwrap_or(u32::MAX);
                    for p in [
                        pos2(self.x(a.ts), self.y(a_hi, l.right)),
                        pos2(self.x(b.ts), self.y(b_hi, l.right)),
                        pos2(self.x(b.ts), self.y(b_lo, l.right)),
                        pos2(self.x(a.ts), self.y(a_lo, l.right)),
                    ] {
                        mesh.colored_vertex(p, band);
                    }
                    mesh.add_triangle(base, base + 1, base + 2);
                    mesh.add_triangle(base, base + 2, base + 3);
                }
                painter.add(Shape::mesh(mesh));
            }
            // The average line, broken at gaps and invalid values (DD-10, DD-41).
            let mut segment: Vec<Pos2> = Vec::new();
            let mut last: Option<&Point> = None;
            let flush = |segment: &mut Vec<Pos2>| {
                match segment.len() {
                    0 => {}
                    1 => {
                        painter.circle_filled(segment[0], 2.5, colour);
                    }
                    _ => {
                        painter.add(Shape::line(
                            std::mem::take(segment),
                            Stroke::new(3.0, colour),
                        ));
                    }
                }
                segment.clear();
            };
            for p in points {
                let Some(v) = p.stats[l.signal].avg else {
                    flush(&mut segment);
                    last = None;
                    continue;
                };
                if last.is_some_and(|a| !self.joined(a, p)) {
                    flush(&mut segment);
                }
                segment.push(pos2(self.x(p.ts), self.y(v, l.right)));
                last = Some(p);
            }
            flush(&mut segment);
        }

        if let Some(i) = tapped {
            let p = &points[i];
            let x = self.x(p.ts);
            full.vline(x, self.area.y_range(), Stroke::new(2.0, Color32::WHITE));
            for l in &self.lines {
                if let Some(v) = p.stats[l.signal].avg {
                    let c = pos2(x, self.y(v, l.right));
                    full.circle_filled(c, 8.0, kit::SERIES[l.colour]);
                    full.circle_stroke(c, 8.0, Stroke::new(2.0, Color32::WHITE));
                }
            }
        }
    }
}

/// A tick label with as many decimals as the tick step needs.
fn tick_text(v: f64, span: (f64, f64)) -> String {
    let step = (span.1 - span.0) / 6.0;
    let decimals = if step >= 1.0 {
        0
    } else {
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small digit count"
        )]
        let d = (-step.log10()).ceil().clamp(0.0, 4.0) as usize;
        d
    };
    format!("{v:.decimals$}")
}

/// Time axis ticks in local time (DD-95): every 10 min for 1 h, 3 h for
/// 24 h, a day for 7 d, 5 days for 30 d, and a round number of days for All.
fn time_ticks(
    from_ms: i64,
    to_ms: i64,
    range: usize,
    tz: &jiff::tz::TimeZone,
) -> Vec<(Timestamp, String)> {
    let (step, format) = match range {
        0 => (10 * 60_000, "%H:%M"),
        1 => (3 * HOUR_MS, "%H:%M"),
        2 => (DAY_MS, "%a"),
        3 => (5 * DAY_MS, "%-d %b"),
        _ => {
            let days = (to_ms - from_ms) / DAY_MS / 6;
            let step = [1, 2, 5, 10, 20, 30, 60, 90, 180, 365]
                .into_iter()
                .find(|&d| d >= days)
                .unwrap_or(365);
            (step * DAY_MS, "%-d %b")
        }
    };
    let Ok(start) = Timestamp::from_millisecond(from_ms) else {
        return Vec::new();
    };
    let offset_ms = i64::from(tz.to_offset(start).seconds()) * 1000;
    let mut t = (from_ms + offset_ms).div_euclid(step) * step - offset_ms + step;
    let mut out = Vec::new();
    while t < to_ms && out.len() < 40 {
        if let Ok(ts) = Timestamp::from_millisecond(t) {
            out.push((ts, super::local(tz, ts, format)));
        }
        t += step;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_ticks_fall_on_local_hours() {
        let tz = jiff::tz::TimeZone::get("Europe/Amsterdam").unwrap();
        let to: Timestamp = "2026-11-30T10:05:00Z".parse().unwrap();
        let from = to.as_millisecond() - DAY_MS;
        let ticks = time_ticks(from, to.as_millisecond(), 1, &tz);
        let labels: Vec<&str> = ticks.iter().map(|(_, l)| l.as_str()).collect();
        assert_eq!(
            labels,
            [
                "12:00", "15:00", "18:00", "21:00", "00:00", "03:00", "06:00", "09:00"
            ]
        );
    }

    #[test]
    fn tick_text_uses_the_decimals_the_step_needs() {
        assert_eq!(tick_text(30.0, (20.0, 40.0)), "30");
        assert_eq!(tick_text(3.3, (3.2, 3.4)), "3.30");
        assert_eq!(tick_text(13.26, (13.0, 14.0)), "13.3");
    }
}
