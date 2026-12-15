//! Overview (D14 §3.1; S9.4, S8.1–S8.3, S8.5, S8.6, S8.13, Table B): the
//! `SoC` and `SoH` gauges, pack voltage, current, power, time to full / empty,
//! the four temperatures with the maximum marked, today's Ah / Wh, the fan duty
//! and speed, and the first two active faults.

#![expect(
    clippy::many_single_char_names,
    reason = "drawing code: k is the kit; x, y, w, h are geometry; s and l the sample and its levels"
)]

use super::kit::{self, Kit, Look};
use super::{Ctx, Page, at};
use bess_core::colour::Level;
use bess_core::estimate::{self, TimeTo};
use eframe::egui::{Align2, Color32, Pos2, Rect, Shape, Stroke, pos2, vec2};

/// Width of the gauge column.
const GAUGES_W: f32 = 262.0;
const GAP: f32 = 12.0;

/// Draws the page; returns its height.
#[expect(
    clippy::too_many_lines,
    reason = "one page, drawn top to bottom in screen order"
)]
pub fn show(k: &mut Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>, page: &mut Page) -> f32 {
    let (s, l, _) = ctx.sample();
    let hidden = ctx.hidden();
    let stale = ctx.stale();

    // Gauges: SoC, and SoH "being measured" until D11 has a baseline (DD-65).
    let gauges = Rect::from_min_size(origin, vec2(GAUGES_W, 470.0));
    k.rect(gauges, 14, kit::TILE);
    let soc_look = ctx.look(l.soc);
    gauge(
        k,
        pos2(gauges.center().x, gauges.top() + 120.0),
        if hidden { None } else { s.soc_pct },
        "SoC",
        None,
        soc_look,
    );
    gauge(
        k,
        pos2(gauges.center().x, gauges.top() + 352.0),
        None,
        "SoH",
        Some("being measured"),
        if stale || hidden {
            Look::Stale
        } else {
            Look::Live(Level::Normal)
        },
    );

    let x0 = GAUGES_W + 14.0;
    let rw = w - x0;
    let cols = |n: usize, h: f32, y: f32| -> Vec<Rect> {
        let tw = (rw - GAP * kit::len_f32(n - 1)) / kit::len_f32(n);
        (0..n)
            .map(|i| {
                Rect::from_min_size(
                    at(origin, x0 + (tw + GAP) * kit::len_f32(i), y),
                    vec2(tw, h),
                )
            })
            .collect()
    };

    // Row 1: pack voltage, current (S8.8 sign), power, time to full / empty.
    let r = cols(4, 100.0, 0.0);
    k.value_tile(
        r[0],
        "Pack voltage",
        &kit::value_text(ctx.look(Level::Normal), s.pack_v, |x| format!("{x:.2} V")),
        ctx.look(Level::Normal),
        42.0,
    );
    k.value_tile(
        r[1],
        "Current",
        &kit::value_text(ctx.look(l.current), s.current_a, |x| {
            format!("{} A", kit::signed(x, 2))
        }),
        ctx.look(l.current),
        42.0,
    );
    k.value_tile(
        r[2],
        "Power",
        &kit::value_text(ctx.look(Level::Normal), s.power_w, |x| {
            format!("{} W", kit::signed(x, 1))
        }),
        ctx.look(Level::Normal),
        42.0,
    );
    let estimate = estimate::time_to(s.soc_pct, s.current_a, ctx.live.capacity_ah, None);
    let (label, value, look) = match (hidden, estimate) {
        (true, _) => ("Time to full / empty", "--".to_owned(), Look::Hidden),
        (false, None) => (
            "Time to full / empty (|I| < 0.2 A)",
            "--:--".to_owned(),
            Look::Stale,
        ),
        (false, Some(t @ TimeTo::Full(_))) => {
            ("Time to full (hh:mm)", t.hh_mm(), ctx.look(Level::Normal))
        }
        (false, Some(t @ TimeTo::Empty(_))) => {
            ("Time to empty (hh:mm)", t.hh_mm(), ctx.look(Level::Normal))
        }
    };
    k.value_tile(r[3], label, &value, look, 42.0);

    // Row 2: the temperatures, the highest valid one marked; NTC4 only when
    // fitted (D14 §3.1).
    let mut temps = vec![
        ("Cell", s.t_cell_c, l.t_cell),
        ("Terminal", s.t_terminal_c, l.t_terminal),
        ("Air out", s.t_air_out_c, l.t_air_out),
    ];
    if ctx.ntc4() {
        temps.push(("Air in", s.t_air_in_c, l.t_air_in));
    }
    let max = temps
        .iter()
        .enumerate()
        .filter_map(|(i, t)| t.1.map(|v| (i, v)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i);
    for (i, (rect, (name, value, level))) in cols(temps.len(), 92.0, 112.0)
        .into_iter()
        .zip(&temps)
        .enumerate()
    {
        let look = ctx.look(*level);
        k.value_tile(
            rect,
            name,
            &kit::value_text(look, *value, |x| format!("{x:.1} °C")),
            look,
            36.0,
        );
        if max == Some(i) && !hidden {
            let (_, _, lab) = look.colours();
            let lw = k.text_width(name, 22.0);
            k.mark(
                pos2(rect.left() + 16.0 + lw + 10.0, rect.bottom() - 21.0),
                true,
                22.0,
                lab,
            );
        }
    }

    // Row 3: today (local day, DD-95) and the fans.
    let tw = (rw - GAP) * 1.25 / 2.25;
    let today_r = Rect::from_min_size(at(origin, x0, 216.0), vec2(tw, 100.0));
    let fans_r = Rect::from_min_size(at(origin, x0 + tw + GAP, 216.0), vec2(rw - tw - GAP, 100.0));
    let dim_look = if stale || hidden {
        Look::Stale
    } else {
        Look::Live(Level::Normal)
    };
    let (fill, text, lab) = dim_look.colours();
    k.rect(today_r, 14, fill);
    k.text(
        today_r.min + vec2(16.0, 10.0),
        Align2::LEFT_TOP,
        "Today (since 00:00)",
        22.0,
        lab,
    );
    let period = ctx.period();
    let now = ctx.now;
    let today = ctx.stored.today(now, period).copied();
    let cell = |v: Option<f64>, d: usize| match (hidden, v) {
        (true, _) | (_, None) => "--".to_owned(),
        (false, Some(x)) => format!("{x:.d$}"),
    };
    let half = (tw - 32.0) / 2.0;
    for (row, (a, b, unit, d)) in [
        (today.map(|t| t.ah_chg), today.map(|t| t.ah_dis), "Ah", 2),
        (today.map(|t| t.wh_chg), today.map(|t| t.wh_dis), "Wh", 1),
    ]
    .into_iter()
    .enumerate()
    {
        let y = today_r.top() + 50.0 + 30.0 * kit::len_f32(row);
        k.text(
            pos2(today_r.left() + 16.0, y),
            Align2::LEFT_CENTER,
            &format!("in {} {unit}", cell(a, d)),
            26.0,
            text,
        );
        k.text(
            pos2(today_r.left() + 16.0 + half, y),
            Align2::LEFT_CENTER,
            &format!("out {} {unit}", cell(b, d)),
            26.0,
            text,
        );
    }

    // Yellow while a fan is stopped (E12, Expo dead-fan rule).
    let fan_look = if ctx.live.fan_stopped.contains(&true) {
        Look::Live(Level::Warning)
    } else if stale {
        Look::Stale
    } else {
        Look::Live(Level::Normal)
    };
    let (fill, text, lab) = fan_look.colours();
    k.rect(fans_r, 14, fill);
    let reason = ctx
        .live
        .fan
        .map_or_else(|| "--".to_owned(), |f| f.reason.to_string());
    k.text_fit(
        fans_r.min + vec2(16.0, 10.0),
        Align2::LEFT_TOP,
        &format!("Fans · {reason}"),
        22.0,
        lab,
        fans_r.width() - 32.0,
    );
    let duty = ctx
        .live
        .fan
        .map_or_else(|| "--".to_owned(), |f| format!("{} %", f.duty_pct));
    let d = k.text(
        pos2(fans_r.left() + 16.0, fans_r.top() + 66.0),
        Align2::LEFT_CENTER,
        &duty,
        34.0,
        text,
    );
    // Expo 3 (DD-109): each fan's speed from its EMC2101 tach.
    let speed = |r: Option<u16>| r.map_or_else(|| "--".to_owned(), |r| r.to_string());
    let [fan1, fan2] = ctx.live.fan_rpm;
    let rpm = format!("{} / {} rpm", speed(fan1), speed(fan2));
    let rpm_colour = if fan1.is_some() || fan2.is_some() {
        text
    } else {
        kit::GREY
    };
    k.text(
        pos2(d.right() + 14.0, fans_r.top() + 68.0),
        Align2::LEFT_CENTER,
        &rpm,
        26.0,
        rpm_colour,
    );

    // Active faults, at most two rows (S8.5, S8.10).
    let faults = &ctx.live.faults;
    let y = 330.0;
    k.heading(
        at(origin, x0, y),
        &format!("Active faults ({})", faults.len()),
    );
    if faults.len() > 2 {
        let label = "All faults ›";
        let cw = k.text_width(label, 25.0) + 40.0;
        let (_, tapped) = k.chip(
            at(origin, w - cw, y - 14.0),
            56.0,
            label,
            false,
            "all-faults",
        );
        if tapped {
            *page = Page::Faults;
        }
    }
    let times = ctx
        .stored
        .open_faults()
        .map(<[_]>::to_vec)
        .unwrap_or_default();
    let mut y = y + 40.0;
    if faults.is_empty() {
        let r = Rect::from_min_size(at(origin, x0, y), vec2(rw, 60.0));
        k.rect(r, 12, kit::TILE);
        k.text(
            pos2(r.left() + 16.0, r.center().y),
            Align2::LEFT_CENTER,
            "No active faults",
            26.0,
            kit::DIM,
        );
        y += 68.0;
    }
    for (i, f) in faults.iter().take(2).enumerate() {
        let r = Rect::from_min_size(at(origin, x0, y), vec2(rw, 60.0));
        if k.tap(r, ("fault-row", i)).clicked() {
            *page = Page::Faults;
        }
        k.rect(r, 12, kit::TILE);
        k.fault_edge(r, f.severity, stale);
        let colour = if stale { kit::GREY } else { kit::TEXT };
        let t = k.text(
            pos2(r.left() + 26.0, r.center().y),
            Align2::LEFT_CENTER,
            &format!("{} {}", f.code, f.name),
            26.0,
            colour,
        );
        k.severity(
            pos2(t.right() + 14.0, r.center().y),
            Align2::LEFT_CENTER,
            f.severity,
            false,
        );
        let since = times
            .iter()
            .find(|(c, _)| *c == f.code.number())
            .map_or_else(String::new, |(_, ts)| ctx.local(*ts, "%H:%M:%S"));
        k.text(
            pos2(r.right() - 16.0, r.center().y),
            Align2::RIGHT_CENTER,
            &since,
            22.0,
            kit::DIM,
        );
        y += 68.0;
    }
    y.max(gauges.height())
}

/// A 270° gauge (mockup `gauge`): the value arc, the number in the middle
/// and the label under it.
fn gauge(k: &Kit, center: Pos2, value: Option<f64>, label: &str, sub: Option<&str>, look: Look) {
    const R: f32 = 93.0;
    let arc = |from: f32, to: f32| -> Vec<Pos2> {
        let n = 48;
        (0..=n)
            .map(|i| {
                let deg = from + (to - from) * kit::len_f32(i) / kit::len_f32(n);
                let a = deg.to_radians();
                center + vec2(R * a.sin(), -R * a.cos())
            })
            .collect()
    };
    let track = Color32::from_rgb(0x33, 0x39, 0x44);
    let width = 20.0;
    let p = k.painter();
    let draw = |pts: Vec<Pos2>, colour: Color32| {
        if let (Some(a), Some(b)) = (pts.first().copied(), pts.last().copied()) {
            p.circle_filled(a, width / 2.0, colour);
            p.circle_filled(b, width / 2.0, colour);
        }
        p.add(Shape::line(pts, Stroke::new(width, colour)));
    };
    draw(arc(-135.0, 135.0), track);
    let colour = match look {
        Look::Live(Level::Warning) => kit::YELLOW,
        Look::Live(Level::Alarm) => kit::RED,
        Look::Live(Level::Normal) => kit::BLUE,
        Look::Stale | Look::Hidden => kit::GREY,
    };
    if let Some(v) = value {
        #[expect(clippy::cast_possible_truncation, reason = "a percentage")]
        let v = v.clamp(0.5, 100.0) as f32;
        draw(arc(-135.0, -135.0 + 270.0 * v / 100.0), colour);
    }
    let text_colour = if matches!(look, Look::Stale | Look::Hidden) {
        kit::GREY
    } else {
        kit::TEXT
    };
    match (value, sub) {
        (Some(v), _) => {
            k.text(
                center + vec2(0.0, 4.0),
                Align2::CENTER_CENTER,
                &format!("{v:.0} %"),
                57.0,
                text_colour,
            );
        }
        (None, Some(sub)) => {
            k.text(
                center + vec2(0.0, -8.0),
                Align2::CENTER_CENTER,
                "N/A",
                32.0,
                text_colour,
            );
            k.text(
                center + vec2(0.0, 26.0),
                Align2::CENTER_CENTER,
                sub,
                20.0,
                kit::DIM,
            );
        }
        (None, None) => {
            k.text(center, Align2::CENTER_CENTER, "--", 34.0, text_colour);
        }
    }
    k.text(
        center + vec2(0.0, 92.0),
        Align2::CENTER_CENTER,
        label,
        26.0,
        kit::DIM,
    );
}
