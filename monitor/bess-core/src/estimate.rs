//! Time to full and time to empty (S8.13; docs/design/soh.md §4, DD-65).
//!
//! - Time to full = (100 % − `SoC`) × `CAP_AH` × `SoH` / |I| while charging.
//! - Time to empty = `SoC` × `CAP_AH` × `SoH` / |I| while discharging.
//!
//! `SoH` is 100 % until a baseline exists (DD-65). Nothing is shown when
//! |I| is below [`MIN_CURRENT_A`] (S8.13 test: "hidden when |I| < 0.2 A"),
//! or when `SoC`, current or capacity is not known (an invalid `SoC` gives
//! no `SoC`-derived values, firmware-requests §4a).

/// Below this current magnitude no time is shown, A.
pub const MIN_CURRENT_A: f64 = 0.2;

/// Which way the battery is heading, and how long it takes, in hours.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TimeTo {
    /// Charging: hours until 100 % `SoC`.
    Full(f64),
    /// Discharging: hours until 0 % `SoC`.
    Empty(f64),
}

impl TimeTo {
    /// The time as hh:mm, rounded to the minute (S8.13, Table B).
    #[must_use]
    pub fn hh_mm(self) -> String {
        let hours = match self {
            TimeTo::Full(h) | TimeTo::Empty(h) => h,
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a non-negative number of minutes, capped first"
        )]
        let minutes = (hours * 60.0).round().clamp(0.0, 99.0 * 60.0 + 59.0) as u32;
        format!("{:02}:{:02}", minutes / 60, minutes % 60)
    }
}

/// The S8.13 estimate. `current_a` is positive while charging (DD-72);
/// `health_pct` (`SoH`) is `None` until a baseline exists, which counts as 100 %.
#[must_use]
pub fn time_to(
    soc_pct: Option<f64>,
    current_a: Option<f64>,
    capacity_ah: Option<f64>,
    health_pct: Option<f64>,
) -> Option<TimeTo> {
    let (soc, current, capacity) = (soc_pct?, current_a?, capacity_ah?);
    if current.abs() < MIN_CURRENT_A || capacity <= 0.0 {
        return None;
    }
    let usable = capacity * health_pct.unwrap_or(100.0) / 100.0;
    let soc = soc.clamp(0.0, 100.0) / 100.0;
    Some(if current > 0.0 {
        TimeTo::Full((1.0 - soc) * usable / current)
    } else {
        TimeTo::Empty(soc * usable / -current)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::close;

    fn hours(t: Option<TimeTo>) -> f64 {
        match t {
            Some(TimeTo::Full(h) | TimeTo::Empty(h)) => h,
            None => panic!("no estimate"),
        }
    }

    #[test]
    fn charging_gives_time_to_full_by_the_formula() {
        // (100 − 64) % × 9.6 Ah × 1.0 / 8 A = 0.432 h = 00:26.
        let t = time_to(Some(64.0), Some(8.0), Some(9.6), None);
        assert!(matches!(t, Some(TimeTo::Full(_))));
        assert!(close(hours(t), 0.432));
        assert_eq!(t.unwrap().hh_mm(), "00:26");
    }

    #[test]
    fn discharging_gives_time_to_empty_with_the_soh() {
        // 50 % × 9.6 Ah × 0.9 / 2 A = 2.16 h = 02:10.
        let t = time_to(Some(50.0), Some(-2.0), Some(9.6), Some(90.0));
        assert!(matches!(t, Some(TimeTo::Empty(_))));
        assert!(close(hours(t), 2.16));
        assert_eq!(t.unwrap().hh_mm(), "02:10");
    }

    #[test]
    fn hidden_below_0_2_a_and_shown_from_0_2_a() {
        assert_eq!(time_to(Some(50.0), Some(0.19), Some(9.6), None), None);
        assert_eq!(time_to(Some(50.0), Some(-0.19), Some(9.6), None), None);
        assert!(time_to(Some(50.0), Some(0.2), Some(9.6), None).is_some());
        assert!(time_to(Some(50.0), Some(-0.2), Some(9.6), None).is_some());
    }

    #[test]
    fn nothing_without_soc_current_or_capacity() {
        assert_eq!(time_to(None, Some(8.0), Some(9.6), None), None);
        assert_eq!(time_to(Some(50.0), None, Some(9.6), None), None);
        assert_eq!(time_to(Some(50.0), Some(8.0), None, None), None);
        assert_eq!(time_to(Some(50.0), Some(8.0), Some(0.0), None), None);
    }

    #[test]
    fn full_battery_reads_zero_and_long_times_are_capped() {
        assert_eq!(
            time_to(Some(100.0), Some(8.0), Some(9.6), None)
                .unwrap()
                .hh_mm(),
            "00:00"
        );
        assert_eq!(
            time_to(Some(100.0), Some(-0.2), Some(9600.0), None)
                .unwrap()
                .hh_mm(),
            "99:59"
        );
    }
}
