//! The `clock_manager` task (docs/design/architecture.md §2,
//! lifecycle.md §4; DD-31, DD-79, DD-107).
//!
//! Looks at the NTP client (chrony, else timesyncd) and the RTC at start
//! and then every [`CHECK_EVERY`], on a blocking thread (`chronyc` is a
//! separate program), and publishes
//! the [`ClockStatus`] on a `watch` for System and Service. It runs beside
//! the core, not inside [`crate::runtime::Core::run`]: the core's wall
//! clock will come from it once it gates the timestamps (DD-11), and the
//! start-up events need that before the core starts. For now the core
//! still uses [`crate::runtime::interim_clock`] (DD-99 (5)). Still to do:
//! the gate itself, the DD-31 event queue, `TIME_INVALID` and
//! `TIME_ADJUSTED`.

use crate::clock::{ClockManager, ClockReading, ClockStatus};
use jiff::Timestamp;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

/// How often the NTP client and the RTC are read.
pub const CHECK_EVERY: Duration = Duration::from_secs(10);

/// Reads the sources; blocking ([`crate::clock::read`] on the Pi, a fixed
/// reading in tests).
pub type Reader = Arc<dyn Fn() -> ClockReading + Send + Sync>;

/// Starts `clock_manager` on the current tokio runtime with the system
/// clock. It stops once every receiver is dropped.
#[must_use]
pub fn spawn(reader: Reader) -> watch::Receiver<ClockStatus> {
    let (tx, rx) = watch::channel(ClockStatus::default());
    tokio::spawn(run(
        ClockManager::new(),
        reader,
        Arc::new(Timestamp::now),
        tx,
    ));
    rx
}

/// Runs the task until every receiver of `status` is dropped. `system` is
/// the system clock.
pub async fn run(
    mut manager: ClockManager,
    reader: Reader,
    system: Arc<dyn Fn() -> Timestamp + Send + Sync>,
    status: watch::Sender<ClockStatus>,
) {
    loop {
        let read = reader.clone();
        let Ok(reading) = tokio::task::spawn_blocking(move || read()).await else {
            eprintln!("clock_manager: reading the clock sources panicked");
            return;
        };
        let new = manager.update(reading, system()).clone();
        status.send_if_modified(|old| {
            let changed = *old != new;
            *old = new;
            changed
        });
        tokio::select! {
            () = tokio::time::sleep(CHECK_EVERY) => {}
            () = status.closed() => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ClockState;
    use std::sync::Mutex;

    #[tokio::test(start_paused = true)]
    async fn publishes_each_look_and_stops_without_receivers() {
        let rtc = Arc::new(Mutex::new(None));
        let reader: Reader = {
            let rtc = rtc.clone();
            Arc::new(move || ClockReading {
                ntp: None,
                rtc: *rtc.lock().unwrap(),
            })
        };
        let t0: Timestamp = "2026-12-01T10:00:00Z".parse().unwrap();
        let start = tokio::time::Instant::now();
        let system: Arc<dyn Fn() -> Timestamp + Send + Sync> = Arc::new(move || {
            let ms = i64::try_from(start.elapsed().as_millis()).unwrap();
            crate::wallclock::add_ms(t0, ms)
        });
        let (tx, mut rx) = watch::channel(ClockStatus::default());
        let task = tokio::spawn(run(ClockManager::new(), reader, system, tx));

        rx.changed().await.unwrap();
        let s = rx.borrow_and_update().clone();
        assert_eq!(s.state, ClockState::Invalid);
        assert_eq!(s.checked, Some(t0));

        // The RTC appears: the next look, 10 s later, says so.
        *rtc.lock().unwrap() = Some(t0);
        rx.changed().await.unwrap();
        let s = rx.borrow_and_update().clone();
        assert_eq!(s.state, ClockState::RtcValid);
        assert_eq!(s.valid_since, s.checked);
        assert_eq!(s.checked, Some(crate::wallclock::add_ms(t0, 10_000)));

        drop(rx);
        task.await.unwrap();
    }
}
