//! System (D14 §3.5; S9.11, S10.12): a read-only list in sections, two
//! columns. What the core does not have yet (D14 §4: the state of health)
//! says so.

use super::Ctx;
use super::kit::Kit;
use bess_core::db::{BackupStatus, capacity_ah};
use bess_core::writer::DEFAULT_SOFT_LIMIT_BYTES;
use eframe::egui::{Pos2, pos2};
use jiff::tz::TimeZone;

/// Draws the page; returns its height.
#[expect(
    clippy::too_many_lines,
    reason = "one page, drawn top to bottom in screen order"
)]
pub fn show(k: &Kit, origin: Pos2, w: f32, ctx: &mut Ctx<'_>) -> f32 {
    let cw = (w - 14.0) / 2.0;
    let kv = |a: &str, b: String| (a.to_owned(), b);
    let none = || "--".to_owned();

    let identity = ctx.link.identity.map_or_else(none, |i| {
        format!("boot {} · revision {}", i.boot_counter, i.config_revision)
    });
    let versions = [
        kv(
            "Firmware",
            ctx.live
                .firmware
                .map_or_else(none, |f| format!("{f} (from CONFIG)")),
        ),
        kv(
            "Pi app",
            format!("bess-display {}", env!("CARGO_PKG_VERSION")),
        ),
        kv(
            "Protocol",
            format!("0x{:02X}", protocol::frame::PROTOCOL_VERSION),
        ),
        kv("CONFIG identity", identity),
    ];

    let config = ctx.link.config();
    let deci = |d: i16| f64::from(d) / 10.0;
    let battery = match config {
        None => vec![kv("Configuration", "waiting for CONFIG".to_owned())],
        Some(c) => vec![
            kv(
                "Configuration",
                format!(
                    "{}S{}P {}",
                    c.series_groups,
                    c.parallel_cells,
                    if c.chemistry == 1 {
                        "LiFePO4"
                    } else {
                        "unknown chemistry"
                    }
                ),
            ),
            kv("CAP_AH", format!("{:.2} Ah", capacity_ah(c))),
            kv("Measured capacity", "being measured (SoH, D11)".to_owned()),
            kv(
                "Cell trips",
                format!(
                    "over {:.2} V · under {:.2} V",
                    f64::from(c.ov_trip_mv) / 1000.0,
                    f64::from(c.uv_trip_mv) / 1000.0
                ),
            ),
            kv(
                "Current trips",
                format!(
                    "charge {:.1} A · discharge {:.1} A",
                    f64::from(c.chg_oc_ma) / 1000.0,
                    f64::from(c.dis_oc_ma) / 1000.0
                ),
            ),
            kv(
                "Temp. trips",
                format!(
                    "cell {:.0} / {:.0} · terminal {:.0} · air {:.0} °C",
                    deci(c.chg_ot_trip_deci_c),
                    deci(c.batt_ot_trip_deci_c),
                    deci(c.terminal_ot_deci_c),
                    deci(c.air_ot_deci_c)
                ),
            ),
            kv(
                "Fan curves",
                format!(
                    "battery {:.0} / {:.0} °C · air {:.0} / {:.0} °C",
                    deci(c.battery_fan_on_deci_c),
                    deci(c.battery_fan_off_deci_c),
                    deci(c.air_fan_on_deci_c),
                    deci(c.air_fan_off_deci_c)
                ),
            ),
        ],
    };

    let link = [
        kv("State", ctx.live.link.to_string()),
        kv("Outages since start", ctx.link.outages.to_string()),
        kv("Lost · CRC · framing errors", {
            let p = ctx.status.parser;
            format!(
                "{} · {} · {}",
                ctx.status.frames_lost,
                p.crc_errors,
                p.errors() - p.crc_errors
            )
        }),
    ];

    let now = ctx.now;
    let period = ctx.period();
    let tz = ctx.tz();
    let (usage, data) = match ctx.stored.usage(now, period) {
        Ok(u) => {
            let t = u.totals;
            let since = u.since.map_or_else(
                || "nothing stored yet".to_owned(),
                |s| super::local(&tz, s, "%-d %b %Y"),
            );
            #[expect(clippy::cast_precision_loss, reason = "a file size in MB")]
            let mb = |b: u64| b as f64 / 1_000_000.0;
            (
                vec![
                    kv(
                        "Equivalent full cycles",
                        t.equiv_cycles
                            .map_or_else(|| "--".to_owned(), |c| format!("{c:.1}")),
                    ),
                    kv(
                        "Charged (total)",
                        format!("{:.2} Ah · {:.1} Wh", t.ah_chg, t.wh_chg),
                    ),
                    kv(
                        "Discharged (total)",
                        format!("{:.2} Ah · {:.1} Wh", t.ah_dis, t.wh_dis),
                    ),
                    kv("Logging since", since),
                ],
                vec![
                    kv(
                        "Database",
                        format!(
                            "{:.1} MB of {:.0} MB",
                            mb(u.used_bytes),
                            mb(DEFAULT_SOFT_LIMIT_BYTES)
                        ),
                    ),
                    kv(
                        "10-min · daily · snapshots · events",
                        format!(
                            "{} · {} · {} · {}",
                            u.counts.ten_min, u.counts.daily, u.counts.snapshots, u.counts.events
                        ),
                    ),
                    kv("1 s data", "last hour (RAM)".to_owned()),
                    kv("Last backup", backup_line(&tz, &u.backup)),
                    kv("Download database", "laptop only (S10.12)".to_owned()),
                ],
            )
        }
        Err(e) => (
            vec![kv("Usage", "--".to_owned())],
            vec![kv(
                "Database",
                if e.is_empty() { "--".to_owned() } else { e },
            )],
        ),
    };

    let up = ctx.started.elapsed().as_secs();
    let pi = [
        kv(
            "Uptime",
            format!(
                "{} d {:02}:{:02}",
                up / 86_400,
                up / 3600 % 24,
                up / 60 % 60
            ),
        ),
        kv("Clock", ctx.clock_line()),
        kv("IP address", ctx.network_line()),
    ];

    let mut left = 0.0;
    for (title, rows) in [
        ("Versions", &versions[..]),
        ("Battery", &battery[..]),
        ("Link", &link[..]),
    ] {
        left += k.section(pos2(origin.x, origin.y + left), cw, title, rows);
    }
    let mut right = 0.0;
    let rx = origin.x + cw + 14.0;
    for (title, rows) in [("Usage", &usage[..]), ("Pi", &pi[..]), ("Data", &data[..])] {
        right += k.section(pos2(rx, origin.y + right), cw, title, rows);
    }
    f32::max(left, right)
}

/// The "Last backup" line (DD-48): when and where, or the newest failure
/// when it came after the last success.
fn backup_line(tz: &TimeZone, b: &BackupStatus) -> String {
    let when = |t| super::local(tz, t, "%-d %b %H:%M");
    if b.failing()
        && let Some((at, detail)) = &b.last_failure
    {
        return format!(
            "FAILED {}: {}",
            when(*at),
            detail.as_deref().unwrap_or("no reason given")
        );
    }
    match (b.last_ok, &b.target) {
        (Some(at), Some(target)) => format!("{} · {target}", when(at)),
        (Some(at), None) => when(at),
        (None, _) => "none yet".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(text: &str) -> jiff::Timestamp {
        text.parse().unwrap()
    }

    #[test]
    fn backup_line_shows_the_last_backup_or_the_newer_failure() {
        let tz = TimeZone::get("Europe/Amsterdam").unwrap();
        assert_eq!(backup_line(&tz, &BackupStatus::default()), "none yet");
        let mut b = BackupStatus {
            last_ok: Some(ts("2026-12-01T23:05:00Z")),
            target: Some("SD card /var/lib/bess/backup".into()),
            last_failure: Some((ts("2026-11-20T23:05:00Z"), Some("old".into()))),
        };
        assert_eq!(
            backup_line(&tz, &b),
            "2 Dec 00:05 · SD card /var/lib/bess/backup"
        );
        b.last_failure = Some((ts("2026-12-02T23:05:00Z"), Some("disk full".into())));
        assert_eq!(backup_line(&tz, &b), "FAILED 3 Dec 00:05: disk full");
    }
}
