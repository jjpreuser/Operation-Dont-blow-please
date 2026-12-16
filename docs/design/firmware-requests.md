# Pi review of the UART interface draft (V2, then V3)

Status: **In review 2026-12-08**: firmware answered with UART draft V3 and a review reply; the Pi answers to their questions are in §7, to be sent to firmware. Drafted 2026-10-28; extended 2026-10-29 (§1 rewritten for D11, §3 extended, §4–§6 added); §7 added 2026-12-08; §8 added 2026-12-16.

From: Pi software. To: firmware (MCU: NUCLEO-G071RB for development and Expo 3, STM32G081RB on the final PCB). About: [STM32_Pi_UART_Interface_Draft_V2.docx](../../Research/STM32_Pi_UART_Interface_Draft_V2.docx), protocol 0x03. Answered by [UART draft V3](../../Research/STM32_Pi_UART_Interface_Draft_V3.pdf) (30 November 2026, same wire layout, protocol still 0x03) and the [review reply](../../Research/STM32_Pi_UART_Interface_Review_Reply.pdf) (Q1–Q13).

Thanks for adding SoC. The Pi implements the draft as written: protocol 0x03, TELEMETRY/FAULT_UPDATE 38 bytes, `soc_cPct` at offset 36 with validity bit 10. The Pi shows and logs the MCU's SoC and does not calculate its own (DD-44). §1–§6 are the points the Pi raised on V2; §7 is where each one stands after V3 and the reply, and the Pi's answers to the questions firmware asked back.

No energy counters are needed from the MCU: the Pi integrates Ah and Wh per 10 minutes and per day from the 1 s telemetry itself (S10.3, S10.4).

| § | Point | What we asked | Outcome (V3 and reply) |
|---|---|---|---|
| 4 | Reference TELEMETRY frame has validity bits 5 and 9 swapped | Fix the frame and its generator | **Done**: V3 prints 0x05FF with CRC `BF CF`; MCU encoder and simulator match (Q1) |
| 6 | CONFIG validation must be the same list on both sides | Confirm our reading of the §7 rules and say whether the MCU checks the four description-text rules | **Agreed** (Q2–Q4): our reading and check order; the four rules fail validation with status 2 on both sides and go into §7. Open: production capacity range and current limits; Expo 3 NTC mask (§7) |
| 5 | A lost FAULT_UPDATE can hide a short fault | Confirm how `sequence` counts; optional `faults_seen` field | **Agreed** (Q5, Q6): one counter for all MCU frames, a dropped frame consumes its number. `faults_seen` not taken up |
| 1 | SoH needs the BMS charge-stop voltage | Value, fixed or compensated; send it in CONFIG | **Open** (Q8): pack voltage and temperature compensation for the 85 % stop still undefined; SoH method still to agree |
| 3 | Pi answers to points V2 leaves open | Confirm, incl. production `fan_offline_action` = 2 and `state` 5 | **Agreed** (Q7, Q9–Q13), with questions back on `fan_offline_ms`, request id 0 and start-up E11: answered in §7 |
| 2 | Reset source in telemetry | Optional | Not taken up |

## 1. SoH: the charge-stop voltage in CONFIG

SoH calculated from the Coulomb-counted SoC is always 100 %: Ah counted divided by a ΔSoC that is itself Ah counted / `capacity_mAh`. So the Pi measures SoH on the 8 A charge itself (D11, [soh.md](soh.md), DD-63). It counts the Ah from a lower pack voltage `V_low` up to the pack voltage where the BMS stops charging at 85 % (`V_stop`; the stop is on pack voltage, confirmed 2026-10-29), and compares that with the same window on the new battery. This replaces our earlier request for a `soc_reference_counter`, which is no longer needed.

The Pi must use the same `V_stop` as the MCU. Requests:

- The value of `V_stop`, and whether it is fixed or temperature-compensated (if compensated: the rule).
- Send it in CONFIG, so a change in `bess_config.h` reaches the Pi without a Pi update (the Pi keeps no copy of MCU settings, DD-24). Proposal: `charge_stop_mV` u16 (pack voltage, mV) appended at payload offset 190, offsets 0–189 unchanged, CONFIG schema 2, N = 192. Validation: nonzero and below 4 × `ov_trip_mV`. This changes the exact CONFIG length, so it needs a new protocol version; it can go in together with the optional `faults_seen` of §5.

Until it is in CONFIG, the Pi takes the value from its own setting file (soh.md §2). That copy must be updated by hand whenever the firmware value changes.

## 2. Reset source (optional, not in V2)

A reset with the BMS button is only visible to the Pi as faults clearing. Proposal for reserved byte 27: bits 0–5 = counter of accepted resets (wraps at 64), bits 6–7 = source of the last one (1 = UART, 2 = button). Low priority.

## 3. Pi answers to points V2 leaves open

| Draft point | Pi position |
|---|---|
| `fan_offline_action` = 0 (undecided) | The Pi runs the fans at 100 % while OFFLINE. Before any valid CONFIG the Pi also runs 100 %, with no time limit. For production the Pi proposes **2 (100 % while OFFLINE)** (DD-60): while OFFLINE the Pi has no temperatures, and if only the MCU → Pi direction fails the MCU keeps charging on our heartbeats, so "hold then off" could stop the fans during charging. `fan_offline_ms` is then unused. |
| Reset `request_id` policy (§8, "persistent/global ID policy remains P review") | The Pi stores the last `request_id` in its database and continues from it after a restart, so it never reuses an id. Ids start at 1. |
| Pi-origin E12 (§5) | Stays Pi-only: detected, shown and logged on the Pi, not sent to the MCU. |
| Heartbeat health (§8) | The Pi sends HEARTBEAT only while its link task and fan control task are both running, so a hung fan task also triggers E11. |
| Logged identity (§9) | The Pi stores firmware version, `boot_counter` and `config_revision` with every event, and every CONFIG it validates (raw bytes + ACK status). |
| SoC invalid (§4a) | The Pi shows "N/A" and stores NULL while bit 10 is clear; no SoC-derived values (time to empty/full) are shown then. |
| TELEMETRY `state` = 5 (OFFLINE, §4) | The Pi derives OFFLINE itself from the 3 s timeout (S8.12). We assume the MCU never sends 5; please confirm, or say when it does. A value outside 0–4 is shown as "unknown state" and logged (DD-68). |
| Reserved bits and bytes in TELEMETRY / FAULT_UPDATE (§4–5) | Validity bits 11–15 and byte 27 are ignored, not a frame error, so byte 27 can be used later (§2) without breaking older Pi software. A set fault bit 19–31 is shown and logged as an unknown fault (kind FAULT): it means firmware and Pi do not match, and hiding it would be worse (DD-68). |
| Reference frames (§10) | Checked by the Pi: CRC and length of all four are correct, and CONFIG decodes to exactly the §6–7 table values. TELEMETRY has a validity error, see §4. |

## 4. Reference TELEMETRY frame: validity bits 5 and 9 swapped

The §10 TELEMETRY example is described as "NTC4 absent, charging at −1.50 A". Its `validity` (bytes `DF 07` = 0x07DF, bits 0–4 and 6–10) says the opposite for two fields:

| Field | Value in the frame | Validity bit in the frame | Description says |
|---|---|---|---|
| `pack_current` | −150 (−1.50 A) | bit 5 = 0 (invalid) | valid, charging |
| `temperature[3]` (NTC4) | 0 | bit 9 = 1 (valid) | absent |

The CRC (`3D E4`) matches the published bytes, so the generator itself produced 0x07DF. Matching the description needs 0x05FF (bits 0–8 and 10). Corrected full frame:

`AA 55 03 01 26 00 E4 0C E4 0C E4 0C E4 0C 90 33 6A FF FD 00 FE 00 FF 00 00 00 01 00 00 00 00 FF 05 00 01 00 00 00 01 00 00 00 7E 1D BF CF`

Please fix the frame and check the generator's bit list before the frame goes into the C and Rust tests (S5.11). Otherwise both sides can pass the same test with the wrong meaning of bits 5 and 9.

## 5. A lost FAULT_UPDATE can hide a short fault

The Pi logs faults from the difference between the bitmaps of consecutive frames (DD-34). A fault that is raised and cleared between two TELEMETRY frames appears only in its two FAULT_UPDATE frames. If the raising frame is lost (CRC error), the Pi sees the bit stay 0 and the fault is never logged. A lost clearing frame only delays the clear to the next TELEMETRY.

The Pi will detect lost frames from the `sequence` byte (DD-66): a jump between two consecutive valid MCU frames is counted with the communication errors (S5.9) and logged as a system event "frames lost", so the log shows where a short fault may be missing. Requests:

- Confirm that `sequence` is one counter for all MCU → Pi frames (TELEMETRY, FAULT_UPDATE, CONFIG, RESET_ACK), +1 per frame.
- Also advance it for a frame the MCU drops itself (e.g. full TX queue), so the Pi sees that loss too.
- Optional, with the next protocol version: `faults_seen` u32 in TELEMETRY = every fault bit that was set at any time since the previous TELEMETRY. The Pi can then log a short fault even when its FAULT_UPDATE frames were lost (time known to within 1 s).

## 6. CONFIG validation: one shared list

If the Pi rejects a CONFIG that the MCU accepted (CONFIG_ACK status 2), the Pi stays in WAIT_CONFIG: no live values on the display, fans at 100 %, and no identity-matched heartbeat, so the MCU keeps charging inhibited. Both sides must therefore check exactly the same rules. The Pi checks the §7 list and adds no rules of its own (DD-67). Two §7 items are not exact enough to implement the same way twice; this is how the Pi reads them:

| §7 item | Pi reading (proposal) |
|---|---|
| Threshold ordering | `ov_recover < ov_trip`; `uv_trip < uv_recover < ov_recover`; temperature pairs with the recover value on the safe side: `chg_ut_trip < chg_ut_recover`, `chg_ot_recover < chg_ot_trip`, `dis_ut_trip < dis_ut_recover`, `batt_ot_recover < batt_ot_trip` (named `dis_ot_*` in V2), `air_recover < air_ot`; fan hysteresis `battery_fan_off < battery_fan_on`, `air_fan_off < air_fan_on` |
| Table endpoints consistent | Per table: first active point at or below the off point with 0 %; last active point 100 %; every active point at or above the on point at least `fan_min_pct` |

The example CONFIG of §10 passes both. Please confirm, or send your exact list. Proposal: the list lives in the `/protocol` spec (S5) as the single source that both the C and the Rust tests check, like the error table (S4.1).

Added 2026-11-20, from writing the Pi check (`monitor/protocol/src/config.rs`). The Pi also had to choose how to read the other §7 items. Please confirm these too:

| §7 item | Pi reading |
|---|---|
| Order of the checks | Schema first (status 1, nothing else checked), then identity against the latest valid TELEMETRY (status 3), then content (status 2). This follows the §8 order "CRC, structural and application checks". |
| Reserved bits/bytes zero | `config_flags` bits 2–15, `ntc_present_mask` bits 4–7, byte 109, and every byte of the table slots after `count` |
| `ntc_mask` includes NTC1–3 | Bits 0–2 set; bit 3 (NTC4) may be either |
| Count 2–8 | Checked per table. A table with a bad count gets only that error; its points are not checked. |
| Strictly increasing temperatures; duty 0–100 and nondecreasing | Active points only. Equal neighbouring duties are allowed. |
| All periods nonzero | All ten `_ms` fields: `voltage_detect`, `temp_detect`, `recover`, `overload`, `fan_fault`, `fan_offline` (65535 counts as nonzero), `telemetry`, `heartbeat`, `mcu_pi_timeout`, `pi_data_timeout` |
| Temperature wire bounds −300..1100 | Every fixed temperature field and every active table point. Not `terminal_delta_dC`, which is a difference, not a temperature. |
| Capacity within approved battery range; current/profile limits meet ratings | Not checked by the Pi (only capacity > 0): the draft gives no numbers. Leaving them out never rejects a CONFIG the MCU accepts. |

Four rules appear only in the §6–7 description text, not in the validation list. Under DD-67 the Pi does **not** reject on them (Jelle, 2026-11-20). It keeps the value and handles it safely:

| Rule in the description text | What the Pi does instead |
|---|---|
| `current_profile` is 0 or 1 | Another value is shown as unknown; the Pi uses the profile only for display |
| `fan_offline_action` is 0, 1 or 2 | Another value is treated like 0 (undecided): fans 100 % while OFFLINE |
| A calibration flag is set only when every active nonzero-duty point has a nonzero RPM | E12 stays disabled for that table, and the screen shows "calibration unavailable" |
| With the flag clear, the RPM fields are 0 | The RPMs are ignored |

Does the MCU reject a CONFIG for any of these four? If yes, they belong in the shared list and the Pi will add them.

**Outcome 2026-12-08 (reply Q2–Q4):** firmware agrees with both readings, the check order and the other items, and agrees that all four description-text rules fail validation (status 2); they go into §7 on both sides. The Pi checks them since branch `monitor/uart-v3` (`Violation::CurrentProfile`, `FanOfflineAction`, `CalibrationIncomplete`, `RpmWithoutCalibration`), so the "What the Pi does instead" column above no longer applies. DD-67 is agreed.

## 7. Reply to V3 and the review reply (2026-12-08)

Firmware sent UART draft V3 (30 November 2026) and a review reply with 13 points (Q1–Q13). V3 changes no wire byte: protocol stays 0x03, and the Pi decodes it unchanged. What changed for the Pi:

- The reference TELEMETRY frame is fixed (0x05FF, CRC `BF CF`); the Pi's tests use only that frame now.
- CONFIG offsets 60–63 are named `batt_ot_trip_dC` / `batt_ot_recover_dC` (were `dis_ot_*`), a neutral name until firmware decision D1; the Pi uses the new names.
- `dis_peak_mA` is unused in profile 0 (equals the overload threshold). The Pi only shows it.
- State 4 is named ESTOP. The Pi still shows it as "E-STOP".
- RESET_ACK may get result 4 "partial reset" (Ownership D14, open). Until it is agreed the Pi shows any result it does not know as "unknown result" and logs it.
- State meanings and the fault catalogue moved to a companion document, "State Codes, Fault Bits and Fault Ownership", which the Pi team does not have yet. **Request:** please send it, so the Pi's error code table (fault-handling.md §1) can be checked against it.

### 7.1 Confirmed by firmware

| Reply | What is now agreed | Pi decision |
|---|---|---|
| Q1 | V3 TELEMETRY example with validity 0x05FF | DD-40 |
| Q2–Q4 | One CONFIG validation list (§6 above, outcome), status 2 for the four description-text rules | DD-67 |
| Q5, Q6 | One `sequence` counter for every MCU → Pi frame, +1 per frame, wraps 255 → 0; a frame the MCU drops itself still consumes its number | DD-66 as built |
| Q7 | Production `fan_offline_action` = 2 (100 % while OFFLINE), after the hardware fan fallback is verified | DD-60 |
| Q9 | The MCU never sends state 5; the Pi derives OFFLINE after 3 s | DD-68 |
| Q10 | Reserved fields are zero; an unknown fault bit is shown and logged as an unknown fault | DD-68 |
| Q11 | `request_id` u32 from 1, saved across Pi restarts; a retry reuses the id | DD-38, DD-110 |
| Q12 | HEARTBEAT only while communication and fan control work | DD-26 |
| Q13 | E12 shown and logged on the Pi only in protocol 0x03; a Pi → MCU path for E12 (cell balancing stop, S3.17) is for a later protocol version | DD-34 |

### 7.2 Pi answers to the questions firmware asked

| Reply | Question | Pi answer |
|---|---|---|
| Q3 | Can the Pi accept `ntc_mask` = 0x01 for Expo 3 (one physical NTC)? | **Yes, for Expo 3 only** (DD-109). The Pi build for Expo 3 is a separate branch, `expo/expo-3`, which accepts a mask with NTC1 (bit 0) set. The production rule in §7 stays "NTC1–3 present", so the production MCU build keeps 0x07. On Expo 3 the missing NTCs show N/A. Without NTC3 the air fan curve has no temperature, so the Pi commands 100 % fan duty (DD-52). |
| Q4 | What should the MCU do after a rejected CONFIG_ACK (status 1, 2 or 3)? | Record the status (as now) and keep answering CONFIG_REQUEST; raise no new fault. Charging stays inhibited because no identity-matched heartbeat arrives; with the start-up E11 below, a CONFIG the Pi keeps rejecting becomes visible as E11 (DD-111). Status 3 can happen when the CONFIG and the latest TELEMETRY cross on a restart; the Pi then requests again within 1 s, so nothing needs to be done. On the Pi side a rejected CONFIG is logged once per identity with every broken rule, and the request repeats every 1 s. |
| Q7 | Which nonzero `fan_offline_ms` to use with action 2? | **Keep 65535** ("not used / undecided"): it is nonzero, so the shared rule "all periods nonzero" needs no exception, and with action 2 the Pi ignores the field. E-stop: while the link is up the Pi commands 0 % on state ESTOP (DD-42); while OFFLINE the Pi cannot see the E-stop and commands 100 %, which the hardware E-stop path overrides (E7.7). The Pi's hardware fallback (fan pull-ups, thermostat, `bess-fan-failsafe`, DD-56, DD-59) is still to be verified on the bench (D10). |
| Q8 | Can the Pi label the simulated SoC as a demo value? Should the MCU end simulated charging at ≥ 85 %, or the Pi only mark it? | **The MCU ends the simulated charge** at a valid SoC of at least 85 % (state CHARGING → IDLE). The Pi is a read-only monitor with no command to stop charging; it only shows the SoC, coloured yellow above 85 % (DD-81). **Demo label:** the Expo 3 Pi build has a start option `--demo` that marks every page "Demo – simulated values", so no wire change is needed (DD-109). V_stop and the SoH method stay open (§1, D9). |
| Q11 | Reserve request id 0? What should the MCU answer to 0? Limit retries to one MCU boot? | **Yes, 0 is reserved** (DD-110). The Pi never sends 0 (its encoder cannot), so the MCU discards a FAULT_RESET with id 0 without a RESET_ACK and counts it as a protocol error (its current behaviour). **Retries stay within one MCU identity:** the Pi never retries on its own (2 s, then "no answer", §8). If the user presses reset again after no answer and the MCU identity (`boot_counter`, `config_revision`) is unchanged, the Pi reuses the unanswered id. After a new identity it uses a new id with the new target identity. The MCU answers a FAULT_RESET whose target identity is not its current one with result 2. **This needs `boot_counter` to change on every MCU reset (V3 §4).** While it is fixed at 1, the Pi cannot see an MCU restart at all: no new CONFIG request, no MCU_RESTART event, and a cached reply could be matched to the wrong boot. Please make it change before Expo 3, even a simple version (for example a counter in flash). |
| Q12 | Should the MCU also raise E11 if the link is still not ready when the start-up timeout expires? | **Yes** (DD-111). Use a separate start-up timeout, longer than a Pi cold start: S7.4 allows up to 60 s to the app on screen, so the Pi proposes 120 s from MCU start. If no identity-matched heartbeat has arrived by then, raise E11; it clears the same way as an E11 after a link loss. A missing Pi, or a Pi that keeps rejecting the CONFIG, then shows as a fault instead of a silent charging inhibit. |

### 7.3 Still open

- **V_stop and SoH** (§1, Q8): the pack voltage of the 85 % stop and any temperature compensation; the SoH method (D9, D11).
- **Production capacity range and current limits** (Q3): the two §7 items the Pi still does not check (only capacity > 0).
- **Ownership document**: the fault catalogue and the decisions D1 (`batt_ot` scope), D14 (partial reset result 4) and D15 (OV limits for the 14.6 V charger) live there.
- **Hardware fan fallback** (Q7): bench check on the Pi side (D10) before `fan_offline_action` = 2 is released.
- **C-generated reference frames** (S5.11): still needed for the Rust tests. Firmware says its encoder matches the V3 frames, so the next step is frames generated from that encoder, sent as a file (§8).

## 8. Firmware parts of the shared requirements (2026-12-16)

The firmware stays in the firmware team's own repository (DD-71, revised 2026-12-15). Some software requirements cover both code bases. The Pi repository checks only the Pi part of each one; the firmware part is checked in the firmware repository. **Request:** please take these into your repository and tell us when each one passes, so the requirement can be closed on both sides.

| Req | Pi part (this repository) | Firmware part (your repository) |
|---|---|---|
| S1.5 | Done: every Pi logic module runs in `cargo test` on a PC | State machine, SoC and limit checks build and pass on a PC with no hardware (Unity/Ceedling) |
| S1.9 | Done: `cargo fmt`, `clippy` (all + pedantic), `cargo doc`, `cargo deny` in CI with zero warnings | CI builds with `-Wall -Wextra` and runs clang-format and cppcheck, zero warnings |
| S1.12 | `cargo test` in CI; every error code has trigger and recovery tests on the Pi side; fan curve tests. Left: E12 at the S6.6 limit (fan bench) | Unity/Ceedling in CI on every push; a trigger and a recovery test for every error code the MCU raises |
| S1.14 | Done except one check: every public Rust item documented, `monitor/README.md`. Left: follow the README on a clean machine | A README that builds, tests and flashes the firmware; Doxygen comments on every public C function |
| S5.11 | A copy of your file in `monitor/protocol` and a test that decodes every frame in it and compares the fields with the values in it. The other way round, if you want it: a file of the four messages the Pi sends (HEARTBEAT, CONFIG_REQUEST, CONFIG_ACK, FAULT_RESET) made by the Pi's encoder, for your decoder tests | CI generates reference frames from the C encoder: at least one of each message the MCU sends (TELEMETRY, FAULT_UPDATE, CONFIG, RESET_ACK), written to a file with the values each was encoded from |

**Frame file (S5.11), proposed:** plain text, one block per frame: the message name, the frame bytes in hex (from `AA 55` up to and including the CRC), then one `field = value` line per payload field in raw wire units, with the field names of the UART specification. For example `TELEMETRY`, then `AA 55 03 01 26 00 …`, then a line such as `cell_mV[0] = 3300` (named as in your specification). When the encoder changes, your CI writes a new file; once we copy it in, a field that moved or changed type fails the Pi's CI. If you prefer another format (JSON, a C header), say so and the Pi side will read that instead.
