# D14 – Screen layout and data map

Status: **Agreed 2026-11-30** (Jelle): the pages, the navigation and the Admin page (DD-102 to DD-104, [decisions.md](decisions.md)), drafted and agreed the same day; "Close application" added on Admin 2026-12-16 (DD-113); D4, D6 and D11 updated for the moved PIN actions and D2 for the new event types; open points in section 7. Builds on D1 ([architecture.md](architecture.md): `bess-display` and the laptop dashboard read the same API, DD-14, DD-18), D3 ([data-lifecycle.md](data-lifecycle.md) §6: the tier per graph range, DD-49, DD-101), D5 ([lifecycle.md](lifecycle.md) §5, §6: display connection, shown state), D6 ([fault-handling.md](fault-handling.md): fault list, banner, colours, fault reset) and D11 ([soh.md](soh.md): SoH and its baseline reset). Screen: Raspberry Pi Touch Display 2, 5-inch, 720 × 1280 (DD-89), mounted turned 90° (Jelle, 2026-11-30), so the layout is **landscape, 1280 × 720**.

Requirements: S8.1–S8.13 (touchscreen values, Table B), S9.3–S9.12 (pages, graphs, logs, System info, PIN-protected actions), S10.11–S10.14 (CSV, database download, backups), S6.6 / DD-85 (Re-enable fan), S10.9 / DD-65 (SoH baseline reset).

This document says **what is on each page and where its data comes from**. A clickable mockup of all six pages with fake data and demo controls (state, link, faults, timers) is in [mockups/screen-layout.html](mockups/screen-layout.html): open it in a browser, no internet needed, demo PIN 0000 (the first PIN, DD-105). It is a design aid only. Since 2026-11-30 the bess-display preview (card C4) draws these pages with the core's real data (`monitor/bess-display/src/ui/`; `--screenshots DIR` saves each page as a PNG); what the core does not have yet says so on the page (section 4).

## 1. Principles

- **One page set for both screens.** The touchscreen and the laptop dashboard (S9) have the same pages, fed by the same API (DD-14): Overview, Cells, Graphs, Faults, System and Admin (DD-102). S9.3 asks for Overview, Cells, Graphs, Fault log and System info; Faults holds the fault log and the event log (S9.10), Admin is new.
- **Read-only, except Admin.** Nothing outside the Admin page changes anything. Admin opens with a small PIN login (DD-103).
- **No safety on the screen (S11.27).** No page can change a protection limit, a fan table or the fan duty: those come only from the MCU CONFIG (DD-24) and the fan rules (D4). Admin only has the actions the design already allows (fault reset as a request to the MCU, Re-enable fan, SoH baseline reset, Pi shutdown, closing the app, DD-113) and Pi-side housekeeping.
- **Landscape, phone-sized pixels.** The panel is turned 90°: 1280 × 720 on a 5-inch panel, about 110 × 62 mm, 295 pixels per inch (11.6 px per mm), like a phone on its side. Sizes below are in screen pixels: touch targets at least 76–104 px high (6.5–9 mm), body text about 26–30 px, small text at least 20 px, the big values 42–64 px. The height is the scarce side, so navigation goes in a rail on the left and most pages use two columns; a 6-column table fits in one-line rows.
- **Rotation.** The panel is natively portrait (DD-89), so the compositor turns its output (the cage / wlroots output transform 90°, DD-105) and the touch input must turn with it. This is check (d) of the D8 reminder (egui + cage on the Pi 4).
- **Touch, no hover.** Graph values are read by tapping (S9.7 "tapping or hovering"); on the laptop, hover works as well.
- **Every value shows its state.** Live values are coloured (S8.11, DD-81, DD-92), greyed while OFFLINE (S8.12), "--" when hidden (S2.4) and "N/A" when invalid (DD-41), on every page.

## 2. Frame shared by every page (DD-102)

```text
   0   120                                                                     1280
 0 ┌──────┬──────────────────────────────────────────────────────────────────────┐
   │  ◉   │ [CHARGING]              SoC 64 %                 14:32:07 last update │ status strip, 80 px
   │Overvw├──────────────────────────────────────────────────────────────────────┤
120├──────┤ ██ E08 ESTOP  Emergency stop pressed. All outputs off.            ██ │ banners, 56 px each,
   │ ▮▮▮▮ │ ░░ BMS communication lost  last update 14:31:58                   ░░ │ only while they apply
   │Cells ├──────────────────────────────────────────────────────────────────────┤
240├──────┤                                                                      │
   │  ╱╲  │                                                                      │
   │Graphs│                                                                      │
360├──────┤                           page content                               │
   │ ⚠ 2  │                  1160 × 640 px without banners                       │
   │Faults│                  scrolls vertically when it does not fit             │
480├──────┤                                                                      │
   │  ⓘ   │                                                                      │
   │System│                                                                      │
600├──────┤                                                                      │
   │  🔒  │                                                                      │
   │Admin │                                                                      │
720└──────┴──────────────────────────────────────────────────────────────────────┘
     navigation rail, 120 px wide, 6 tabs of 120 × 120 px
```

- **Status strip** on every page: the shown state as a coloured badge (S8.9: IDLE, CHARGING, DISCHARGING, FAULT, E-STOP, OFFLINE or unknown), SoC (S8.7) and the time of the last BMS update, hh:mm:ss (Table B). Tapping the strip goes to Overview.
- **Banners**, stacked in this order, only while they apply:
  1. red: a Critical fault, code, name and description (S8.10; stays while OFFLINE, DD-29); several Critical faults show the first and "+1 more";
  2. grey: "BMS communication lost" with the time of the last update (S8.12);
  3. grey: "Monitor service restarting…" when the display has lost the core (DD-32, DD-77), instead of banner 2;
  4. blue: "Waiting for BMS configuration" in WAIT_CONFIG (DD-69).
  Tapping a fault banner opens Faults.
- **Navigation rail** on the left: six tabs of 120 × 120 px with icon and label, always visible, the open page marked by a bar on its left edge. The Faults tab carries the number of active faults, red when one is Critical, yellow for Warnings only. The Admin tab shows a lock, open while the Admin session lasts.
- The display starts on Overview (S7.4) and returns to it after 5 minutes without a touch (open point 7.3); the Admin session ends then too.

## 3. Pages

### 3.1 Overview (S9.4, S8.1–S8.3, S8.5, S8.6, S8.13, Table B)

```text
┌───────────────┬──────────────┬──────────────┬──────────────┬──────────────┐
│    ╭─────╮    │ 13.28 V      │ +7.95 A      │ +105.6 W     │ 01:12        │ pack V, current, power
│   │ 64 % │    │ Pack voltage │ Current      │ Power        │ Time to full │ (S8.8 sign), time to
│    ╰─────╯    │              │              │              │ (hh:mm)      │ full / empty (S8.13)
│      SoC      ├──────────────┼──────────────┼──────────────┼──────────────┤
│               │ 31.2 °C      │ 29.8 °C      │ 27.5 °C      │ 22.4 °C      │ 4 temperatures,
│    ╭─────╮    │ Cell ▲ max   │ Terminal     │ Air out      │ Air in       │ max marked
│   │ 97 % │    ├──────────────┴──────────────┼──────────────┴──────────────┤
│    ╰─────╯    │ Today  in 4.21 Ah  out 2.05 │ Fans · battery curve        │ Table B today values;
│      SoH      │        in 55.3 Wh  out 26.9 │ 45 %   1260 / 1250 rpm      │ duty, rpm, reason
│               ├─────────────────────────────┴─────────────────────────────┤
│  gauges,      │ Active faults (2)                          [All faults ›] │ S8.5, S8.10: at most
│  262 px wide  │ ┃ E08 ESTOP  Critical                           14:30:12 │ 2 rows, the rest on
│               │ ┃ E13 CELL_IMBALANCE  Warning                   14:31:40 │ Faults
└───────────────┴───────────────────────────────────────────────────────────┘
```

- SoH shows "N/A – being measured" until a baseline exists (DD-65).
- The state badge in the strip also covers S8.6 (charging, discharging, idle); the current sign repeats it.
- "Today" is 00:00–24:00 local time (S8.7, DD-95); the totals are on System.
- NTC4 (air in) only when fitted; otherwise its tile is left out and the others widen.

### 3.2 Cells (S9.5, S8.4)

```text
┌────────────────────────────────────────┬──────────────────────────────┐
│ 3.40 ┤              ▲ max              │ CG1   3321 mV                │ table, min and max
│      │              ████               │ CG2   3318 mV  ▼ min         │ marked, 1 mV
│ 3.35 ┤              ████               │ CG3   3334 mV  ▲ max         │ (Table B)
│      │ ████  ▼ min  ████  ████         │ CG4   3325 mV                │
│ 3.30 ┤ ████  ████   ████  ████         │ ΔV    16 mV                  │
│      └─CG1───CG2────CG3───CG4──        ├──────────────────────────────┤
│ bar chart 690 × 560 px, y axis zoomed  │ note on the axis zoom        │
│ to the values ± 50 mV, yellow / red    │                              │
│ levels as dashed lines when in view    │                              │
└────────────────────────────────────────┴──────────────────────────────┘
```

Each bar and row carries its S8.11 colour. ΔV = max − min of the valid groups; with an invalid group it is computed from the others and marked.

### 3.3 Graphs (S9.6–S9.8)

```text
┌──────────────────────────────────────────────────────────────────────────┐
│ (Temps) (SoC · SoH) (Voltage) (Current · Power) (Cells) (Fans)           │ group chips, 64 px
├────────────────────────────────────────────────┬─────────────────────────┤
│ °C                                             │ [ 1 h ] [24 h ] [ 7 d ] │ range buttons,
│ 35 ┤      ╱╲            ╱╲            ╱╲       │ [30 d ] [ All ]         │ 84 px high
│    │     ╱  ╲          ╱  ╲     │    ╱  ╲      │ agg_10min · 1008 points │ tier read (DD-101)
│ 30 ┤    ╱    ╲        ╱    ╲    │   ╱    ╲     ├─────────────────────────┤
│    │ ░░╱░░░░░░╲░░░░░░╱░░░░░░╲░░●░░╱░░░░░░╲░░   │ Thu 26 Nov 23:30–23:40  │ tap: crosshair,
│ 25 ┤                            │              │ ■ Cell 23.0 °C (23.0 to │ time, values
│    │                            │              │   23.2)  …              │ (min / max for
│ 20 ┤                            │              ├─────────────────────────┤ aggregate points)
│    └──Tue────Wed────Thu────Fri──┼─Sat────Sun── │ ■ Cell     21.0 to 33.9 │ legend: tap a row
│ one plot, 790 × 528 px; min–max band + average │ ■ Terminal 20.4 to 35.2 │ to hide the line;
│ line for 10-min and daily data (S9.8)          │ …                       │ min / max of range
└────────────────────────────────────────────────┴─────────────────────────┘
```

Groups (each one plot, its lines in one unit):

| Group | Lines | Source (DD-101 points) |
|---|---|---|
| Temps | `t_cell_c`, `t_terminal_c`, `t_air_out_c`, `t_air_in_c` (if fitted) | ring / `agg_10min` / `agg_daily` |
| SoC · SoH | `soc_pct`; SoH results as dots | samples; `soh` table (one result per day at most) |
| Voltage | `pack_v` | samples |
| Current · Power | `current_a` and `power_w`, two y axes | samples |
| Cells | `cg1_v` … `cg4_v` | samples |
| Fans | `fan_duty_pct`; `fan1_rpm`, `fan2_rpm` on a second axis | samples |

Ranges (S9.7) and the tier they read (DD-49, DD-101: the start of the range decides):

| Range | Tier | Points |
|---|---|---|
| 1 h | ring buffer, 1 s | 3600 |
| 24 h | `agg_10min` | 144 |
| 7 d | `agg_10min` | 1008 |
| 30 d | `agg_10min` | 4320 |
| All (proposal, DD-104) | `agg_daily` | 1 per day |

- Tap a point: a crosshair with the exact time (local, DD-95) and the value of each line at that point; for 10-min and daily points also min and max (S9.7, S9.8). Tap again or elsewhere to clear.
- A gap in the data is a gap in the line (DD-10); the newest, still open 10-min interval is not drawn (DD-101 point 4).
- The 1 h graph moves along every 1 s; the others reload when a new 10-min row is written.
- Pinch-zoom and pan are not needed for S9; left for later.

### 3.4 Faults (S8.10, S9.9, S9.10)

Three tabs at the top of the page: **Active**, **Fault log**, **Event log**.

```text
┌──────────────────────────────────────────────────────────────────────────┐
│ [ Active (2) ] [ Fault log ] [ Event log ]                               │ 76 px
├──────────────────────────────────────────────────────────────────────────┤
│ Active: cards in two columns (S8.10: code, name, description,            │
│ severity, time)                                                          │
│ ┃ E08 ESTOP           Critical  │ ┃ E13 CELL_IMBALANCE       Warning      │
│ ┃ Emergency stop pressed. All   │ ┃ Voltage difference between cells     │
│ ┃ outputs off.  since 14:30:12  │ ┃ larger than allowed. since 14:31:40  │
├──────────────────────────────────────────────────────────────────────────┤
│ Fault log: (All)(Critical)(Protection)(Warning)  (Today)(7 d)(30 d)(All) │ filter chips (S9.9)
│ TIME ▼      CODE NAME                  SEVERITY  AT REPORT     CLEARED   │ tap a title to sort
│ 30 Nov 14:30 E08 ESTOP                 Critical  –             active    │ one-line rows, 76 px;
│ 30 Nov 11:02 E13 CELL_IMBALANCE        Warning   ΔV 58 mV      11:09     │ tap a row for its
│ 27 Nov 12:15 E04 OVERCURRENT_DISCHARGE Latched   −5.62 A       12:27     │ detail
└──────────────────────────────────────────────────────────────────────────┘
```

- **Active**: the live fault list in display order (Critical > Protection > Warning, then lowest code, DD-33), from the live state; "last known" in grey while OFFLINE (DD-29). Unknown codes E20–E32 last (DD-68).
- **Fault log**: the `event` rows of kind FAULT and WARNING (DD-20). Columns S9.9: time, code, name, severity, the value at report (DD-35, labelled so), cleared time. Filter by severity and by date (today, 7 days, 30 days, all); sort by time, code or severity by tapping the column title. Tap a row: the detail, with every value of the raising frame (DD-22) on the left and, when it has one, the ±60 s snapshot as a graph (DD-21) on the right, with "Export CSV" on the laptop.
- **Event log**: the SYSTEM events (S9.10: STARTUP, SHUTDOWN, LOG_GAP, STATE_CHANGE, FAULT_RESET, FW_CHANGE, CONFIG_ACCEPTED, FRAMES_LOST, …), newest first, with a type filter.

### 3.5 System (S9.11, S10.12)

A read-only list in sections, in two columns:

| Section | Items | Source |
|---|---|---|
| Versions | Firmware version (CONFIG), Pi app version, protocol version, CONFIG identity (boot counter, revision) | live state, `mcu_config` |
| Battery | Configuration 4S3P, `CAP_AH`, measured capacity (SoH × `CAP_AH`, D11), protection limits, fan tables and timeouts | installed CONFIG (DD-24) |
| Usage | Equivalent full cycles (0.1, Table B), Ah and Wh in and out since the start of logging | sum of `agg_daily` + today |
| Pi | Uptime, clock status (NTP / RTC / not valid, DD-79), IP address | core |
| Data | Database size and its soft limit, oldest data per tier, last backup (time, target, result, DD-48) | core, `event` |
| Link | Communication error count: frames lost, CRC and framing errors since start (S5.9, DD-66) | core counters |

On the laptop the Data section has **Download database** (S10.12): a consistent copy made with the SQLite online backup, the same way as the daily backup (DD-48). The touchscreen has no download; copying to a USB stick is on Admin.

### 3.6 Admin (DD-103; S9.12 and Jelle's additions 2026-11-30)

**Login.** Tapping the Admin tab shows a small PIN keypad: 4–6 digits (S9.12), dots for the digits, a counter "2 of 5 tries left" after a wrong PIN; after 5 wrong tries the keypad is locked for 5 minutes with a countdown (S9.12, `PIN_LOCK` event). A correct PIN opens the Admin page.

```text
┌──────────────────────────────────────────────────────────────────────────┐
│                                           ┌─────┐ ┌─────┐ ┌─────┐        │
│                                           │  1  │ │  2  │ │  3  │        │ keypad: keys of
│                                           ├─────┤ ├─────┤ ├─────┤        │ 140 × 108 px
│   Admin – enter PIN                       │  4  │ │  5  │ │  6  │        │
│   ● ● ● ○ ○ ○                             ├─────┤ ├─────┤ ├─────┤        │
│   Wrong PIN · 3 of 5 tries left           │  7  │ │  8  │ │  9  │        │
│                                           ├─────┤ ├─────┤ ├─────┤        │
│                                           │  ⌫  │ │  0  │ │  ✓  │        │
│                                           └─────┘ └─────┘ └─────┘        │
└──────────────────────────────────────────────────────────────────────────┘
                                    │ correct PIN
                                    ▼
┌──────────────────────────────────────────────────────────────────────────┐
│ Admin   locks in 1:57 without a touch                          [🔒 Lock] │
│ ACTIONS                              │ PIN                               │
│ [ Fault reset        ] E04 latched   │ [ Change PIN       ] 0 wrong tries│
│ [ Re-enable fan 2    ] only if off   │ DATA AND BACKUP                   │
│ [ Reset SoH baseline ] battery swap  │ [ Back up to USB   ] last 00:00 OK│
│ [ Shut down Pi       ] fans 100 %    │ [ Export CSV to USB]              │
│ [ Close application  ] Pi stays on   │ [ Service  link, CONFIG, fans … ›]│
└──────────────────────────────────────────────────────────────────────────┘
```

**Session.** The session ends on Lock, on leaving the Admin tab, or after 2 minutes without a touch (on the laptop: 10 minutes without a request). Every action inside still asks for confirmation in a dialog that says what will happen (S9.12 "confirmation dialog and a PIN": the PIN is the login). Every login, the lock (`PIN_LOCK`) and every action are logged as SYSTEM events, with the screen it came from (touchscreen or laptop address) in the detail. New system types for it (open point 8): `ADMIN_LOGIN`, `PIN_CHANGED`, `SOH_BASELINE_RESET`; the others exist (`FAULT_RESET`, `FAN_REENABLED`, `SHUTDOWN`). Wrong tries before the lock are counted, not logged one by one.

**Close application** (DD-113) closes the touchscreen app and leaves the Pi on, for example to reach the desktop during commissioning. In the current build the core runs inside the app (DD-94), so it stops cleanly with it (`SHUTDOWN` logged, as on SIGTERM); once the core is its own service (D1, D5) it keeps running and only the screen closes. The laptop dashboard does not have it: it would close nothing on the Pi. Until DD-59 is built the fans keep their last duty, and the dialog says so.

**Actions** (each only enabled when it can do something):

| Action | Enabled when | What it does | Ref. |
|---|---|---|---|
| Fault reset | a latched fault is active | `FAULT_RESET` to the MCU, result shown (accepted, refused, timeout); the bitmap shows the outcome | DD-38, D6 §5 |
| Re-enable fan N | fan N was switched off for E12 | clears the fan's off state, E12 can raise again | DD-85 |
| Reset SoH baseline | always (after a battery replacement) | starts a new baseline; dialog warns that SoH shows "being measured" until then | DD-65 |
| Shut down Pi | always | clean core stop, then Pi power-off; the dialog says the fans run at 100 % until the Pi starts again | DD-78 |

**PIN.** Change PIN: the current PIN, then the new one twice; stored hashed (S9.12, DD-24). Shows the number of wrong tries since the last login and the last lock.

**Data and backup.**
- Back up now to USB: the DD-48 backup on demand to the USB stick; the result and the stick's free space are shown.
- Export CSV to USB: range, resolution (tier) and format (English or Dutch Excel, DD-62) as in the preview's export panel, written to the stick.
- Database size against the soft limit; snapshot count.

**Service** (a sub-page, read-only):
- Link: state, outage count, frames received, CRC / framing / length errors, resyncs, frames lost (S5.9, DD-66).
- CONFIG: the installed CONFIG decoded, and its 190 raw bytes as hex (DD-43); the last rejected one with the broken rules.
- Fans: commanded duty, control reason, RPM and expected RPM per fan, E12 state and timer, fan off state (D4, DD-54).
- Clock: system time, NTP sync, RTC time, clock valid since (DD-79).
- Network: IP address per interface.
- Screen: brightness (backlight, stored on the Pi only).

## 4. Data map

Everything the pages show, where it comes from, and whether the core has it today. "Live" = the live state on the SSE stream (DD-18); the rest are API requests.

| Item | Pages | Unit, resolution, update (Table B) | Source | In the core today? |
|---|---|---|---|---|
| Shown state | strip | –, 1 s | live: `shown` | yes |
| SoC | strip, Overview, Graphs | %, 1 %, 1 s | live: `soc_pct`; history | yes |
| SoH | Overview, Graphs, System | %, 1 %, 1 day | `soh` table (D11) | **no**: D11 blocked |
| Pack voltage | Overview, Graphs | V, 0.01 V, 1 s | live: `pack_v`; history | yes |
| Current (+ charge) | Overview, Graphs | A, 0.01 A, 1 s | live: `current_a` (sign inverted once, DD-72) | yes |
| Power | Overview, Graphs | W, 0.1 W, 1 s | live: `power_w` | yes |
| Energy in / out, today | Overview | Wh, 0.1 Wh, 1 s | aggregator: today's closed 10-min rows + the open interval | preview: the rows + the ring buffer after them (`bess-display/src/data.rs`); still a new live field |
| Charge in / out, today | Overview | Ah, 0.01 Ah, 1 s | as above | as above |
| Energy and charge, total | System | Wh / Ah | sum of `agg_daily` + today | preview: summed on the display from `Store::points` |
| Each temperature + max | Overview, Graphs | °C, 0.1 °C, 1 s | live: `t_*`; max picked on the display | yes |
| Cell-group voltages, min / max / ΔV | Cells, Graphs | mV, 1 mV, 1 s | live: `cell_v`; min / max / ΔV on the display | yes |
| Fan duty, reason | Overview, Graphs, Service | %, 1 %, 1 s | live: `fan` | yes |
| Fan speed per fan | Overview, Graphs, Service | rpm, 30 rpm, 1 s | fan_controller tach read | **no**: fan output and tach not written (D10) |
| Active faults: code, name, description, severity | strip, Overview, Faults | ≤ 1 s | live: `faults` | yes |
| Active faults: time of occurrence | Overview, Faults | hh:mm:ss | open event's raise time | `Store::open_fault_times`; still to add to the live fault list |
| Critical banner | every page | ≤ 1 s | live: `critical_banner` | yes |
| Time of last BMS update | strip, comm-lost banner | hh:mm:ss, 1 s | receive time of the last valid frame | preview: the newest ring buffer sample; still to add to the live state |
| Time to empty / full | Overview | hh:mm | current, SoC, `CAP_AH`, SoH (S8.13); 100 % SoH until a baseline (DD-65) | yes: `bess_core::estimate` (on the display for now) |
| Equivalent full cycles | System | 0.1, 1 day | sum of `agg_daily.equiv_cycles` | stored; **no** query |
| Graph points | Graphs | per range | `history` (DD-101) | yes (not on the API yet) |
| Fault log, event log | Faults | – | `event` table, filter and sort | yes: `Store::events` (filter and sort on the screen) |
| Fault detail + snapshot | Faults | – | `event`, `snapshot_sample` | yes: `Store::events`, `Store::snapshot_rows` |
| Versions, CONFIG, limits | System, Service | – | live: `firmware`, `capacity_ah`; `mcu_config` | partly: firmware and capacity only |
| Uptime, clock status, IP | System, Service | – | core, `clock_manager`, `bess_core::net` | yes (DD-107): clock state, NTP client (chrony or timesyncd), RTC and valid since; addresses per interface |
| DB size, last backup | System, Admin | – | file size, `core_state`, `event` | yes (DD-108): last backup with its target, or the newer `BACKUP_FAILED`; "Back up to USB" on Admin needs `api_server` |
| Link counters | System, Service | – | parser counters, `frames_lost_total` | yes (DD-107): a `watch` each, in memory from core start |
| PIN state (tries, lock) | Admin | – | `setting` table | **no**: `api_server` |

## 5. What the API needs (input for `api_server`)

A first list, to be designed with `api_server` (D1); the names are placeholders.

| Request | For | Notes |
|---|---|---|
| `GET /live` (SSE) | every page | the live state each second and on every change, keep-alive ≤ 1 s (DD-77); add: last update time, today's Ah / Wh, fault raise times, time to empty / full |
| `GET /history?group&range` | Graphs | DD-101 points for the lines of one group |
| `GET /soh` | Graphs, Overview | SoH results (D11) |
| `GET /events?kind&severity&from&to&sort` | Faults | fault log and event log |
| `GET /events/{id}` | Faults | detail with frame values and snapshot samples |
| `GET /system` | System, Service | versions, CONFIG, usage totals, uptime, clock, DB, link counters |
| `GET /export.csv?…`, `GET /backup.db` | laptop System / Faults | streamed (DD-101 point 6, S10.12) |
| `POST /admin/login`, `POST /admin/logout` | Admin | returns a session token; wrong tries and lock (S9.12) |
| `POST /actions/fault-reset`, `/actions/fan-reenable`, `/actions/soh-baseline-reset`, `/actions/shutdown` | Admin | need a valid session token |
| `POST /admin/pin`, `/admin/backup-usb`, `/admin/export-usb`, `/admin/brightness` | Admin | need a valid session token |

## 6. Diagrams

D14a – pages and navigation:

```mermaid
flowchart TB
    START(["display start (S7.4)"]) --> OV
    subgraph TABS["Navigation rail (every page)"]
        OV["Overview\nSoC, SoH, V, I, P, today, temps, fans, faults"]
        CE["Cells\nbars + table, min / max / ΔV"]
        GR["Graphs\ngroup chips, range, tap for value"]
        FA["Faults\nActive · Fault log · Event log"]
        SY["System\nversions, battery, usage, Pi, data, link"]
        AD["Admin\nPIN login, then actions"]
    end
    OV -- "fault row / All faults" --> FA
    STRIP["status strip / banner tap"] --> OV
    STRIP -. "fault banner" .-> FA
    FA -- "row tap" --> DET["Fault detail\nframe values, ±60 s snapshot graph"]
    AD --> SV["Service\nlink, CONFIG, fans, clock, network, screen"]
    TABS -- "5 min without a touch" --> OV
```

D14b – Admin session (DD-103):

```mermaid
stateDiagram-v2
    [*] --> KEYPAD : Admin tab
    KEYPAD --> OPEN : correct PIN (ADMIN_LOGIN)
    KEYPAD --> KEYPAD : wrong PIN, tries left
    KEYPAD --> LOCKED_OUT : 5th wrong PIN (PIN_LOCK), or a lock still running
    LOCKED_OUT --> KEYPAD : 5 min passed
    OPEN --> CONFIRM : action tapped
    CONFIRM --> OPEN : Cancel
    CONFIRM --> OPEN : Confirm, action sent and logged
    OPEN --> [*] : Lock, leave Admin, 2 min idle
    note right of OPEN
        laptop: 10 min without a request
        tries and lock shared by screen and laptop
    end note
```

## 7. Open points

1. ~~**The first PIN**~~: decided 2026-11-30 (Jelle, DD-105): **0000**. S9.12 does not say how a PIN is set the first time; when the `setting` table has no PIN, `bess-core` stores the hash of 0000 at start-up, and it is changed on Admin with Change PIN. 0000 is the same on every unit, so change it at installation.
2. ~~**"All" range**~~ on Graphs (daily data since the start) is not in S9.7's list; kept for the SoH trend and the long-term view. Agreed with DD-104 (2026-11-30).
3. ~~**Timeouts**~~: back to Overview after 5 minutes without a touch, Admin session 2 minutes (screen) and 10 minutes (laptop). Agreed with DD-102 and DD-103 (2026-11-30); they become TOML settings.
4. ~~**Screen off / dimming**~~: dropped 2026-11-30 (Jelle, DD-105). The screen never dims or switches off by itself; the backlight stays at the brightness set on the Service page.
5. ~~**Rotation direction**~~: decided 2026-11-30 (Jelle, DD-105): output transform **90°** in cage. Check (d) of the D8 reminder checks that touch turns with the picture. The bess-display preview is landscape since 2026-11-30.
6. **Laptop layout**: the same pages and blocks, laid out wider (two columns) on a laptop; the touchscreen layout above is the reference. Deferred 2026-11-30 (Jelle, DD-105): designed at the end, after the touchscreen screens are built.
7. ~~**Icons and fonts**~~: decided 2026-11-30 (Jelle): every font and icon is free and open source, like the rest of the UI (DD-19). They are stored on the Pi, nothing loaded from the internet (S9.2), and their licence is on the DD-19 list (fonts: OFL-1.1 or Ubuntu-font-1.0 as added in DD-93, which covers egui's built-in fonts); a font or icon set with another licence needs a decision first.
8. **New event types** `ADMIN_LOGIN`, `PIN_CHANGED` and `SOH_BASELINE_RESET`: added to the D2 `system_type` list ([database.md](database.md)) 2026-11-30. Still to do in the code: the list has a CHECK in the schema (DD-96), so adding them is a schema migration (DD-73), written with `api_server`.
9. ~~**Moved actions**~~: done 2026-11-30. "Re-enable fan" (D4, [fan-control.md](fan-control.md) §5) and the SoH baseline reset (D11, [soh.md](soh.md) §4) moved from System info to Admin, System stays read-only. D6 ([fault-handling.md](fault-handling.md) §5) now logs in once and sends the Admin session token with the fault reset request; the wrong-PIN handling is at the login.

## 8. Decisions

- DD-102 Page set and frame: Overview, Cells, Graphs, Faults (Active, Fault log, Event log), System and Admin on the touchscreen and the laptop dashboard alike; status strip, banners and a navigation rail on the left on every page; landscape 1280 × 720, the panel turned 90°. Agreed 2026-11-30.
- DD-103 Admin page behind a small PIN login: one PIN (S9.12 rules), session until Lock, leaving the page or idle; every action still confirmed in a dialog; tries and lock shared by both screens; everything logged. Agreed 2026-11-30.
- DD-104 Graphs page: one plot per signal group, ranges 1 h, 24 h, 7 d, 30 d and All, tap for exact value and time, min–max band with the average line for aggregate data. Agreed 2026-11-30.
- DD-105 Screen details decided by Jelle: first PIN 0000, no dimming, rotation 90°, laptop layout last. Agreed 2026-11-30.
