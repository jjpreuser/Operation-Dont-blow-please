//! `--screenshots DIR`: shows each page in turn, saves it as a PNG and
//! closes, for reviewing the screens without the Pi (D14). egui hands over
//! its own rendered frame, so nothing else on the desktop is captured.

use crate::png;
use eframe::egui::{self, Rect};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The shots, in order: a page name for `Screen::prepare_shot`.
pub const SHOTS: [&str; 11] = [
    "overview",
    "cells",
    "graphs",
    "faults",
    "fault-log",
    "event-log",
    "system",
    "admin-login",
    "admin",
    "service",
    "estop",
];

/// Let the core reach ONLINE and the ring buffer fill first.
const WARM_UP: Duration = Duration::from_secs(6);
/// Let a page load its data before the shot.
const SETTLE: Duration = Duration::from_millis(1500);

enum Step {
    WarmUp,
    Settle(usize, Instant),
    Taken(usize),
    Done,
}

/// The screenshot run.
pub struct Shots {
    dir: PathBuf,
    started: Instant,
    step: Step,
    /// Set by the screenshot callback: the result of the last save.
    saved: Arc<Mutex<Option<Result<PathBuf, String>>>>,
}

impl Shots {
    #[must_use]
    pub fn new(dir: PathBuf) -> Shots {
        Shots {
            dir,
            started: Instant::now(),
            step: Step::WarmUp,
            saved: Arc::new(Mutex::new(None)),
        }
    }

    /// One frame: returns the shot to prepare when a new one starts.
    /// `screen` is the screen's rect in points.
    pub fn frame(&mut self, ctx: &egui::Context, screen: Rect) -> Option<&'static str> {
        ctx.request_repaint_after(Duration::from_millis(100));
        match self.step {
            Step::WarmUp if self.started.elapsed() >= WARM_UP => {
                self.step = Step::Settle(0, Instant::now());
                Some(SHOTS[0])
            }
            Step::Settle(i, at) if at.elapsed() >= SETTLE => {
                let path = self.dir.join(format!("{:02}-{}.png", i + 1, SHOTS[i]));
                let crop = screen * ctx.pixels_per_point();
                let saved = self.saved.clone();
                ctx.request_screenshot(move |image| {
                    let result = save(&image, crop, &path).map(|()| path);
                    *saved
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(result);
                });
                self.step = Step::Taken(i);
                None
            }
            Step::WarmUp | Step::Done | Step::Settle(..) => None,
            Step::Taken(i) => {
                let result = self
                    .saved
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()?;
                match result {
                    Ok(path) => println!("saved {}", path.display()),
                    Err(e) => eprintln!("bess-display: screenshot {}: {e}", SHOTS[i]),
                }
                if i + 1 < SHOTS.len() {
                    self.step = Step::Settle(i + 1, Instant::now());
                    Some(SHOTS[i + 1])
                } else {
                    self.step = Step::Done;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    None
                }
            }
        }
    }
}

/// Crops `image` to `crop` (pixels) and writes it as PNG.
fn save(image: &egui::ColorImage, crop: Rect, path: &std::path::Path) -> Result<(), String> {
    let [w, h] = image.size;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "pixel coordinates"
    )]
    let px = |v: f32, max: usize| (v.round().max(0.0) as usize).min(max);
    let (x0, y0) = (px(crop.left(), w), px(crop.top(), h));
    let (x1, y1) = (px(crop.right(), w), px(crop.bottom(), h));
    let mut rgb = Vec::with_capacity((x1 - x0) * (y1 - y0) * 3);
    for y in y0..y1 {
        for c in &image.pixels[y * w + x0..y * w + x1] {
            rgb.extend_from_slice(&[c.r(), c.g(), c.b()]);
        }
    }
    let size = |n: usize| u32::try_from(n).map_err(|e| e.to_string());
    let file = png::encode_rgb(size(x1 - x0)?, size(y1 - y0)?, &rgb);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, file).map_err(|e| format!("{}: {e}", path.display()))
}
