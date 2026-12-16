# mcu-sim: the L3 test harness

L3 in [`docs/testing/test-levels.md`](../../docs/testing/test-levels.md) is "the real Pi app, with a simulator on a virtual serial port replaying scripted scenarios". This folder is that simulator:

- **The real app.** The `bess-core` binary, unchanged, is started the way systemd will start it, with `--serial` pointing at the virtual port.
- **A virtual serial port.** This is a pseudo-terminal pair:
  - The core opens the `/dev/pts/N` end with the same termios set-up it uses for `/dev/ttyAMA0` on the Pi.
  - The simulated MCU reads and writes the other end.
- **The simulated MCU.** It is `protocol::sim::SimMcu`, the MCU end of the UART protocol with numbered frames, CONFIG on request and the heartbeat it heard, plus the battery values a scenario sets. It is not a model of the BMS firmware: a scenario says what the MCU reports.
- **Scenarios.** Plain text files in [`scenarios/`](scenarios/). They drive the MCU, start, stop and kill the core, and check three things:
  - what the core sends back: HEARTBEAT, CONFIG_REQUEST and CONFIG_ACK;
  - what the core stores, read through `bess-core`'s own read-only queries, the ones the screen and API use;
  - what the core writes to its log.

Each scenario gets a fresh core, database and port. Its files stay in `target/l3/<scenario>/` (`bess.db`, `backup/`, `core.log`), so a failure can be looked at afterwards.

L3 needs Linux, for the pty and the core's serial port. It runs in CI on every push (the `l3` job in `.github/workflows/monitor-ci.yml`), in WSL, or on the Pi. On Windows, `mcu-sim check` still parses the scenarios, and `cargo test -p mcu-sim` runs the harness's own unit tests (L1).

## Running it

From `monitor/`:

```sh
./mcu-sim/run-l3.sh                                  # build, then every scenario in parallel
./mcu-sim/run-l3.sh mcu-sim/scenarios/04-link-loss.l3   # one scenario
cargo run -p mcu-sim -- check mcu-sim/scenarios/*.l3    # parse only, any PC
```

Each step is printed as it runs, prefixed with the scenario name, followed by a PASS or FAIL summary. A failure names the line, says what was expected and what was there, and shows the last lines of `core.log`. The exit status is 0 only when every scenario passes.

The `mcu-sim run` options behind the script:

- `--core PATH`: the core binary. The default is the `bess-core` next to `mcu-sim` (`target/debug/`).
- `--out DIR`: where the result folders go. The default is `target/l3`.
- `--parallel`: run all the scenarios at the same time.
- `--min-within D`: raise every check deadline shorter than `D` to `D` for this run, for example `--min-within 3s`. The scenarios themselves keep their deadlines, so CI still checks that a fault is stored within 1 s (S10.5); the run prints how many it raised.

### On the Pi

The SD card is much slower than a PC's disk. The bench Pi's 16 GB card from 2017 takes 16 ms for a typical SQLite commit and up to 1.2 s for the slowest. Two things follow:

- Run the scenarios one after another, not with `--parallel`. Nine cores creating their databases on the card at once miss even the 5 s start-up checks.
- Give `--min-within 3s`. Otherwise the 1 s deadlines in `02-faults`, `05-snapshot` and `06-restart` fail on a slow commit, although every event is stored with the right time and values. Even with 3 s that card now and then holds a commit back for longer, while a core starts or writes a snapshot: on 2026-12-16 `02-faults` failed 2 times in 22 runs, each time with the event stored but late. A newer card (A1 or A2) should not need the option at all.

`run-l3.sh` builds debug binaries and runs in parallel, so on the Pi call `mcu-sim` directly with the release build (about eight minutes):

```sh
cd ~/bess/monitor
cargo build --release --locked -p bess-core -p mcu-sim
./target/release/mcu-sim run --min-within 3s mcu-sim/scenarios/*.l3
```

Each core writes its database in its result folder, so this tests the SD card itself (`target/l3`). To see whether a failure comes from the card, run again with `--out /tmp/l3`: the databases are then in RAM, where the scenarios also pass in parallel with their 1 s deadlines.

The full run takes about three minutes in parallel. Most of that is the snapshot, start-up fault and power-loss scenarios, which have to wait out real minutes.

### In WSL on a Windows PC

WSL needs a C compiler (SQLite is compiled in) and rustup, installed once:

```sh
sudo apt install build-essential
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # rust-toolchain.toml picks the version
```

Then run from the repository, with the build kept on the Linux disk, because building on `/mnt/c` is slow:

```sh
cd /mnt/c/Users/<you>/Documents/GitHub/Te-connectivity-Pi/monitor
CARGO_TARGET_DIR=~/bess-target cargo build --locked -p bess-core -p mcu-sim
~/bess-target/debug/mcu-sim run --parallel --out ~/bess-target/l3 mcu-sim/scenarios/*.l3
```

### By hand: the screen against the simulated MCU

`serve` opens a port and runs a steady MCU on it (boots, then idle at 50 %, TELEMETRY every second) until Ctrl-C. It prints the device to give the app:

```sh
cargo run -p mcu-sim -- serve
# mcu-sim: MCU end ready; start the Pi app on it, for example
#   bess-display --serial /dev/pts/3 --demo
```

`serve --script FILE` plays a scenario first and then keeps reporting its last values. Such a scenario may not start the core or read its database, because in `serve` you start the app yourself. This is how a fault or a state can be put on the real screen at L5 without the MCU.

## The scenario language

There is one step per line, and `#` starts a comment. The file starts with `scenario <title>`, optionally followed by `covers <requirement ids>`. Steps run in order and in real time. Between steps the MCU keeps going: TELEMETRY when it is due, and the CONFIG answer to every CONFIG_REQUEST.

### Actions

| Step | What it does |
|---|---|
| `core start` | Starts `bess-core` on the port. Its database stays for the whole scenario, across restarts. |
| `core stop` | SIGTERM, as systemd sends it. Fails unless the core exits with status 0 within 15 s. |
| `core kill` | SIGKILL: a crash. |
| `mcu boot` | The CONFIG the MCU sends once after a reset (§8). |
| `mcu restart` | Next `boot_counter`, then as `mcu boot`. |
| `mcu revision` | Next `config_revision`. TELEMETRY carries the new identity from now on. |
| `mcu config invalid` / `valid` | Makes the CONFIG break a content rule (five series groups), or puts it back. |
| `telemetry on` / `off` | TELEMETRY every second (it starts off). |
| `link cut` / `restore` | A cut link loses every frame both ways. The MCU still numbers its frames, as on a real cable fault. |
| `send garbage <n>` | `n` bytes of line noise. |
| `send bad-crc` | One TELEMETRY with a broken CRC. |
| `set state idle\|charging\|discharging\|fault\|estop` | The MCU state byte. |
| `set current <A>` | Pack current; positive means charging (sent with the wire sign, E5.8). |
| `set cells <mV> <mV> <mV> <mV>` | The four cell groups. The pack voltage is their sum. |
| `set ntc <1-4> <°C>\|invalid` | One temperature, or its validity bit cleared. NTC4 starts invalid (not fitted). |
| `set soc <%>` | State of charge. |
| `fault on\|off E<nn>` | A reported fault bit, E01–E32. A change goes out at once as `FAULT_UPDATE`. |
| `wait <d>` | Keeps the MCU going for `d`: `500ms`, `5s` or `2m`. |

At the start the MCU reports idle, 0 A, 3300 mV per group, NTC1–3 at 25, 26 and 24 °C, SoC 50 %, and no faults. It uses the UART draft's reference CONFIG.

### Checks

Every check except `no event`, `silent` and `integrity` waits for its condition. It waits up to 3 s, or up to the time a trailing `within <d>` gives. It passes as soon as the condition holds.

| Check | Passes when |
|---|---|
| `expect heartbeat accepted` / `waiting` | The newest HEARTBEAT since the last action carries the MCU's identity, or identity zero (no CONFIG installed). |
| `expect heard config-request` | A CONFIG_REQUEST came from the Pi since the last action. |
| `expect heard config-ack accepted` / `rejected` | A CONFIG_ACK with that verdict came since the last action. |
| `expect heard heartbeat` | Any HEARTBEAT came since the last action. |
| `expect silent <d>` | Nothing at all came from the Pi for `d`. |
| `expect event <name> [options]` | At least one stored event matches, or exactly `count n`. |
| `expect no event <name> [options]` | No stored event matches (checked once). |
| `expect snapshot E<nn> before <d> after <d>` | The newest snapshot of that fault has 1 s rows from `before` ahead of the raise to `after` past it. |
| `expect snapshot E<nn> before at most <d> after <d>` | The same, but its first row is at most `before` ahead of the raise: all that a ring buffer filled since start-up holds. |
| `expect integrity` | `PRAGMA integrity_check` passes on the core's database. |
| `expect log "<text>"` | The core's stderr contains the text. |

"Since the last action" means since the last line that is not a `wait` or an `expect`. So `mcu boot`, `wait 2s`, `expect heard config-ack accepted` counts an answer that came during the wait.

An event `<name>` is a fault code (`E05`) or a stored system type (`STARTUP`, `SHUTDOWN`, `LOG_GAP`, `STATE_CHANGE`, `MCU_RESTART`, `CONFIG_CHANGE`, `CONFIG_ACCEPTED`, `CONFIG_REJECTED`, `FW_CHANGE`, `FRAMES_LOST`, …). Options, in any order:

- `open` or `cleared`
- `severity CRITICAL|PROTECTION|LATCHED|WARNING|INFO`
- `detail "<text>"`: the detail contains the text
- `snapshot`: the event has a fault snapshot
- `count <n>`

### Example

```text
scenario Link loss: OFFLINE 3 s after the last frame
covers S8.12

core start
mcu boot
telemetry on
expect heartbeat accepted within 5s
link cut
expect event STATE_CHANGE detail "ONLINE -> OFFLINE" within 5s
link restore
expect event STATE_CHANGE detail "OFFLINE -> ONLINE"
```

If a core still runs at the end, it is stopped with SIGTERM. A scenario also fails if the core does not then exit cleanly.

## The scenarios

| File | Covers | What it checks |
|---|---|---|
| `01-config-handshake.l3` | S2.4, S9.10 | No CONFIG accepted before the MCU sends a valid one. A new revision with invalid content is rejected every time but logged once. Faults are logged while waiting. A fixed CONFIG is accepted. An MCU reset goes back to WAIT_CONFIG. |
| `02-faults.l3` | S10.5, S8.10, S9.9, S9.10 | A warning, a protection fault and a critical fault are stored within 1 s with severity and state change. Faults get snapshots, warnings do not. All three clear. A second raise is a new event. |
| `03-table-a.l3` | S8.5, S1.12, S9.9 | E01–E19, each with its Table A severity, and an unknown bit (E24) as PROTECTION. |
| `04-link-loss.l3` | S8.12, S5.8, S9.10 | OFFLINE 3 s after the last frame. Back ONLINE without a new CONFIG. The sequence gap across the outage is not counted as lost frames. A loose connector is logged once with a count. |
| `05-snapshot.l3` | S10.6, S10.2 | 60 s before (from the ring buffer) and 60 s after a fault, extended by a second fault inside the window. No snapshot for a warning. |
| `06-restart.l3` | S10.17, S9.10, S10.1 | A clean stop writes SHUTDOWN and the next start logs a `clean` gap. A kill logs a `crash` gap without SHUTDOWN. The database passes `integrity_check` after both. A fault that cleared while the core was down is closed at start-up. |
| `07-power-loss.l3` | S10.17 | More than 2 min since the last sign of life is logged as `power loss`. |
| `08-bad-frames.l3` | S5.9, S5.8, S9.11 | Line noise and CRC errors keep the link up, count the lost frames, and show in the parser counters. |
| `09-start-up-fault.l3` | S10.6, S10.2 | A fault 8 s after the link comes up gets a snapshot with only those seconds before it and the full 60 s after. After a core restart the ring buffer starts empty again: a fault soon after has no rows from the run before. |

## What L3 does not check yet

- **What the screen and the dashboard show.** Per the test plan, the L3 checks of the S8 and S9 values run against the API (DD-14) that feeds them. `api_server` does not exist yet, so these scenarios check the data behind those pages; the pages themselves are checked by eye (`bess-display --screenshots`, and `serve` with the real screen).
- **Runs of days.** Midnight, the daily backup and the 30-day compaction (S10.4, S10.7, S10.14) would need an advanced clock. The core reads the system clock, so that waits for a clock hook or a tool such as `faketime`. These rules have L1 tests on tokio's paused clock (`bess-core/tests/runtime.rs`).
- **Power cuts during writes** (S10.1, 20 cuts) and the fan output (EMC2101 over I2C) need the Pi itself (L4/L5).
