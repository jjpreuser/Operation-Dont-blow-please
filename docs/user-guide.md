# User guide: the monitor screen

Status: **written 2026-12-15** for S1.13. It describes the touchscreen as it is now (`bess-display` on `development`). The laptop dashboard will have the same six pages (DD-102), so this guide will cover it too once it is built. The design behind each page is in [screen-layout.md](design/screen-layout.md) (D14).

## What the screen is for

The screen on the cabinet shows what the battery is doing: its state, charge, voltages, currents, temperatures, fans and faults, and the history of all of these. It only **shows**: the battery management system (BMS) in the cabinet does all the protection on its own, with or without the screen. Nothing on the screen can change a protection limit or a fan setting, and a blank or frozen screen does not make the battery unsafe.

Only the Admin page can do anything (fault reset, Pi shutdown, backups), and it needs a PIN.

## The parts on every page

**Navigation rail (left).** Six tabs: Overview, Cells, Graphs, Faults, System, Admin. Tap one to open that page; the open page has a blue bar on its left edge. The Faults tab shows how many faults are active: red when one of them is critical, yellow when they are all warnings. The Admin tab shows a lock, which opens while you are logged in.

**Status strip (top).** Three things:
- The **state badge**: CHARGING (green), DISCHARGING (blue), IDLE (grey), FAULT or E-STOP (red), OFFLINE (dark grey), or UNKNOWN (purple) when the BMS sends a state this screen does not know.
- The **state of charge** (SoC) in %.
- The **time of the last BMS update**. It should tick every second. If it stops, the screen has lost contact with the BMS (see the banners).

Tap the strip to go back to Overview.

**Banners (below the strip).** They only appear while they apply:
- **Red**: a critical fault, with its code, name and what it means. For example *E08 ESTOP – Emergency stop pressed. All outputs off.* Tap it to open the Faults page.
- **Grey, "BMS communication lost"**: no data from the BMS for 3 seconds. The values on screen are the last ones received and are shown greyed. The BMS keeps protecting the battery; check the cable between the BMS and the Pi.
- **Blue, "Waiting for BMS configuration"**: the BMS has not yet sent its settings, so no measured values are shown. Faults are still shown. This normally lasts a few seconds after a start.

**Colours of values.** A value turns **yellow** at a warning level and **red** at the protection limit of the BMS. A red value means the BMS is about to switch off, or already has. A value that cannot be measured shows **N/A**; "--" means there is nothing to show yet.

**Back to Overview.** After 5 minutes without a touch the screen goes back to Overview.

## Overview

The main page.

- **SoC gauge**: the state of charge.
- **SoH gauge**: the state of health, the capacity left compared with a new battery. It shows "N/A – being measured" until enough charges have been measured. This part is not built yet.
- **Pack voltage, current and power.** Current and power are positive while charging and negative while discharging.
- **Time to full** while charging and **time to empty** while discharging, in hours and minutes. It shows "--:--" when the current is too small to give a sensible time.
- **Temperatures**: Cell (inside the pack), Terminal (the battery connections), Air out (and Air in when that sensor is fitted). The highest one is marked **▲ max**.
- **Today**: charge (Ah) and energy (Wh) in and out since midnight.
- **Fans**: the fan duty in %, the speed of each fan in rpm, and the reason for the duty (for example *battery temperature* or *E-STOP*).
- **Active faults**: the two most important active faults. The rest are on the Faults page.

## Cells

The four cell groups (CG1–CG4) of the 4S3P pack.

- **Bar chart** on the left. The axis is zoomed in to the values ± 50 mV, so small differences are visible. The yellow and red levels are dashed lines when they are within view.
- **Table** on the right, in mV. The lowest group is marked **▼ min** and the highest **▲ max**. **ΔV** is the difference between them; a large ΔV means the cells are out of balance (fault E13).

## Graphs

History of every measured value.

1. Pick a **group** at the top: Temps, SoC · SoH, Voltage, Current · Power, Cells or Fans.
2. Pick a **range** on the right: 1 h, 24 h, 7 d, 30 d or All. The line below the buttons says which data you are seeing: 1-second data for the last hour, 10-minute data up to 30 days back, and one point per day for All.
3. **Tap the graph** for the exact time and value of every line at that point. For 10-minute and daily data it also gives the lowest and highest value in that interval; on the graph these show as a shaded band around the average line.

The legend beside the graph shows each line's colour and its lowest and highest value over the range. A gap in a line means there was no data at that time, for example while the Pi was off.

## Faults

Three tabs.

**Active.** Every fault active now, most serious first: critical, then protection, then warning. Each shows its code (E01–E19), name, severity and the time it started. While the BMS link is lost this is the last known list, shown greyed.

**Fault log.** Every fault and warning that has happened, newest first.
- Filter by severity (All, Critical, Protection, Warning) and by date (Today, 7 d, 30 d, All).
- Tap a column title (TIME, CODE, SEVERITY) to sort by it.
- **AT REPORT** is the measured value that triggered the fault, such as the cell voltage difference for E13.
- **CLEARED** is when the fault went away; an empty cell means it is still active.
- Tap a row for its details: every value at the moment of the fault and, for faults (not warnings), a graph of the 60 seconds before and after it.

**Event log.** What the monitor itself did: starts and stops, gaps while the Pi was off (and whether that was a clean stop, a crash or a power loss), BMS restarts, new BMS settings, link lost and back, and backups that failed. Filter by type.

## System

Information only; nothing to set.

- **Versions**: BMS firmware, the Pi app, the protocol, and the identity of the BMS settings in use.
- **Battery**: 4S3P LiFePO4, the rated capacity, the measured capacity (from SoH, not built yet), and the protection limits and fan curve temperatures the BMS sent.
- **Usage**: equivalent full cycles, total charge and energy in and out, and since when the monitor has been logging.
- **Pi**: uptime, whether the clock is valid (synchronised by internet time or the clock module), and the Pi's IP addresses.
- **Data**: database size against its limit, the number of stored records, and the last backup.
- **Link**: errors on the connection to the BMS: lost frames and damaged frames.

## Admin

**Logging in.** Tap the Admin tab and enter the PIN (4 to 6 digits) on the keypad. After 5 wrong PINs the keypad locks for 5 minutes. The first PIN is 0000; change it after installation.

**The session** ends when you tap **Lock**, leave the Admin page, or do not touch the screen for 2 minutes. The time left is shown next to the title.

Every action asks for confirmation first and says what it will do.

| Button | When it works | What it does |
|---|---|---|
| **Fault reset** | Only when a latched fault is active | Asks the BMS to reset the fault. The BMS decides: if the cause is still there, the fault stays. |
| **Re-enable fan** | Only when a fan was switched off because it stopped | Lets the fan run again. Not built yet. |
| **Reset SoH baseline** | After a battery replacement | Starts measuring the state of health from scratch. |
| **Shut down Pi** | Always | Stops the monitor cleanly and switches the Pi off. The BMS keeps running and the fans run at 100 % until the Pi is started again. |
| **Close application** | Always | Closes the monitor screen; the Pi stays on, so you see its desktop. The BMS keeps running. The fans keep their last speed until the monitor is started again. To start it again, restart the Pi. |
| **Change PIN** | Always | Enter the current PIN, then the new one twice. Also shows the number of wrong tries since the last login. |
| **Back up to USB** | With a USB stick in the Pi | Copies the database to the stick. A backup is also made every night at 00:05 without anyone doing anything. |
| **Export CSV to USB** | With a USB stick in the Pi | Saves measurements for a chosen range and resolution as a CSV file that opens in Excel (English or Dutch format). |
| **Service** | Always | A read-only page for service engineers: link counters, the BMS settings in detail, fans, clock and network. |

**Not active yet.** Until the monitor's API service is built (`api_server`), the screen keeps the PIN only until the app restarts, and Fault reset, Reset SoH baseline, Shut down Pi and Back up to USB show a message instead of acting. Export CSV already works.

## If something looks wrong

| You see | What it means | What to do |
|---|---|---|
| Red banner with E08 ESTOP | The emergency stop is pressed; all outputs are off. | Find out why it was pressed. Release it once it is safe. |
| Another red banner or a red value | A critical fault or a value at its protection limit. The BMS has switched off, or is about to. | Read the fault on the Faults page. Contact the person responsible for the cabinet. |
| "BMS communication lost" and greyed values | The Pi gets no data from the BMS. The BMS still protects the battery. | Check the cable between the BMS and the Pi. The screen recovers by itself when data returns. |
| "Waiting for BMS configuration" for more than a few seconds | The BMS has not sent its settings, or the Pi refused them. | See Admin → Service for the reason. Contact the firmware team. |
| The time in the status strip does not change | No new data, the same as "communication lost". | As above. |
| Fans at 100 % | A temperature fault, a fan fault (E12), or a sensor without a value. | Check the Faults page. |
