//! MCU ↔ Pi UART protocol, as specified in the firmware team's interface draft V3
//! (`Research/STM32_Pi_UART_Interface_Draft_V3.pdf`, protocol version 0x03; the
//! wire layout is the same as V2), DD-40. The CONFIG validation list is the one
//! agreed in the firmware team's review reply
//! (`Research/STM32_Pi_UART_Interface_Review_Reply.pdf`).
//!
//! Bytes in, typed messages out, and the reverse. No serial I/O and no async:
//! the `bess-core` app (docs/design/architecture.md §2) owns
//! the port, and an MCU simulator can use the same crate.
//! Values stay in wire units (10 mA, 0.1 °C, negative current = charging);
//! `bess-core` converts them to SI units once when it builds a sample (DD-72).

pub mod config;
pub mod crc;
pub mod frame;
pub mod messages;
pub mod parser;
pub mod reference;
#[cfg(feature = "sim")]
pub mod sim;
