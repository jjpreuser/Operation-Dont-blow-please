# Questions for the firmware team

From: Jelle, Pi software. To: BMS firmware team (MCU STM32G071RB). Date: 2026-12-02.
About: the MCU ↔ Pi UART interface draft V2 (protocol 0x03). Section numbers (§) in this document refer to that draft.

I build the Pi software on draft V2 exactly as written. The questions below are the problems and open points I found in it. Each one says why I ask and what I propose. For most of them a short answer is enough: "agree", or your alternative. Please answer per question number.

## Summary

| # | Topic | Question | Priority |
|---|---|---|---|
| Q1 | Reference frames | Fix the TELEMETRY example frame (validity bits 5 and 9 swapped) and its generator | High |
| Q2 | CONFIG checks | Is my reading of "threshold ordering" and "table endpoints consistent" right? | High |
| Q3 | CONFIG checks | Is my reading of the other §7 rules right? | High |
| Q4 | CONFIG checks | Does the MCU reject a CONFIG on any of four rules that are only in the description text? | High |
| Q5 | Lost frames | Is `sequence` one counter for every MCU → Pi frame, +1 per frame? | Medium |
| Q6 | Lost frames | Can `sequence` also advance for a frame the MCU drops itself? | Medium |
| Q7 | Fans when the link is down | Can production use `fan_offline_action` = 2 (100 % while OFFLINE)? | Medium |
| Q8 | Battery health | What is the charge-stop voltage, and is it fixed or temperature-compensated? | Medium |
| Q9 | Values V2 leaves open | Does the MCU ever send `state` = 5 (OFFLINE)? | Medium |
| Q10 | Values V2 leaves open | Is it OK that the Pi ignores reserved bits and shows unknown fault bits? | Low |
| Q11 | Values V2 leaves open | Is my `request_id` policy OK? | Low |
| Q12 | Values V2 leaves open | Is my heartbeat rule OK? | Low |
| Q13 | Values V2 leaves open | Is it OK that the Pi's own fan fault (E12) is not sent to the MCU? | Low |

## 1. Reference frames

**Q1. The TELEMETRY example in §10 has validity bits 5 and 9 swapped.**
The frame is described as "NTC4 absent, charging at −1.50 A". Its `validity` (bytes `DF 07` = 0x07DF, bits 0–4 and 6–10) says the opposite for two fields:

| Field | Value in the frame | Validity bit in the frame | Description says |
|---|---|---|---|
| `pack_current` | −150 (−1.50 A) | bit 5 = 0 (invalid) | valid, charging |
| `temperature[3]` (NTC4) | 0 | bit 9 = 1 (valid) | absent |

The CRC (`3D E4`) matches the published bytes, so the generator itself produced 0x07DF. Matching the description needs 0x05FF (bits 0–8 and 10). The corrected frame is:

`AA 55 03 01 26 00 E4 0C E4 0C E4 0C E4 0C 90 33 6A FF FD 00 FE 00 FF 00 00 00 01 00 00 00 00 FF 05 00 01 00 00 00 01 00 00 00 7E 1D BF CF`

Please fix the frame in the draft and check the generator's list of validity bits. Otherwise the C and the Rust tests can both pass with the wrong meaning of these two bits. The other three §10 frames are correct: CRC and length check out, and the CONFIG example decodes to exactly the §6–7 table values.

## 2. CONFIG checks

If the Pi rejects a CONFIG that the MCU accepted (CONFIG_ACK status 2), the Pi keeps waiting for a valid CONFIG. Until then it shows no live values, runs the fans at 100 % and sends no heartbeat that matches the MCU identity, so the MCU keeps charging inhibited. Both sides must therefore check exactly the same rules. The Pi checks the §7 list and adds no rules of its own.

**Q2. Two §7 items are not exact enough to implement the same way twice.** This is how the Pi reads them; please confirm or send your exact rules:

| §7 item | Pi reading |
|---|---|
| Threshold ordering | `ov_recover < ov_trip`; `uv_trip < uv_recover < ov_recover`; temperature pairs with the recover value on the safe side: `chg_ut_trip < chg_ut_recover`, `chg_ot_recover < chg_ot_trip`, `dis_ut_trip < dis_ut_recover`, `dis_ot_recover < dis_ot_trip`, `air_recover < air_ot`; fan hysteresis `battery_fan_off < battery_fan_on`, `air_fan_off < air_fan_on` |
| Table endpoints consistent | Per table: the first active point is at or below the off point, with 0 %; the last active point is 100 %; every active point at or above the on point is at least `fan_min_pct` |

The §10 example CONFIG passes both.

**Q3. How the Pi reads the other §7 items.** Please confirm:

| §7 item | Pi reading |
|---|---|
| Order of the checks | Schema first (status 1, nothing else checked), then identity against the latest valid TELEMETRY (status 3), then content (status 2). This follows the §8 order "CRC, structural and application checks". |
| Reserved bits and bytes are zero | `config_flags` bits 2–15, `ntc_present_mask` bits 4–7, byte 109, and every byte of the table slots after `count` |
| `ntc_mask` includes NTC1–3 | Bits 0–2 set; bit 3 (NTC4) may be either |
| Count 2–8 | Checked per table. A table with a bad count gets only that error; its points are not checked. |
| Strictly increasing temperatures; duty 0–100 and nondecreasing | Active points only. Equal neighbouring duties are allowed. |
| All periods nonzero | All ten `_ms` fields: `voltage_detect`, `temp_detect`, `recover`, `overload`, `fan_fault`, `fan_offline` (65535 counts as nonzero), `telemetry`, `heartbeat`, `mcu_pi_timeout`, `pi_data_timeout` |
| Temperature wire bounds −300..1100 | Every fixed temperature field and every active table point. Not `terminal_delta_dC`, which is a difference, not a temperature. |
| Capacity within the approved battery range; current and profile limits meet the ratings | Not checked by the Pi (only capacity > 0), because the draft gives no numbers. If the MCU checks numbers here, please send them. |

**Q4. Four rules appear only in the §6–7 description text, not in the §7 list.** The Pi does not reject a CONFIG on them; it keeps the value and handles it safely:

| Rule in the description text | What the Pi does instead |
|---|---|
| `current_profile` is 0 or 1 | Another value is shown as unknown; the Pi uses the profile only for display |
| `fan_offline_action` is 0, 1 or 2 | Another value is treated like 0 (undecided): fans at 100 % while OFFLINE |
| A calibration flag is set only when every active nonzero-duty point has a nonzero RPM | The fan fault check stays off for that table, and the screen shows "calibration unavailable" |
| With the flag clear, the RPM fields are 0 | The RPMs are ignored |

Does the MCU reject a CONFIG for any of these four? If yes, they belong in the §7 list and the Pi will check them too.

## 3. Lost frames

The Pi logs a fault when its bit changes between two consecutive frames. A fault that is raised and cleared between two TELEMETRY frames appears only in its two FAULT_UPDATE frames. If the frame that raises it is lost (for example a CRC error), the fault is never logged. The Pi detects lost frames from the `sequence` byte and logs them, so the log shows where a short fault may be missing.

**Q5.** Is `sequence` one counter for all MCU → Pi frames (TELEMETRY, FAULT_UPDATE, CONFIG, RESET_ACK), +1 per frame?

**Q6.** Can `sequence` also advance for a frame the MCU drops itself (for example when the TX queue is full), so the Pi sees that loss too?

## 4. Fans when the link is down

**Q7. Production value of `fan_offline_action`.** The draft leaves it at 0 (undecided). For production I propose **2 (100 % while OFFLINE)**, with `fan_offline_ms` unused, because:

- While OFFLINE the Pi has no temperatures, so it cannot follow the fan curves.
- If only the MCU → Pi direction fails, the MCU still receives heartbeats and keeps charging. Holding a low duty and then switching off (action 1) could stop the fans during charging.

Do you agree, or do you prefer another value?

## 5. Battery health

The Pi measures the battery's state of health by counting the Ah during the 8 A charge, from a lower pack voltage up to the pack voltage where the BMS stops charging at 85 %. To count the same window as the MCU, the Pi needs the same charge-stop voltage.

**Q8.** What is the charge-stop voltage (pack voltage, mV)? Is it fixed, or temperature-compensated? If it is compensated, what is the rule? The Pi keeps this value in its own settings, so please also tell me whenever it changes.

## 6. Values V2 leaves open

These are my answers to points the draft leaves open. Please tell me if any of them conflicts with how the MCU works.

**Q9. `state` = 5 (OFFLINE, §4).** The Pi decides OFFLINE itself, from the 3 s timeout. I assume the MCU never sends 5. Please confirm, or tell me when it does. A value outside 0–4 is shown as "unknown state" and logged.

**Q10. Reserved bits and bytes in TELEMETRY and FAULT_UPDATE (§4–5).** Validity bits 11–15 and byte 27 are ignored and are not a frame error. A set fault bit 19–31 is shown and logged as an unknown fault: it means the firmware and the Pi do not match, and hiding it would be worse. Is that OK?

**Q11. `request_id` for fault reset (§8, "persistent/global ID policy remains in review").** The Pi stores the last `request_id` and continues from it after a restart, so it never reuses an id. Ids start at 1. Is that OK?

**Q12. Heartbeat health (§8).** The Pi sends HEARTBEAT only while its link handling and its fan control are both running. A hung fan control therefore also stops the heartbeat, and the MCU raises E11. Is that OK?

**Q13. The Pi's own fan fault (E12, §5).** The Pi detects the fan fault, shows it and logs it, but does not send it to the MCU. Is that OK, or does the MCU need to know?
