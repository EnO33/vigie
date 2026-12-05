//! Fake of [`HistoryRecovery`]: scripted outcome, call count, received time.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vigie_domain::VisitTime;

use super::{History, HistoryRecovery, RecoveryError};

pub(crate) struct FakeHistoryRecovery {
    outcome: Option<Result<Box<dyn History>, RecoveryError>>,
    calls: Vec<VisitTime>,
    watched: Option<Rc<Cell<bool>>>,
    watched_at_call: Option<bool>,
}

impl FakeHistoryRecovery {
    /// The next call succeeds with `history`.
    pub(crate) fn succeeding(history: Box<dyn History>) -> Self {
        Self::scripted(Ok(history))
    }

    fn scripted(outcome: Result<Box<dyn History>, RecoveryError>) -> Self {
        Self {
            outcome: Some(outcome),
            calls: Vec::new(),
            watched: None,
            watched_at_call: None,
        }
    }

    /// Records the value of `flag` at the moment of the call.
    pub(crate) fn watching(mut self, flag: Rc<Cell<bool>>) -> Self {
        self.watched = Some(flag);
        self
    }

    /// Script the following call.
    pub(crate) fn script(&mut self, outcome: Result<Box<dyn History>, RecoveryError>) {
        self.outcome = Some(outcome);
    }

    /// Every `at` received, in order.
    pub(crate) fn calls(&self) -> &[VisitTime] {
        &self.calls
    }

    /// The watched flag as the (last) call saw it.
    pub(crate) const fn watched_at_call(&self) -> Option<bool> {
        self.watched_at_call
    }
}

impl HistoryRecovery for FakeHistoryRecovery {
    fn set_aside_and_open(&mut self, at: VisitTime) -> Result<Box<dyn History>, RecoveryError> {
        self.calls.push(at);
        self.watched_at_call = self.watched.as_ref().map(|flag| flag.get());
        self.outcome.take().unwrap_or(Err(RecoveryError::SetAside))
    }
}

/// Lets a test keep a handle after boxing the fake into a `Browser`.
impl HistoryRecovery for Rc<RefCell<FakeHistoryRecovery>> {
    fn set_aside_and_open(&mut self, at: VisitTime) -> Result<Box<dyn History>, RecoveryError> {
        self.borrow_mut().set_aside_and_open(at)
    }
}
