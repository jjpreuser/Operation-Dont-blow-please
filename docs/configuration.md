# Configuration parameters

Status: **written 2026-12-15** for S1.13. It describes `development` as it is now (the Expo 3 build, DD-112); keep it in step with `monitor/protocol/src/config.rs`, the command-line options and the settings file once it exists.

The monitor has three kinds of settings (DD-24):

| Kind | Where it lives | Who changes it |
|---|---|---|
| Battery configuration, protection limits, fan tables, timeouts | The **CONFIG** message from the MCU (section 1). The Pi keeps no copy of its own; the installed CONFIG is stored in the `mcu_config` table only as a record (DD-43). | The firmware team, in the MCU firmware. |
| Pi-only settings: serial port, paths, display levels, timeouts of the screen | Today **command-line options** and **built-in values** (section 2). Later a TOML file in `/etc/bess/` (section 3, not written yet). | Whoever installs the Pi. |
| Runtime state: PIN hash, wrong tries, lock | The `setting` table of the database (DD-24, DD-103), once `api_server` exists. Until then the preview keeps the PIN in memory. | The Admin page. |

No setting on the Pi can change a protection limit, a fan table or a fan duty (S11.27): those come only from CONFIG and the fan rules (D4).

## 1. CONFIG (UART draft V3 §6–7, schema 1)

The MCU sends CONFIG (message 0x20, 190 bytes, little-endian) after it starts and whenever the Pi sends `CONFIG_REQUEST`. The Pi checks it in the order of §8 and answers with `CONFIG_ACK`:

1. `schema` is not 1: status 1, unsupported schema; nothing else is looked at.
2. `boot_counter` and `config_revision` differ from the latest TELEMETRY: status 3, identity mismatch.
3. Any content rule below broken: status 2, invalid content, with every broken rule listed in the log and the Service page.
4. Otherwise status 0: the CONFIG is installed and its values are used from the next frame on.

Until a CONFIG is installed the Pi shows and stores no measured values (S2.4); the fault list, the banner and the fault events still work (DD-69), and the screen shows "Waiting for BMS configuration".

Names are the wire names of the draft. **Example** is the UART draft §10 example CONFIG (`protocol::reference::config`); the Expo 3 fallback CONFIG (`bess-display --fallback-config`, DD-109) is the same with `ntc_present_mask` 0x01.

### 1.1 Identity and build

| Offset | Field | Type | Unit | Example | Rule | What the Pi does with it |
|---|---|---|---|---|---|---|
| 0 | `schema` | u16 | – | 1 | must be 1 | Rejects other schemas (status 1). |
| 2 | `config_revision` | u32 | – | 1 | must match TELEMETRY | Identity. Echoed in HEARTBEAT and `CONFIG_ACK`; a new revision in the same boot is logged as `CONFIG_CHANGE`. |
| 6 | `boot_counter` | u32 | – | 1 | must match TELEMETRY | Identity. A new value is logged as `MCU_RESTART` and the Pi waits for a new CONFIG. |
| 10–12 | firmware major, minor, patch | 3 × u8 | – | 0.0.0 | – | Shown on System; stored with every event; a change is logged as `FW_CHANGE` (S7.5). |
| 13 | `chemistry` | u8 | – | 1 | must be 1 (LFP) | – |
| 14 | `series_groups` | u8 | – | 4 | must be 4 | Shown as 4S3P on System. |
| 15 | `parallel_cells` | u8 | – | 3 | must be 3 | Shown as 4S3P on System. |
| 16 | `ntc_present_mask` | u8 | bits 0–3 = NTC1–4 | 0x07 | bits 4–7 zero; NTC1 set (Expo 3, DD-112; production: NTC1–3, DD-67) | The NTC4 (air in) tile only when bit 3 is set; NTC2 and NTC3 show N/A when missing, and without NTC3 the air fan curve is left out. |
| 17 | `current_profile` | u8 | 0 today, 1 the 12 A upgrade | 0 | 0 or 1 | Not used otherwise. |
| 18 | `capacity_mAh` | u32 | mAh | 9600 | not 0 | `CAP_AH`: time to full / empty (S8.13), equivalent full cycles (S10.4), System page. |
| 22 | `config_flags` | u16 | bit 0 battery RPM calibrated, bit 1 air RPM calibrated | 0 | bits 2–15 zero | Says whether the fan tables carry expected RPMs; read, not used yet (the S6.6 limit, DD-54). |

### 1.2 Protection limits (Table E)

The MCU acts on these; the Pi only colours values red at the trip levels (S8.11, DD-81, DD-92) and shows them on System. The recover values only take part in the ordering rule.

| Offset | Field | Type | Unit | Example | Pi use |
|---|---|---|---|---|---|
| 24 | `ov_trip_mV` | u16 | mV, per cell group | 3600 | Cell group red at or above; red line on Cells. |
| 26 | `ov_recover_mV` | u16 | mV | 3450 | – |
| 28 | `uv_trip_mV` | u16 | mV | 2700 | Cell group red at or below; red line on Cells. |
| 30 | `uv_recover_mV` | u16 | mV | 2900 | – |
| 32 | `chg_oc_mA` | u32 | mA, magnitude | 9000 | Current red at or above while charging. |
| 36 | `dis_oc_mA` | u32 | mA | 6500 | Current red at or above while discharging. |
| 40 | `dis_overload_mA` | u32 | mA | 5500 | – |
| 44 | `dis_peak_mA` | u32 | mA | 5500 | – |
| 48 | `chg_ut_trip_dC` | i16 | 0.1 °C | 50 | NTC1 red at or below while CHARGING. |
| 50 | `chg_ut_recover_dC` | i16 | 0.1 °C | 100 | – |
| 52 | `chg_ot_trip_dC` | i16 | 0.1 °C | 500 | NTC1 red at or above while CHARGING. |
| 54 | `chg_ot_recover_dC` | i16 | 0.1 °C | 450 | – |
| 56 | `dis_ut_trip_dC` | i16 | 0.1 °C | −100 | NTC1 red at or below when not charging. |
| 58 | `dis_ut_recover_dC` | i16 | 0.1 °C | −50 | – |
| 60 | `batt_ot_trip_dC` (E05; `dis_ot` before V3) | i16 | 0.1 °C | 550 | NTC1 red at or above when not charging. |
| 62 | `batt_ot_recover_dC` | i16 | 0.1 °C | 500 | – |
| 64 | `terminal_ot_dC` | i16 | 0.1 °C | 700 | NTC2 (terminal) red at or above. |
| 66 | `terminal_delta_dC` | i16 | 0.1 °C, NTC2 − NTC1 | 150 | – |
| 68 | `air_ot_dC` | i16 | 0.1 °C | 450 | NTC3 (air out) red at or above. |
| 70 | `air_recover_dC` | i16 | 0.1 °C | 400 | – |
| 72 | `voltage_detect_ms` | u16 | ms | 1000 | – |
| 74 | `temp_detect_ms` | u16 | ms | 1000 | – |
| 76 | `recover_ms` | u16 | ms | 5000 | – |
| 78 | `overload_ms` | u16 | ms | 10000 | – |
| 80 | `soc_min` | u16 | 0.01 % | 2000 | – (the yellow SoC levels are Pi settings, section 2.3) |
| 82 | `soc_max` | u16 | 0.01 % | 8500 | – |

### 1.3 Fans and link

| Offset | Field | Type | Unit | Example | Pi use |
|---|---|---|---|---|---|
| 84 | `battery_fan_on_dC` | i16 | 0.1 °C | 300 | Battery curve switches on at or above (hysteresis, S6.4). |
| 86 | `battery_fan_off_dC` | i16 | 0.1 °C | 270 | Battery curve switches off at or below. |
| 88 | `air_fan_on_dC` | i16 | 0.1 °C | 350 | Air curve on at or above. Without NTC3 in `ntc_present_mask` (Expo 3) the air curve is left out. |
| 90 | `air_fan_off_dC` | i16 | 0.1 °C | 320 | Air curve off at or below. |
| 92 | `fan_min_pct` | u8 | % | 30 | Lowest duty while a curve is on; the dead-fan rule only checks a fan at or above it. |
| 93 | `fan_speed_min_pct` | u8 | % of expected RPM | 70 | The S6.6 E12 limit; not used yet (DD-54). |
| 94 | `fan_fault_ms` | u16 | ms | 5000 | How long a fan must read 0 rpm before E12 (interim rule, DD-112). |
| 96 | `fan_offline_ms` | u16 | ms; 65535 = undecided | 65535 | With action 1: how long the last duty is held while OFFLINE. |
| 98 | `telemetry_ms` | u16 | ms | 1000 | How long one sample counts for in the Ah / Wh totals (DD-46). |
| 100 | `heartbeat_ms` | u16 | ms | 1000 | HEARTBEAT period of the Pi. |
| 102 | `mcu_pi_timeout_ms` | u16 | ms | 5000 | – (the MCU's own timeout for the Pi). |
| 104 | `pi_data_timeout_ms` | u16 | ms | 3000 | The Pi goes OFFLINE this long after the last valid frame (S8.12). |
| 106 | battery table count | u8 | points | 4 | Number of active battery table points. |
| 107 | air table count | u8 | points | 4 | Number of active air table points. |
| 108 | `fan_offline_action` | u8 | 0, 1, 2 | 0 | Fans while OFFLINE (DD-16): 0 undecided = 100 %, 1 hold the last duty for `fan_offline_ms` then off, 2 = 100 % (production, DD-60). |
| 109 | reserved | u8 | – | 0 | Must be 0. |
| 110 | battery table, 8 points | 8 × 5 bytes | see 1.4 | 27/30/40/45 °C at 0/30/65/100 % | Battery fan curve, driven by NTC1. |
| 150 | air table, 8 points | 8 × 5 bytes | see 1.4 | 32/35/40/45 °C at 0/30/65/100 % | Air fan curve, driven by NTC3. |

The fans run at the higher of the two curves (S6.3), at 100 % on E05 and E17 (S6.5, S6.8) and on any invalid input; D4 ([fan-control.md](design/fan-control.md)) has the full rule order.

### 1.4 Fan table point (5 bytes)

| Offset in point | Field | Type | Unit |
|---|---|---|---|
| +0 | temperature | i16 | 0.1 °C |
| +2 | duty | u8 | 0–100 % |
| +3 | expected RPM | u16 | rpm; 0 = not calibrated |

### 1.5 Content rules (§7, as the Pi reads them)

Every rule is checked and every broken one is reported (`protocol::config::Violation`):

- Reserved bits and bytes are zero: `config_flags` bits 2–15, `ntc_present_mask` bits 4–7, byte 109, and every table slot past the count.
- `chemistry` = 1, `series_groups` = 4, `parallel_cells` = 3, `capacity_mAh` > 0, the required NTCs present, `current_profile` 0 or 1, `fan_offline_action` 0, 1 or 2.
- Each table: count 2–8; active temperatures within −30.0 to 110.0 °C and strictly increasing; duties 0–100 % and never decreasing; the first point at or below the off temperature with 0 %; the last point 100 %; every point at or above the on temperature at least `fan_min_pct`.
- RPM calibration: with the table's flag set, every active point with a duty above 0 has an expected RPM; with it clear, every expected RPM is 0.
- Ordering, each strictly below the next: `ov_recover` < `ov_trip`; `uv_trip` < `uv_recover` < `ov_recover`; `chg_ut_trip` < `chg_ut_recover`; `chg_ot_recover` < `chg_ot_trip`; `dis_ut_trip` < `dis_ut_recover`; `batt_ot_recover` < `batt_ot_trip`; `air_recover` < `air_ot`; `battery_fan_off` < `battery_fan_on`; `air_fan_off` < `air_fan_on`.
- `soc_min` < `soc_max` ≤ 10000.
- Every `_ms` field above 0.
- Every fixed temperature field within −30.0 to 110.0 °C (`terminal_delta_dC` is a difference and has no bound).

## 2. Pi settings today

### 2.1 `bess-core` (the core service on the Pi)

| Option | Default | Meaning |
|---|---|---|
| `--db PATH` | `/var/lib/bess/bess.db` | The SQLite database. |
| `--serial DEVICE` | `/dev/ttyAMA0` | The MCU UART, raw 115200 8N1 ([pi-pinout.md](design/pi-pinout.md)). |
| `--backup-dir DIR` | `/var/lib/bess/backup` | Daily backups on the SD card. |
| `--backup-usb DIR` | none | A USB stick mount point; backups go there when a stick is mounted and writable (DD-48, DD-108). |

### 2.2 `bess-display` (the touchscreen app)

| Option | Meaning |
|---|---|
| `--kiosk` | Full-screen at 1:1, as on the Pi. |
| `--data DIR` | Where the preview keeps its database, backups and exports (default: `bess-display-preview` in the temp folder). |
| `--serial DEVICE` | Run the core on the real MCU UART instead of the demo MCU. |
| `--demo` | Label the screen as a demo (Expo 3). Needs `--serial`. |
| `--fallback-config` | Install the built-in Expo 3 CONFIG when the MCU sends no valid one within 5 s (DD-109). Needs `--serial`. |
| `--fan-i2c DEVICE` | An EMC2101 fan controller on this I2C bus, once per fan, at most twice (DD-112). Needs `--serial`. |
| `--screenshots DIR` | Save a PNG of every page and close. Demo MCU only. |

### 2.3 Built-in values

These are constants in the code today. The ones marked TOML are meant to move to the settings file (section 3).

| Value | Setting | Source |
|---|---|---|
| Yellow (warning) levels, TOML | cell ≥ 3.50 V or ≤ 2.90 V; temperatures ≥ 45 °C or ≤ 10 °C; SoC < 20 % or > 85 % | S8.11, DD-81 (`bess_core::colour::WarningLevels`) |
| Database soft limit, TOML | 150 MB; above it the oldest snapshots are deleted | DD-23, proposal (`writer::DEFAULT_SOFT_LIMIT_BYTES`) |
| Link timeout before a CONFIG | 3 s (after it: `pi_data_timeout_ms`) | `link::DEFAULT_DATA_TIMEOUT` |
| Heartbeat period before a CONFIG | 1 s (after it: `heartbeat_ms`) | `link::DEFAULT_HEARTBEAT_PERIOD` |
| `CONFIG_REQUEST` repeat | every 1 s while waiting | `link::CONFIG_REQUEST_PERIOD` |
| Ring buffer | the last hour of 1 s samples, in RAM | S10.2 |
| 10-min records kept | 30 days | S10.7 |
| Fault snapshot | 60 s before and 60 s after | S10.6 |
| Backups | daily at 00:05 local, and 5 min after start when the last is over 24 h old; the newest 7 kept | S10.14, DD-48, DD-108 |
| Time zone | the Pi's system time zone (`Europe/Amsterdam` at installation); no setting | DD-95 |
| Clock valid | NTP synced within 24 h, else an RTC time from the build year on | DD-79 |
| Screen back to Overview, TOML | after 5 min without a touch | D14 §2 |
| Admin session, TOML | ends after 2 min without a touch (laptop: 10 min) | DD-103 |
| PIN rules, TOML | 4–6 digits; 5 wrong tries lock the keypad for 5 min; first PIN 0000 | S9.12, DD-105 |

## 3. Settings file (planned, not read yet)

DD-24 puts the Pi-only settings in a TOML file in `/etc/bess/`. It is not written yet (card C7); until then the options and built-in values above apply. Planned contents: the serial device; the API ports (Unix socket for the display, TCP for laptops, DD-14); the database path and soft limit; the backup folder and USB mount point (`backup_usb_path`); the PIN rules; the yellow levels (DD-81); the screen and Admin timeouts; `V_stop` for SoH until CONFIG carries it (D11); and the cloud upload, off unless enabled after TE IT approval (DD-75, P1.7).
