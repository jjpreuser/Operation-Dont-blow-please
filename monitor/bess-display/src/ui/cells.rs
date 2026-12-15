//! Cells (D14 §3.2; S9.5, S8.4): the four cell-group voltages as bars and
//! as a table, min and max marked, ΔV; the y axis zoomed to the values
//! ± 50 mV, with the yellow (S8.11) and red (CONFIG) levels dashed when in
//! view.

#![expect(
    clippy::many_single_char_names,
    reason = "drawing code: k is the kit; x, y, w, h are geometry; s and l the sample and its levels"
)]

use super::Ctx;
use super::kit::{self, Kit, Look};
use bess_core::colour::{Level, WarningLevels};
use eframe::egui::{Align2, Color32, CornerRadius, Pos2, Rect, Shape, Stroke, pos2, vec2};

const CHART: eframe::egui::Vec2 = vec2(690.0, 560.0);

/// Draws the page; returns its height.
#[expect(
    clippy::too_many_lines,
    reason = "one page, drawn top to bottom in screen order"
)]
pub fn show(k: &Kit, origin: Pos2, w: f32, ctx: &Ctx<'_>) -> f32 {
    let (s, l, _) = ctx.sample();
    let hidden = ctx.hidden();
    let cells = s.cell_v;
    let valid: Vec<(usize, f64)> = cells
        .iter()
        .enumerate()
        .filter_map(|(i, v)| v.map(|v| (i, v)))
        .collect();
    let min = valid.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1));
    let max = valid.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1));
    let (lo, hi) = match (min, max) {
        (Some(a), Some(b)) if !hidden => (a.1, b.1),
        _ => (3.25, 3.35),
    };
    let y0 = ((lo - 0.05) * 100.0).floor() / 100.0;
    let y1 = ((hi + 0.05) * 100.0).ceil() / 100.0;

    let chart = Rect::from_min_size(origin, CHART + vec2(20.0, 12.0));
    k.rect(chart, 14, kit::TILE);
    let plot = Rect::from_min_max(
        chart.min + vec2(90.0, 40.0),
        chart.min + vec2(CHART.x, CHART.y - 60.0),
    );
    #[expect(clippy::cast_possible_truncation, reason = "screen coordinates")]
    let y_of = |v: f64| plot.bottom() - plot.height() * ((v - y0) / (y1 - y0)) as f32;
    for t in nice_ticks(y0, y1, 5) {
        let y = y_of(t);
        k.painter().hline(
            plot.left()..=chart.right() - 10.0,
            y,
            Stroke::new(1.0, kit::GRID),
        );
        k.text(
            pos2(plot.left() - 10.0, y),
            Align2::RIGHT_CENTER,
            &format!("{t:.2}"),
            22.0,
            kit::DIM,
        );
    }
    k.text(
        chart.min + vec2(12.0, 14.0),
        Align2::LEFT_TOP,
        "V",
        22.0,
        kit::DIM,
    );

    // The S8.11 yellow levels and the CONFIG red trips, when in view.
    let warn = WarningLevels::default();
    let mut levels = vec![
        (warn.cell_high_v, kit::YELLOW),
        (warn.cell_low_v, kit::YELLOW),
    ];
    if let Some(c) = ctx.link.config() {
        levels.push((f64::from(c.ov_trip_mv) / 1000.0, kit::RED));
        levels.push((f64::from(c.uv_trip_mv) / 1000.0, kit::RED));
    }
    for (v, colour) in levels.into_iter().filter(|(v, _)| *v > y0 && *v < y1) {
        let y = y_of(v);
        k.painter().extend(Shape::dashed_line(
            &[pos2(plot.left(), y), pos2(chart.right() - 10.0, y)],
            Stroke::new(2.0, colour),
            8.0,
            6.0,
        ));
    }

    let bw = 110.0;
    let gap = (CHART.x - 90.0 - 4.0 * bw) / 4.0;
    for (i, cell) in cells.iter().enumerate() {
        let x = plot.left() + gap / 2.0 + kit::len_f32(i) * (bw + gap);
        k.text(
            pos2(x + bw / 2.0, chart.top() + CHART.y - 22.0),
            Align2::CENTER_CENTER,
            &format!("CG{}", i + 1),
            26.0,
            kit::TEXT,
        );
        let (Some(v), false) = (*cell, hidden) else {
            continue;
        };
        let colour = match ctx.look(l.cell[i]) {
            Look::Stale | Look::Hidden => Color32::from_gray(0x55),
            Look::Live(Level::Warning) => kit::YELLOW,
            Look::Live(Level::Alarm) => kit::RED,
            Look::Live(Level::Normal) => kit::BLUE,
        };
        let top = y_of(v).min(plot.bottom() - 2.0);
        let bar = Rect::from_min_max(pos2(x, top), pos2(x + bw, plot.bottom()));
        k.painter().rect_filled(
            bar,
            CornerRadius {
                nw: 6,
                ne: 6,
                sw: 0,
                se: 0,
            },
            colour,
        );
        let mark = if Some(i) == max.map(|m| m.0) {
            Some(true)
        } else if Some(i) == min.map(|m| m.0) {
            Some(false)
        } else {
            None
        };
        if let Some(up) = mark {
            let mw = k.text_width(if up { "max" } else { "min" }, 22.0) + 22.0;
            k.mark(pos2(x + (bw - mw) / 2.0, top - 18.0), up, 22.0, kit::TEXT);
        }
    }

    // The table.
    let tx = chart.right() + 14.0;
    let tw = w - (tx - origin.x);
    let row_h = 64.0;
    let table = Rect::from_min_size(pos2(tx, origin.y), vec2(tw, row_h * 5.0 + 8.0));
    k.rect(table, 14, kit::TILE);
    for (i, cell) in cells.iter().enumerate() {
        let r = Rect::from_min_size(
            pos2(tx + 18.0, origin.y + 4.0 + row_h * kit::len_f32(i)),
            vec2(tw - 36.0, row_h),
        );
        let look = ctx.look(l.cell[i]);
        let key_colour = if matches!(look, Look::Stale) {
            kit::GREY
        } else {
            kit::DIM
        };
        k.text(
            r.left_center(),
            Align2::LEFT_CENTER,
            &format!("CG{}", i + 1),
            28.0,
            key_colour,
        );
        let text = kit::value_text(look, *cell, |v| format!("{:.0} mV", v * 1000.0));
        let (fill, colour, _) = look.colours();
        let tw_ = k.text_width(&text, 28.0);
        let mark_w = 96.0;
        let pill = Rect::from_min_size(
            pos2(r.right() - mark_w - tw_ - 20.0, r.center().y - 21.0),
            vec2(tw_ + 20.0, 42.0),
        );
        if fill != kit::TILE {
            k.rect(pill, 8, fill);
        }
        k.text(pill.center(), Align2::CENTER_CENTER, &text, 28.0, colour);
        if !hidden {
            if Some(i) == min.map(|m| m.0) && valid.len() > 1 {
                k.mark(
                    pos2(r.right() - mark_w + 8.0, r.center().y),
                    false,
                    24.0,
                    kit::TEXT,
                );
            } else if Some(i) == max.map(|m| m.0) && valid.len() > 1 {
                k.mark(
                    pos2(r.right() - mark_w + 8.0, r.center().y),
                    true,
                    24.0,
                    kit::TEXT,
                );
            }
        }
        k.painter()
            .hline(r.x_range(), r.bottom(), Stroke::new(1.0, kit::LINE));
    }
    let r = Rect::from_min_size(
        pos2(tx + 18.0, origin.y + 4.0 + row_h * 4.0),
        vec2(tw - 36.0, row_h),
    );
    k.text(
        r.left_center(),
        Align2::LEFT_CENTER,
        "ΔV (max − min)",
        28.0,
        kit::DIM,
    );
    // ΔV over the valid groups; marked when a group is invalid (D14 §3.2).
    let dv = match (min, max, hidden) {
        (_, _, true) => "--".to_owned(),
        (Some(a), Some(b), false) => {
            let partial = if valid.len() < 4 { " *" } else { "" };
            format!("{:.0} mV{partial}", (b.1 - a.1) * 1000.0)
        }
        _ => "N/A".to_owned(),
    };
    let e13 = ctx.live.faults.iter().any(|f| f.code.number() == 13);
    let mut right = r.right() - 96.0;
    if e13 {
        let b = Rect::from_min_size(
            pos2(r.right() - 62.0, r.center().y - 16.0),
            vec2(62.0, 32.0),
        );
        k.rect(b, 8, kit::YELLOW);
        k.text(
            b.center(),
            Align2::CENTER_CENTER,
            "E13",
            21.0,
            kit::DARK_TEXT,
        );
        right = b.left() - 12.0;
    }
    k.text(
        pos2(right, r.center().y),
        Align2::RIGHT_CENTER,
        &dv,
        28.0,
        kit::TEXT,
    );

    let note = if valid.len() < 4 && !hidden && !valid.is_empty() {
        "* ΔV from the valid groups only. Axis zoomed to the values ± 50 mV; dashed lines are the yellow / red levels when in view."
    } else {
        "Axis zoomed to the values ± 50 mV; dashed lines are the yellow / red levels when in view."
    };
    k.text_wrap(
        pos2(tx + 4.0, table.bottom() + 12.0),
        note,
        22.0,
        kit::DIM,
        tw - 8.0,
    );
    chart.height()
}

/// Round tick values between `lo` and `hi`, about `n` of them.
#[must_use]
pub fn nice_ticks(lo: f64, hi: f64, n: u32) -> Vec<f64> {
    let span = if hi > lo { hi - lo } else { 1.0 };
    let raw = span / f64::from(n);
    let mag = 10f64.powf(raw.log10().floor());
    let f = raw / mag;
    let step = mag
        * if f < 1.5 {
            1.0
        } else if f < 3.0 {
            2.0
        } else if f < 7.0 {
            5.0
        } else {
            10.0
        };
    let mut out = Vec::new();
    let mut v = (lo / step).ceil() * step;
    while v <= hi + step * 1e-6 && out.len() < 50 {
        out.push((v / step).round() * step);
        v += step;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::nice_ticks;

    #[test]
    fn ticks_are_round_and_inside_the_range() {
        let t = nice_ticks(3.27, 3.39, 5);
        assert_eq!(t.len(), 6);
        assert!(
            (t[0] - 3.28).abs() < 1e-9 && (t[5] - 3.38).abs() < 1e-9,
            "{t:?}"
        );
        assert_eq!(
            nice_ticks(0.0, 100.0, 6),
            [0.0, 20.0, 40.0, 60.0, 80.0, 100.0]
        );
        assert_eq!(nice_ticks(5.0, 5.0, 4), [5.0], "a flat range does not loop");
    }
}
