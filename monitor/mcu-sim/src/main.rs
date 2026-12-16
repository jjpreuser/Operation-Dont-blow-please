//! `mcu-sim`: the L3 test harness (docs/testing/test-levels.md). The real
//! `bess-core` runs on a virtual serial port against a scripted MCU that
//! replays a scenario, and the scenario checks what the core sends back and
//! stores. See `mcu-sim/README.md`.
//!
//! ```text
//! mcu-sim check SCENARIO...                        parse only (any PC)
//! mcu-sim run [--core PATH] [--out DIR] [--parallel] [--min-within D] SCENARIO...
//! mcu-sim serve [--script SCENARIO]                the MCU end for a manual run
//! ```
//!
//! `run` starts a fresh core per scenario with its database, backups and
//! log in `DIR/<scenario>/` (default `target/l3/`). `--core` defaults to the
//! `bess-core` beside this binary (`target/debug/` after `cargo build`).
//! `--min-within D` raises every shorter check deadline to `D`, for a Pi
//! whose SD card stalls a commit for more than 1 s.
//! `serve` prints the device to give `bess-core --serial` or `bess-display
//! --serial` and runs a steady MCU until Ctrl-C, or the script and then the
//! steady MCU. `run` and `serve` need Linux.

mod checks;
mod mcu;
mod platform;
mod runner;
mod script;

use platform::{CoreProcess, Pty};
use runner::{Failure, Runner};
use script::Scenario;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "usage:
  mcu-sim check SCENARIO...
  mcu-sim run [--core PATH] [--out DIR] [--parallel] [--min-within D] SCENARIO...
  mcu-sim serve [--script SCENARIO]";

/// What `serve` runs without a script: an MCU that boots and reports a
/// steady, idle battery.
const STEADY: &str = "scenario steady MCU\nmcu boot\ntelemetry on\n";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("check") => check(&args[1..]),
        Some("run") => run(&args[1..]),
        Some("serve") => serve(&args[1..]),
        _ => Err(USAGE.into()),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("mcu-sim: {e}");
            ExitCode::from(2)
        }
    }
}

fn load(path: &Path) -> Result<Scenario, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    script::parse(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// The scenario's name for folders and reports: the file name without
/// `.l3`.
fn stem(path: &Path) -> String {
    path.file_stem()
        .map_or_else(|| "scenario".into(), |s| s.to_string_lossy().into_owned())
}

fn check(files: &[String]) -> Result<bool, String> {
    if files.is_empty() {
        return Err(USAGE.into());
    }
    let mut ok = true;
    for file in files {
        match load(Path::new(file)) {
            Ok(s) => println!(
                "ok    {file}: {} ({} steps; covers {})",
                s.title,
                s.steps.len(),
                covers(&s)
            ),
            Err(e) => {
                println!("error {e}");
                ok = false;
            }
        }
    }
    Ok(ok)
}

fn covers(s: &Scenario) -> String {
    if s.covers.is_empty() {
        "-".into()
    } else {
        s.covers.join(" ")
    }
}

struct RunArgs {
    core: PathBuf,
    out: PathBuf,
    parallel: bool,
    min_within: Option<Duration>,
    files: Vec<PathBuf>,
}

fn run_args(args: &[String]) -> Result<RunArgs, String> {
    let here = std::env::current_exe()
        .map_err(|e| e.to_string())?
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut out = RunArgs {
        core: here.join(format!("bess-core{}", std::env::consts::EXE_SUFFIX)),
        // target/debug/mcu-sim -> target/l3
        out: here.parent().unwrap_or(&here).join("l3"),
        parallel: false,
        min_within: None,
        files: Vec::new(),
    };
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--core" => out.core = PathBuf::from(value()?),
            "--out" => out.out = PathBuf::from(value()?),
            "--parallel" => out.parallel = true,
            "--min-within" => out.min_within = Some(script::duration(value()?)?),
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag}")),
            file => out.files.push(PathBuf::from(file)),
        }
    }
    if out.files.is_empty() {
        return Err(USAGE.into());
    }
    if !out.core.exists() {
        return Err(format!(
            "{} not found: `cargo build -p bess-core` first, or give --core",
            out.core.display()
        ));
    }
    Ok(out)
}

fn run(args: &[String]) -> Result<bool, String> {
    let args = run_args(args)?;
    // Every file must parse before anything runs.
    let scenarios = args
        .files
        .iter()
        .map(|f| load(f).map(|s| (stem(f), s)))
        .collect::<Result<Vec<_>, _>>()?;
    let scenarios = match args.min_within {
        None => scenarios,
        Some(floor) => {
            let mut raised = 0;
            let scenarios = scenarios
                .into_iter()
                .map(|(name, mut s)| {
                    raised += s.min_within(floor);
                    (name, s)
                })
                .collect();
            println!(
                "mcu-sim: {raised} check deadlines raised to {} s (--min-within); \
                 the 1 s deadlines of S10.5 are not checked in this run",
                floor.as_secs_f64()
            );
            scenarios
        }
    };
    let results: Vec<(String, Result<Duration, String>)> = if args.parallel {
        std::thread::scope(|scope| {
            let handles: Vec<_> = scenarios
                .iter()
                .map(|(name, s)| {
                    let args = &args;
                    scope.spawn(move || (name.clone(), run_one(args, name, s)))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().expect("scenario thread panicked"))
                .collect()
        })
    } else {
        scenarios
            .iter()
            .map(|(name, s)| (name.clone(), run_one(&args, name, s)))
            .collect()
    };

    println!();
    let failed = results.iter().filter(|(_, r)| r.is_err()).count();
    for (name, result) in &results {
        match result {
            Ok(took) => println!("PASS  {name} ({:.1} s)", took.as_secs_f64()),
            Err(e) => println!("FAIL  {name}: {e}"),
        }
    }
    println!(
        "\nL3: {} passed, {failed} failed; databases and logs in {}",
        results.len() - failed,
        args.out.display()
    );
    Ok(failed == 0)
}

/// One scenario with its own pty, core and folder.
fn run_one(args: &RunArgs, name: &str, scenario: &Scenario) -> Result<Duration, String> {
    let started = Instant::now();
    let dir = args.out.join(name);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let pty = Pty::open().map_err(|e| e.to_string())?;
    let mut core = CoreProcess::new(&args.core, &dir, pty.path());
    println!(
        "[{name}] {} (covers {}) on {}",
        scenario.title,
        covers(scenario),
        pty.path().display()
    );
    let mut say = |line: &str| println!("[{name}] {line}");
    let result = Runner::new(pty, Some(&mut core), &mut say).run(scenario);
    match result {
        Ok(()) => Ok(started.elapsed()),
        Err(Failure { line, text, reason }) => {
            let log = runner::tail(&runner::Core::log(&core), 30);
            println!(
                "[{name}] FAILED at line {line} `{text}`: {reason}\n[{name}] core.log (last lines):\n{log}"
            );
            Err(format!("line {line} `{text}`: {reason}"))
        }
    }
}

fn serve(args: &[String]) -> Result<bool, String> {
    let scenario = match args {
        [] => script::parse(STEADY).map_err(|e| e.to_string())?,
        [flag, file] if flag == "--script" => load(Path::new(file))?,
        _ => return Err(USAGE.into()),
    };
    if scenario.controls_core() || scenario.reads_core() {
        return Err(
            "`serve` runs no core: start it yourself, and use `run` for the core and database checks"
                .into(),
        );
    }
    let pty = Pty::open().map_err(|e| e.to_string())?;
    println!(
        "mcu-sim: MCU end ready; start the Pi app on it, for example\n  \
         bess-core --serial {0} --db /tmp/bess-sim.db --backup-dir /tmp/bess-sim-backup\n  \
         bess-display --serial {0} --demo\n\
         Ctrl-C stops.",
        pty.path().display()
    );
    let mut say = |line: &str| println!("{line}");
    let mut runner = Runner::new(pty, None, &mut say);
    if let Err(Failure { line, text, reason }) = runner.run(&scenario) {
        return Err(format!("line {line} `{text}`: {reason}"));
    }
    if args.is_empty() {
        println!("steady: idle at 50 %, TELEMETRY every 1 s");
    } else {
        println!("script done; the MCU keeps reporting the last values");
    }
    loop {
        runner.idle(Duration::from_secs(1))?;
    }
}
