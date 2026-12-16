# Software test plan

Draft, 2026-11-02; [section 5](#5-tests-in-the-repo) added 2026-11-25 with the tests written so far. Covers all 135 software requirements (S1–S11) from the Miro Software Backlog. Levels L0–L5 and Cloud are defined in [test-levels.md](test-levels.md).

| Section | Scope | Requirements | Test status |
|---|---|---|---|
| [1. Firmware](#1-firmware) | Only the BMS firmware on the MCU | 35 | Listed only; tests to be written with the firmware team |
| [2. Combined](#2-combined) | Firmware and the Pi or the whole repo | 21 | Tests below; Pi-side L0 and L1 tests written ([section 5](#5-tests-in-the-repo)) |
| [3. Non-firmware](#3-non-firmware) | Pi app, fans and cloud | 79 | Tests below; L1 tests written for fans, display logic and storage ([section 5](#5-tests-in-the-repo)) |

Fan requirements are all in section 3, including those that use a fault bit from the MCU.

Columns: **M** = MoSCoW, **V** = verification method on the card (I inspection, T test, D demonstration, A analysis). Limits come from the requirement cards; a limit marked TBC on the card is not final until confirmed (see [Open points](#4-open-points)). Tests of Pi behaviour use the MCU simulator (L3) unless they say otherwise.

## 1. Firmware

Tests to be written later.

| Area | Requirements |
|---|---|
| Process and code | S1.1, S1.4, S1.6, S1.7, S1.10 |
| Configuration | S2.1, S2.2, S2.3 |
| Protection logic | S3.1–S3.23 |
| AFE link | S5.7 |
| Debug tooling | S7.1, S7.2, S7.3 |

## 2. Combined

The tests marked "real MCU" need the firmware and a Pi connected over UART. Until then, only the Pi side can run, against the simulator.

The firmware is in the firmware team's own repository (DD-71). Where a requirement covers both code bases (S1.5, S1.9, S1.12, S1.14), this repository is checked on the Pi part only: the firmware part is the firmware team's, checked in their repository ([firmware-requests.md](../design/firmware-requests.md) §8).

### Repo and process

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S1.3 | Must | I | L0 | Check the repo layout | `/monitor` and `/docs` exist with the agreed content. `/firmware` and `/protocol` are dropped (Jelle, 2026-12-15, DD-71): the firmware team keeps the firmware in its own repository and will not move it into this one, and the UART specification stays their document. Passed 2026-12-15 |
| S1.5 | Should | T | L1 | Run the hardware-free logic of the Pi code on a PC | Link state machine, fan curve and limit checks build and pass with no hardware attached. Firmware part (state machine, SoC; Ceedling on a PC): firmware team's repository (DD-71). Passed 2026-12-16 |
| S1.8 | Should | D | L3, L5 | Read both versions on the dashboard, raise a fault, read the stored event | Both are MAJOR.MINOR.PATCH, shown correctly and stored with the fault (DD-36) |
| S1.9 | Should | T | L0 | CI runs the build, format and static checks of the Pi code | Rust: `cargo fmt`, `cargo clippy` (all + pedantic), `cargo doc` and `cargo deny` clean. Zero warnings. Firmware part (C: `-Wall -Wextra`, clang-format, cppcheck clean): firmware team's repository (DD-71). Passed 2026-12-16 |
| S1.11 | Should | I | L0 | Check the branch protection and a sample of merged pull requests | One repo; merges to main only through a pull request (branch protection, no bypass). The review by another team member is dropped (Jelle, 2026-12-15): Jelle is the only member of the repo and GitHub does not let anyone approve their own pull request. Passed 2026-12-15: main protected, updated from development in PR #37 |
| S1.12 | Should | T | L0, L1 | CI runs the `cargo test` suites on a push | Runs on every push; every error code has trigger and recovery tests on the Pi side; the fan curve has tests. Firmware part (Unity/Ceedling): firmware team's repository (DD-71) |
| S1.13 | Must | I | L0 | Review `/docs` against the list on the card | All eight documents are present and current |
| S1.14 | Should | I | L0 | Follow `monitor/README.md` on a clean machine; build the rustdoc output | The README works as written; public Rust items are documented. Firmware part (README, Doxygen on public C functions): firmware team's repository (DD-71) |

### Configuration and error codes

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S2.4 | Must | T | L3, real MCU | Start with no CONFIG, then a valid one, an invalid one, and one with a new `boot_counter` or `config_revision` | No live values until a valid CONFIG is accepted; the Pi uses the received values and keeps no copy; a changed identity sends it back to WAIT_CONFIG (DD-24, DD-27). Faults still show while waiting (DD-69) |
| S4.1 | Must | I | L0 | CI regenerates all error tables from the one source file and compares them | Firmware, Rust, dashboard and documentation tables are identical; a deliberate mismatch fails CI. Check on real MCU that a code means the same in UART, LED, dashboard and database |

### UART link

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S5.1 | Must | D | L2, real MCU | Send known cell-group voltages and compare with the Pi's values | All 4 groups arrive in every telemetry frame, with the right values |
| S5.2 | Must | D | L2, real MCU | Same for pack voltage | Arrives in every telemetry frame, with the right value |
| S5.3 | Must | D | L2, real MCU | Same for current, while charging and discharging | Wire value is negative when charging (E5.8); the Pi inverts it once (DD-72) |
| S5.4 | Must | D | L2, real MCU | Same for all temperatures, with and without NTC4 | All fitted sensors arrive; an absent sensor is shown as N/A (DD-41) |
| S5.5 | Must | D | Real MCU | Trigger and clear faults; timestamp the fault detection and the FAULT_UPDATE on the wire with a logic analyser | ≤ 100 ms for new and cleared faults, over at least 20 trials |
| S5.6 | Should | D | L2, real MCU | Step through all states | The state in the telemetry matches the MCU state; an unknown value is shown as unknown (DD-68) |
| S5.8 | Must | T | Real MCU | Check the UART settings and log frame times for 1 h | 115200 8N1; telemetry every 1 s ± 10 %; fault timing as S5.5 |
| S5.9 | Must | T | L1, L2 | Decode valid frames; corrupt the CRC, length, header and version; send truncated frames and random bytes | Valid frames decode; bad frames are discarded and counted in S9.11; the parser resyncs and never crashes |
| S5.10 | Must | I | L0 | Review the firmware team's UART specification (their repository, DD-71) against the card; check both sides use it | IDs, field order, types, units, little-endian and checksum are all defined in one document |
| S5.11 | Should | T | L2 | The firmware team's CI generates reference frames from the C encoder and sends them as a file with the encoded values (DD-71); the Pi's CI decodes every frame in that file | Every message type decodes to the expected values; a changed field fails CI |

### Firmware update

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S7.5 | Should | D | Real MCU | Flash a new firmware version through SWD with the Pi running | Update succeeds; a version change event appears in the event log |

## 3. Non-firmware

### Pi app basics

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S1.2 | Must | I | L0 | Check the source and `rust-toolchain.toml` | Pi app is Rust; toolchain version is pinned |
| S7.4 | Must | D | L5 | Cold-start the Pi 10 times with the Touch Display 2 and time power-on to app on screen (the display alone can take up to a minute, DD-89) | Full-screen without login, ≤ 60 s every time |

### Fans

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S6.1 | Must | I | L5 | Inspect the wiring and code path | The Pi sets the duty through the fan controller; the MCU does not |
| S6.2 | Must | T | L1, L5 | L1: temperatures at, between and outside the table points, with 2 to 8 points, and a changed CONFIG table. L5: measure the PWM duty with a scope at each point | Linear interpolation; the table comes from CONFIG; duty within ± 1 % |
| S6.3 | Must | T | L1 | Battery higher, air higher, equal; each input invalid | Duty is the higher of the NTC1 and NTC3 tables; an invalid input demands 100 % (DD-52) |
| S6.4 | Must | T | L1 | Ramp up and down across 27, 30 and 45 °C; hold inside the band; start the core inside the band | On at ≥ 30 °C with 30 % duty; stays at ≥ 30 % until ≤ 27 °C; 100 % at ≥ 45 °C; no oscillation in the band |
| S6.5 | Must | T | L1, L3 | Set and clear E05 at a low temperature; set E05 and E-stop together | 100 % while E05 is active, curve again after it clears; E-stop gives fans off. The MCU owns the > 55 °C and ≤ 50 °C for 5 s limits |
| S6.6 | Should | T | L1, L5 | L1: simulated RPM just above and below the limit, shorter and longer than 5 s. L5: stall each fan in turn, then both | E12 after 5 s below 70 % of expected speed, naming the fan; not raised on a short dip; shown and logged by the Pi only (DD-39, DD-58). Dead-fan behaviour per DD-76 and DD-85 |
| S6.7 | Should | T | L5 | Disconnect the PWM line; remove the controller's power; stop the Pi; heat the thermostat past its set point; press the E-stop during the fallback | Fans go to 100 % in each case with no Pi software involved in the PWM-loss and thermostat cases; the E-stop stops the fans (E7.7) |
| S6.8 | Should | T | L1, L3 | Set and clear E17 at a low battery temperature | 100 % while E17 is active, curve again after it clears. The MCU owns the > 45 °C and ≤ 40 °C for 5 s limits |

### Touchscreen display

Run on the real touchscreen (L5: Raspberry Pi Touch Display 2, 5-inch, 720 × 1280, DD-89) with values from the simulator. Automated checks at L3 run against the API (DD-14) that feeds the display.

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S8.1 | Should | D | L3, L5 | Send known pack voltages | Shown value matches the input |
| S8.2 | Should | D | L3, L5 | Send known currents | Shown value matches the input |
| S8.3 | Should | D | L3, L5 | Send known temperatures, including an invalid one | Shown value matches the input; invalid shows N/A (DD-41) |
| S8.4 | Could | D | L3, L5 | Send different values for each cell group | Each of the 4 groups shows its own value |
| S8.5 | Must | D | L3, L5 | Raise each code in Table A | Every code is displayed |
| S8.6 | Should | D | L3, L5 | Send charging, discharging and idle | The right indication is shown for each |
| S8.7 | Must | T | L3 | Check every Table B value against an input script; measure the update rate; cross midnight for "today" values | Unit, resolution and update rate match Table B; "today" resets at 00:00 local time |
| S8.8 | Must | D | L1, L3 | Send a known negative and positive wire current with a known voltage | Charging shows positive, discharging negative; power = pack voltage × current |
| S8.9 | Must | D | L1, L3, L5 | Step through all six states; send combinations of states | Priority is E-STOP > FAULT > OFFLINE > CHARGING / DISCHARGING > IDLE; a last-known ESTOP or FAULT stays shown while OFFLINE (DD-29) |
| S8.10 | Must | D | L3, L5 | Raise a warning, a protection fault and a critical fault; open every page; clear them | Code, name, description, severity and time are shown; a red banner on every page until a critical fault clears |
| S8.11 | Must | D | L1, L5 | Send values just either side of each yellow and red limit | Colour changes at the limits on the card and from CONFIG (DD-81) |
| S8.12 | Must | T | L3 | Stop the frames, then resume them; stop the core separately | Within 3 s "BMS communication lost" with all live values grey; recovers when frames return; a stopped core shows "Monitor service restarting…" instead (DD-32) |
| S8.13 | Could | D | L1, L3 | Known current, SoC, capacity and SoH; current either side of 0.2 A | Result matches the formula, shown as hh:mm; hidden when \|I\| < 0.2 A |

### Web dashboard

Run from a laptop on Ethernet (DD-03) against the Pi, with the simulator for repeatable values.

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S9.1 | Must | D | L3, L5 | Open the dashboard from the laptop | The Pi serves it |
| S9.2 | Must | T | L3 | Disconnect all networks except the laptop link; watch the browser's network log | Everything loads; no request leaves the Pi |
| S9.3 | Must | I | L3 | Open every page | Overview, Cells, Graphs, Fault log and System info exist |
| S9.4 | Must | D | L3 | Compare with known input | SoC, SoH, voltage, current, power, max temperature, state and faults are right; refresh 1 s |
| S9.5 | Should | D | L3 | Send cell groups with a known spread | Bar chart and table are right; min, max and ΔV are highlighted |
| S9.6 | Must | D | L3 | Replay a known profile | Graphs exist for fan speed, all temperatures, SoC, SoH, voltage, current and power, and match the input |
| S9.7 | Should | D | L3 | Select 1 h, 24 h, 7 days and 30 days; tap and hover on points | Each range shows the right period; the tooltip shows exact value and time |
| S9.8 | Could | D | L3 | Graph 10-minute and daily data with a known spread | Min–max band and average line match the stored data |
| S9.9 | Must | D | L3 | Raise and clear faults; use every filter and sort | All columns are right, labelled as value at report (DD-35); filters and sorting work |
| S9.10 | Should | D | L3 | Cause start-up, shutdown, state change, fault reset and firmware change | Each one appears in the event log |
| S9.11 | Should | D | L3 | Compare with CONFIG and known counters; send bad frames | Versions, battery configuration, uptime, cycle count, database size and error count are right |
| S9.12 | Should | D | L1, L3, real MCU | Reset and shutdown with right and wrong PINs; 5 wrong tries; wait out the lock; inspect the database; reset an active and a cleared fault on a real MCU | Read-only without a PIN; dialog and PIN required; lock for 5 min after 5 wrong tries; PIN stored hashed; reset results handled and logged (DD-38) |

### Data storage

Tests over days or years use a controllable clock in the Pi app.

| Req | M | V | Level | Test | Pass when |
|---|---|---|---|---|---|
| S10.1 | Must | T | L3, L5 | Check the journal mode; cut the Pi's power during writes, at least 20 times | WAL mode; `PRAGMA integrity_check` passes every time; at most the last record is lost |
| S10.2 | Should | I | L1, L3 | Run past 1 h and check the buffer; watch database writes | Holds the last 1 h of 1 s data; none of it goes to disk except snapshots (DD-04) |
| S10.3 | Must | T | L1, L3 | Replay a known profile across several intervals; include gaps and invalid fields | Min, avg, max, Ah and Wh match values calculated by hand; intervals align to :00, :10, … (DD-45); gaps and NULLs handled (DD-10, DD-41) |
| S10.4 | Must | T | L1, L3 | Advance the clock past midnight, including DST days and a Pi that was off at midnight | Daily record is right; 10-minute records over 30 days are deleted only for days with a daily record; missed days are caught up (DD-09, DD-47) |
| S10.5 | Must | T | L3 | Raise faults and events; time the write; try to age them out | Stored ≤ 1 s with timestamp, code, severity and values; never compacted or deleted automatically |
| S10.6 | Must | T | L3 | Raise a fault after 2 min of known data; raise a second inside the window; raise one just after start-up | ± 60 s of 1 s data is saved; an overlapping fault extends the snapshot (DD-07); warnings get no snapshot (DD-21) |
| S10.7 | Must | A | L3 | Analysis of the retention rules, checked by a run with an advanced clock | 10-minute data ≥ 30 days; daily, faults and events ≥ 2 years |
| S10.8 | Must | A | L3 | Size calculation, checked by filling a database with 4 years of simulated data | < 200 MB after 4 years; the soft limit removes oldest snapshots first and logs it (DD-23); storage ≥ 16 GB |
| S10.9 | Must | T | L1, L5 | Blocked: method not final (see Open points). Replay known charge or rest data | SoH matches a hand calculation; at most once per day; each value is stored and shown in the graph |
| S10.10 | Must | T | L1, L3 | Inspect stored values; display them in a summer and winter time zone setting; start without a valid clock | Stored as UTC ISO 8601 (DD-06), shown in local time; nothing is timestamped until the clock is valid (DD-11) |
| S10.11 | Must | D | L1, L3 | Export a chosen range and set of values, including a range across tiers | UTF-8, commas, header with units, ISO 8601 timestamps; content matches the database |
| S10.12 | Should | D | L3, L5 | Download from System info during logging; copy with `scp` over Ethernet | Both copies open and pass `PRAGMA integrity_check` |
| S10.13 | Could | D | Manual | Open an export in English-locale Excel (DD-62, D12 method) | One column per value; units in the header |
| S10.14 | Should | T | L3, L5 | Run 8 or more days with an advanced clock; with and without a USB stick; with the target full | One copy a day; newest 7 kept; failure logged as `BACKUP_FAILED`, logging continues (DD-48) |
| S10.15 | Could | T | L3 | Upload to a stub server; take it down; slow it down; search the source for credentials | Queued and retried without loss; local logging never blocked; no credentials in the source |
| S10.16 | Must | T | L5 | Compare with a reference clock with NTP; disconnect the network for 24 h; power-cycle offline | Error ≤ 2 s with NTP; drift ≤ 2 s/day without; the RTC keeps time |
| S10.17 | Should | T | L3, L5 | Clean restart, killed process and power cut | Logging resumes ≤ 60 s; the gap is logged as `clean`, `crash` or `power loss` (DD-30) |

### Cloud

All at the Cloud level, or by inspection. These tests start once TE IT approves external hosting (P1.7). The cloud design is not done yet, so these tests stay general until it is.

| Req | M | V | Test | Pass when |
|---|---|---|---|---|
| S11.1 | Could | D | Upload known data; view it as a TE user | All uploaded data types are viewable and match |
| S11.2 | Must* | T | Open every URL without login; log in with TE SSO and with an admin-made account | No page or data without login; both logins work |
| S11.3 | Should* | D | Try admin actions as a Viewer, directly through the API as well | Viewer is refused; Admin can manage users and recipients |
| S11.4 | Could | D | Compare with the uploaded values | All values and the last update time are right |
| S11.5 | Could | D | Select 24 h, 7 days, 30 days and 1 year | Same graphs as the dashboard; ranges are right |
| S11.6 | Could | D | Filter by date and severity; export CSV | Filters work; CSV matches the table |
| S11.7 | Should* | T | Time a 10-minute record and a fault from the Pi to the website | Records ≤ 2 min; faults ≤ 30 s |
| S11.8 | Must* | I | Inspect the traffic and key storage; try plain HTTP; revoke a key and try again | TLS only; device key in a protected file, not in the source; a revoked key is refused |
| S11.9 | Must* | T | Review the Pi's inbound paths; try to send commands from the website | No path exists for commands, settings or resets from the website to the BESS |
| S11.10 | – | I | None: stub, moved to P1.7 | Not applicable |
| S11.11 | Could | I | Upload from two device IDs | IDs are unique; both systems are shown separately |
| S11.12 | Could | T | Lighthouse on every page at Slow 4G; view at 360 px wide | Load < 3 s; usable at ≥ 360 px |
| S11.13 | Could | T | Raise and clear a fault; time both | Active error with all fields ≤ 60 s; in the fault log ≤ 60 s after clearing |
| S11.14 | Could | D | Force each condition | Green, yellow, red and grey at the right times |
| S11.15 | Could | T | Stop the heartbeat with an active and with no active error | Sent every 60 s; "Offline" and last-seen time after 5 min; never "no errors" while offline |
| S11.16 | Could | I | CI compares the website table with the single source (S4.1) | Codes and descriptions are identical |
| S11.17 | Could | D | Upload a known fault history, including faults older than 30 days | Count per code covers only the last 30 days |
| S11.18 | Could | T | Raise a critical fault and a warning, with recipients with and without warnings selected | Critical goes to all; warning only to those who chose it |
| S11.19 | Could | D | Add, edit and remove recipients as Admin; try 0 and 11 | Works without a software change; limited to 1–10 |
| S11.20 | Could | T | Time from error to email arrival | ≤ 5 min |
| S11.21 | Could | I | Review a received email | Subject format and all body fields are right; the link works |
| S11.22 | Could | T | Repeat one code within and after 30 min, using a second code as a check | No second email inside the window; the next email states the count |
| S11.23 | Could | T | Clear an error | A follow-up email is sent |
| S11.24 | Could | T | Stop the Pi for more than 15 min | The cloud sends an "offline" email; the Pi sends nothing |
| S11.25 | Could | I | Review the code and configuration | Emails come only from the cloud; no credentials in the source |
| S11.26 | Could | I | Compare the log with emails sent | Each has time, recipient and error code |
| S11.27 | Must | A | Safety analysis; check on the bench (L5) by stopping the website, internet and Pi during a fault | All protection stays on the BMS; no protection depends on these |

## 4. Open points

- **Firmware needed:** the "real MCU" tests in section 2 need the firmware team to work in this repo or supply a test build.
- **S6.6:** the card raises E12 at duty ≥ 30 %, DD-39 at duty > 0. Limits and time come from CONFIG. The dead-fan rule in DD-54 is still proposed.
- **S6.7:** depends on proposed DD-56, DD-59 and DD-86, and on the fan parts and bench tests (D10, D13).
- **S8.7:** expected values must be taken from Table B in the requirements PDF.
- **S9.3:** the card's page list leaves out the event log, but S9.10 requires one. DD-20 makes it a filter on the same table; to confirm with the requirements owner.
- **S10.9:** the card's rest-point method differs from the window method in proposed DD-63 to DD-65. The test can't be finalised until this is settled and firmware gives V_stop.
- **TBC limits:** S5.8, S6.7, S7.4, S8.11, S8.13, S9.12, S10.9, S10.16 and S10.17 contain values marked TBC on the card.
- **Verification method:** S5.5, S7.4, S8.9 and S9.12 have measurable limits or logic but are marked D; S10.2 and S11.8 are marked I. The tests above already measure them; ask the requirements owner to change the method.
- **Proposed numbers:** the trial counts (S5.5 20, S7.4 10, S10.1 20) and the 1 h log in S5.8 are proposals from this plan, not requirements.

## 5. Tests in the repo

Status 2026-12-16: the tests written so far, all in `monitor/` and run by CI ([monitor-ci.yml](../../.github/workflows/monitor-ci.yml)) on every push. Paths are relative to `monitor/`; a file under `src/` holds its tests in a `tests` module at the bottom.

For the first checks with the real MCU (S5.8, S5.9 at L4), `uart-probe` (`bess-core/src/probe.rs`, L1-tested there) listens on the UART and reports decoded frames, parser rejections, sequence jumps, silences and TELEMETRY intervals outside 1 s ± 10 %; the steps are in [pi-bringup.md](pi-bringup.md).

`bess-core/tests/runtime.rs` and the `bess-display` preview tests (`src/pipeline.rs`) run the whole core in `cargo test` against a simulated MCU (`protocol::sim`) over an in-process link. It counts as L1 here.

L3 is `monitor/mcu-sim` ([README](../../monitor/mcu-sim/README.md)). It runs the real `bess-core` binary on a virtual serial port (a pty) against a scripted MCU. Each scenario in `mcu-sim/scenarios/` gets its own core and database, and checks what the core sends back (HEARTBEAT, CONFIG_REQUEST, CONFIG_ACK) and what it stores. The `l3` CI job runs every scenario on each push. Its first scenarios, added 2026-12-15, are listed below; the first eight passed their first CI run on 2026-12-15 (merged in PR #34), and `09-start-up-fault` was added after them. In the table after them, the scenarios are named by file (in `mcu-sim/scenarios/`), and "L3 (part)" means they cover some of the requirement's L3 test, with the rest under "Still to do".

| Scenario | Requirements | What it checks |
|---|---|---|
| `01-config-handshake.l3` | S2.4, S9.10 | No CONFIG accepted before a valid one. An invalid new revision is rejected every time but logged once. Faults are logged while waiting. An MCU reset goes back to WAIT_CONFIG. |
| `02-faults.l3` | S10.5, S8.10, S9.9, S9.10 | A warning, a protection fault and a critical fault are each stored within 1 s with severity and state change. Snapshots for faults, not warnings. All three clear. |
| `03-table-a.l3` | S8.5, S1.12, S9.9 | E01–E19 stored with their Table A severity; an unknown bit (E24) as PROTECTION. |
| `04-link-loss.l3` | S8.12, S5.8, S9.10 | OFFLINE 3 s after the last frame. Back ONLINE without a new CONFIG. The gap across the outage not counted as lost frames. A loose connector logged once with a count. |
| `05-snapshot.l3` | S10.6, S10.2 | 60 s before and after a fault, extended by a second fault inside the window. |
| `06-restart.l3` | S10.17, S9.10, S10.1 | Clean stop and crash told apart in `LOG_GAP`. `integrity_check` passes after both. A fault cleared while the core was down is closed at start-up. |
| `07-power-loss.l3` | S10.17 | More than 2 min since the last sign of life is logged as `power loss`. |
| `08-bad-frames.l3` | S5.9, S5.8, S9.11 | Line noise and CRC errors keep the link up and count the lost frames. |
| `09-start-up-fault.l3` | S10.6, S10.2 | A fault just after start-up gets only the seconds since the link came up before it, and the full 60 s after. After a core restart the ring buffer starts empty: no rows from the run before. |

Not at L3 yet: what the screen and dashboard show (the test plan checks that through `api_server`, which does not exist yet), runs of days with an advanced clock (S10.4, S10.7, S10.14), and the power-cut test (S10.1, on the Pi).

| Req | Level done | Tests | What they cover | Still to do |
|---|---|---|---|---|
| S1.2 | L0 | `rust-toolchain.toml`, CI | Pinned toolchain; every Pi crate is Rust | – |
| S1.5 | L1 | Every `cargo test` suite | Link supervisor, fan curve and colour limits run on a PC with no hardware | – (firmware part: firmware team's repository, DD-71) |
| S1.9 | L0 | CI | `cargo fmt`, `cargo clippy` (all + pedantic as errors, `missing_docs`), `cargo doc -D warnings`, `cargo deny`, `--locked` | – (C checks: firmware team's repository, DD-71) |
| S1.12 | L0, L1 | CI; `bess-core/tests/detector.rs` (`every_error_code_has_a_trigger_and_a_recovery`); `bess-core/tests/fan.rs` | `cargo test` on every push; trigger and recovery for every Table A code; the fan curve | E12 at the S6.6 limit (< 70 % of the expected speed, DD-85; the interim rule raises it at 0 rpm, DD-112). Unity/Ceedling: firmware team's repository (DD-71) |
| S1.13 | L0 (7 of 8) | – (inspection) | In `/docs`: architecture block diagram and data flow (`design/architecture.md`, `design/data-lifecycle.md`), state diagram (`design/lifecycle.md`), error code table (`design/fault-handling.md` §1), database schema (`design/database.md`), configuration parameter table (`configuration.md`), user guide for the six pages (`user-guide.md`) | The UART protocol specification (S5.10): the firmware team's document, kept in their repository (DD-71) |
| S1.14 | L0 (Pi side) | CI (`missing_docs` in `monitor/Cargo.toml`, `cargo doc -D warnings`); `monitor/README.md` | Every public Rust item in every crate has a doc comment, and the build fails without one; rustdoc builds with no warnings or broken links; the README covers the crates, build, test, the CI checks and running the preview and the core | Follow the README on a clean machine (the bench Pi build). Firmware README and Doxygen: firmware team's repository (DD-71) |
| S2.4 | L1, L3 (Pi side) | `protocol/tests/config.rs`, `bess-core/tests/link.rs`, `bess-core/tests/runtime.rs`, `bess-core/tests/display.rs`; L3 `01-config-handshake` | Every rule of the CONFIG validation list agreed with firmware (DD-67) with its boundaries, including the four description-text rules (profile, offline action, RPM calibration flag) that reject since UART draft V3; no live values before a valid CONFIG; invalid, unsupported and other-identity CONFIGs refused; a restart or new revision goes back to WAIT_CONFIG; faults show while waiting. L3: the real core on a serial port sends CONFIG_REQUEST and a waiting HEARTBEAT until a valid CONFIG, acks it, rejects an invalid new revision every time but logs it once, and goes back to WAIT_CONFIG on an MCU reset | Real MCU |
| S5.9 | L1, L3 | `protocol/tests/parser.rs`, `frame.rs`, `messages.rs`, `crc.rs`; `bess-core/tests/runtime.rs`; L3 `08-bad-frames` | Valid frames decode; bad CRC, length, version, unknown ID and truncated frames are counted and skipped; random noise never panics and the parser resyncs; the running core publishes the counters and the frames lost while it runs (DD-107), shown on System and Service. L3: line noise and bad CRCs on the serial port keep the link ONLINE, `FRAMES_LOST` is logged and the CRC errors are counted | L2 with frames from the C code |
| S5.11 | – | `protocol/src/reference.rs`, used by every test suite | Reference frames typed in from UART draft V3 §10 (the TELEMETRY frame as corrected in V3), decoded and re-encoded | The file of frames generated from the C encoder, sent by the firmware team (DD-71, [firmware-requests.md](../design/firmware-requests.md) §8) |
| S6.2 | L1 | `bess-core/tests/fan.rs`, `bess-core/src/emc2101.rs`, `tests/runtime.rs` | Interpolation at, between and outside the points; 2 and 8 points; the table comes from CONFIG; the duty written to the EMC2101 in 62 steps rounded to the nearest (± 0.81 %, DD-57), initialisation, read-back, re-initialisation after a reset or a dead bus, a wrong chip refused; the NTC1-only curve (DD-112) | L5 (measure the PWM with a scope) |
| S6.3 | L1 | `bess-core/tests/fan.rs` | Higher curve wins; equal curves; an invalid input demands 100 % | – |
| S6.4 | L1 | `bess-core/tests/fan.rs` | On at 30 °C with 30 %; stays on until 27 °C; no oscillation in the band; core start inside the band | – |
| S6.5 | L1 | `bess-core/tests/fan.rs` | E05 forces 100 % and the curve returns when it clears; E-stop wins over every rule | L3 |
| S6.8 | L1 | `bess-core/tests/fan.rs` | E17 forces 100 % and the curve returns when it clears | L3 |
| S6.6 | L1 (interim rule) | `bess-core/src/deadfan.rs`, `src/emc2101.rs`, `tests/display.rs`, `tests/runtime.rs` | DD-112 rule: a fan at a duty ≥ `fan_min_pct` reading 0 rpm or not answering for 5 s is stopped, both fans 100 % and E12 (source PI) naming the fan; a short dip or spin-up is no stop; nothing checked below `fan_min_pct` or without a controller; both fans named; E05/E17 and E-stop still win; E12 clears after 5 s of turning; end to end: on the screen and in the event log, fans off by the curve are no stop; tach count to rpm | The S6.6 limit (< 70 % of the expected speed) and switching the dead fan off (DD-85); L5 stall each fan |
| S8.8 | L1 | `bess-core/tests/display.rs` | Wire current inverted once; power needs both voltage and current | L3 (needs `bess-api`) |
| S8.9 | L1 | `bess-core/tests/display.rs` | Shown-state priority table; E-STOP kept while OFFLINE | L3, L5 |
| S8.10 | L1 (logic), L3 (data) | `bess-core/tests/display.rs`; L3 `02-faults`, `03-table-a` | Table A names; sorted by severity then code; red banner only for critical faults. L3: a warning, a protection and a critical fault (and every Table A code) are stored with their severity and cleared | L3 of the screen (needs `bess-api`), L5 (screen) |
| S8.11 | L1 | `bess-core/tests/display.rs` | Yellow and red at the card limits and from CONFIG; invalid values never coloured | L5 |
| S8.13 | L1 | `bess-core/src/estimate.rs` | Time to full and to empty match the soh.md §4 formula; hidden below 0.2 A and shown from 0.2 A either way; nothing without SoC, current or capacity; hh:mm, capped at 99:59 | L3 (needs `bess-api`); SoH from D11 instead of 100 % |
| S8.12 | L1 (logic), L3 (link) | `bess-core/tests/link.rs`, `bess-core/tests/display.rs`; L3 `04-link-loss` | OFFLINE 3 s after the last valid frame; values greyed; recovery. L3: the real core goes OFFLINE when the frames stop and back ONLINE without a new CONFIG when they return; a flapping link is logged once with a count | L3 of the screen (grey values, "Monitor service restarting…"; needs `bess-api`) |
| S10.1 | L1, L3 (part) | `bess-core/src/db/mod.rs`; L3 `06-restart` | New file gets WAL and `synchronous=FULL`. L3: `integrity_check` passes after a clean stop and after the core is killed | Power-cut test (L5, on the Pi) |
| S10.2 | L1, L3 (part) | `bess-core/src/ring.rs`; L3 `05-snapshot`, `09-start-up-fault` | Holds the last hour of 1 s samples; drops older ones after a gap. L3: a fault's snapshot holds the 60 s before it, taken from the buffer; after a core restart the buffer starts empty (RAM only) | L3 (watch the writes: nothing but snapshots goes to disk) |
| S10.3 | L1 | `bess-core/src/aggregate.rs`, `src/db/aggregates.rs`, `tests/runtime.rs` | 10-min alignment, min/avg/max, Ah and Wh, gaps and invalid values, restart merge | L3 replay |
| S10.4 | L1 | `bess-core/src/db/aggregates.rs`, `src/db/maintenance.rs`, `src/wallclock.rs`, `tests/runtime.rs` | Daily record, DST days, catch-up of missed days, compaction only for days with a daily record | L3 |
| S9.9, S9.10 | L1, L3 (data) | `bess-core/src/db/events.rs`; L3 every scenario | The fault log (FAULT and WARNING) and the event log (SYSTEM) read back newest first, with the values at report, cleared time, `from` and a row limit; the raise time of each open fault. L3: faults with severity and clear time; start-up, shutdown, state changes, CONFIG changes and MCU restarts in the event log of the real core | Filters and sorting are on the screen (`bess-display/src/ui/faults.rs`), checked by eye; L3 through `api_server` |
| S10.5 | L1, L3 (part) | `bess-core/src/db/events.rs`, `tests/detector.rs`, `tests/runtime.rs`; L3 `02-faults`, `03-table-a` | Faults and events stored with their values; the size guard never deletes events. L3: each fault is stored within 1 s with its code and severity | L3 run with an advanced clock (never aged out) |
| S10.6 | L1, L3 | `bess-core/tests/detector.rs`, `src/db/snapshots.rs`; L3 `05-snapshot`, `02-faults`, `09-start-up-fault` | ±60 s snapshot; overlap extends it; short before-part just after start-up. L3: 60 s before and after a fault from the real core, a second fault inside the window extends it, a warning gets none; a fault 8 s after start-up gets only those seconds before it and the full 60 s after, also after a core restart | – |
| S10.7 | L1 (part) | `bess-core/src/db/aggregates.rs` | 10-min rows kept at least 30 days | L3 run with an advanced clock |
| S10.8 | L1 (part) | `bess-core/src/db/maintenance.rs` | Size guard removes the oldest snapshots first | L3 fill with 4 years of data |
| S10.11 | L1 | `bess-core/src/history.rs`, `src/csv.rs`, `src/db/history.rs`; `bess-display/src/export.rs`, `src/pipeline.rs` | Tier per range (DD-49, DD-101), also a range across the 30-day boundary; chosen signals only; header with units; ISO 8601 and local times; CRLF, no BOM, no `sep=`; the 10-min CSV read back matches the database; NULL as an empty cell; fault snapshot export; streaming from a read-only connection beside the writer; the preview's export button over the real core's database file and ring buffer, and its clean stop writing the partial 10-min row | API endpoint (`api_server`), then L3 |
| S10.13 | Manual | `bess-core/src/csv.rs`, `bess-display/src/export.rs` | Both DD-62 formats (English `,` and `.`, Dutch `;` and `,`), the D12 variants that open correctly, tested by D12 with hand-made files; the preview picks the format from the Windows decimal sign | Manual check passed 2026-11-25 in Dutch-locale Excel (Jelle: preview export, Open file, one column per value). English-locale Excel check passed 2026-12-15 (Jelle: export opens with one column per value, units in the header). S10.13 done |
| S10.12 | L1 (copy) | `bess-core/src/db/backup.rs`, `src/backup.rs`; `bess-display/src/export.rs` | The online copy holds every committed row (also rows still in the WAL), passes `integrity_check`, does not block the writer and is one self-contained file; written through `.part` and renamed, nothing left on failure; the preview's "Copy database" | `GET /backup.db` with `api_server`; L3 download during logging; L5 `scp` of the backup folder |
| S10.14 | L1 | `bess-core/src/backup.rs`, `src/tasks/maintenance.rs`, `src/db/backup.rs`, `tests/runtime.rs` | USB stick when ready, else the SD card; 8 daily backups keep the newest 7, other files untouched; stale `.part` removed; a target that cannot be written gives `BACKUP_FAILED` with target and reason; schedule 00:05 local (DST days too) and the catch-up 5 min after start; `last_backup_ts` and `last_backup_target`; the running core makes the first backup and records it (DD-108) | L3 run of 8+ days with an advanced clock, with a full target; L5 with a real USB stick (mount check) |
| S10.10 | L1 | `bess-core/src/wallclock.rs`, `src/clock.rs`, `src/tasks/clock.rs`, `tests/runtime.rs` | UTC ISO text format, local time, nothing timestamped without a valid clock; the clock state from `chronyc -c tracking` and the RTC (NTP within 24 h, else RTC from the build year on, else not valid; valid since), published by `clock_manager` (DD-79, DD-107) | The gate on the timestamps (an interim rule stands in, DD-99) and the queue for events from before the clock is valid (DD-31); on the Pi: chrony and the RTC read for real (L4); then L3 (shown in local time) |
| S9.11 | L1, L3 (counters) | `bess-core/src/net.rs`, `src/clock.rs`, `tests/runtime.rs`; L3 `08-bad-frames` | System info data: the IP addresses kept (up, no loopback, no IPv6 link-local; IPv4 first) and the System and Service lines; clock status; link counters (DD-107). L3: bad frames on the serial port show up in the lost-frame and CRC-error counts | Versions, usage and DB size come from the core and the database already; the page itself is checked by eye (`bess-display --screenshots`); L3 through `api_server` |
| S10.17 | L1, L3 | `bess-core/tests/runtime.rs`; L3 `06-restart`, `07-power-loss` | `clean`, `crash` and `power loss` told apart at start-up. L3: the real core after a stop, a kill and a kill followed by 2 min down logs each `LOG_GAP` once, and a fault cleared while it was down is closed at start-up | L5 (a real power cut; resume within 60 s) |

No code yet, so no tests: S9 (the laptop dashboard; the data for the S9.6–S9.8 graphs is read by `history` and `db/history.rs`, tested under S10.11), S10.9 (SoH), S10.15, S10.16 (upload, clock). The touchscreen pages of D14 (S8.1 to S8.7 and the S9 pages on the touchscreen) are drawn by `bess-display/src/ui/` with the preview's data; their L1 tests cover the helpers (today's Ah / Wh, axis ticks, local midnight, the screenshot PNG writer); the screens themselves are checked by eye with `--screenshots` until L5 on the Pi.
