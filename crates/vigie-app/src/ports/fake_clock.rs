//! Fake de [`Clock`] : valeur programmable.

use std::cell::Cell;
use std::rc::Rc;

use vigie_domain::VisitTime;

use super::Clock;

pub(crate) struct FakeClock(Cell<u64>);

impl FakeClock {
    pub(crate) const fn at(millis: u64) -> Self {
        Self(Cell::new(millis))
    }

    pub(crate) fn advance(&self, millis: u64) {
        self.0.set(self.0.get().saturating_add(millis));
    }
}

impl Clock for FakeClock {
    fn now(&self) -> VisitTime {
        VisitTime::from_millis(self.0.get())
    }
}

/// Lets a test keep a handle on the clock after boxing it into a `Browser`.
impl Clock for Rc<FakeClock> {
    fn now(&self) -> VisitTime {
        FakeClock::now(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returns_programmed_time_and_advances() {
        let clock = FakeClock::at(1_000);
        assert_eq!(clock.now(), VisitTime::from_millis(1_000));
        clock.advance(250);
        assert_eq!(clock.now(), VisitTime::from_millis(1_250));
    }
}
