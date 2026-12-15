#!/bin/sh
# L3: builds bess-core and mcu-sim, then runs every scenario in
# mcu-sim/scenarios/ (or the ones given) at the same time, each with its own
# virtual serial port, core and database in target/l3/<scenario>/.
# Linux only (CI, WSL, the Pi). Exit status 0 when every scenario passes.
set -e
cd "$(dirname "$0")/.."
cargo build --locked -p bess-core -p mcu-sim
if [ "$#" -eq 0 ]; then
    set -- mcu-sim/scenarios/*.l3
fi
exec ./target/debug/mcu-sim run --parallel "$@"
