//! `uart-probe`: shows what the MCU sends on the UART, for bring-up
//! (docs/testing/pi-bringup.md). The logic is [`bess_core::probe`].
//!
//! ```text
//! uart-probe [--serial DEVICE] [--no-hex] [--save FILE] [--seconds N]
//! uart-probe --replay FILE [--no-hex]
//! ```
//!
//! It opens the port as `bess-core` does (raw 115200 8N1, DD-98) and only
//! reads: it never sends HEARTBEAT, so the MCU sees no Pi (S5.8). Stop
//! `bess-core` first; two readers would split the bytes between them.
//! `--save` appends every received byte to FILE, so a capture can be sent
//! on and read again with `--replay` on any PC. Ctrl-C (or `--seconds`)
//! stops it and prints the totals.

use bess_core::probe::Probe;
use std::path::PathBuf;
use std::process::ExitCode;

const DEFAULT_SERIAL: &str = "/dev/ttyAMA0";
const USAGE: &str = "usage: uart-probe [--serial DEVICE] [--no-hex] [--save FILE] [--seconds N]\n       uart-probe --replay FILE [--no-hex]";

struct Args {
    serial: PathBuf,
    show_hex: bool,
    save: Option<PathBuf>,
    seconds: Option<u64>,
    replay: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        serial: PathBuf::from(DEFAULT_SERIAL),
        show_hex: true,
        save: None,
        seconds: None,
        replay: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--serial" => args.serial = PathBuf::from(value()?),
            "--no-hex" => args.show_hex = false,
            "--save" => args.save = Some(PathBuf::from(value()?)),
            "--seconds" => {
                let v = value()?;
                args.seconds = Some(
                    v.parse()
                        .map_err(|_| format!("--seconds {v}: not a number"))?,
                );
            }
            "--replay" => args.replay = Some(PathBuf::from(value()?)),
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(args)
}

fn main() -> ExitCode {
    let result = parse_args().and_then(|args| match &args.replay {
        Some(file) => replay(file, args.show_hex),
        None => listen(&args),
    });
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("uart-probe: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Reads a capture made with `--save` as if it arrived in one read.
fn replay(file: &std::path::Path, show_hex: bool) -> Result<(), String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let mut probe = Probe::new(show_hex);
    print_lines(&probe.on_bytes(0, &bytes));
    println!();
    print_lines(&probe.summary());
    Ok(())
}

#[cfg(target_os = "linux")]
fn listen(args: &Args) -> Result<(), String> {
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    let mut port = bess_core::runtime::open_serial(&args.serial)
        .map_err(|e| format!("{}: {e}", args.serial.display()))?;
    let mut save = match &args.save {
        Some(path) => Some(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|e| format!("{}: {e}", path.display()))?,
        ),
        None => None,
    };
    let stop = Arc::new(AtomicBool::new(false));
    watch_signals(Arc::clone(&stop))?;
    println!(
        "uart-probe: listening on {} (115200 8N1, read only); Ctrl-C to stop",
        args.serial.display()
    );

    let start = Instant::now();
    let limit = args.seconds.map(Duration::from_secs);
    let mut probe = Probe::new(args.show_hex);
    let mut buf = [0u8; 512];
    // A read returns after at most 0.1 s without data (VTIME, open_serial).
    while !stop.load(Ordering::Relaxed) && limit.is_none_or(|l| start.elapsed() < l) {
        let n = match port.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("{}: {e}", args.serial.display())),
        };
        let at_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        if n == 0 {
            if let Some(line) = probe.on_idle(at_ms) {
                println!("{line}");
            }
            continue;
        }
        if let Some(file) = &mut save {
            file.write_all(&buf[..n])
                .map_err(|e| format!("--save: {e}"))?;
        }
        print_lines(&probe.on_bytes(at_ms, &buf[..n]));
    }
    println!();
    print_lines(&probe.summary());
    Ok(())
}

/// Sets `stop` on Ctrl-C or SIGTERM, so the totals still print.
#[cfg(target_os = "linux")]
fn watch_signals(stop: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Result<(), String> {
    use tokio::signal::unix::{SignalKind, signal};
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_io()
        .build()
        .map_err(|e| e.to_string())?;
    std::thread::spawn(move || {
        rt.block_on(async {
            if let Ok(mut term) = signal(SignalKind::terminate()) {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            } else {
                let _ = tokio::signal::ctrl_c().await;
            }
        });
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
    });
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn listen(args: &Args) -> Result<(), String> {
    Err(format!(
        "{}: the MCU UART is only supported on the Pi (Linux); on this PC use --replay FILE with a capture made by --save",
        args.serial.display()
    ))
}

fn print_lines(lines: &[String]) {
    for line in lines {
        println!("{line}");
    }
}
