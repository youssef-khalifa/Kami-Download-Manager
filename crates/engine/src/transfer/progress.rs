//! Speed and time left for `downloads:progress` (API design, surface A): bytes per second over
//! a sliding window, from samples of a transfer's received count.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// The speed of one transfer, from the samples of its last `window`.
#[derive(Debug)]
pub(crate) struct Meter {
    window: Duration,
    samples: VecDeque<(Instant, u64)>,
}

impl Meter {
    pub(crate) fn new(window: Duration) -> Meter {
        Meter {
            window,
            samples: VecDeque::new(),
        }
    }

    /// Records `received` at `now` and returns bytes per second since the oldest sample of the
    /// window. 0 until there are two samples, and again after the count went down (a restart
    /// from byte 0).
    pub(crate) fn speed(&mut self, now: Instant, received: u64) -> u64 {
        if self
            .samples
            .back()
            .is_some_and(|&(_, last)| received < last)
        {
            self.samples.clear();
        }
        self.samples.push_back((now, received));
        // The oldest sample kept is the last one at or before the window's start.
        if let Some(window_start) = now.checked_sub(self.window) {
            while self
                .samples
                .get(1)
                .is_some_and(|&(time, _)| time <= window_start)
            {
                self.samples.pop_front();
            }
        }
        let Some(&(since, base)) = self.samples.front() else {
            return 0;
        };
        let elapsed = now.duration_since(since).as_secs_f64();
        if elapsed == 0.0 {
            return 0;
        }
        // Rounded to whole bytes; f64 is exact far beyond any real speed.
        ((received - base) as f64 / elapsed).round() as u64
    }
}

/// Seconds left, rounded up; `None` while the size is unknown or nothing arrives.
pub(crate) fn eta_secs(received: u64, total: Option<u64>, speed: u64) -> Option<u64> {
    let total = total?;
    (speed > 0).then(|| total.saturating_sub(received).div_ceil(speed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    const MIB: u64 = 1024 * 1024;

    fn at(start: Instant, millis: u64) -> Instant {
        start + Duration::from_millis(millis)
    }

    #[test]
    fn a_single_sample_has_no_speed_yet() {
        let start = Instant::now();
        let mut meter = Meter::new(Duration::from_secs(2));
        assert_eq!(meter.speed(start, 5 * MIB), 0);
    }

    #[test]
    fn a_steady_rate_is_measured() {
        let start = Instant::now();
        let mut meter = Meter::new(Duration::from_secs(2));
        let mut speed = 0;
        for tick in 0..=12 {
            speed = meter.speed(at(start, tick * 250), tick * MIB);
        }
        assert_eq!(speed, 4 * MIB, "1 MiB every 250 ms");
    }

    #[test]
    fn old_samples_leave_the_window() {
        let start = Instant::now();
        let mut meter = Meter::new(Duration::from_secs(2));
        // Fast for 2 s, then stalled for 3 s: the window holds only the stall.
        for tick in 0..=8 {
            meter.speed(at(start, tick * 250), tick * MIB);
        }
        let mut speed = u64::MAX;
        for tick in 9..=20 {
            speed = meter.speed(at(start, tick * 250), 8 * MIB);
        }
        assert_eq!(speed, 0);
    }

    #[test]
    fn a_restart_from_zero_starts_the_measure_again() {
        let start = Instant::now();
        let mut meter = Meter::new(Duration::from_secs(2));
        meter.speed(start, 0);
        meter.speed(at(start, 250), 3 * MIB);
        assert_eq!(meter.speed(at(start, 500), 0), 0, "no negative speed");
        assert_eq!(meter.speed(at(start, 750), MIB / 2), 2 * MIB);
    }

    #[test]
    fn the_time_left_rounds_up_and_needs_a_size_and_a_speed() {
        assert_eq!(eta_secs(0, Some(10 * MIB), 4 * MIB), Some(3));
        assert_eq!(eta_secs(2 * MIB, Some(10 * MIB), 4 * MIB), Some(2));
        assert_eq!(eta_secs(10 * MIB, Some(10 * MIB), 4 * MIB), Some(0));
        assert_eq!(eta_secs(0, None, 4 * MIB), None, "unknown size");
        assert_eq!(eta_secs(0, Some(10 * MIB), 0), None, "nothing arriving");
    }
}
