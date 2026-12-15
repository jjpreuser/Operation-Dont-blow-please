//! The building blocks of the D14 screens (docs/design/screen-layout.md,
//! mockups/screen-layout.html): colours, text, tiles, buttons, chips,
//! key-value rows, severity badges and the rail icons.
//!
//! The screen is a fixed 1280 × 720 canvas (DD-102), so the blocks are
//! drawn with the painter at the D14 pixel sizes rather than laid out by
//! egui. Taps go through [`Kit::tap`]. Fonts are egui's built-in ones (DD-93);
//! icons are drawn as lines, so no icon font is needed.

use bess_core::colour::Level;
use bess_core::faults::Severity;
use eframe::egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Ui, pos2, text::LayoutJob, text::TextFormat, vec2,
};

pub const BG: Color32 = Color32::from_rgb(0x12, 0x14, 0x18);
pub const STRIP: Color32 = Color32::from_rgb(0x1a, 0x1d, 0x23);
pub const TILE: Color32 = Color32::from_rgb(0x26, 0x2a, 0x32);
pub const LINE: Color32 = Color32::from_rgb(0x35, 0x3a, 0x44);
pub const GRID: Color32 = Color32::from_rgb(0x2c, 0x31, 0x3a);
pub const BUTTON: Color32 = Color32::from_rgb(0x31, 0x37, 0x44);
pub const TAB_ON: Color32 = Color32::from_rgb(0x20, 0x24, 0x2c);
pub const DIALOG: Color32 = Color32::from_rgb(0x22, 0x26, 0x2e);
pub const TEXT: Color32 = Color32::from_rgb(0xeb, 0xeb, 0xeb);
pub const DIM: Color32 = Color32::from_rgb(0xa0, 0xa0, 0xa0);
pub const GREY: Color32 = Color32::from_rgb(0x6e, 0x6e, 0x6e);
pub const YELLOW: Color32 = Color32::from_rgb(0xf2, 0xc4, 0x3a);
pub const RED: Color32 = Color32::from_rgb(0xd6, 0x3a, 0x30);
pub const ORANGE: Color32 = Color32::from_rgb(0xc9, 0x7a, 0x2a);
pub const LATCHED: Color32 = Color32::from_rgb(0xb5, 0x56, 0x2a);
pub const GREEN: Color32 = Color32::from_rgb(0x34, 0xa0, 0x5a);
pub const BLUE: Color32 = Color32::from_rgb(0x3a, 0x78, 0xd6);
pub const PURPLE: Color32 = Color32::from_rgb(0x8c, 0x5a, 0xb4);
pub const DARK_TEXT: Color32 = Color32::from_rgb(0x11, 0x11, 0x11);

/// Line colours of the graphs (mockup GROUPS).
pub const SERIES: [Color32; 4] = [
    Color32::from_rgb(0x4a, 0xa8, 0xe8),
    Color32::from_rgb(0xe8, 0x68, 0x4a),
    Color32::from_rgb(0xf2, 0xc4, 0x3a),
    Color32::from_rgb(0x7c, 0xc4, 0x7c),
];

/// Text size in screen pixels.
pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}

/// How a live value is drawn (D14 §1 "every value shows its state").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Fresh, with its S8.11 colour.
    Live(Level),
    /// OFFLINE: greyed (S8.12).
    Stale,
    /// No CONFIG yet: "--" (S2.4).
    Hidden,
}

impl Look {
    /// Tile fill and text colour.
    #[must_use]
    pub fn colours(self) -> (Color32, Color32, Color32) {
        match self {
            Look::Live(Level::Alarm) => (RED, Color32::WHITE, Color32::from_rgb(0xff, 0xdd, 0xee)),
            Look::Live(Level::Warning) => (YELLOW, DARK_TEXT, Color32::from_rgb(0x33, 0x33, 0x33)),
            Look::Live(Level::Normal) => (TILE, TEXT, DIM),
            Look::Stale | Look::Hidden => (TILE, GREY, GREY),
        }
    }
}

/// The value text: "--" when hidden, "N/A" when invalid (DD-41).
pub fn value_text(look: Look, value: Option<f64>, text: impl FnOnce(f64) -> String) -> String {
    match (look, value) {
        (Look::Hidden, _) => "--".to_owned(),
        (_, None) => "N/A".to_owned(),
        (_, Some(v)) => text(v),
    }
}

/// `+7.95` / `−3.20`: the sign always shown, with a real minus.
pub fn signed(x: f64, decimals: usize) -> String {
    let sign = if x < 0.0 { '−' } else { '+' };
    format!("{sign}{:.decimals$}", x.abs())
}

/// A colour with its alpha scaled.
pub fn alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a)
}

/// Drawing on the screen canvas.
pub struct Kit<'a> {
    pub ui: &'a mut Ui,
}

impl Kit<'_> {
    pub fn painter(&self) -> &Painter {
        self.ui.painter()
    }

    /// A tap area; `salt` must be unique on the page.
    pub fn tap(&mut self, rect: Rect, salt: impl std::hash::Hash + std::fmt::Debug) -> Response {
        let id = self.ui.scope_id().with(("tap", salt));
        self.ui.interact(rect, id, Sense::click())
    }

    pub fn rect(&self, rect: Rect, radius: u8, fill: Color32) {
        self.painter()
            .rect_filled(rect, CornerRadius::same(radius), fill);
    }

    /// Text anchored at `pos`; returns its rect.
    pub fn text(&self, pos: Pos2, anchor: Align2, text: &str, size: f32, color: Color32) -> Rect {
        self.painter().text(pos, anchor, text, font(size), color)
    }

    /// Text cut to `width` with "…".
    pub fn text_fit(
        &self,
        pos: Pos2,
        anchor: Align2,
        text: &str,
        size: f32,
        color: Color32,
        width: f32,
    ) -> Rect {
        let mut job =
            LayoutJob::single_section(text.to_owned(), TextFormat::simple(font(size), color));
        job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(width.max(1.0));
        let galley = self.painter().layout_job(job);
        let rect = anchor.anchor_size(pos, galley.size());
        self.painter().galley(rect.min, galley, color);
        rect
    }

    /// Text wrapped into `width`; returns its height.
    pub fn text_wrap(&self, pos: Pos2, text: &str, size: f32, color: Color32, width: f32) -> f32 {
        let galley = self
            .painter()
            .layout(text.to_owned(), font(size), color, width);
        let h = galley.size().y;
        self.painter().galley(pos, galley, color);
        h
    }

    /// Width of `text` at `size`.
    pub fn text_width(&self, text: &str, size: f32) -> f32 {
        self.painter()
            .layout_no_wrap(text.to_owned(), font(size), TEXT)
            .size()
            .x
    }

    /// A value tile: the big value with its label under it (mockup `.tile`).
    pub fn value_tile(&self, rect: Rect, label: &str, value: &str, look: Look, value_size: f32) {
        let (fill, text, lab) = look.colours();
        self.rect(rect, 14, fill);
        let x = rect.left() + 16.0;
        let room = rect.width() - 28.0;
        // Shrink to fit, as the mockup's narrow tiles do; cut only below the minimum.
        let size = self.fit_size(value, value_size, room, 26.0);
        self.text_fit(
            pos2(x, rect.top() + 10.0 + (value_size - size) / 2.0),
            Align2::LEFT_TOP,
            value,
            size,
            text,
            room,
        );
        let size = self.fit_size(label, 22.0, room, 17.0);
        self.text_fit(
            pos2(x, rect.bottom() - 10.0),
            Align2::LEFT_BOTTOM,
            label,
            size,
            lab,
            room,
        );
    }

    /// The largest size up to `size` at which `text` fits `width`, not
    /// below `min`.
    pub fn fit_size(&self, text: &str, size: f32, width: f32, min: f32) -> f32 {
        let w = self.text_width(text, size);
        if w <= width {
            size
        } else {
            (size * width / w).max(min)
        }
    }

    /// A button (mockup `.btn`); `None` style = disabled.
    pub fn button(
        &mut self,
        rect: Rect,
        label: &str,
        style: Btn,
        salt: impl std::hash::Hash + std::fmt::Debug,
    ) -> bool {
        let (fill, color) = match style {
            Btn::Normal | Btn::Off => (BUTTON, Color32::WHITE),
            Btn::Primary => (BLUE, Color32::WHITE),
            Btn::Danger => (RED, Color32::WHITE),
        };
        let response = self.tap(rect, salt);
        let enabled = style != Btn::Off;
        let fill = if !enabled {
            alpha(fill, 0.35)
        } else if response.is_pointer_button_down_on() {
            fill.linear_multiply(1.3)
        } else {
            fill
        };
        self.rect(rect, 14, fill);
        self.text_fit(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            28.0,
            if enabled { color } else { alpha(color, 0.35) },
            rect.width() - 20.0,
        );
        enabled && response.clicked()
    }

    /// A round chip (mockup `.chip`), sized to its text; returns its rect
    /// and whether it was tapped.
    pub fn chip(
        &mut self,
        pos: Pos2,
        h: f32,
        label: &str,
        on: bool,
        salt: impl std::hash::Hash + std::fmt::Debug,
    ) -> (Rect, bool) {
        let w = self.text_width(label, 25.0) + 40.0;
        let rect = Rect::from_min_size(pos, vec2(w, h));
        let clicked = self.tap(rect, salt).clicked();
        self.rect(rect, 32, if on { BLUE } else { TILE });
        self.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            25.0,
            if on { Color32::WHITE } else { TEXT },
        );
        (rect, clicked)
    }

    /// A row of chips from `x`, 6 px apart; returns the tapped index.
    pub fn chips(
        &mut self,
        pos: Pos2,
        h: f32,
        labels: &[&str],
        on: usize,
        salt: &str,
    ) -> Option<usize> {
        let mut x = pos.x;
        let mut tapped = None;
        for (i, label) in labels.iter().enumerate() {
            let (rect, clicked) = self.chip(pos2(x, pos.y), h, label, i == on, (salt, i));
            if clicked {
                tapped = Some(i);
            }
            x = rect.right() + 6.0;
        }
        tapped
    }

    /// A key-value row (mockup `.kv`): key left and dim, value right, a
    /// line under it unless it is the last.
    pub fn kv(&self, rect: Rect, key: &str, value: &str, size: f32, last: bool) {
        let key_rect = self.text(rect.left_center(), Align2::LEFT_CENTER, key, size, DIM);
        self.text_fit(
            rect.right_center(),
            Align2::RIGHT_CENTER,
            value,
            size,
            TEXT,
            rect.width() - key_rect.width() - 16.0,
        );
        if !last {
            self.painter()
                .hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, LINE));
        }
    }

    /// A section of key-value rows (mockup `sec`): an upper-case heading and
    /// a tile with the rows; returns the height used.
    pub fn section(&self, pos: Pos2, w: f32, title: &str, rows: &[(String, String)]) -> f32 {
        const ROW: f32 = 50.0;
        self.heading(pos2(pos.x, pos.y), title);
        let top = pos.y + 34.0;
        let body = Rect::from_min_size(pos2(pos.x, top), vec2(w, ROW * len_f32(rows.len())));
        self.rect(body, 14, TILE);
        for (i, (k, v)) in rows.iter().enumerate() {
            let row = Rect::from_min_size(
                pos2(body.left() + 16.0, top + ROW * len_f32(i)),
                vec2(w - 32.0, ROW),
            );
            self.kv(row, k, v, 24.0, i + 1 == rows.len());
        }
        34.0 + body.height() + 12.0
    }

    /// The upper-case dim heading (mockup `.h`).
    pub fn heading(&self, pos: Pos2, text: &str) {
        self.text(
            pos + vec2(4.0, 4.0),
            Align2::LEFT_TOP,
            &text.to_uppercase(),
            22.0,
            DIM,
        );
    }

    /// A severity badge (mockup `.sev`); returns its rect.
    pub fn severity(
        &self,
        pos: Pos2,
        anchor: Align2,
        severity: Option<Severity>,
        short: bool,
    ) -> Rect {
        let (fill, color) = severity_colours(severity);
        let label = severity_label(severity, short);
        let w = self.text_width(label, 21.0) + 20.0;
        let rect = anchor.anchor_size(pos, vec2(w, 32.0));
        self.rect(rect, 8, fill);
        self.text(rect.center(), Align2::CENTER_CENTER, label, 21.0, color);
        rect
    }

    /// A fault card edge colour bar on the left of `rect` (mockup
    /// `.fault-card`).
    pub fn fault_edge(&self, rect: Rect, severity: Option<Severity>, stale: bool) {
        let edge = if stale { GREY } else { edge_colour(severity) };
        let bar = Rect::from_min_size(rect.min, vec2(10.0, rect.height()));
        self.painter().rect_filled(
            bar,
            CornerRadius {
                nw: 12,
                sw: 12,
                ne: 0,
                se: 0,
            },
            edge,
        );
    }

    /// A small up or down triangle (the min / max marks).
    pub fn triangle(&self, center: Pos2, up: bool, size: f32, color: Color32) {
        let h = size * 0.8;
        let pts = if up {
            vec![
                center + vec2(0.0, -h / 2.0),
                center + vec2(size / 2.0, h / 2.0),
                center + vec2(-size / 2.0, h / 2.0),
            ]
        } else {
            vec![
                center + vec2(-size / 2.0, -h / 2.0),
                center + vec2(size / 2.0, -h / 2.0),
                center + vec2(0.0, h / 2.0),
            ]
        };
        self.painter()
            .add(Shape::convex_polygon(pts, color, Stroke::NONE));
    }

    /// "▲ max" or "▼ min" at `pos` (left centre); returns the right edge.
    pub fn mark(&self, pos: Pos2, up: bool, size: f32, color: Color32) -> f32 {
        self.triangle(pos + vec2(size * 0.4, 0.0), up, size * 0.75, color);
        let r = self.text(
            pos + vec2(size * 0.95, 0.0),
            Align2::LEFT_CENTER,
            if up { "max" } else { "min" },
            size,
            color,
        );
        r.right()
    }
}

/// Button looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Normal,
    Primary,
    Danger,
    /// Disabled: drawn faint, not tappable.
    Off,
}

pub fn severity_label(severity: Option<Severity>, short: bool) -> &'static str {
    match severity {
        Some(Severity::Critical) => "Critical",
        Some(Severity::LatchedProtection) if short => "Latched",
        Some(Severity::LatchedProtection) => "Latched protection",
        Some(Severity::Protection) => "Protection",
        Some(Severity::Warning) => "Warning",
        None => "Unknown",
    }
}

pub fn severity_colours(severity: Option<Severity>) -> (Color32, Color32) {
    match severity {
        Some(Severity::Critical) => (RED, Color32::WHITE),
        Some(Severity::LatchedProtection) => (LATCHED, Color32::WHITE),
        Some(Severity::Protection) => (ORANGE, Color32::WHITE),
        Some(Severity::Warning) => (YELLOW, DARK_TEXT),
        None => (PURPLE, Color32::WHITE),
    }
}

pub fn edge_colour(severity: Option<Severity>) -> Color32 {
    match severity {
        Some(Severity::Critical) => RED,
        Some(Severity::LatchedProtection | Severity::Protection) => ORANGE,
        Some(Severity::Warning) => YELLOW,
        None => PURPLE,
    }
}

/// A count as `f32` for layout sums.
#[expect(clippy::cast_precision_loss, reason = "small layout counts")]
pub fn len_f32(n: usize) -> f32 {
    n as f32
}

/// The rail icons, drawn as lines in a 24-unit box (the mockup's SVG
/// paths), scaled to `size` around `center`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Overview,
    Cells,
    Graphs,
    Faults,
    System,
    Lock,
    Unlock,
}

pub fn icon(painter: &Painter, icon: Icon, center: Pos2, size: f32, color: Color32) {
    let k = size / 24.0;
    let p = |x: f32, y: f32| center + vec2((x - 12.0) * k, (y - 12.0) * k);
    let stroke = Stroke::new(2.0 * k, color);
    let line = |pts: Vec<Pos2>| {
        painter.add(Shape::line(pts, stroke));
    };
    let rect = |x: f32, y: f32, w: f32, h: f32| {
        painter.rect_stroke(
            Rect::from_min_max(p(x, y), p(x + w, y + h)),
            CornerRadius::ZERO,
            stroke,
            StrokeKind::Middle,
        );
    };
    match icon {
        Icon::Overview => {
            // A gauge: half circle from (4,16) over the top to (20,16), needle.
            let arc: Vec<Pos2> = (0..=24)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + len_f32(i) / 24.0);
                    p(12.0 + 8.0 * a.cos(), 16.0 + 8.0 * a.sin())
                })
                .collect();
            line(arc);
            line(vec![p(12.0, 16.0), p(16.0, 11.0)]);
        }
        Icon::Cells => {
            rect(3.0, 8.0, 3.5, 12.0);
            rect(8.5, 6.0, 3.5, 14.0);
            rect(14.0, 9.0, 3.5, 11.0);
            rect(19.5, 7.0, 1.5, 13.0);
        }
        Icon::Graphs => {
            line(vec![p(3.0, 20.0), p(21.0, 20.0)]);
            line(vec![
                p(4.0, 16.0),
                p(9.0, 10.0),
                p(13.0, 14.0),
                p(20.0, 5.0),
            ]);
        }
        Icon::Faults => {
            line(vec![
                p(12.0, 3.0),
                p(22.0, 21.0),
                p(2.0, 21.0),
                p(12.0, 3.0),
            ]);
            line(vec![p(12.0, 10.0), p(12.0, 15.0)]);
            painter.circle_filled(p(12.0, 18.3), 1.2 * k, color);
        }
        Icon::System => {
            painter.circle_stroke(p(12.0, 12.0), 9.0 * k, stroke);
            line(vec![p(12.0, 11.0), p(12.0, 17.0)]);
            painter.circle_filled(p(12.0, 7.8), 1.2 * k, color);
        }
        Icon::Lock | Icon::Unlock => {
            painter.rect_stroke(
                Rect::from_min_max(p(5.0, 11.0), p(19.0, 21.0)),
                CornerRadius::same(2),
                stroke,
                StrokeKind::Middle,
            );
            let end = if icon == Icon::Lock { 16.0 } else { 15.0 };
            let shackle: Vec<Pos2> = (0..=16)
                .map(|i| {
                    let a = std::f32::consts::PI * (1.0 + len_f32(i) / 16.0);
                    p(12.0 + 4.0 * a.cos(), 8.0 + 4.0 * a.sin())
                })
                .collect();
            let mut pts = vec![p(8.0, 11.0)];
            pts.extend(shackle);
            if icon == Icon::Lock {
                pts.push(p(end, 11.0));
            }
            line(pts);
        }
    }
}
