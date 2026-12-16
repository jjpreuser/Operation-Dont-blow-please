# BESS monitor (Pi app)

The Raspberry Pi app of the TE Connectivity BESS: a read-only touchscreen
monitor. It reads the BMS (the MCU) over UART, shows the live values, logs
them to SQLite and drives the fans. All safety stays on the MCU; nothing
here is needed to keep the battery safe (S11.27).

The design lives in [`docs/design/`](../docs/design/) (start with
[`architecture.md`](../docs/design/architecture.md) and the decision log
[`decisions.md`](../docs/design/decisions.md)); the tests per requirement are
in [`docs/testing/test-plan.md`](../docs/testing/test-plan.md).

## Crates

| Crate | What it is |
|---|---|
| [`protocol`](protocol/) | The MCU ↔ Pi UART protocol, draft V3 (version `0x03`): frames, CRC-16, typed messages, CONFIG decoding and checks. No I/O, no dependencies. `reference` holds the UART draft's example frames; the `sim` feature adds `SimMcu`, a simulated MCU end of the link. |
| [`bess-core`](bess-core/) | The core service: link supervisor, fan duty, live state, event detector, the SQLite log, one tokio task per box of the architecture, and the `bess-core` binary. |
| [`bess-display`](bess-display/) | The egui touchscreen app with the six D14 pages (Overview, Cells, Graphs, Faults, System, Admin; `docs/design/screen-layout.md`). For now a preview: it runs the real core against a demo MCU, with demo controls beside the screen. |
| [`mcu-sim`](mcu-sim/) | The L3 test harness. It runs the real `bess-core` binary on a virtual serial port against a scripted MCU that replays the scenarios in `mcu-sim/scenarios/`, and checks what the core sends back and stores. Linux only; see its [README](mcu-sim/README.md). |

## Build and test

The toolchain is pinned in [`rust-toolchain.toml`](rust-toolchain.toml)
(S1.2); `rustup` installs it on the first `cargo` call. Run everything from
this folder.

```sh
cargo build --workspace
cargo test --workspace
```

The tests need no hardware (S1.5): the end-to-end tests run every core task
against `SimMcu` on tokio's paused clock.

L3, the real `bess-core` against the simulated MCU on a virtual serial port,
runs on Linux (CI, WSL, the Pi). It takes about three minutes in real time:

```sh
./mcu-sim/run-l3.sh   # every scenario; results in target/l3/<scenario>/
```

Before pushing, run what CI runs ([`monitor-ci.yml`](../.github/workflows/monitor-ci.yml));
every step must pass with zero warnings:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked
cargo test --workspace --locked
cargo deny --locked check   # cargo install cargo-deny
```

The lint levels (`clippy::all` and `clippy::pedantic` as errors, and
`missing_docs`: every public item has a doc comment, S1.14) are set in
[`Cargo.toml`](Cargo.toml); a justified exception is a local
`#[expect(lint, reason = "...")]`. [`deny.toml`](deny.toml) holds the allowed
licences of dependencies (DD-19): adding one is a design decision, recorded
in `decisions.md` first.

## Run

**Display preview** (any PC):

```sh
cargo run -p bess-display            # 1280 × 720 landscape screen (D14), scaled down, with demo controls
cargo run -p bess-display -- --kiosk # full-screen at 1:1, as on the Pi
cargo run -p bess-display -- --data DIR  # keep the database and exports in DIR
cargo run -p bess-display -- --screenshots DIR  # a PNG of every page in DIR, then close
```

How to read and use each page: [`docs/user-guide.md`](../docs/user-guide.md); every setting: [`docs/configuration.md`](../docs/configuration.md).

The screen follows the D14 mockup (`docs/design/mockups/screen-layout.html`)
with the core's real data: the live state, the ring buffer and the database
(graphs, fault log, event log, usage totals). What the core does not have yet
says so on the page (D14 §4): SoH and fan speeds. The link
counters, the clock status (the NTP client, chrony or timesyncd, and the RTC, which a PC has neither of,
so it says "not valid" there) and the IP addresses are real (DD-107). Admin opens with PIN 0000 (DD-105);
the PIN, the session and the actions belong to `api_server`, so until then the
PIN lives in memory and the actions that need the API say so instead of acting.
Export CSV to USB writes to `exports/`, which stands in for the stick.

The preview's core writes a real database, `bess.db`, in `bess-display-preview`
in the temp folder (or `--data DIR`). It is kept between runs, so 10-min records
(one every 10 minutes, and a partial one when the window closes) and daily
records (at 00:00 local, or at start-up for missed days) build up. The
**Export (CSV)** section of the demo panel writes what is stored to `exports/`
in the same folder, in the dashboard's CSV format (DD-62, DD-101; English `,` and `.` or Dutch `;` and `,`, preset to what this PC's Excel uses, so the values split into columns): pick a range
(the last hour comes from the 1 s ring buffer, up to 30 days from the 10-min
records, older from the daily records) or the newest fault snapshot, then
**Open file** opens it in the default app (Excel). **Copy database** writes a
copy of `bess.db` there too, as the laptop download will (S10.12). The core
also backs up into `backup/` in the same folder (DD-48). Delete the folder to start
over.

**Core service** (on the Pi; the UART is Linux only):

```sh
cargo run --release -p bess-core -- [--db PATH] [--serial DEVICE] [--backup-dir DIR] [--backup-usb DIR]
```

Defaults: database `/var/lib/bess/bess.db`, MCU UART `/dev/ttyAMA0`
(raw 115200 8N1, wiring in [`pi-pinout.md`](../docs/design/pi-pinout.md)),
backups `/var/lib/bess/backup`; with `--backup-usb DIR` they go to the USB
stick mounted there when one is (DD-48, DD-108). A backup runs daily at 00:05
local and 5 min after start when the last one is over 24 h old; the newest 7
are kept.
It stops cleanly on SIGTERM or Ctrl-C, and logs each change of the clock
state (NTP, RTC, not valid; DD-79) to stderr. The systemd units, the settings file
and the web dashboard are not written yet.

**UART probe** (bring-up on the Pi, [`pi-bringup.md`](../docs/testing/pi-bringup.md)):

```sh
cargo run --release -p bess-core --bin uart-probe -- [--serial DEVICE] [--no-hex] [--save FILE] [--seconds N]
cargo run -p bess-core --bin uart-probe -- --replay FILE   # any PC
```

It only listens on the MCU UART and shows every read as hex and text, each
valid frame decoded, what the parser rejected, sequence jumps, silences of
3 s and TELEMETRY intervals outside 1 s ± 10 %, then the totals on Ctrl-C.
Stop `bess-core` first.

## Running on the Pi with the MCU (Expo 3)

The Expo 3 build (DD-109) runs the app on the NUCLEO-G071RB with simulated AFE
data and one physical NTC. It was written on the `expo/` branches and is part
of `development` since 2026-12-15 (DD-112). Where it differs from the
production rules:

- CONFIG validation needs only NTC1 in `ntc_present_mask`, so the NUCLEO's
  CONFIG with mask 0x01 is accepted (production needs NTC1–3). NTC2–4 show
  N/A. Without NTC3 in the mask the air fan curve is left out, so the fan
  follows the battery curve (NTC1) alone; with NTC3 in the mask and no valid
  NTC3 value the duty is 100 % (DD-52), as in production.
- `bess-display` can run the core on the real MCU UART and mark the screen as
  a demo:

```sh
# on the Pi (Linux only): the screen on the NUCLEO's frames, full-screen,
# every page marked "DEMO, simulated values"
cargo run --release -p bess-display -- --kiosk --serial /dev/ttyAMA0 --demo --data ~/bess-expo
```

- Workaround while the MCU does not answer `CONFIG_REQUEST` yet:
  `--fallback-config` (with `--serial` only). After 5 s in `WAIT_CONFIG`
  without an accepted CONFIG, the Pi installs the UART draft V3 §10 example
  CONFIG itself, with `ntc_present_mask` 0x01 and the identity (boot counter,
  revision) of the MCU's TELEMETRY, and goes ONLINE on TELEMETRY alone. It is
  logged as `CONFIG_ACCEPTED` with the detail `FALLBACK: …` and not stored in
  `mcu_config`. A real CONFIG from the MCU still replaces it; an MCU restart
  drops it and the 5 s wait starts again.

```sh
cargo run --release -p bess-display -- --kiosk --serial /dev/ttyAMA0 --demo --fallback-config --data ~/bess-expo
```

- Two fans, driven by the core: `--fan-i2c DEVICE` (with `--serial` only,
  once per fan, fan 1 first) opens the EMC2101 on that I2C bus (fan 1:
  `/dev/i2c-1`, fan 2: `/dev/i2c-3` with `dtoverlay=i2c3`, DD-86; wiring in
  `docs/design/pi-pinout.md`). `fan_controller` writes the same duty to
  both on every run (≈ 5.8 kHz, 62 steps, DD-57), reads it back and
  initialises a chip again after a reset. A failed write to either is
  logged on stderr (with the fan number) and stops the HEARTBEAT (DD-51)
  until the writes work again. After every write each fan's speed is read
  from its EMC2101 tach (the 4-wire fan on the breakout's fan header,
  ALERT/TACH pin set as tach input; rpm = 5 400 000 / count, 2 pulses/rev),
  shown on Overview, Graphs (Fans) and Admin, and stored as `fan1_rpm` /
  `fan2_rpm`; a failed read is logged once and shows `--`. One `--fan-i2c`
  drives fan 1 only. The fans are not set to 100 % when the app stops
  (DD-59 is not in this build): the EMC2101s keep the last duty.
- Dead fan (`bess-core::deadfan`): a fan that should turn (duty at or above
  `fan_min_pct`) but reads 0 rpm, or whose EMC2101 does not answer, for
  `fan_fault_ms` (5 s) is stopped: both fans go to 100 % (reason "fan 2
  stopped", fan tile yellow) and E12 FAN_FAULT is active (source PI, detail
  "fan 2: 0 rpm") on the screen and in the event log. Unlike DD-85 the
  stopped fan is not switched off: it gets 100 % too, so it restarts when it
  is plugged back in, and once it turns for 5 s E12 clears and the curve
  drives the fans again. E-STOP, no CONFIG, OFFLINE and E05 / E17 still win;
  with the fans off nothing is checked.

```sh
cargo run --release -p bess-display -- --kiosk --serial /dev/ttyAMA0 --demo --fallback-config --fan-i2c /dev/i2c-1 --fan-i2c /dev/i2c-3 --data ~/bess-expo
```

- Admin → **Close application** (DD-113) closes the window after a
  confirmation; the core inside the app stops cleanly (`SHUTDOWN`, as on
  SIGTERM) and the app exits with status 0. The Pi stays on. An autostart
  that restarts the app whenever it ends (the desktop's `lwrespawn`) would
  bring it straight back, so the start script ends that loop on a clean exit
  and leaves a crash to be restarted:

```sh
#!/bin/sh
# ~/expo.sh, started by lwrespawn from ~/.config/autostart
~/bess/monitor/target/release/bess-display --kiosk --serial /dev/ttyAMA0 --demo --fallback-config --fan-i2c /dev/i2c-3 --data ~/bess-expo
[ $? -eq 0 ] && kill $PPID   # closed on purpose: stop lwrespawn
```

`--serial` turns the demo panel off (the demo MCU is not connected) and
cannot be combined with `--screenshots`. `--demo` also works with the demo MCU,
for example `--demo --screenshots DIR`. UART set-up on the Pi and the first
checks with `uart-probe` are in `docs/testing/pi-bringup.md`; the Expo 3
integration order is UART draft V3 §9: CONFIG exchange, 1 s TELEMETRY on the
screen, an injected E01 in a FAULT_UPDATE, and a link cut (OFFLINE after 3 s).

## Licence

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option. Dependencies are limited to
free, open-source, permissive licences (DD-19), checked by `cargo deny`.
