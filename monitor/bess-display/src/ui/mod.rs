//! The touchscreen (D14, docs/design/screen-layout.md; DD-102 to DD-105):
//! landscape 1280 × 720, a navigation rail on the left, the status strip
//! and banners on top, and six pages: Overview, Cells, Graphs, Faults,
//! System and Admin. Laid out as the clickable mockup
//! `docs/design/mockups/screen-layout.html`, with the core's real data where
//! it has it; what the core does not have yet says so on the page (D14 §4).

mod admin;
mod cells;
mod faults;
mod graphs;
mod kit;
mod overview;
mod system;

use crate::data::Stored;
use crate::export::Sources;
use bess_core::clock::{ClockState, ClockStatus};
use bess_core::faults::Severity;
use bess_core::link::LinkView;
use bess_core::live::{LiveState, Values};
use bess_core::net::Address;
use bess_core::sample::Sample;
use bess_core::state::ShownState;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Id, LayerId, Order, Pos2, Rect, Sense, Ui, UiBuilder,
    pos2, vec2,
};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use kit::{Icon, Kit, Look};
use protocol::parser::ParserStats;
use std::time::{Duration, Instant};

/// The screen in pixels: the Touch Display 2 turned 90° (DD-89, DD-105).
pub const SCREEN_SIZE: egui::Vec2 = egui::vec2(1280.0, 720.0);
const RAIL_W: f32 = 120.0;
const STRIP_H: f32 = 80.0;
const BANNER_H: f32 = 56.0;
/// Back to Overview after this long without a touch (D14 §2, DD-102).
pub const HOME_AFTER: Duration = Duration::from_mins(5);
/// How long a toast stays.
const TOAST_FOR: Duration = Duration::from_millis(3500);

/// The scroll area of a page: no scroll bar, a finger drag scrolls it.
///
/// Drag-to-scroll is on always, not only once egui has seen a touch event
/// (egui's default): the Pi desktop (labwc with `mouseEmulation="yes"`)
/// turns the touchscreen into a mouse, so egui never sees one and a long
/// list such as Faults or System would not scroll (bench 2026-12-16).
fn page_scroll(id_salt: impl std::hash::Hash + std::fmt::Debug) -> egui::ScrollArea {
    egui::ScrollArea::vertical()
        .id_salt(id_salt)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .scroll_source(egui::scroll_area::ScrollSource::ALL)
}

/// The six pages (DD-102).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Cells,
    Graphs,
    Faults,
    System,
    Admin,
}

/// What System and Service show beside the live state (D14 §3.5, §3.6):
/// the link counters, the clock and the network.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// The frame parser counters since core start (S5.9).
    pub parser: ParserStats,
    /// Frames lost since core start (DD-66).
    pub frames_lost: u64,
    pub clock: ClockStatus,
    /// The addresses, or why they could not be read; `None` before the
    /// first look.
    pub network: Option<Result<Vec<Address>, String>>,
}

/// Everything a page reads in one frame.
pub struct Ctx<'a> {
    pub live: &'a LiveState,
    pub link: &'a LinkView,
    pub status: &'a Status,
    pub now: Timestamp,
    pub stored: &'a mut Stored,
    pub export: &'a Sources,
    /// When the app started: the uptime on System.
    pub started: Instant,
}

impl Ctx<'_> {
    pub fn tz(&self) -> TimeZone {
        self.stored.tz().clone()
    }

    /// The sample and how to draw it.
    pub fn sample(&self) -> (Sample, bess_core::colour::SampleLevels, Values) {
        match self.live.values {
            Values::Live(s, l) => (s, l, self.live.values),
            Values::Stale(s) => (
                s,
                bess_core::colour::SampleLevels::default(),
                self.live.values,
            ),
            Values::Hidden => (
                Sample::default(),
                bess_core::colour::SampleLevels::default(),
                self.live.values,
            ),
        }
    }

    /// The look of a value with its level.
    pub fn look(&self, level: bess_core::colour::Level) -> Look {
        match self.live.values {
            Values::Live(..) => Look::Live(level),
            Values::Stale(_) => Look::Stale,
            Values::Hidden => Look::Hidden,
        }
    }

    pub fn hidden(&self) -> bool {
        matches!(self.live.values, Values::Hidden)
    }

    pub fn stale(&self) -> bool {
        matches!(self.live.values, Values::Stale(_))
    }

    /// The telemetry period from the CONFIG, 1 s by default.
    pub fn period(&self) -> Duration {
        self.link.config().map_or(Duration::from_secs(1), |c| {
            Duration::from_millis(u64::from(c.telemetry_ms.max(1)))
        })
    }

    /// Whether NTC4 (air in) is fitted.
    pub fn ntc4(&self) -> bool {
        self.link
            .config()
            .is_some_and(|c| c.ntc_present_mask & (1 << 3) != 0)
    }

    /// Local time as text with a jiff strftime format.
    pub fn local(&self, ts: Timestamp, format: &str) -> String {
        local(self.stored.tz(), ts, format)
    }

    /// The clock in one line (DD-79): its source and since when it is
    /// valid.
    pub fn clock_line(&self) -> String {
        let c = &self.status.clock;
        if c.checked.is_none() {
            return "--".to_owned();
        }
        let since = c.valid_since.map_or_else(String::new, |t| {
            format!(" · valid since {}", self.local(t, "%-d %b %H:%M"))
        });
        match c.state {
            ClockState::NtpSynced => {
                let source = c
                    .reading
                    .ntp
                    .as_ref()
                    .map_or_else(String::new, bess_core::clock::Ntp::source_or_client);
                format!("NTP ({source}){since}")
            }
            ClockState::RtcValid => format!("RTC{since}"),
            ClockState::Invalid => "not valid: no NTP sync, no RTC".to_owned(),
        }
    }

    /// The addresses in one line, or why there are none.
    pub fn network_line(&self) -> String {
        match &self.status.network {
            None => "--".to_owned(),
            Some(Ok(addresses)) => bess_core::net::summary(addresses),
            Some(Err(e)) => format!("not read: {e}"),
        }
    }
}

/// The screen's own state.
pub struct Screen {
    pub page: Page,
    pub last_touch: Instant,
    graphs: graphs::State,
    faults: faults::State,
    pub admin: admin::State,
    toast: Option<(String, Instant)>,
    /// Backlight, % (Service page; no dimming, DD-105).
    pub brightness: u8,
    /// Mark every page "Demo – simulated values" (`--demo`, Expo 3, DD-109).
    pub demo_label: bool,
}

impl Screen {
    #[must_use]
    pub fn new() -> Screen {
        Screen {
            page: Page::Overview,
            last_touch: Instant::now(),
            graphs: graphs::State::default(),
            faults: faults::State::default(),
            admin: admin::State::default(),
            toast: None,
            brightness: 100,
            demo_label: false,
        }
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some((text.into(), Instant::now()));
    }

    /// Opens a page; leaving Admin ends the session (DD-103).
    pub fn go(&mut self, page: Page) {
        if self.page == Page::Admin && page != Page::Admin && self.admin.close() {
            self.toast("Admin locked (left the page)");
        }
        self.page = page;
        self.faults.detail = None;
        self.graphs.tap = None;
    }

    /// Sets the screen up for one `--screenshots` shot (see `shots::SHOTS`).
    pub fn prepare_shot(&mut self, shot: &str) {
        self.last_touch = Instant::now();
        let (page, tab) = match shot {
            "cells" => (Page::Cells, 0),
            "graphs" => (Page::Graphs, 0),
            "faults" => (Page::Faults, 0),
            "fault-log" => (Page::Faults, 1),
            "event-log" => (Page::Faults, 2),
            "system" => (Page::System, 0),
            "admin-login" | "admin" | "service" => (Page::Admin, 0),
            _ => (Page::Overview, 0),
        };
        self.go(page);
        self.toast = None;
        self.faults.open_tab(tab);
        self.graphs.show_range(0);
        self.admin.close();
        self.admin.open = matches!(shot, "admin" | "service");
        self.admin.service = shot == "service";
    }

    /// The timers: Admin locks after 2 min, every page goes back to
    /// Overview after 5 min without a touch (DD-102, DD-103).
    fn timers(&mut self) {
        let idle = self.last_touch.elapsed();
        if idle >= admin::SESSION_IDLE && self.admin.close() {
            self.toast("Admin locked after 2 min without a touch");
        }
        if idle >= HOME_AFTER && self.page != Page::Overview {
            self.go(Page::Overview);
            self.toast("Back to Overview after 5 min without a touch");
        }
    }

    /// Draws the screen into `rect` (1280 × 720 points).
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, ctx: &mut Ctx<'_>) {
        let touched = ui.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p))
        });
        if touched {
            self.last_touch = Instant::now();
        }
        self.timers();

        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), kit::BG);
        let mut k = Kit { ui: &mut *ui };
        self.rail(&mut k, rect, ctx);
        let main = Rect::from_min_max(pos2(rect.left() + RAIL_W, rect.top()), rect.max);
        self.strip(&mut k, main, ctx);
        let banners = self.banners(&mut k, main, ctx);
        let content =
            Rect::from_min_max(pos2(main.left(), main.top() + STRIP_H + banners), main.max)
                .shrink2(vec2(16.0, 14.0));

        let mut child = ui.new_child(
            UiBuilder::new()
                .max_rect(content)
                .id_salt(("page", self.page as u8)),
        );
        child.set_clip_rect(content.expand2(vec2(16.0, 14.0)).intersect(rect));
        page_scroll((
            "scroll",
            self.page as u8,
            self.faults.scroll_key(),
            self.admin.service,
        ))
        .show(&mut child, |ui| {
            let origin = ui.cursor().min;
            let w = content.width();
            let mut k = Kit { ui: &mut *ui };
            let h = match self.page {
                Page::Overview => overview::show(&mut k, origin, w, ctx, &mut self.page),
                Page::Cells => cells::show(&k, origin, w, ctx),
                Page::Graphs => graphs::show(&mut k, origin, w, ctx, &mut self.graphs),
                Page::Faults => faults::show(&mut k, origin, w, ctx, &mut self.faults),
                Page::System => system::show(&k, origin, w, ctx),
                Page::Admin => {
                    let mut toast = None;
                    let h = admin::show(
                        &mut k,
                        origin,
                        vec2(w, content.height()),
                        ctx,
                        &mut self.admin,
                        &mut self.brightness,
                        &mut toast,
                        self.last_touch.elapsed(),
                    );
                    if let Some(t) = toast {
                        self.toast(t);
                    }
                    h
                }
            };
            ui.allocate_rect(Rect::from_min_size(origin, vec2(w, h)), Sense::hover());
        });

        if self.page == Page::Admin {
            let mut toast = None;
            admin::modal(ui, rect, ctx, &mut self.admin, &mut toast);
            if let Some(t) = toast {
                self.toast(t);
            }
            // "Close application" (DD-113): the app's `on_exit` stops the
            // core cleanly, as SIGTERM does.
            if self.admin.take_quit() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.show_toast(ui, rect);
        // The backlight: darker as the brightness goes down (no dimming of
        // its own, DD-105).
        let dark = 0.65 * (1.0 - f32::from(self.brightness) / 100.0);
        if dark > 0.0 {
            ui.ctx()
                .layer_painter(LayerId::new(Order::Tooltip, Id::unique("backlight")))
                .rect_filled(
                    rect,
                    CornerRadius::same(4),
                    Color32::from_black_alpha(alpha_u8(dark)),
                );
        }
    }

    /// The navigation rail: six tabs of 120 × 120 (D14 §2).
    fn rail(&mut self, k: &mut Kit, rect: Rect, ctx: &Ctx<'_>) {
        let rail = Rect::from_min_size(rect.min, vec2(RAIL_W, rect.height()));
        k.rect(rail, 4, kit::STRIP);
        k.painter().vline(
            rail.right() - 1.0,
            rail.y_range(),
            egui::Stroke::new(2.0, kit::LINE),
        );
        let tabs = [
            (Page::Overview, "Overview", Icon::Overview),
            (Page::Cells, "Cells", Icon::Cells),
            (Page::Graphs, "Graphs", Icon::Graphs),
            (Page::Faults, "Faults", Icon::Faults),
            (Page::System, "System", Icon::System),
            (
                Page::Admin,
                "Admin",
                if self.admin.open {
                    Icon::Unlock
                } else {
                    Icon::Lock
                },
            ),
        ];
        for (i, (page, label, icon)) in tabs.into_iter().enumerate() {
            let tab = Rect::from_min_size(
                pos2(rail.left(), rail.top() + 120.0 * kit::len_f32(i)),
                vec2(RAIL_W - 2.0, 120.0),
            );
            let on = self.page == page;
            if k.tap(tab, ("tab", i)).clicked() {
                self.go(page);
            }
            let color = if on { Color32::WHITE } else { kit::DIM };
            if on {
                k.painter()
                    .rect_filled(tab, CornerRadius::ZERO, kit::TAB_ON);
                k.painter().rect_filled(
                    Rect::from_min_size(tab.min, vec2(6.0, tab.height())),
                    CornerRadius::ZERO,
                    kit::BLUE,
                );
            }
            kit::icon(
                k.painter(),
                icon,
                tab.center() + vec2(3.0, -14.0),
                42.0,
                color,
            );
            k.text(
                tab.center() + vec2(3.0, 28.0),
                Align2::CENTER_CENTER,
                label,
                21.0,
                color,
            );
            if page == Page::Faults && !ctx.live.faults.is_empty() {
                let f = &ctx.live.faults;
                let worst = f
                    .iter()
                    .map(|f| f.severity)
                    .max_by_key(|s| s.map_or(4, |s| s as u8));
                let (fill, text) = match worst {
                    Some(Some(Severity::Critical)) => (kit::RED, Color32::WHITE),
                    Some(Some(Severity::Warning)) => (kit::YELLOW, kit::DARK_TEXT),
                    Some(None) => (kit::PURPLE, Color32::WHITE),
                    _ => (kit::ORANGE, Color32::WHITE),
                };
                let n = f.len().to_string();
                let w = (k.text_width(&n, 21.0) + 14.0).max(32.0);
                let badge = Rect::from_min_size(
                    pos2(tab.right() - 14.0 - w, tab.top() + 10.0),
                    vec2(w, 32.0),
                );
                k.rect(badge, 16, fill);
                k.text(badge.center(), Align2::CENTER_CENTER, &n, 21.0, text);
            }
        }
    }

    /// The status strip: state badge, `SoC` and the last BMS update (D14 §2).
    fn strip(&mut self, k: &mut Kit, main: Rect, ctx: &mut Ctx<'_>) {
        let strip = Rect::from_min_size(main.min, vec2(main.width(), STRIP_H));
        if k.tap(strip, "strip").clicked() {
            self.go(Page::Overview);
        }
        k.painter()
            .rect_filled(strip, CornerRadius::ZERO, kit::STRIP);
        k.painter().hline(
            strip.x_range(),
            strip.bottom() - 1.0,
            egui::Stroke::new(2.0, kit::LINE),
        );

        let state = ctx.live.shown.state;
        let label = state.to_string();
        let w = (k.text_width(&label, 28.0) + 36.0).max(200.0);
        let badge = Rect::from_min_size(
            pos2(strip.left() + 20.0, strip.center().y - 24.0),
            vec2(w, 48.0),
        );
        k.rect(badge, 12, state_colour(state));
        k.text(
            badge.center(),
            Align2::CENTER_CENTER,
            &label,
            28.0,
            Color32::WHITE,
        );
        if self.demo_label {
            demo_mark(k, badge.right() + 16.0, badge.center().y);
        }

        let (sample, levels, _) = ctx.sample();
        let look = ctx.look(levels.soc);
        let soc = kit::value_text(look, sample.soc_pct, |x| format!("{x:.0} %"));
        let soc_colour = match look {
            Look::Live(bess_core::colour::Level::Warning) => kit::YELLOW,
            Look::Live(bess_core::colour::Level::Alarm) => kit::RED,
            Look::Live(_) => kit::TEXT,
            Look::Stale | Look::Hidden => kit::GREY,
        };
        let value_w = k.text_width(&soc, 46.0);
        let label_w = k.text_width("SoC", 24.0) + 8.0;
        let x = strip.center().x - f32::midpoint(value_w, label_w);
        k.text(
            pos2(x, strip.center().y + 6.0),
            Align2::LEFT_CENTER,
            "SoC",
            24.0,
            kit::DIM,
        );
        k.text(
            pos2(x + label_w, strip.center().y),
            Align2::LEFT_CENTER,
            &soc,
            46.0,
            soc_colour,
        );

        let last = ctx.stored.last_update();
        let time = last.map_or_else(|| "--:--:--".to_owned(), |t| ctx.local(t, "%H:%M:%S"));
        let right = strip.right() - 20.0;
        let live = matches!(ctx.live.values, Values::Live(..));
        k.text(
            pos2(right, strip.center().y - 10.0),
            Align2::RIGHT_CENTER,
            &time,
            32.0,
            if live { kit::TEXT } else { kit::GREY },
        );
        k.text(
            pos2(right, strip.center().y + 22.0),
            Align2::RIGHT_CENTER,
            "last BMS update",
            20.0,
            kit::DIM,
        );
    }

    /// The banners, in the D14 §2 order; returns their total height.
    fn banners(&mut self, k: &mut Kit, main: Rect, ctx: &mut Ctx<'_>) -> f32 {
        let mut y = main.top() + STRIP_H;
        let mut add = |k: &mut Kit,
                       fill: Color32,
                       bold: &str,
                       text: &str,
                       more: Option<String>,
                       tap: bool|
         -> bool {
            let r = Rect::from_min_size(pos2(main.left(), y), vec2(main.width(), BANNER_H));
            y += BANNER_H;
            k.painter().rect_filled(r, CornerRadius::ZERO, fill);
            let b = k.text(
                pos2(r.left() + 20.0, r.center().y),
                Align2::LEFT_CENTER,
                bold,
                26.0,
                Color32::WHITE,
            );
            let more_w = more.as_ref().map_or(0.0, |m| k.text_width(m, 26.0) + 20.0);
            k.text_fit(
                pos2(b.right() + 14.0, r.center().y),
                Align2::LEFT_CENTER,
                text,
                26.0,
                Color32::WHITE,
                r.right() - 20.0 - more_w - b.right() - 14.0,
            );
            if let Some(m) = more {
                k.text(
                    pos2(r.right() - 20.0, r.center().y),
                    Align2::RIGHT_CENTER,
                    &m,
                    26.0,
                    Color32::WHITE,
                );
            }
            tap && k.tap(r, ("banner", bold.to_owned())).clicked()
        };
        if ctx.live.critical_banner {
            let critical: Vec<_> = ctx
                .live
                .faults
                .iter()
                .filter(|f| f.severity == Some(Severity::Critical))
                .collect();
            if let Some(first) = critical.first() {
                let more = (critical.len() > 1).then(|| format!("+{} more", critical.len() - 1));
                if add(
                    k,
                    kit::RED,
                    &format!("{} {}", first.code, first.name),
                    first.description,
                    more,
                    true,
                ) {
                    self.go(Page::Faults);
                }
            }
        }
        if ctx.live.shown.comm_lost {
            let last = ctx
                .stored
                .last_update()
                .map_or_else(|| "--:--:--".to_owned(), |t| ctx.local(t, "%H:%M:%S"));
            add(
                k,
                Color32::from_rgb(0x5a, 0x5a, 0x60),
                "BMS communication lost",
                &format!("last update {last}"),
                None,
                false,
            );
        } else if ctx.live.shown.waiting_for_config {
            add(
                k,
                Color32::from_rgb(0x46, 0x50, 0x7a),
                "Waiting for BMS configuration",
                "values hidden until a CONFIG is accepted",
                None,
                false,
            );
        }
        y - (main.top() + STRIP_H)
    }

    fn show_toast(&mut self, ui: &Ui, rect: Rect) {
        let Some((text, at)) = &self.toast else {
            return;
        };
        if at.elapsed() > TOAST_FOR {
            self.toast = None;
            return;
        }
        let painter = ui
            .ctx()
            .layer_painter(LayerId::new(Order::Tooltip, Id::unique("toast")));
        let galley = painter.layout(
            text.clone(),
            kit::font(26.0),
            Color32::WHITE,
            rect.width() - 220.0,
        );
        let r = Rect::from_min_max(
            pos2(
                rect.left() + 150.0,
                rect.bottom() - 24.0 - galley.size().y - 40.0,
            ),
            pos2(rect.right() - 30.0, rect.bottom() - 24.0),
        );
        painter.rect_filled(
            r,
            CornerRadius::same(14),
            Color32::from_rgb(0x2f, 0x6b, 0x45),
        );
        painter.galley(r.min + vec2(20.0, 20.0), galley, Color32::WHITE);
        ui.ctx().request_repaint_after(Duration::from_millis(200));
    }
}

impl Default for Screen {
    fn default() -> Self {
        Screen::new()
    }
}

/// The badge colour of the shown state (S8.9).
/// "DEMO – simulated values" beside the state badge (`--demo`, DD-109):
/// the values come from the NUCLEO's simulated AFE data, not a battery.
fn demo_mark(k: &mut Kit, left: f32, centre_y: f32) {
    const SMALL: &str = "simulated values";
    let w = k.text_width(SMALL, 16.0) + 24.0;
    let mark = Rect::from_min_size(pos2(left, centre_y - 24.0), vec2(w, 48.0));
    k.rect(mark, 12, kit::PURPLE);
    k.text(
        pos2(mark.center().x, centre_y - 9.0),
        Align2::CENTER_CENTER,
        "DEMO",
        20.0,
        Color32::WHITE,
    );
    k.text(
        pos2(mark.center().x, centre_y + 12.0),
        Align2::CENTER_CENTER,
        SMALL,
        16.0,
        Color32::WHITE,
    );
}

fn state_colour(state: ShownState) -> Color32 {
    match state {
        ShownState::EStop | ShownState::Fault => kit::RED,
        ShownState::Charging => kit::GREEN,
        ShownState::Discharging => kit::BLUE,
        ShownState::Offline => Color32::from_rgb(0x5a, 0x5a, 0x60),
        ShownState::Idle => Color32::from_rgb(0x46, 0x4c, 0x58),
        ShownState::Unknown(_) => kit::PURPLE,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "0–1 scaled to a byte"
)]
fn alpha_u8(a: f32) -> u8 {
    (a.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `ts` in local time (DD-95) with a jiff strftime format.
pub fn local(tz: &TimeZone, ts: Timestamp, format: &str) -> String {
    tz.to_datetime(ts).strftime(format).to_string()
}

/// The point at `x`, `y` from a page's origin.
pub fn at(origin: Pos2, x: f32, y: f32) -> Pos2 {
    origin + vec2(x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Drags with the mouse (what labwc's touch emulation sends) from
    /// y = 300 to y = 100 over a 400 point high window, with 2000 points of
    /// content in `area`, and gives the scroll offset after the drag.
    fn offset_after_mouse_drag(area: impl Fn() -> egui::ScrollArea) -> f32 {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0));
        let at = |y: f32| pos2(200.0, y);
        // Two frames first: egui adds the drag area once it knows (from the
        // frame before) that the content is taller than the window.
        let mut steps = vec![vec![egui::Event::PointerMoved(at(300.0))], vec![], vec![]];
        steps.push(vec![egui::Event::PointerButton {
            pos: at(300.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        }]);
        for i in 1..=10_u8 {
            steps.push(vec![egui::Event::PointerMoved(at(
                300.0 - 20.0 * f32::from(i)
            ))]);
        }
        steps.push(vec![egui::Event::PointerButton {
            pos: at(100.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        let mut offset = 0.0;
        for (i, events) in steps.into_iter().enumerate() {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(f64::from(u32::try_from(i).unwrap_or(0)) * 0.016),
                events,
                ..egui::RawInput::default()
            };
            let mut frame = ctx.run_ui(input, |ui| {
                let out = area().show(ui, |ui| {
                    ui.allocate_rect(
                        Rect::from_min_size(ui.cursor().min, vec2(380.0, 2000.0)),
                        Sense::hover(),
                    );
                });
                offset = out.state.clamped_offset().y;
            });
            frame.textures_delta.clear(); // no painter in a test
        }
        offset
    }

    #[test]
    fn a_page_scrolls_when_the_touchscreen_comes_as_a_mouse() {
        let offset = offset_after_mouse_drag(|| page_scroll("page"));
        assert!(offset > 150.0, "dragged 200 points up, scrolled {offset}");
    }

    #[test]
    fn egui_alone_would_not_scroll_on_a_mouse_drag() {
        // Why `page_scroll` sets the scroll source: egui's default only
        // drags to scroll after a touch event, which labwc never sends.
        let offset = offset_after_mouse_drag(|| egui::ScrollArea::vertical().id_salt("page"));
        assert!(offset.abs() < f32::EPSILON, "scrolled {offset}");
    }
}
