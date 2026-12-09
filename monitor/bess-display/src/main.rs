//! `bess-display`, the touchscreen app (DD-02, DD-87), first preview.
//!
//! There is no API yet, so this preview runs the real `bess-core` core
//! (every task, `Core::run`) inside the app, against a demo MCU over the
//! real UART bytes (see `pipeline` and `sim`). The core writes a real
//! database, which the screens read (see `data`) and the demo panel exports
//! as CSV (see `export`).
//! The window shows the D14 screens (see `ui`) at the Touch Display 2 size
//! turned 90°: landscape, 1280 × 720 (DD-89, DD-102, DD-105), scaled down,
//! with demo controls on the right.
//!
//! ```text
//! bess-display [--kiosk] [--data DIR] [--screenshots DIR] [--serial DEVICE] [--demo]
//!              [--fallback-config] [--fan-i2c DEVICE [--fan-i2c DEVICE]]
//! ```
//!
//! Expo 3 build (DD-109, branch `expo/expo-3`): `--serial DEVICE` runs the
//! core on the real MCU UART (for example `/dev/ttyAMA0` on the Pi, Linux
//! only) instead of the demo MCU, without the demo panel; `--demo` marks
//! every page "Demo – simulated values", for the NUCLEO's simulated AFE data;
//! `--fallback-config` (with `--serial` only) installs the UART draft V3
//! example CONFIG when the MCU answers no `CONFIG_REQUEST` within 5 s, so
//! the link goes ONLINE on TELEMETRY alone (a workaround until the MCU
//! sends CONFIG).
//! `--fan-i2c DEVICE` (with `--serial` only) drives an Expo 3 fan: the core
//! writes its duty, from the battery temperature curve, to the EMC2101 on
//! that I2C bus and reads the fan speed from its tach (the fan on the
//! breakout's fan header). Give it twice for both fans, fan 1 first (for
//! example `/dev/i2c-1`, then `/dev/i2c-3`, DD-86).
//!
//! `--kiosk` runs full-screen at 1:1 without the demo controls, as on the
//! Pi. `--screenshots` shows every page in turn at 1:1, saves each as a PNG
//! in DIR and closes (see `shots`). `--data` is where the database (`bess.db`) and the exports
//! (`exports/`) go; by default `bess-display-preview` in the temp folder.
//! The database is kept between runs, so 10-min and daily records build up.

mod data;
mod export;
mod pipeline;
mod png;
mod shots;
mod sim;
mod ui;

use bess_core::csv::Format;
use bess_core::db::StoredCounts;
use bess_core::history::Tier;
use bess_core::tasks::hub;
use eframe::egui;
use export::{Exported, SPANS, Sources};
use pipeline::{Preview, lock};
use sim::Mode;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// Screen scale in the desktop window: 1280 × 720 shown as 960 × 540.
const PREVIEW_ZOOM: f32 = 0.75;
/// Width of the demo panel, in points.
const DEMO_WIDTH: f32 = 520.0;
/// How often the panel re-reads the database row counts.
const COUNTS_EVERY: Duration = Duration::from_secs(2);
/// How often the network addresses are read again (System, Service).
const NETWORK_EVERY: Duration = Duration::from_secs(10);

/// The export section of the demo panel.
struct ExportPanel {
    sources: Sources,
    /// Index into [`SPANS`].
    span: usize,
    /// A coarser tier than the range needs (DD-49); `None` = automatic.
    coarser: Option<Tier>,
    last: Option<Result<Exported, String>>,
    counts: Option<(Instant, Result<StoredCounts, String>)>,
    /// The last database copy (S10.12).
    copied: Option<Result<PathBuf, String>>,
}

impl ExportPanel {
    /// The result of the last database copy; `Some(folder)` when "Open
    /// folder" is clicked.
    fn copy_result(&self, ui: &mut egui::Ui) -> Option<PathBuf> {
        let mut open = None;
        match &self.copied {
            None => {}
            Some(Err(error)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            Some(Ok(path)) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                ui.horizontal(|ui| {
                    ui.label(format!("Database copied to {name}"));
                    if ui.button("Open folder").clicked() {
                        open = Some(self.sources.dir.clone());
                    }
                });
            }
        }
        open
    }

    /// The range, resolution and Excel format boxes.
    fn choices(&mut self, ui: &mut egui::Ui) {
        egui::ComboBox::from_label("range")
            .selected_text(SPANS[self.span].0)
            .show_ui(ui, |ui| {
                for (i, (label, _)) in SPANS.iter().enumerate() {
                    ui.selectable_value(&mut self.span, i, *label);
                }
            });
        egui::ComboBox::from_label("resolution")
            .selected_text(match self.coarser {
                None => "automatic",
                Some(Tier::Ring) => "1 s",
                Some(Tier::TenMin) => "10-min",
                Some(Tier::Daily) => "daily",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.coarser, None, "automatic");
                ui.selectable_value(&mut self.coarser, Some(Tier::TenMin), "10-min at least");
                ui.selectable_value(&mut self.coarser, Some(Tier::Daily), "daily");
            });
        let format = &mut self.sources.format;
        egui::ComboBox::from_label("Excel number settings")
            .selected_text(format_name(*format))
            .show_ui(ui, |ui| {
                for f in [Format::English, Format::Dutch] {
                    ui.selectable_value(format, f, format_name(f));
                }
            });
    }
}

/// The CSV format as the panel names it (DD-62).
fn format_name(format: Format) -> &'static str {
    match format {
        Format::English => "English: , between cells, . decimal",
        Format::Dutch => "Dutch: ; between cells, , decimal",
    }
}

struct App {
    /// Runs the core and the demo MCU; dropped when the window closes.
    runtime: tokio::runtime::Runtime,
    preview: Preview,
    export: ExportPanel,
    screen: ui::Screen,
    stored: data::Stored,
    started: Instant,
    /// The network addresses and when they were read.
    network: Option<(Instant, Result<Vec<bess_core::net::Address>, String>)>,
    demo: bool,
    shots: Option<shots::Shots>,
}

/// How the app starts, from the command line.
struct Launch<'a> {
    /// Show the demo panel.
    demo: bool,
    /// The "Demo – simulated values" mark (`--demo`).
    demo_label: bool,
    /// The MCU UART (`--serial`); `None` = the demo MCU.
    port: Option<std::fs::File>,
    /// The Expo 3 fallback CONFIG (`--fallback-config`).
    fallback: bool,
    /// The Expo 3 fan controllers (`--fan-i2c`), fan 1 first.
    fan: Vec<Box<dyn bess_core::tasks::fan::FanOutput>>,
    data: &'a std::path::Path,
    shots: Option<PathBuf>,
}

impl App {
    fn new(launch: Launch<'_>) -> App {
        let Launch {
            demo,
            demo_label,
            port,
            fallback,
            fan,
            data,
            shots,
        } = launch;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_time()
            .build()
            .expect("tokio runtime");
        let preview = {
            let _entered = runtime.enter();
            let db = Some(data.join("bess.db"));
            match port {
                Some(port) => pipeline::start_serial(db, port, fallback, fan),
                None => pipeline::start(db),
            }
        };
        let mut screen = ui::Screen::new();
        screen.demo_label = demo_label;
        let export = ExportPanel {
            sources: Sources {
                ring: preview.ring.clone(),
                db: preview.db.clone(),
                dir: data.join("exports"),
                tz: jiff::tz::TimeZone::system(),
                // Matches this PC's Excel, so the columns split on double-click.
                format: export::system_format(),
            },
            span: 1,
            coarser: None,
            last: None,
            counts: None,
            copied: None,
        };
        let stored = data::Stored::new(
            preview.db.clone(),
            preview.ring.clone(),
            jiff::tz::TimeZone::system(),
        );
        App {
            runtime,
            preview,
            export,
            screen,
            stored,
            started: Instant::now(),
            network: None,
            demo,
            shots: shots.map(shots::Shots::new),
        }
    }

    fn demo_panel(&mut self, ui: &mut egui::Ui) {
        let now = hub::now();
        ui.heading("Demo controls");
        ui.label("Simulated MCU, not part of the Pi app. The Pi side runs the real bess-core tasks on the real UART bytes.");
        ui.separator();
        let mut mcu = lock(&self.preview.mcu);
        let c = &mut mcu.controls;
        ui.horizontal(|ui| {
            ui.radio_value(&mut c.mode, Mode::Idle, "Idle");
            ui.radio_value(&mut c.mode, Mode::Charging, "Charging");
            ui.radio_value(&mut c.mode, Mode::Discharging, "Discharging");
        });
        ui.add(
            egui::Slider::new(&mut c.current_a, 0.0..=10.0)
                .text("current")
                .suffix(" A"),
        );
        ui.add(
            egui::Slider::new(&mut c.cell_temp_c, -20.0..=70.0)
                .text("cell temp (NTC1)")
                .suffix(" °C"),
        );
        ui.add(
            egui::Slider::new(&mut c.air_temp_c, 0.0..=60.0)
                .text("air temp (NTC3)")
                .suffix(" °C"),
        );
        ui.label("E05 above 55 °C cell, E17 above 45 °C air; fans: 30 °C on, 27 °C off.");
        ui.checkbox(&mut c.e_stop, "E-STOP pressed (E08)");
        ui.checkbox(&mut c.ntc1_fault, "NTC1 sensor fault (E09)");
        ui.checkbox(&mut c.imbalance, "Cell imbalance (E13)");
        ui.checkbox(&mut c.unknown_fault, "Unknown fault bit (E24)");
        ui.checkbox(&mut c.link_cut, "Cut the UART link");
        if ui.button("Restart MCU (new boot_counter)").clicked() {
            mcu.restart(now);
        }
        ui.separator();
        let identity = mcu.identity();
        ui.label(format!(
            "MCU boot {} revision {}, SoC {:.1} %",
            identity.boot_counter,
            identity.config_revision,
            mcu.soc_pct()
        ));
        match mcu.pi_heartbeat(now) {
            Some(h) if h == identity => {
                ui.label("MCU hears an identity-matched heartbeat: charging allowed.")
            }
            Some(_) => ui.label("MCU hears a heartbeat for another identity."),
            None => ui.label("MCU hears no accepted heartbeat (identity 0): charging inhibited."),
        };
        drop(mcu);
        let link = self.preview.link.borrow().clone();
        ui.label(format!(
            "Pi link: {}, {} outages since start",
            link.state, link.outages
        ));
        ui.separator();
        self.screen_section(ui);
        ui.separator();
        self.export_section(ui);
        ui.separator();
        ui.label("Core events (newest first)");
        for (at, text) in lock(&self.preview.events).iter() {
            ui.label(
                egui::RichText::new(format!("{at:6.1} s  {text}"))
                    .monospace()
                    .size(13.0),
            );
        }
    }

    /// The screen timers and the PIN lock (the mockup's demo buttons).
    fn screen_section(&mut self, ui: &mut egui::Ui) {
        ui.heading("Screen");
        ui.label("Admin PIN 0000 (DD-105). Admin locks after 2 min without a touch, every page goes back to Overview after 5 min.");
        let back = |s: &mut ui::Screen, secs: u64| {
            if let Some(t) = Instant::now().checked_sub(Duration::from_secs(secs)) {
                s.last_touch = t;
            }
        };
        ui.horizontal(|ui| {
            if ui.button("2 min without a touch").clicked() {
                back(&mut self.screen, 121);
            }
            if ui.button("5 min without a touch").clicked() {
                back(&mut self.screen, 301);
            }
            if ui.button("Clear PIN lock").clicked() {
                self.screen.admin.clear_lock();
            }
        });
    }

    /// Export to CSV what the core stored (S10.11), as the dashboard
    /// download will once `api_server` exists.
    fn export_section(&mut self, ui: &mut egui::Ui) {
        let e = &mut self.export;
        ui.heading("Export (CSV)");
        if let Some(error) = &self.preview.db_error {
            ui.colored_label(
                egui::Color32::LIGHT_RED,
                format!("No database file, only the ring buffer: {error}"),
            );
        }
        e.choices(ui);
        let now = jiff::Timestamp::now();
        let span_ms = SPANS[e.span].1;
        ui.label(format!(
            "Reads the {} (DD-49).",
            export::tier_name(export::tier_for(span_ms, now, e.coarser))
        ));
        ui.horizontal(|ui| {
            if ui.button("Export CSV").clicked() {
                e.last = Some(e.sources.export(span_ms, e.coarser, now));
                e.counts = None;
            }
            if ui.button("Export latest fault snapshot").clicked() {
                e.last = Some(e.sources.export_latest_snapshot(now));
            }
            // S10.12: the laptop's "Download database", as a file here.
            if ui.button("Copy database").clicked() {
                e.copied = Some(e.sources.copy_database(now));
            }
        });
        let mut open = None;
        match &e.last {
            None => {}
            Some(Err(error)) => {
                ui.colored_label(egui::Color32::LIGHT_RED, error);
            }
            Some(Ok(Exported {
                rows,
                path: Some(path),
                ..
            })) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                ui.label(format!("Wrote {rows} rows to {name}"));
                ui.horizontal(|ui| {
                    if ui.button("Open file").clicked() {
                        open = Some(path.clone());
                    }
                    if ui.button("Open folder").clicked() {
                        open = Some(e.sources.dir.clone());
                    }
                });
            }
            Some(Ok(Exported {
                tier, path: None, ..
            })) => {
                let hint = tier.map_or("", export::empty_hint);
                ui.label(format!("Nothing stored in that range yet: {hint}."));
            }
        }
        open = open.or(e.copy_result(ui));
        if let Some(path) = open
            && let Err(error) = export::open_path(&path)
        {
            e.last = Some(Err(error));
        }
        let stale = e
            .counts
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() > COUNTS_EVERY);
        if stale && e.sources.db.is_some() {
            e.counts = Some((Instant::now(), e.sources.counts()));
        }
        match e.counts.as_ref().map(|(_, c)| c) {
            Some(Ok(c)) => ui.label(format!(
                "Stored: {} 10-min records, {} daily records, {} snapshots, {} events.",
                c.ten_min, c.daily, c.snapshots, c.events
            )),
            Some(Err(error)) => ui.colored_label(egui::Color32::LIGHT_RED, error),
            None => ui.label("Stored: nothing (no database file)."),
        };
        ui.label(
            egui::RichText::new(format!("Folder: {}", e.sources.dir.display()))
                .small()
                .weak(),
        );
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let live = self.preview.live.borrow().clone();
        let link = self.preview.link.borrow().clone();
        if self
            .network
            .as_ref()
            .is_none_or(|(at, _)| at.elapsed() > NETWORK_EVERY)
        {
            let read = bess_core::net::addresses().map_err(|e| e.to_string());
            self.network = Some((Instant::now(), read));
        }
        let status = ui::Status {
            parser: *self.preview.parser.borrow(),
            frames_lost: *self.preview.frames_lost.borrow(),
            clock: self.preview.clock.borrow().clone(),
            network: self.network.as_ref().map(|(_, n)| n.clone()),
        };
        if self.demo {
            egui::Panel::right("demo")
                .resizable(false)
                .exact_size(DEMO_WIDTH)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| self.demo_panel(ui));
                });
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(egui::Color32::from_rgb(0x0a, 0x0b, 0x0d)))
            .show(ui, |ui| {
                let margin = if self.demo {
                    egui::vec2(10.0, 10.0)
                } else {
                    egui::Vec2::ZERO
                };
                let rect = egui::Rect::from_min_size(ui.max_rect().min + margin, ui::SCREEN_SIZE);
                let mut ctx = ui::Ctx {
                    live: &live,
                    link: &link,
                    status: &status,
                    now: jiff::Timestamp::now(),
                    stored: &mut self.stored,
                    export: &self.export.sources,
                    started: self.started,
                };
                self.screen.show(ui, rect, &mut ctx);
                if let Some(shots) = &mut self.shots
                    && let Some(shot) = shots.frame(ui.ctx(), rect)
                {
                    // The E-STOP shot: the demo MCU's E-STOP and imbalance.
                    let mut mcu = lock(&self.preview.mcu);
                    mcu.controls.e_stop = shot == "estop";
                    mcu.controls.imbalance = shot == "estop";
                    drop(mcu);
                    self.screen.prepare_shot(shot);
                }
            });
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }

    /// The window closes: stop the core cleanly, so the open 10-min
    /// interval and `SHUTDOWN` are written.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.preview.stop(&self.runtime);
    }
}

#[derive(Debug)]
struct Args {
    kiosk: bool,
    shots: Option<PathBuf>,
    data: PathBuf,
    serial: Option<PathBuf>,
    demo_label: bool,
    fallback: bool,
    /// One I2C bus per fan, fan 1 first (at most two).
    fan_i2c: Vec<PathBuf>,
}

const USAGE: &str = "usage: bess-display [--kiosk] [--data DIR] [--screenshots DIR]                      [--serial DEVICE] [--demo] [--fallback-config] [--fan-i2c DEVICE [--fan-i2c DEVICE]]";

/// Reads the arguments after the program name.
fn parse_args(mut it: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut args = Args {
        kiosk: false,
        shots: None,
        data: std::env::temp_dir().join("bess-display-preview"),
        serial: None,
        demo_label: false,
        fallback: false,
        fan_i2c: Vec::new(),
    };
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--kiosk" => args.kiosk = true,
            "--screenshots" => {
                args.shots = Some(it.next().ok_or("--screenshots needs a folder")?.into());
            }
            "--data" => args.data = it.next().ok_or("--data needs a folder")?.into(),
            "--serial" => {
                args.serial = Some(it.next().ok_or("--serial needs a device")?.into());
            }
            "--demo" => args.demo_label = true,
            "--fallback-config" => args.fallback = true,
            "--fan-i2c" => {
                args.fan_i2c
                    .push(it.next().ok_or("--fan-i2c needs a device")?.into());
                if args.fan_i2c.len() > bess_core::fan::FANS {
                    return Err("--fan-i2c at most twice: there are two fans".into());
                }
            }
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if args.serial.is_some() && args.shots.is_some() {
        return Err("--screenshots needs the demo MCU, not --serial".into());
    }
    if args.fallback && args.serial.is_none() {
        return Err("--fallback-config needs --serial: the demo MCU sends its CONFIG".into());
    }
    if !args.fan_i2c.is_empty() && args.serial.is_none() {
        return Err("--fan-i2c needs --serial: the demo MCU has no fan".into());
    }
    Ok(args)
}

fn main() -> eframe::Result {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("bess-display: {e}\n{USAGE}");
            std::process::exit(2);
        }
    };
    // Opened before the window, so a wrong device fails at once.
    let port = match args.serial.as_deref().map(pipeline::open_port).transpose() {
        Ok(port) => port,
        Err(e) => {
            eprintln!("bess-display: {e}");
            std::process::exit(1);
        }
    };
    let fan = match args
        .fan_i2c
        .iter()
        .map(|d| pipeline::open_fan(d))
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(fan) => fan,
        Err(e) => {
            eprintln!("bess-display: {e}");
            std::process::exit(1);
        }
    };
    let serial = port.is_some();
    let kiosk = args.kiosk;
    let shots = args.shots.clone();
    let zoom = if kiosk || shots.is_some() {
        1.0
    } else {
        PREVIEW_ZOOM
    };
    let viewport = if kiosk {
        egui::ViewportBuilder::default().with_fullscreen(true)
    } else if shots.is_some() {
        egui::ViewportBuilder::default().with_inner_size(ui::SCREEN_SIZE)
    } else {
        egui::ViewportBuilder::default().with_inner_size([
            (ui::SCREEN_SIZE.x + DEMO_WIDTH + 20.0) * zoom,
            (ui::SCREEN_SIZE.y + 20.0) * zoom,
        ])
    };
    let options = eframe::NativeOptions {
        viewport: viewport.with_title("BESS monitor (preview)"),
        ..Default::default()
    };
    eframe::run_native(
        "bess-display",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_zoom_factor(zoom);
            cc.egui_ctx.set_visuals(egui::Visuals::dark());
            // The demo panel drives the demo MCU, which is not connected
            // on a serial port.
            let demo = !kiosk && shots.is_none() && !serial;
            Ok(Box::new(App::new(Launch {
                demo,
                demo_label: args.demo_label,
                port,
                fallback: args.fallback,
                fan,
                data: &args.data,
                shots,
            })))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::parse_args;
    use std::path::PathBuf;

    fn parse(args: &[&str]) -> Result<super::Args, String> {
        parse_args(args.iter().map(ToString::to_string))
    }

    #[test]
    fn no_arguments_run_the_demo_mcu_without_the_mark() {
        let args = parse(&[]).unwrap();
        assert!(args.serial.is_none());
        assert!(!args.demo_label && !args.kiosk);
    }

    #[test]
    fn expo_arguments_give_the_port_and_the_demo_mark() {
        let args = parse(&["--kiosk", "--serial", "/dev/ttyAMA0", "--demo"]).unwrap();
        assert_eq!(args.serial, Some(PathBuf::from("/dev/ttyAMA0")));
        assert!(args.demo_label && args.kiosk);
    }

    #[test]
    fn serial_needs_a_device_and_excludes_screenshots() {
        assert!(parse(&["--serial"]).unwrap_err().contains("needs a device"));
        let both = parse(&["--serial", "/dev/ttyAMA0", "--screenshots", "shots"]);
        assert!(both.unwrap_err().contains("--screenshots"));
        assert!(parse(&["--nonsense"]).is_err());
    }

    #[test]
    fn fallback_config_is_off_by_default_and_needs_serial() {
        assert!(!parse(&["--serial", "/dev/ttyAMA0"]).unwrap().fallback);
        let expo = parse(&["--serial", "/dev/ttyAMA0", "--demo", "--fallback-config"]).unwrap();
        assert!(expo.fallback && expo.demo_label);
        let alone = parse(&["--fallback-config"]).unwrap_err();
        assert!(alone.contains("needs --serial"), "{alone}");
    }

    #[test]
    fn fan_i2c_gives_the_bus_and_needs_serial() {
        assert!(parse(&[]).unwrap().fan_i2c.is_empty());
        let expo = parse(&["--serial", "/dev/ttyAMA0", "--fan-i2c", "/dev/i2c-1"]).unwrap();
        assert_eq!(expo.fan_i2c, [PathBuf::from("/dev/i2c-1")]);
        let two = ["--serial", "/dev/ttyAMA0", "--fan-i2c", "/dev/i2c-1"];
        let two = parse(&[&two[..], &["--fan-i2c", "/dev/i2c-3"]].concat()).unwrap();
        assert_eq!(
            two.fan_i2c,
            [PathBuf::from("/dev/i2c-1"), PathBuf::from("/dev/i2c-3")]
        );
        let three = [
            "--serial",
            "x",
            "--fan-i2c",
            "a",
            "--fan-i2c",
            "b",
            "--fan-i2c",
            "c",
        ];
        let three = parse(&three).unwrap_err();
        assert!(three.contains("at most twice"), "{three}");
        let alone = parse(&["--fan-i2c", "/dev/i2c-1"]).unwrap_err();
        assert!(alone.contains("needs --serial"), "{alone}");
        let bare = parse(&["--serial", "/dev/ttyAMA0", "--fan-i2c"]).unwrap_err();
        assert!(bare.contains("needs a device"), "{bare}");
    }
}
