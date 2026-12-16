# Pi 4 bring-up: MCU UART and touchscreen

Status: **Draft 2026-12-01**; on the bench Pi 4 on 2026-12-16 the build and the touchscreen checks (a) to (d) passed, under the labwc desktop of the Expo set-up, not yet under cage, and the UART loopback of section 2 passed; the UART checks with the MCU wait for the MCU. Fill in section 6 as the checks are done.

The first steps on the real Raspberry Pi 4, before `bess-core` runs as a service (D5). Two checks share the same Pi:

- **The MCU UART link** (Kanban electrical card "MCU-Pi connection"): the Pi side of "Verify that Raspberry Pi receives dummy data every second", "Implement and verify packet framing, sequence numbers, and CRC" and "Test communication stability and cable disconnection/reconnection". The tool is `uart-probe` (section 3).
- **The touchscreen** (D8 reminder, DD-87, DD-89, DD-105): egui + cage on the Pi 4 with the Touch Display 2, checks (a) to (d) in section 5.

Pin numbers and the Pi configuration come from [pi-pinout.md](../design/pi-pinout.md); this page does not repeat them except where a step needs them.

## 1. Build on the Pi

Raspberry Pi OS (64-bit) with the desktop left out is enough: cage is its own compositor. Build on the Pi itself; cross-compiling is not set up.

```sh
sudo apt install -y build-essential git          # C compiler for the bundled SQLite
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # then log out and in again
git clone https://github.com/jjpreuser/Operation-Dont-blow-please.git bess
cd bess/monitor                                  # rust-toolchain.toml installs the pinned toolchain
cargo build --release --locked -p bess-core --bins   # bess-core and uart-probe
cargo build --release --locked -p bess-display       # for section 5; takes a while on a Pi 4
```

The programs land in `monitor/target/release/`. If a build stops on a missing system library, install its `-dev` package and run it again; note the package in section 6.

## 2. UART set-up on the Pi

1. Apply [pi-pinout.md](../design/pi-pinout.md) §3: `enable_uart=1` and `dtoverlay=disable-bt` in `/boot/firmware/config.txt`, and the serial console off (remove `console=serial0,115200` from `/boot/firmware/cmdline.txt`, or `raspi-config` → Interface → Serial: login shell *No*, hardware *Yes*). Reboot.
2. Check:
   - `ls -l /dev/serial0` points to `ttyAMA0` (the PL011, not `ttyS0`);
   - `groups` lists `dialout` (otherwise `sudo usermod -aG dialout $USER` and log in again);
   - `systemctl is-active serial-getty@ttyAMA0` says `inactive`.
3. **Loopback, without the MCU:** put a jumper wire from pin 8 (GPIO14 TXD) to pin 10 (GPIO15 RXD). In one terminal run `uart-probe`; in a second one run `printf 'hello\n' > /dev/ttyAMA0`. The probe shows a 6-byte read, `68 65 6C 6C 6F 0A |hello.|`, and `6 bytes skipped` (it is not a frame). That proves the Pi side alone. Remove the jumper.

   If the probe shows nothing: `pinctrl get 14,15` must say `GPIO14 = TXD0` and `GPIO15 = RXD0`, and the jumper must sit firmly on both pins (on the bench the first try read 0 bytes, every try after it passed). Pin 8 sits next to pin 6 (GND) and pin 4 (5 V): fit and remove the jumper with care, or with the Pi off.

## 3. `uart-probe`

`bess-core` drops every byte that is not a valid UART frame (protocol 0x03, UART draft V3), so dummy data or a slightly wrong frame shows nothing there. `uart-probe` shows what arrives instead. It opens the port like `bess-core` does (raw 115200 8N1) and **only listens**: it never sends HEARTBEAT, so for the MCU there is no Pi. Stop `bess-core` before using it; two readers would split the bytes between them.

```text
uart-probe [--serial DEVICE] [--no-hex] [--save FILE] [--seconds N]
uart-probe --replay FILE [--no-hex]
```

| Line | Meaning |
|---|---|
| `12.004 s   46 B  +1001 ms` | A read: time since the start, bytes, time since the previous read |
| `AA 55 03 01 … \|..U..\|` | The bytes as hex and as text (`--no-hex` leaves this out) |
| `TELEMETRY #17  CHARGING  pack 13.200 V  I -1.50 A (wire sign) …` | A valid frame, decoded with the values as sent (current negative = charging); N/A = validity bit clear (DD-41) |
| `CONFIG #0  boot 1 rev 1 … content valid (§7)` | CONFIG with the Pi's §7 content check (DD-67) |
| `rejected: 1 CRC error, 46 bytes skipped …` | What the parser threw away from this read |
| `sequence 16 -> 19: 2 frame(s) missing …` | A jump in the frame sequence number (DD-66) |
| `TELEMETRY interval 1251 ms: outside 1 s ± 10 % (S5.8)` | TELEMETRY came too early or too late; the totals give the shortest and longest interval |
| `no data for 3.0 s …` / `data again after 7.4 s` | A silence of the link timeout (S8.12) and its end |
| `no data yet: check …` | Nothing at all 5 s after the start |

Ctrl-C (or `--seconds N`) stops it and prints the totals. `--save FILE` appends every received byte to FILE; send that file with a report, and `uart-probe --replay FILE` shows it again on any PC (also on Windows: `cargo run -p bess-core --bin uart-probe -- --replay FILE`).

## 4. MCU to Pi

**Wiring** (3.3 V logic on both sides, no level shifter, never 5 V on a signal):

| Pi pin | Signal | MCU |
|---|---|---|
| 10 | GPIO15 RXD | USART TX |
| 8 | GPIO14 TXD | USART RX |
| 14 | GND | GND |

Power each board from its own supply for now; join only the grounds.

**Checks**, in the order of the "MCU-Pi connection" card:

1. **Dummy data every second.** Run `uart-probe --save dummy.bin`. Expect one read about every second (`+1000 ms`), with the dummy text readable in the right column. Unreadable bytes mean a baud rate or frame format mismatch: the MCU must send 115200 baud, 8 data bits, no parity, 1 stop bit. Nothing at all: TX and RX swapped, no common ground, or the UART not set up (section 2).
2. **Framing, sequence numbers and CRC** (UART draft V3 §3). Every frame from the MCU should give a decoded line and no `rejected:` line. What a rejection points to:
   - `CRC error`: CRC-16/CCITT-FALSE (polynomial 0x1021, start 0xFFFF, no reflection, no final XOR) over the version byte through the last payload byte, sent **low byte first**. A check value: ASCII `123456789` gives 0x29B1.
   - `wrong length`: the length byte must be exactly the payload size of that id (TELEMETRY and FAULT_UPDATE 38, CONFIG 190, RESET_ACK 13).
   - `wrong version`: byte 2 must be 0x03.
   - `unknown id`: an id the Pi does not receive (the MCU sends 0x01, 0x02, 0x20, 0x31).
   - `sequence … missing` with no rejection: the MCU's sequence number must go up by 1 for **every** frame it sends, all message types on one counter, 255 → 0.
3. **Measured NTC values** instead of dummy data: the TELEMETRY line shows the four NTCs in °C; an NTC that is not fitted or not valid shows N/A (validity bits 6–9).
4. **Stability and cable pulls.** Run `uart-probe --no-hex --save run.bin --seconds 3600 | tee run.txt` for an hour: the totals should show 0 rejected, 0 frames missing and 0 TELEMETRY intervals outside 1 s ± 10 %. That is the 1 h frame-time log of the S5.8 test (test-plan.md §2). Then pull the MCU TX wire for about 10 s and put it back: the probe shows `no data for 3.0 s` and then `data again after …`, and the frames continue with no rejected bytes after the first one.
5. **Send `run.bin` and `run.txt` to the Pi team.** A capture of frames made by the MCU's own C code is what S5.11 asks for: the Rust tests can then decode real C-generated frames instead of only the draft's examples.

When the MCU answers CONFIG_REQUEST with CONFIG and takes HEARTBEAT, the full core can take over: stop the probe and run `bess-core --db /tmp/bess.db`; it logs the link going ONLINE.

## 5. Touchscreen checks (D8 reminder)

The Touch Display 2 on the DSI connector, powered from pins 2 and 6 ([pi-pinout.md](../design/pi-pinout.md) §1). `bess-display --kiosk` still runs its own simulated MCU (DD-94), which is enough for these checks.

```sh
sudo apt install -y cage wlr-randr
cage -- ./target/release/bess-display --kiosk
```

- **(a) Touch under cage.** Tap through all six pages, the Graphs ranges and the Admin PIN keypad (PIN 0000). Every tap should land where the finger is.
- **(b) Hardware rendering.** While it runs, in a second terminal (ssh): `ps -T -p $(pidof bess-display) | grep -c llvmpipe`. `0` means the GPU (V3D) draws; any `llvmpipe` threads mean Mesa fell back to software rendering. Also note the CPU use from `top` while the Graphs page is open.
- **(c) On screen within 60 s of power-on (S7.4).** For this check only, start it at boot with console autologin (`raspi-config` → System → Boot / Auto login → Console Autologin) and these lines at the end of `~/.bash_profile`:

  ```sh
  if [ "$(tty)" = /dev/tty1 ]; then
      exec cage -- "$HOME/bess/monitor/target/release/bess-display" --kiosk
  fi
  ```

  Time from switching the power on to the Overview page with a stopwatch; Raspberry Pi says the display alone can take up to a minute to show output, so also note when the first picture appears. This is a test set-up, not the service start-up of D5 (systemd, DD-77).
- **(d) Landscape, with touch turned along (DD-102, DD-105).** The panel is natively portrait 720 × 1280. Run `cage -h`: if it lists `-r`, start `cage -r -- …` (each `-r` turns 90° clockwise); otherwise turn the output from inside the session:

  ```sh
  cage -- sh -c 'wlr-randr --output DSI-1 --transform 90 && exec ./target/release/bess-display --kiosk'
  ```

  Use `270` instead of `90` if the picture is upside down for the way the panel is mounted. Then repeat (a): if the picture is right but taps land in the wrong place, touch did not turn with it. The fix to try is a libinput calibration matrix in a udev rule, `/etc/udev/rules.d/99-touch-rotate.rules`:

  ```text
  ENV{ID_INPUT_TOUCHSCREEN}=="1", ENV{LIBINPUT_CALIBRATION_MATRIX}="0 -1 1 1 0 0"
  ```

  (`0 -1 1 1 0 0` for 90°, `0 1 0 -1 0 1` for 270°), then reboot. Write down which combination works: it goes into DD-105.

**Under the Raspberry Pi OS desktop (labwc)**, as the Expo Pi runs it (`monitor/README.md`): labwc already turns DSI-1 by 90° and maps the touchscreen to it (`mapToOutput="DSI-1"`), so no calibration matrix is needed. It also sets `mouseEmulation="yes"` for the Touch Display 2, so the app sees a mouse instead of touch. Taps work the same, but egui's default only scrolls on a drag after a real touch event, so the long pages (Faults, System) did not scroll; the page scroll area now always scrolls on a drag (bench 2026-12-16, `ui::page_scroll`).

If (a) to (d) pass, DD-87 (egui/eframe in cage) can be agreed. If they cannot be made to pass, the fallback is own drawing on the screen (trade-off T2), which is weeks more work.

## 6. Results

| Date | Check | Result | Notes (OS version, packages, settings) |
|---|---|---|---|
| 2026-12-16 | Build (section 1) | Pass | Bench Pi 4 Model B 4 GB, Raspberry Pi OS trixie 64-bit with desktop, Rust 1.98.1 from `rust-toolchain.toml`; `development` 2b522a7: `bess-core`, `uart-probe`, `bess-display` and `mcu-sim` built with `--release --locked` (rebuild over an earlier build). UART set-up of section 2 already on the card; `uart-probe` heard nothing (no MCU connected that day). |
| 2026-12-16 | Loopback (section 2) | Pass | Jumper pin 8 to pin 10, fitted with the Pi running; port free (the bench screen used a pty). Section 2 checks: `/dev/serial0` → `ttyAMA0`, `dialout` listed, `serial-getty@ttyAMA0` inactive, no `console=serial0` on the kernel command line; `pinctrl`: GPIO14 = TXD0, GPIO15 = RXD0. Without the jumper `uart-probe` heard nothing. With it: `hello` read back as `68 65 6C 6C 6F 0A`, `6 bytes skipped`, 4 runs of 4 after a first try with 0 bytes (jumper not seated yet); all 256 byte values written in one block came back the same and in order; a break on TX pulled pin 10 low with pin 8. |
| | Dummy data every second | | |
| | Framing, sequence, CRC | | |
| | NTC values | | |
| | 1 h run and cable pulls | | |
| 2026-12-16 | (a) Touch under cage | Pass under labwc; cage not tested | Touch Display 2 (Goodix GT911, DSI-1 720 × 1280) under the labwc desktop, `bess-display --kiosk --serial /dev/ttyAMA0 --demo --fallback-config` started by `~/expo.sh` (`monitor/README.md`). Every tap on the six pages, the Graphs ranges and the PIN keypad landed under the finger. Drag-to-scroll on Faults and System failed at first (labwc `mouseEmulation="yes"`, section 5) and passed after the fix (`ui::page_scroll` in `bess-display`); taps still work. "Close application" (DD-113) closed the app with exit status 0 and `~/expo.sh` did not restart it. |
| 2026-12-16 | (b) Hardware rendering | Pass | 0 `llvmpipe` threads; Mesa `libgallium` 26.2.8 with EGL (eframe `glow`). CPU over 4 min while tapping through every page and 30 s on Graphs: the app 2 % of one core, at most 6 % while changing pages; the whole Pi at most 3.4 % busy; RSS 82 to 84 MB of 3.8 GB; SoC 39 to 42 °C, `throttled=0x0`, ARM 1.8 GHz. |
| 2026-12-16 | (c) Time to screen | Pass (1 of 10 cold starts) | Clean shutdown, then USB-C in with a stopwatch: first picture (boot screen) at 17.3 s, Overview at **44.4 s** (limit 60 s, S7.4). Log: kernel 3.0 s + userspace 26.8 s; lightdm at 22.3 s, labwc 23.0 s, `bess-display` started 27.9 s after the kernel. Desktop autologin with an autostart entry, not the console autologin of this section. Slowest units: NetworkManager 9.8 s (on the path to `graphical.target`), NetworkManager-wait-online 6.9 s, cloud-init 3.8 s: room to gain if needed. Still to do: 9 more cold starts. |
| 2026-12-16 | (d) Landscape and touch | Pass under labwc | labwc output transform 90 on DSI-1 (the picture the right way up for the bench mounting) and `<touch deviceName="10-005d Goodix Capacitive TouchScreen" mapToOutput="DSI-1" mouseEmulation="yes"/>` in `~/.config/labwc/rc.xml`: touch turns with the picture, no udev calibration matrix. Under cage still to check. |
| 2026-12-16 | L3 suite on the Pi | Pass on RAM; on the SD card with `--min-within 3s` | `mcu-sim` release build, `development` with PR #42. All nine scenarios in parallel on `/tmp`: 9 of 9. On the SD card (16 GB from 2017) in parallel: 0 of 9 (start-up checks too slow); one at a time: 6 of 9, the misses all `within 1s`. With `--min-within 3s`: 8 of 9, then 9 of 9; `02-faults` alone 20 of 22. Every event was stored with the right time and values, only later than the deadline: SQLite commits on this card took 9 ms median, at most 1.36 s in a 90 s test, over 3 s now and then while a core starts or writes a snapshot. A newer A1/A2 card is needed to meet S10.5 (1 s); `mcu-sim/README.md`, "On the Pi". |
| 2026-12-16 | Clock (NTP) | Pass with timesyncd | Stock image: `systemd-timesyncd`, no chrony, no RTC. Before PR #42 the core logged `clock not valid`; after it every core logs `bess-core: clock NTP (timesyncd)` (DD-79). RTC still to check once a module is fitted. |
| 2026-12-16 | Power supply | Fail | `vcgencmd get_throttled` = `0x50000` in the afternoon (undervoltage and throttling since boot; `0x0` in the morning during (b)): the USB-C supply is too weak for the Pi with the Touch Display 2. Use the official 5.1 V 3 A supply before the cold-start and power-cut timings. |
