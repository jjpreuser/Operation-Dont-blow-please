# D10 – Fan controller hardware and fallback

Status: **Proposed 2026-10-29**, to be agreed with electronics and firmware; DD-57 and DD-58 agreed 2026-10-29 (DD-56 to DD-61, [decisions.md](decisions.md)); DD-84 agreed 2026-10-29 (one fan controller per fan, so a dead fan can be switched off, DD-76), wiring details DD-86 proposed; open points in section 7. Builds on D1 ([architecture.md](architecture.md)): `fan_controller`, DD-17 (crash policy); D4 ([fan-control.md](fan-control.md)): duty rules, E12; D5 ([lifecycle.md](lifecycle.md)): heartbeat, shutdown. Decisions it relies on: DD-16 (OFFLINE policy from CONFIG), DD-17 (systemd restart + watchdog), DD-26 (heartbeat only while fans alive), DD-28 (100 % before CONFIG), DD-42 (E-STOP → off), DD-51 (PWM written each run), DD-54 (E12).

Requirements: S6.1 (Pi + fan controller), S6.2 (duty ± 1 %), S6.6 (E12), S6.7 (hardware fallback: PWM lost → 100 %, thermostat 50 °C TBC), E7.7 (E-stop switches the fan supply), S8 (fan duty and speed, 30 rpm resolution, 2 pulses/rev, 1 s window), M5 (one fan disconnected → E12; PWM lost → 100 %), BOM (2 fans, fan controller module), OI19 (thermostat set point).

Chosen hardware: **Raspberry Pi 4** with **two Adafruit EMC2101 breakouts, one per fan** (DD-84; Microchip/SMSC EMC2101, [datasheet](https://ww1.microchip.com/downloads/en/DeviceDoc/2101.pdf) rev 2.54) driving **2 × 12 V 4-wire PWM fans**.

## 1. What the EMC2101 does and does not do

| Property (datasheet) | Value | Consequence |
|---|---|---|
| Fan outputs | 1 (FAN pin, open drain, 5 V tolerant) | One controller per fan (DD-84), so each fan has its own PWM line. Both get the same duty (one-curve CONFIG) except a dead fan, which gets 0 % (DD-76). |
| Tach inputs | 1 (ALERT/TACH pin, shared with ALERT) | One fan per chip could be read, but the tachs stay on Pi GPIOs (DD-58), so speed counting does not depend on I2C (section 3). |
| SMBus address | 0x4C, fixed | One EMC2101 per I2C bus: the second controller needs its own bus or an I2C mux (DD-86). |
| PWM resolution / frequency | 2 × PWM_F steps; 360 kHz / (2 × PWM_F × PWM_D) | 62 steps (1.6 %) only up to ≈ 5.8 kHz; at 25 kHz only 14 steps (section 2). |
| Power-up state (EMC2101, not -R) | Fan Setting 00h, non-inverted → **0 %** | Fans at 0 % until the Pi writes the duty (section 4). |
| Communication watchdog | **None** | The last duty is held for ever if the Pi stops writing (section 4). |
| Look-up table mode | 8-point LUT on the external diode | Not used: the Pi controls the duty (S6.1, D4). `PROG` = 1, Fan Setting written directly. |
| TCRIT | External diode above TCRIT → fan full on; default 85 °C, changeable once per power cycle | Optional extra layer (section 7). |

## 2. Wiring and settings

```mermaid
flowchart LR
    subgraph PI["Raspberry Pi 4"]
        I2C["I2C-1\nGPIO2 SDA / GPIO3 SCL"]
        I2C3["I2C-3 (proposal, DD-86)\nGPIO4 SDA / GPIO5 SCL"]
        T1["GPIO17 (tach fan 1)"]
        T2["GPIO27 (tach fan 2)"]
        V33["3.3 V"]
    end
    subgraph EMC1["EMC2101 fan 1 (0x4C)\nFAN pull-up jumper CUT"]
        FAN1["FAN (open drain)"]
    end
    subgraph EMC2["EMC2101 fan 2 (0x4C)\nFAN pull-up jumper CUT"]
        FAN2["FAN (open drain)"]
    end
    TH1["Thermostat contact 1\nNC, opens at 50 °C (OI19)"]
    TH2["Thermostat contact 2\nNC, opens at 50 °C (OI19)"]
    subgraph FANS["2 × 4-wire PWM fans (12 V)"]
        P1["Fan 1 PWM in\n(internal pull-up)"]
        P2["Fan 2 PWM in\n(internal pull-up)"]
        K1["Fan 1 tach (open collector)"]
        K2["Fan 2 tach (open collector)"]
    end
    SR["Safety relay\n(E-stop, E7.7)"]
    PSU["12 V aux supply"]

    I2C --- EMC1
    I2C3 --- EMC2
    V33 -- "VIN" --> EMC1
    V33 -- "VIN" --> EMC2
    FAN1 --> TH1 --> P1
    FAN2 --> TH2 --> P2
    K1 -- "10 kΩ pull-up to 3.3 V\n+ RC filter" --> T1
    K2 -- "10 kΩ pull-up to 3.3 V\n+ RC filter" --> T2
    PSU --> SR -- "fan +12 V" --> FANS
```

- **PWM lines:** each fan has its own controller and PWM line (DD-84); each EMC2101 FAN pin sinks its fan's line and the **fan's own pull-up** pulls it high. The FAN pull-up jumper on the breakout is **cut**, so a powered-off EMC2101 cannot drag the line low through a pull-up to a dead 3.3 V rail. A cut wire, an open thermostat or an unpowered EMC2101 then all mean "PWM high" = 100 % (S6.7, M5). The fans' pull-up voltage (typically 5 V) is within the FAN pin's 5 V tolerance. Bench test in section 6.
- **Thermostat:** normally closed bimetal switch in series with each PWM line (two thermostats or one double-pole part, DD-86), opening on rising temperature at 50 °C (OI19, TBC). Open → PWM line floats high → 100 %. It needs no power and works with the Pi, the EMC2101 and the I2C bus all dead. It is a signal switch, not in the 12 V path, so it cannot stop the fans.
- **E-stop:** the fans' 12 V comes through the safety relay (E7.7), so the E-stop stops the fans whatever the PWM line does.
- **Tach:** each fan's tach goes to its own Pi GPIO with a 10 kΩ pull-up to 3.3 V (never to 12 V) and a small RC filter against PWM and relay noise (E10). The EMC2101 ALERT/TACH pin is not connected.
- **Two controllers** (DD-84 agreed, DD-86 proposed, electronics to confirm): a dead fan is switched off by setting its own controller to 0 % while the other runs at 100 % (DD-76), so the fan must stop at 0 % duty (DD-61). The EMC2101 address 0x4C is fixed, so fan 2's breakout goes on its own I2C bus: proposal I2C-3 on GPIO4/GPIO5 (`dtoverlay=i2c3`); alternative a TCA9548A I2C mux on I2C-1.
- **Pins:** GPIO17 and GPIO27 (tach), GPIO4 and GPIO5 (I2C-3) are a proposal; they avoid I2C-1 (GPIO2/3) and the MCU UART (GPIO14/15). To be confirmed with the wiring diagram. The full Pi header map (physical pins, ground and power, Pi config) is in [pi-pinout.md](pi-pinout.md); change both together.
- **EMC2101 registers** written by `bess-core` on both controllers at start and after a detected reset (DD-57):

| Register | Value | Meaning |
|---|---|---|
| 0x03 Configuration | 0x00 | ALERT/TACH pin as ALERT (unused), TCRIT locked at default |
| 0x4A Fan Configuration | `PROG` = 1, `POLARITY` = 0, `CLK_OVR` = 1 | Fan Setting written directly, non-inverted, PWM_D used |
| 0x4B Fan Spin-Up | 0x00 | Spin-up bypassed: the Pi sets the duty itself; spin-up time is covered by `fan_fault_ms` (DD-54, D13) |
| 0x4D PWM Frequency | 0x1F (PWM_F = 31) | 62 steps, 1.61 % |
| 0x4E PWM Frequency Divide | 0x01 (PWM_D = 1) | ≈ 5.8 kHz |
| 0x4C Fan Setting | `min(round(duty × 62 / 100), 63)` | Written every run (DD-51); 63 = 100 % |

**Frequency vs accuracy:** the 4-wire fan specification asks for ≈ 25 kHz. On the EMC2101 that gives only 14 steps (7 %), which breaks the S6.2 accuracy of ± 1 %. At 5.8 kHz the duty steps are 1.61 %, so rounding to the nearest step stays within ± 0.81 %. Most 4-wire fans accept a few kHz (the signal goes into the fan's own controller), but some hum or have a non-linear response. Proposal: 5.8 kHz, checked in the bench test with the chosen fan; if the fan misbehaves, 25.7 kHz (PWM_F = 7) and S6.2 relaxed to ± 4 % (DD-57).

## 3. Fan speed (S6.6, S8, M5)

- `fan_controller` counts rising edges on each tach GPIO over a sliding 1 s window (gpio character device edge events). `rpm = pulses × 60 / 2` (2 pulses/rev, S8), which gives exactly the 30 rpm resolution in S8.
- **E12 per fan:** each fan is compared with the expected RPM from DD-54; E12 is raised when **either** fan stays below `fan_speed_min_pct` × expected for `fan_fault_ms`. This is what the M5 test needs (one fan disconnected under LC1 → E12). The E12 event's `detail` names the fan(s) ("fan 2: 0 rpm, expected 1450"). That fan is then switched off and the other runs at 100 % (DD-76, DD-85, [fan-control.md](fan-control.md) §5).
- **Stored value:** both fans are stored separately as `fan1_rpm` and `fan2_rpm` in samples, aggregates, snapshots and events (DD-58, agreed 2026-10-29), so a failing fan shows in the graphs and the CSV. This changes the D2 signal set from 14 to 15 signals (45 aggregate columns); the size impact is negligible.

## 4. Behaviour when the Pi software is not in control (S6.7, DD-17)

The EMC2101 has no watchdog and powers up at 0 %, so the fallback is built from systemd, the wiring and the thermostat (DD-59):

| Situation | What drives the fans | Time without Pi control |
|---|---|---|
| `bess-core` crashes, aborts (`panic = "abort"`) or is killed by systemd `WatchdogSec` | systemd `ExecStopPost=` runs `bess-fan-failsafe`, a small separate binary that writes 100 % (Fan Setting 63) to both controllers over I2C; systemd restarts the core, which starts at 100 % (NO_CONFIG, DD-28) | < 1 s to 100 % |
| `bess-core` hangs (tasks stuck, process alive) | `WatchdogSec` kills it → as above. A stuck `fan_controller` also stops the heartbeat (DD-26) → MCU E11 → charging off after 5 s | Watchdog time (≈ 10 s) |
| Kernel or Pi hang | BCM2711 hardware watchdog (systemd `RuntimeWatchdogSec`) reboots the Pi. The EMC2101 stays powered and holds the last duty through the reboot, then `bess-core` starts at 100 % | Reboot (≈ 30–60 s); thermostat above 50 °C; MCU E11 stops charging |
| Pi boot from power-off | EMC2101 powers up at **0 %** until `bess-fan-failsafe.service` (early boot unit, before `bess-core`) writes 100 % | Early boot (≈ 10 s); the MCU inhibits charging until the first heartbeat (D5) |
| PIN-protected Pi shutdown (S9.12) / SIGTERM | `bess-core` writes 100 % on exit (and `ExecStopPost` again); after power-off see next row | none |
| Pi or EMC2101 without power | FAN pin high impedance, fans' pull-ups → **100 %** (FAN pull-up jumper cut) | none (bench test) |
| PWM wire broken | Fans' pull-ups → 100 % (M5) | none |
| I2C bus fault | Write fails → liveness not fed → no heartbeat → MCU E11 (DD-51); EMC2101 holds the last duty | Until fixed; thermostat above 50 °C |
| EMC2101 reset (brown-out) | Registers back to defaults (0 %, ≈ 7.8 kHz). `fan_controller` reads back 0x4A, 0x4D and 0x4C after each write; a mismatch re-initialises the chip and logs `FAN_CTRL_RESET` | ≤ 1 s |
| A fan at 0 % for E12 (DD-76) and the core stops | `bess-fan-failsafe` writes 100 % to both controllers; after the restart the core sets the dead fan to 0 % again (`core_state`) | none |
| Battery hot while any of the above | Thermostat opens at 50 °C → 100 % | none |
| E-stop | Safety relay removes the fans' 12 V → off, overrides everything (E7.7) | – |

```mermaid
flowchart TB
    START["bess-core not writing\nthe fan duty"] --> WHY{"Why?"}
    WHY -- "process exited / killed" --> FS["ExecStopPost:\nbess-fan-failsafe → 100 %"]
    WHY -- "hung" --> WD["systemd WatchdogSec\nkills the core"] --> FS
    WHY -- "Pi / kernel hang" --> HW["BCM2711 watchdog reboot\nEMC2101 holds last duty"] --> BOOT
    WHY -- "power-on" --> BOOT["early boot unit\nbess-fan-failsafe → 100 %"]
    WHY -- "no power at Pi / EMC2101" --> PU["FAN pin high-Z\nfan pull-ups → 100 %"]
    FS --> RS["core restarts → 100 %\nuntil CONFIG (DD-28)"]
    BOOT --> RS
    ANY["Always, in parallel"] --> TH["Thermostat ≥ 50 °C → 100 %"]
    ANY --> ES["E-stop → fan supply off"]
    ANY --> E11["No heartbeat > 5 s →\nMCU E11, charging off"]
```

The remaining gap is a hung Pi or a broken I2C bus while the EMC2101 holds a low duty and the battery is below 50 °C. That is acceptable: the MCU stops charging on E11 (the main heat source), the MCU still protects on E05/E17 by itself, and the thermostat takes over above 50 °C.

## 5. OFFLINE policy proposal (DD-16, DD-60)

Proposed production values for the MCU CONFIG: **`fan_offline_action` = 2 (100 % while OFFLINE)**; `fan_offline_ms` unused. Reasons:

- While OFFLINE the Pi has no temperatures, so it cannot run the curves.
- If only the MCU → Pi direction fails, the MCU still receives heartbeats and keeps charging; holding a low duty and then switching off (action 1) would stop the fans during charging.
- It matches the core-down fallback (100 %) and DD-28, so all "Pi does not know" cases behave the same.
- The cost (noise and fan wear while the BMS is switched off on purpose) is small for a lab cabinet.

Sent to firmware in [firmware-requests.md](firmware-requests.md) §3.

## 6. Bench tests

To run with the chosen fans before the M5 thermal tests (results go into this document):

1. PWM line with the FAN jumper cut: duty 0 / 30 / 50 / 100 % → measure the line levels and fan RPM; check each EMC2101 sinks its fan's pull-up current within V_OL ≤ 0.3 V.
2. 5.8 kHz: RPM vs duty is monotonic from 30 to 100 %, no audible hum that matters; otherwise switch to 25.7 kHz (DD-57).
3. Fail-safe: Pi powered off (EMC2101 unpowered), PWM wire pulled, thermostat open (heat gun or replaced by a switch) → fans at full speed each time (S6.7, M5).
4. `kill -9` and `systemctl stop` of `bess-core` at 30 % duty → fans at 100 % within 1 s.
5. Tach: both GPIOs read the same RPM as a handheld tachometer within 30 rpm; disconnect one fan at 100 % → E12 after `fan_fault_ms` naming that fan.
6. Duty 0 %: do the chosen fans stop or keep a minimum speed (open point below)?
7. Spin-up times for D13 can be taken in the same session.
8. Two controllers (DD-84, DD-86): both EMC2101s found on their buses; fan 1 at 0 % → it stops (DD-61) and fan 2 reaches the 100 % speed; same the other way round; `bess-core` stopped and Pi powered off → both fans at 100 %.

### 6.1 Results, 2026-12-16 (one fan)

Set-up: the bench Pi 4, one **Arctic P14 Pro PST CO** (140 mm, 12 V 4-wire PWM; datasheet 400–2500 rpm, 0 rpm below 5 % PWM) on one Adafruit EMC2101 breakout, the fan on its own 12 V supply with its ground joined to the Pi's (pin 20), the Pi on its own USB-C supply. The speed was read from the EMC2101's own TACH input (as the `development` code does), not from the DD-58 GPIOs. The duty was set straight in the registers with the DD-57 values (5.8 kHz, 62 steps, spin-up off) for steps 2, 6 and 7, and by the core on `development` (2b522a7) against `mcu-sim serve` (NTC1 at 30.0 °C → battery curve 30 %) for steps 4 and 5. No multimeter, scope or handheld tachometer was used.

**RPM against duty** (each step held 8 s, then 10 readings over 2 s; sweep up and back down):

| Duty asked | 0–5 % | 6 % | 8 % | 10 % | 15 % | 20 % | 30 % | 40 % | 50 % | 60 % | 70 % | 80 % | 90 % | 100 % |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Setting / 62 (actual %) | 0–3 (≤ 4.8 %) | 4 (6.5 %) | 5 (8.1 %) | 6 (9.7 %) | 9 (14.5 %) | 12 (19.4 %) | 19 (30.6 %) | 25 (40.3 %) | 31 (50.0 %) | 37 (59.7 %) | 43 (69.4 %) | 50 (80.6 %) | 56 (90.3 %) | 62 (100 %) |
| rpm, up | 0 | 712 | 546 | 526 | 633 | 740 | 987 | 1203 | 1420 | 1634 | 1852 | 2099 | 2317 | 2405 |
| rpm, down | 0 | 514 | 514 | 526 | 635 | 744 | 990 | 1204 | 1420 | 1632 | 1849 | 2098 | 2317 | 2406 |

| Step | Result |
|---|---|
| 1. PWM line levels, V_OL | Not measured (no meter). |
| 2. 5.8 kHz | **Pass on RPM:** monotonic from 10 % to 100 % (about 21.7 rpm per %), up and down within 4 rpm; spread of one reading ± 4 rpm at 100 %. Below 10 % the fan holds its own minimum (≈ 515–545 rpm) and kicks to 712 rpm when it starts. 2405 rpm at 100 % is 4 % under the datasheet's 2500. Hum: not yet noted. |
| 3. Fail-safe | **Partly:** with the core driving 30 % (988 rpm), pulling the breakout's I2C cable (so the EMC2101 lost its 3.3 V) sent the fan to 2399 rpm within 10 s: the fan's own pull-up gave 100 % (DD-56). Pi powered off, PWM wire pulled and the thermostat: not done. See also "damage" below. |
| 4. Core stopped at 30 % | **Fail, as expected:** after `kill -9` and after SIGTERM the setting stayed 19/62 and the fan at 988–990 rpm for the 10 s watched. The 100 % write on exit and `bess-fan-failsafe` (DD-59) are not built yet. |
| 5. Tach and E12 | Tach against a handheld tachometer: not done. **E12 pass:** with the core at 30 %, the fan's 12 V pulled: first 0 rpm reading at 11:28:57.6, both fans at 100 % (setting 62) at 11:29:03.6, i.e. 6.0 s = `fan_fault_ms` (5 s) + the 1 s read period. Losing the controller instead gave E12 "controller not answering" 5 s after the first failed write. After a new breakout was plugged in, the core initialised it by itself and logged "fan 1 turns again, E12 cleared". |
| 6. Duty 0 % | **Pass (DD-61):** 0 rpm at settings 0–3 (≤ 4.8 %), as the datasheet's "0 rpm below 5 %". |
| 7. Spin-up (D13) | See below. |
| 8. Two controllers | Not done (one fan). |

**Spin-up** (100 ms readings after one write; t90 = 90 % of the way to the final speed):

| Step | First tach reading | 70 % of final (D13) | t90 | Note |
|---|---|---|---|---|
| 0 → 30 % | 1.9 s | 3.4 s | 4.9 s | overshoots to 1234 rpm at 7.6 s; still 1034 rpm (final 990) at 12 s |
| 0 → 50 % | 1.2 s | 4.9 s | 6.7 s | overshoots to 1637 rpm at 9.2 s |
| 0 → 100 % | 1.6 s | **8.8 s** | 10.5 s | 2288 rpm at 12 s, still rising |
| 30 → 100 % | – | 1.1 s | 3.0 s | |
| 100 → 30 % | – | – | 1.5 s | undershoots to 617 rpm at 3.2 s, settles at 983 |
| 100 → 0 % | – | – | 0.8 s | the tach reads 0 after 0.8 s while the rotor still coasts |

From standstill the tach reads within 2 s, so `fan_fault_ms` (5 s) gives no false E12 at start ([fan-control.md](fan-control.md) §5). D13 asks for 70 % of the expected speed within 5 s: met from 30 % to 100 % (1.1 s) and from 0 % to 30 % (3.4 s), **not met from standstill to 100 % (8.8 s)** or only just to 50 % (4.9 s). So for the DD-54 check against the expected speed (S6.6) the 5 s timer must restart on a duty step (the fallback D4 names), or the check must wait about 10 s after a start from standstill; the speed also overshoots and settles only after 10 s or more.

**Damage during the session:**

- Pulling the I2C cable while the fan was powered left **GPIO23 (SCL6) of the bench Pi held low**, also with nothing connected (the second pin to fail this way on this Pi after GPIO3). The breakout was then moved to I2C-3 (GPIO4/5, pins 1/9/7/29).
- Plugging the fan's 12 V back in **crashed the Pi** (own supply) and **damaged that breakout**: it no longer answered, and it held the PWM line low, so the fan stood still with 12 V present. Without the breakout the fan ran at full speed. A new breakout fixed it.
- Likely cause, not proven: while a connector makes or breaks, the fan's ground is not yet or no longer joined to the Pi's, so fan current finds a path through the PWM, tach and I2C lines. Consequences for the design: a damaged EMC2101 can hold PWM low and defeat the pull-up fail-safe, so the thermostat in the PWM line (DD-56, S6.7) is needed for this case; the wiring should keep the fan ground joined before any signal (ground on its own fixed wire, no connector that can break ground alone). Until then: power off before plugging or unplugging I2C, fan or 12 V wires.

Still to do: steps 1, 3 (Pi off, PWM wire, thermostat), the handheld tachometer of 5, 8, the hum check of 2, and step 4 again once DD-59 is built.

## 7. Decisions

Proposed 2026-10-29; DD-57 and DD-58 agreed 2026-10-29. See [decisions.md](decisions.md):

| ID | Decision |
|---|---|
| DD-56 | Fan controller: Adafruit EMC2101 breakout, one per fan (DD-84), host-controlled (`PROG` = 1, LUT not used); fan 1 on Pi 4 I2C-1 (0x4C), fan 2 see DD-86. Each breakout's FAN pull-up jumper is cut so the fan's own pull-up holds its line high when the EMC2101 is unpowered or the line is broken. NC thermostat (opens at 50 °C, OI19) in series with each PWM line. |
| DD-57 | PWM ≈ 5.8 kHz (PWM_F = 31, PWM_D = 1, `CLK_OVR` = 1), 62 steps, duty rounded to the nearest step (± 0.81 %, S6.2); spin-up bypassed. Fallback if the fan misbehaves at 5.8 kHz: 25.7 kHz with 14 steps and an S6.2 change. Registers read back after each write; a mismatch re-initialises the chip and logs `FAN_CTRL_RESET`. |
| DD-58 | Each fan's tach on its own Pi GPIO (proposed GPIO17, GPIO27; 10 kΩ pull-up to 3.3 V, RC filter), counted over 1 s, 2 pulses/rev. E12 when either fan is low; the event detail names the fan. Both speeds stored and shown (`fan1_rpm`, `fan2_rpm`). |
| DD-59 | Core-down fallback (resolves the open part of DD-17): `bess-fan-failsafe` writes 100 % to both controllers from `ExecStopPost=` and from an early boot unit; `bess-core` writes 100 % on SIGTERM; BCM2711 hardware watchdog via `RuntimeWatchdogSec`; unpowered EMC2101 → 100 % via the fans' pull-ups; thermostat and MCU E11 cover a hung Pi. |
| DD-60 | Pi proposal to firmware: production `fan_offline_action` = 2 (100 % while OFFLINE), `fan_offline_ms` unused. |
| DD-84 | Two fan controllers, one per fan: a dead fan is switched off by setting its controller to 0 % while the other runs at 100 % (DD-76). Agreed 2026-10-29. |
| DD-86 | Second EMC2101 on its own I2C bus (proposal I2C-3 on GPIO4/GPIO5, alternative a TCA9548A mux), FAN pull-up jumper cut, own NC thermostat contact per PWM line; both controllers get the DD-57 settings. Proposed 2026-10-29. |
| DD-61 | Fan selection requirements: 12 V 4-wire PWM fan per the 4-wire PC fan specification with an internal pull-up on the PWM input, open-collector tach with 2 pulses/rev, starts reliably from standstill at 30 % duty, works at 5.8 kHz PWM, stops at 0 % duty (DD-84). |

Open:

- **Fan model** (electronics): to meet DD-61. It must stop at 0 % duty (DD-61): Table C says "0 % (off)" and a dead fan is switched off at 0 % (DD-84), but many 4-wire fans keep a minimum speed at 0 %, so check the datasheet and on the bench.
- **Thermostat part and set point** (OI19, 50 °C TBC): needs NC, opening-on-rise signal-level contacts, one per PWM line (DD-86), with a tolerance that keeps it between 45 °C (full speed) and 55 °C (E05).
- **Firmware answer** on DD-60.
- **Optional TCRIT layer:** a 2N3904 on the breakout's DP/DN near the battery and TCRIT set to 50 °C at start would force 100 % from the EMC2101 itself while the core is down. It only works after the Pi has configured it once after power-up, so it does not replace the thermostat. Not planned unless the thermostat cannot be sourced.
- **Bench test results** (section 6).
