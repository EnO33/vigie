//! System clock for the visit history.

use std::time::{SystemTime, UNIX_EPOCH};

use vigie_app::ports::Clock;
use vigie_domain::VisitTime;

/// Wall clock. A time before the epoch, or one that overflows `u64` milliseconds, reads as 0.
pub(crate) struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> VisitTime {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| u64::try_from(d.as_millis()).ok())
            .unwrap_or(0);
        VisitTime::from_millis(millis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_is_non_zero_and_never_goes_back() {
        let (a, b) = (SystemClock.now(), SystemClock.now());
        assert!(a.as_millis() > 0);
        assert!(b >= a);
    }
}
