//! The EMC2101 fan controller output (docs/design/fan-hardware.md §2;
//! DD-56, DD-57).
//!
//! Expo 3 build (DD-109, on `development` since DD-112): one EMC2101 per
//! fan (up to two), each with its tach on the breakout's fan header (the
//! chip's ALERT/TACH pin, not a Pi GPIO as DD-58 plans for production); the
//! dead-fan rule is in [`crate::deadfan`]. The register logic works on a
//! [`Bus`], so it runs in `cargo test` against a simulated chip; `open` gives
//! the Linux `/dev/i2c-N` bus (Linux only).
//!
//! - [`Emc2101::set_duty`] initialises the chip on its first write: it checks
//!   the product and maker IDs, bypasses spin-up and sets PWM ≈ 5.8 kHz with
//!   62 steps ([`PWM_F`], [`PWM_D`], `CLK_OVR`), host control (`PROG`) and
//!   the ALERT/TACH pin as tach input (`ALT_TCH`).
//! - Every write is read back (Configuration, Fan Configuration, PWM
//!   Frequency and Fan Setting). A mismatch means the chip was reset (brown-out, re-plugged
//!   cable): it is initialised again and the duty written again, reported as
//!   [`Written::Reinitialised`] (`FAN_CTRL_RESET`, DD-57).
//! - A failed write leaves the chip marked uninitialised, so the next write
//!   starts with the initialisation.
//! - [`Emc2101::read_rpm`] reads the tach count: rpm = 5 400 000 / count
//!   (2 pulses/rev), `0xFFFF` = stopped (0 rpm).

use std::fmt;
use std::io;

/// The EMC2101's fixed `SMBus` address (DD-86).
pub const ADDRESS: u16 = 0x4C;

/// Registers (EMC2101 datasheet rev 2.54).
pub mod reg {
    /// Configuration.
    pub const CONFIG: u8 = 0x03;
    /// Tach reading, low byte.
    pub const TACH_LSB: u8 = 0x46;
    /// Tach reading, high byte.
    pub const TACH_MSB: u8 = 0x47;
    /// Fan configuration.
    pub const FAN_CONFIG: u8 = 0x4A;
    /// Fan spin-up configuration.
    pub const SPIN_UP: u8 = 0x4B;
    /// Fan setting (the duty).
    pub const FAN_SETTING: u8 = 0x4C;
    /// PWM frequency.
    pub const PWM_FREQUENCY: u8 = 0x4D;
    /// PWM frequency divide.
    pub const PWM_DIVIDE: u8 = 0x4E;
    /// Product id.
    pub const PRODUCT_ID: u8 = 0xFD;
    /// Manufacturer id.
    pub const MANUFACTURER_ID: u8 = 0xFE;
}

/// Configuration: `ALT_TCH` (bit 2), so the ALERT/TACH pin is the tach
/// input; the other bits at their defaults.
pub const CONFIG_VALUE: u8 = 0b0000_0100;
/// Fan Configuration: `PROG` (bit 5, Fan Setting written directly) and
/// `CLK_OVR` (bit 2, `PWM_D` used); `POLARITY` 0 (non-inverted), tach bits 0.
pub const FAN_CONFIG_VALUE: u8 = 0b0010_0100;
/// PWM Frequency register: 31, so 62 steps of 1.61 % (DD-57).
pub const PWM_F: u8 = 31;
/// PWM Frequency Divide: 1, so 360 kHz / (2 × 31) ≈ 5.8 kHz (DD-57).
pub const PWM_D: u8 = 1;
/// Spin-up bypassed: the Pi sets the duty itself (DD-57).
pub const SPIN_UP_VALUE: u8 = 0x00;
/// Product IDs of the EMC2101 (0x16) and the EMC2101-R (0x28), and 0x26:
/// not in the datasheet, but one Expo 3 breakout reads 0x26 on every read
/// (maker 0x5D, revision 0x01) and works as an EMC2101 (settings read back,
/// tach follows the duty; bench test 2026-12-10).
pub const PRODUCT_IDS: [u8; 3] = [0x16, 0x26, 0x28];
/// SMSC / Microchip.
pub const MANUFACTURER: u8 = 0x5D;
/// Tach count to rpm: 5 400 000 / count, for a fan with 2 pulses/rev
/// (DD-61).
pub const RPM_NUMERATOR: u32 = 5_400_000;
/// The tach count of a stopped fan (or one too slow to measure).
pub const TACH_STOPPED: u16 = 0xFFFF;

/// The fan speed for a tach `count`: 0 for a stopped fan ([`TACH_STOPPED`])
/// or a count of 0, otherwise [`RPM_NUMERATOR`] / count, at most
/// `u16::MAX`.
#[must_use]
pub fn rpm_for(count: u16) -> u16 {
    if count == TACH_STOPPED || count == 0 {
        return 0;
    }
    u16::try_from(RPM_NUMERATOR / u32::from(count)).unwrap_or(u16::MAX)
}

/// The Fan Setting for `duty_pct` (S6.2): duty × 2·[`PWM_F`] / 100,
/// rounded to the nearest step, half up (± 0.81 %, DD-57). Above 100 %
/// counts as 100 %.
#[must_use]
pub fn setting_for(duty_pct: u8) -> u8 {
    let steps = 2 * u32::from(PWM_F);
    let duty = u32::from(duty_pct.min(100));
    // round(duty × steps / 100), half up.
    u8::try_from((duty * steps * 2 + 100) / 200).unwrap_or(2 * PWM_F)
}

/// One register access on the I2C bus to the chip at [`ADDRESS`].
pub trait Bus {
    /// Reads one register.
    ///
    /// # Errors
    ///
    /// The bus transfer fails (no chip, no ACK, cable loose).
    fn read(&mut self, register: u8) -> io::Result<u8>;

    /// Writes one register.
    ///
    /// # Errors
    ///
    /// As [`Bus::read`].
    fn write(&mut self, register: u8, value: u8) -> io::Result<()>;
}

/// What a successful [`Emc2101::set_duty`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Written {
    /// The duty was written and read back.
    Written,
    /// The chip was (re)initialised first: the first write, after a failed
    /// one, or after the read-back found it reset (`FAN_CTRL_RESET`, DD-57).
    Reinitialised,
}

/// Why the chip is not driven.
#[derive(Debug)]
pub enum Error {
    /// The bus transfer failed.
    Bus(io::Error),
    /// Another chip answers at [`ADDRESS`].
    NotEmc2101 {
        /// The product id read.
        product: u8,
        /// The manufacturer id read.
        maker: u8,
    },
    /// A register does not hold what was just written, also after a new
    /// initialisation.
    ReadBack {
        /// The register.
        register: u8,
        /// The value written.
        wrote: u8,
        /// The value read back.
        read: u8,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Bus(e) => write!(f, "I2C: {e}"),
            Error::NotEmc2101 { product, maker } => write!(
                f,
                "no EMC2101 at {ADDRESS:#04x}: product {product:#04x}, maker {maker:#04x}"
            ),
            Error::ReadBack {
                register,
                wrote,
                read,
            } => write!(
                f,
                "register {register:#04x} reads {read:#04x} after writing {wrote:#04x}"
            ),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        Error::Bus(e)
    }
}

/// One EMC2101 driving one fan.
#[derive(Debug)]
pub struct Emc2101<B> {
    bus: B,
    /// The chip holds this build's settings (set after an initialisation,
    /// cleared by a failure).
    ready: bool,
}

impl<B: Bus> Emc2101<B> {
    /// A chip on `bus`, not touched until the first [`Emc2101::set_duty`].
    pub fn new(bus: B) -> Emc2101<B> {
        Emc2101 { bus, ready: false }
    }

    /// The bus, for tests.
    pub fn bus(&self) -> &B {
        &self.bus
    }

    /// Writes `duty_pct` (0–100 %) and reads it back, initialising the
    /// chip first when needed.
    ///
    /// # Errors
    ///
    /// The bus fails, the chip is no EMC2101, or a register does not hold
    /// its value after a new initialisation. The next call starts with the
    /// initialisation again.
    pub fn set_duty(&mut self, duty_pct: u8) -> Result<Written, Error> {
        let result = self.try_set(duty_pct);
        if result.is_err() {
            self.ready = false;
        }
        result
    }

    fn try_set(&mut self, duty_pct: u8) -> Result<Written, Error> {
        let setting = setting_for(duty_pct);
        let mut done = Written::Written;
        if !self.ready {
            self.init()?;
            done = Written::Reinitialised;
        }
        self.bus.write(reg::FAN_SETTING, setting)?;
        if self.check(setting)?.is_some() {
            // Reset since the last write: settings back to the defaults.
            self.init()?;
            self.bus.write(reg::FAN_SETTING, setting)?;
            if let Some((register, wrote, read)) = self.check(setting)? {
                return Err(Error::ReadBack {
                    register,
                    wrote,
                    read,
                });
            }
            done = Written::Reinitialised;
        }
        Ok(done)
    }

    /// Reads the fan speed from the tach count, LSB first (reading the LSB
    /// latches the MSB).
    ///
    /// # Errors
    ///
    /// The bus fails. The next [`Emc2101::set_duty`] then starts with the
    /// initialisation again.
    pub fn read_rpm(&mut self) -> Result<u16, Error> {
        let result = self.try_read_rpm();
        if result.is_err() {
            self.ready = false;
        }
        result
    }

    fn try_read_rpm(&mut self) -> Result<u16, Error> {
        let lsb = self.bus.read(reg::TACH_LSB)?;
        let msb = self.bus.read(reg::TACH_MSB)?;
        Ok(rpm_for(u16::from_le_bytes([lsb, msb])))
    }

    /// The first register that does not hold this build's value, as
    /// (register, expected, read).
    fn check(&mut self, setting: u8) -> Result<Option<(u8, u8, u8)>, Error> {
        for (register, expected) in [
            (reg::CONFIG, CONFIG_VALUE),
            (reg::FAN_CONFIG, FAN_CONFIG_VALUE),
            (reg::PWM_FREQUENCY, PWM_F),
            (reg::FAN_SETTING, setting),
        ] {
            let read = self.bus.read(register)?;
            if read != expected {
                return Ok(Some((register, expected, read)));
            }
        }
        Ok(None)
    }

    fn init(&mut self) -> Result<(), Error> {
        let product = self.bus.read(reg::PRODUCT_ID)?;
        let maker = self.bus.read(reg::MANUFACTURER_ID)?;
        if !PRODUCT_IDS.contains(&product) || maker != MANUFACTURER {
            return Err(Error::NotEmc2101 { product, maker });
        }
        self.bus.write(reg::SPIN_UP, SPIN_UP_VALUE)?;
        self.bus.write(reg::PWM_FREQUENCY, PWM_F)?;
        self.bus.write(reg::PWM_DIVIDE, PWM_D)?;
        self.bus.write(reg::FAN_CONFIG, FAN_CONFIG_VALUE)?;
        self.bus.write(reg::CONFIG, CONFIG_VALUE)?;
        self.ready = true;
        Ok(())
    }
}

/// The Linux I2C bus `/dev/i2c-N` with the EMC2101 address selected.
#[cfg(target_os = "linux")]
#[derive(Debug)]
pub struct LinuxBus {
    file: std::fs::File,
}

#[cfg(target_os = "linux")]
impl Bus for LinuxBus {
    fn read(&mut self, register: u8) -> io::Result<u8> {
        use std::io::{Read, Write};
        self.file.write_all(&[register])?;
        let mut value = [0u8];
        self.file.read_exact(&mut value)?;
        Ok(value[0])
    }

    fn write(&mut self, register: u8, value: u8) -> io::Result<()> {
        use std::io::Write;
        self.file.write_all(&[register, value])
    }
}

/// Opens `device` (for example `/dev/i2c-1`) and selects [`ADDRESS`].
///
/// # Errors
///
/// The device cannot be opened, or the kernel refuses the address.
#[cfg(target_os = "linux")]
pub fn open(device: &std::path::Path) -> io::Result<Emc2101<LinuxBus>> {
    use rustix::fs::{Mode, OFlags};
    use rustix::ioctl::{IntegerSetter, Opcode, ioctl};
    /// `I2C_SLAVE` from `linux/i2c-dev.h`: the address of the next transfers.
    const I2C_SLAVE: Opcode = 0x0703;
    let fd = rustix::fs::open(device, OFlags::RDWR | OFlags::CLOEXEC, Mode::empty())?;
    // SAFETY: I2C_SLAVE takes the 7-bit address as an integer argument, and
    // ADDRESS (0x4C) is a valid 7-bit address.
    unsafe {
        ioctl(
            &fd,
            IntegerSetter::<I2C_SLAVE>::new_usize(usize::from(ADDRESS)),
        )?;
    }
    Ok(Emc2101::new(LinuxBus {
        file: std::fs::File::from(fd),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A simulated EMC2101: 256 registers, a log of the writes, and
    /// switches for a dead bus or a reset.
    struct Chip {
        regs: [u8; 256],
        writes: Vec<(u8, u8)>,
        reads: Vec<u8>,
        dead: bool,
        /// Registers that ignore writes (a stuck chip).
        stuck: Option<u8>,
    }

    impl Chip {
        fn new() -> Chip {
            let mut chip = Chip {
                regs: [0; 256],
                writes: Vec::new(),
                reads: Vec::new(),
                dead: false,
                stuck: None,
            };
            chip.power_up();
            chip
        }

        /// The datasheet defaults that matter here.
        fn power_up(&mut self) {
            self.regs[usize::from(reg::CONFIG)] = 0x00;
            self.regs[usize::from(reg::TACH_LSB)] = 0xFF;
            self.regs[usize::from(reg::TACH_MSB)] = 0xFF;
            self.regs[usize::from(reg::FAN_CONFIG)] = 0x20;
            self.regs[usize::from(reg::SPIN_UP)] = 0x3F;
            self.regs[usize::from(reg::FAN_SETTING)] = 0x00;
            self.regs[usize::from(reg::PWM_FREQUENCY)] = 0x17;
            self.regs[usize::from(reg::PWM_DIVIDE)] = 0x01;
            self.regs[usize::from(reg::PRODUCT_ID)] = 0x16;
            self.regs[usize::from(reg::MANUFACTURER_ID)] = 0x5D;
        }
    }

    impl Bus for Chip {
        fn read(&mut self, register: u8) -> io::Result<u8> {
            if self.dead {
                return Err(io::Error::other("no ACK"));
            }
            self.reads.push(register);
            Ok(self.regs[usize::from(register)])
        }

        fn write(&mut self, register: u8, value: u8) -> io::Result<()> {
            if self.dead {
                return Err(io::Error::other("no ACK"));
            }
            self.writes.push((register, value));
            if self.stuck != Some(register) {
                self.regs[usize::from(register)] = value;
            }
            Ok(())
        }
    }

    fn reg_of(emc: &Emc2101<Chip>, register: u8) -> u8 {
        emc.bus().regs[usize::from(register)]
    }

    #[test]
    fn duty_maps_to_62_steps_rounded_half_up() {
        assert_eq!(setting_for(0), 0);
        assert_eq!(setting_for(100), 62);
        assert_eq!(setting_for(50), 31);
        assert_eq!(setting_for(30), 19); // 18.6
        assert_eq!(setting_for(65), 40); // 40.3
        assert_eq!(setting_for(1), 1); // 0.62
        assert_eq!(setting_for(250), 62);
        // Every duty lands within half a step (0.81 %) of the request (S6.2).
        for duty in 0..=100u8 {
            let got = f64::from(setting_for(duty)) * 100.0 / 62.0;
            assert!((got - f64::from(duty)).abs() <= 0.81, "{duty} % -> {got}");
        }
    }

    #[test]
    fn the_first_write_initialises_the_chip() {
        let mut emc = Emc2101::new(Chip::new());
        assert_eq!(emc.set_duty(30).unwrap(), Written::Reinitialised);
        assert_eq!(reg_of(&emc, reg::CONFIG), CONFIG_VALUE);
        assert_eq!(reg_of(&emc, reg::FAN_CONFIG), FAN_CONFIG_VALUE);
        assert_eq!(reg_of(&emc, reg::SPIN_UP), SPIN_UP_VALUE);
        assert_eq!(reg_of(&emc, reg::PWM_FREQUENCY), PWM_F);
        assert_eq!(reg_of(&emc, reg::PWM_DIVIDE), PWM_D);
        assert_eq!(reg_of(&emc, reg::FAN_SETTING), 19);
        // The settings go in before the duty.
        assert_eq!(emc.bus().writes.last(), Some(&(reg::FAN_SETTING, 19)));
    }

    #[test]
    fn later_writes_only_set_the_duty() {
        let mut emc = Emc2101::new(Chip::new());
        emc.set_duty(30).unwrap();
        let before = emc.bus().writes.len();
        assert_eq!(emc.set_duty(100).unwrap(), Written::Written);
        assert_eq!(emc.bus().writes[before..], [(reg::FAN_SETTING, 62)]);
        assert_eq!(emc.set_duty(0).unwrap(), Written::Written);
        assert_eq!(reg_of(&emc, reg::FAN_SETTING), 0);
    }

    #[test]
    fn a_reset_chip_is_initialised_again() {
        let mut emc = Emc2101::new(Chip::new());
        emc.set_duty(65).unwrap();
        emc.bus.power_up(); // brown-out: back to the defaults
        assert_eq!(emc.set_duty(65).unwrap(), Written::Reinitialised);
        assert_eq!(reg_of(&emc, reg::FAN_CONFIG), FAN_CONFIG_VALUE);
        assert_eq!(reg_of(&emc, reg::PWM_FREQUENCY), PWM_F);
        assert_eq!(reg_of(&emc, reg::FAN_SETTING), 40);
        assert_eq!(emc.set_duty(65).unwrap(), Written::Written);
    }

    #[test]
    fn a_dead_bus_fails_and_recovers_with_a_new_initialisation() {
        let mut emc = Emc2101::new(Chip::new());
        emc.set_duty(30).unwrap();
        emc.bus.dead = true;
        assert!(matches!(emc.set_duty(50), Err(Error::Bus(_))));
        // Cable back, chip re-plugged (defaults).
        emc.bus.dead = false;
        emc.bus.power_up();
        assert_eq!(emc.set_duty(50).unwrap(), Written::Reinitialised);
        assert_eq!(reg_of(&emc, reg::FAN_SETTING), 31);
        assert_eq!(reg_of(&emc, reg::FAN_CONFIG), FAN_CONFIG_VALUE);
    }

    #[test]
    fn another_chip_at_the_address_is_refused() {
        let mut chip = Chip::new();
        chip.regs[usize::from(reg::PRODUCT_ID)] = 0x42;
        let mut emc = Emc2101::new(chip);
        let err = emc.set_duty(30).unwrap_err();
        assert!(matches!(
            err,
            Error::NotEmc2101 {
                product: 0x42,
                maker: 0x5D
            }
        ));
        assert!(err.to_string().contains("no EMC2101"), "{err}");
        // Nothing was written to it.
        assert!(emc.bus().writes.is_empty());
    }

    #[test]
    fn the_emc2101_r_is_accepted() {
        let mut chip = Chip::new();
        chip.regs[usize::from(reg::PRODUCT_ID)] = 0x28;
        let mut emc = Emc2101::new(chip);
        assert_eq!(emc.set_duty(30).unwrap(), Written::Reinitialised);
    }

    #[test]
    fn the_0x26_breakout_is_accepted() {
        let mut chip = Chip::new();
        chip.regs[usize::from(reg::PRODUCT_ID)] = 0x26;
        let mut emc = Emc2101::new(chip);
        assert_eq!(emc.set_duty(30).unwrap(), Written::Reinitialised);
        assert_eq!(reg_of(&emc, reg::FAN_SETTING), 19);
    }

    #[test]
    fn a_register_that_keeps_its_value_is_an_error() {
        let mut chip = Chip::new();
        chip.stuck = Some(reg::FAN_SETTING);
        let mut emc = Emc2101::new(chip);
        let err = emc.set_duty(100).unwrap_err();
        assert!(
            matches!(
                err,
                Error::ReadBack {
                    register: reg::FAN_SETTING,
                    wrote: 62,
                    read: 0
                }
            ),
            "{err}"
        );
        // The next write starts with the initialisation again.
        emc.bus.stuck = None;
        assert_eq!(emc.set_duty(100).unwrap(), Written::Reinitialised);
    }

    #[test]
    fn tach_count_maps_to_rpm() {
        assert_eq!(rpm_for(TACH_STOPPED), 0);
        assert_eq!(rpm_for(0), 0);
        assert_eq!(rpm_for(2700), 2000);
        assert_eq!(rpm_for(4500), 1200);
        assert_eq!(rpm_for(5400), 1000);
        // Too fast to be a fan (noise): capped, no overflow.
        assert_eq!(rpm_for(83), 65_060);
        assert_eq!(rpm_for(82), u16::MAX);
        assert_eq!(rpm_for(1), u16::MAX);
    }

    #[test]
    fn the_rpm_is_read_lsb_first() {
        let mut emc = Emc2101::new(Chip::new());
        emc.set_duty(50).unwrap();
        // 0xFFFF at power-up: stopped.
        assert_eq!(emc.read_rpm().unwrap(), 0);
        let [lsb, msb] = 2700u16.to_le_bytes();
        emc.bus.regs[usize::from(reg::TACH_LSB)] = lsb;
        emc.bus.regs[usize::from(reg::TACH_MSB)] = msb;
        emc.bus.reads.clear();
        assert_eq!(emc.read_rpm().unwrap(), 2000);
        assert_eq!(emc.bus().reads, [reg::TACH_LSB, reg::TACH_MSB]);
    }

    #[test]
    fn a_cleared_tach_input_is_set_again() {
        let mut emc = Emc2101::new(Chip::new());
        emc.set_duty(50).unwrap();
        emc.bus.regs[usize::from(reg::CONFIG)] = 0x00;
        assert_eq!(emc.set_duty(50).unwrap(), Written::Reinitialised);
        assert_eq!(reg_of(&emc, reg::CONFIG), CONFIG_VALUE);
    }

    #[test]
    fn a_failed_rpm_read_initialises_the_chip_on_the_next_write() {
        let mut emc = Emc2101::new(Chip::new());
        emc.set_duty(50).unwrap();
        emc.bus.dead = true;
        assert!(matches!(emc.read_rpm(), Err(Error::Bus(_))));
        emc.bus.dead = false;
        assert_eq!(emc.set_duty(50).unwrap(), Written::Reinitialised);
        assert_eq!(emc.set_duty(50).unwrap(), Written::Written);
    }
}
