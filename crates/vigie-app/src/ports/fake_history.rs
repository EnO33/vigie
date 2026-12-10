//! Fake en mémoire de [`History`] : référence exécutable du contrat.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use vigie_domain::{
    HistoryEntry, HistoryEntryId, HistoryQuery, HistoryUrl, PageTitle, VisitTime, VisitUrl,
};

use super::{History, HistoryError};

/// Appel reçu par le fake.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HistoryCall {
    RecordVisit,
    SetTitle,
    Search,
    Remove,
    Clear,
}

#[derive(Default)]
pub(crate) struct FakeHistory {
    entries: Vec<HistoryEntry>,
    failure: Cell<Option<HistoryError>>,
    after_remove: Cell<Option<HistoryError>>,
    calls: RefCell<Vec<HistoryCall>>,
    dropped: Option<Rc<Cell<bool>>>,
}

impl FakeHistory {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// `flag` is set when this fake is dropped.
    pub(crate) fn with_drop_flag(mut self, flag: Rc<Cell<bool>>) -> Self {
        self.dropped = Some(flag);
        self
    }

    /// Le prochain appel, quel qu'il soit, échoue avec `error`.
    pub(crate) fn fail_next(&self, error: HistoryError) {
        self.failure.set(Some(error));
    }

    /// The call after the next `remove` fails with `error`. Armed by any `remove` that
    /// gets past `enter`, even one returning `NotFound`; consumed by the next call.
    pub(crate) fn fail_after_remove(&self, error: HistoryError) {
        self.after_remove.set(Some(error));
    }

    pub(crate) fn calls(&self) -> Vec<HistoryCall> {
        self.calls.borrow().clone()
    }

    fn entry_mut(&mut self, url: &VisitUrl) -> Option<&mut HistoryEntry> {
        self.entries
            .iter_mut()
            .find(|e| &e.url == url.as_history_url())
    }

    fn enter(&self, call: HistoryCall) -> Result<(), HistoryError> {
        self.calls.borrow_mut().push(call);
        self.failure.take().map_or(Ok(()), Err)
    }
}

impl Drop for FakeHistory {
    fn drop(&mut self) {
        if let Some(flag) = &self.dropped {
            flag.set(true);
        }
    }
}

impl History for FakeHistory {
    fn record_visit(&mut self, url: &VisitUrl, at: VisitTime) -> Result<(), HistoryError> {
        self.enter(HistoryCall::RecordVisit)?;
        if let Some(entry) = self.entry_mut(url) {
            entry.last_visit = at;
        } else {
            // Like SQLite's rowid: max + 1, so an id is reused after a removal or a clear.
            let next = self.entries.iter().map(|e| e.id.get()).max().unwrap_or(0);
            self.entries.push(HistoryEntry {
                id: HistoryEntryId::from_raw(next.saturating_add(1)),
                url: url.as_history_url().clone(),
                title: None,
                last_visit: at,
            });
        }
        Ok(())
    }

    fn set_title(&mut self, url: &VisitUrl, title: &PageTitle) -> Result<(), HistoryError> {
        self.enter(HistoryCall::SetTitle)?;
        if let Some(entry) = self.entry_mut(url) {
            entry.title = Some(title.clone());
        }
        Ok(())
    }

    fn search(
        &self,
        query: &HistoryQuery,
        limit: usize,
    ) -> Result<Vec<HistoryEntry>, HistoryError> {
        self.enter(HistoryCall::Search)?;
        let needle = query.as_str().to_ascii_lowercase();
        let mut found: Vec<HistoryEntry> = self
            .entries
            .iter()
            .filter(|e| {
                e.url.as_str().to_ascii_lowercase().contains(&needle)
                    || e.title
                        .as_ref()
                        .is_some_and(|t| t.as_str().to_ascii_lowercase().contains(&needle))
            })
            .cloned()
            .collect();
        found.sort_by_key(|e| std::cmp::Reverse((e.last_visit, e.id)));
        found.truncate(limit);
        Ok(found)
    }

    fn remove(&mut self, id: HistoryEntryId, url: &HistoryUrl) -> Result<(), HistoryError> {
        self.enter(HistoryCall::Remove)?;
        self.failure.set(self.after_remove.take());
        let before = self.entries.len();
        self.entries.retain(|e| !(e.id == id && e.url == *url));
        if self.entries.len() == before {
            return Err(HistoryError::NotFound);
        }
        Ok(())
    }

    fn clear(&mut self) -> Result<(), HistoryError> {
        self.enter(HistoryCall::Clear)?;
        self.entries.clear();
        Ok(())
    }
}

/// Lets a test keep a handle on the fake after boxing it into a `Browser`.
impl History for Rc<RefCell<FakeHistory>> {
    fn record_visit(&mut self, url: &VisitUrl, at: VisitTime) -> Result<(), HistoryError> {
        self.borrow_mut().record_visit(url, at)
    }

    fn set_title(&mut self, url: &VisitUrl, title: &PageTitle) -> Result<(), HistoryError> {
        self.borrow_mut().set_title(url, title)
    }

    fn search(
        &self,
        query: &HistoryQuery,
        limit: usize,
    ) -> Result<Vec<HistoryEntry>, HistoryError> {
        self.borrow().search(query, limit)
    }

    fn remove(&mut self, id: HistoryEntryId, url: &HistoryUrl) -> Result<(), HistoryError> {
        self.borrow_mut().remove(id, url)
    }

    fn clear(&mut self) -> Result<(), HistoryError> {
        self.borrow_mut().clear()
    }
}

#[cfg(test)]
mod tests {
    use vigie_domain::WebUrl;

    use super::*;

    fn vu(s: &str) -> VisitUrl {
        VisitUrl::new(&WebUrl::parse(s).unwrap()).unwrap()
    }

    fn hu(s: &str) -> HistoryUrl {
        HistoryUrl::from_web_url(&WebUrl::parse(s).unwrap()).unwrap()
    }

    fn q(s: &str) -> HistoryQuery {
        HistoryQuery::new(s).unwrap()
    }

    fn at(ms: u64) -> VisitTime {
        VisitTime::from_millis(ms)
    }

    #[test]
    fn hu_keeps_the_fragment() {
        assert_ne!(hu("https://a.test/x#f"), hu("https://a.test/x"));
    }

    #[test]
    fn one_entry_per_url_with_latest_visit() {
        let mut h = FakeHistory::new();
        let a = vu("https://a.example/");
        h.record_visit(&a, at(1)).unwrap();
        h.record_visit(&a, at(2)).unwrap();
        let found = h.search(&q(""), 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].last_visit, at(2));
    }

    #[test]
    fn revisit_keeps_title() {
        let mut h = FakeHistory::new();
        let a = vu("https://a.example/");
        h.record_visit(&a, at(1)).unwrap();
        h.set_title(&a, &PageTitle::parse("Rust Book").unwrap())
            .unwrap();
        h.record_visit(&a, at(2)).unwrap();
        assert_eq!(
            h.search(&q(""), 10).unwrap()[0].title,
            Some(PageTitle::parse("Rust Book").unwrap())
        );
    }

    #[test]
    fn set_title_on_absent_url_is_a_noop() {
        let mut h = FakeHistory::new();
        h.set_title(&vu("https://a.example/"), &PageTitle::parse("T").unwrap())
            .unwrap();
        assert_eq!(h.search(&q(""), 10).unwrap().len(), 0);
    }

    #[test]
    fn search_matches_url_or_title_ignoring_ascii_case() {
        let mut h = FakeHistory::new();
        let a = vu("https://a.example/");
        let b = vu("https://b.example/");
        h.record_visit(&a, at(1)).unwrap();
        h.record_visit(&b, at(2)).unwrap();
        h.set_title(&a, &PageTitle::parse("Rust Book").unwrap())
            .unwrap();
        for text in ["rust", "RUST"] {
            let found = h.search(&q(text), 10).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].url, hu("https://a.example/"));
        }
        assert_eq!(h.search(&q("B.EXAMPLE"), 10).unwrap().len(), 1);
    }

    #[test]
    fn search_treats_special_characters_literally() {
        let mut h = FakeHistory::new();
        let plain = vu("https://a.example/plain");
        let pct = vu("https://a.example/100%25");
        let us = vu("https://a.example/a_b");
        for (i, u) in (0_u64..).zip([&plain, &pct, &us]) {
            h.record_visit(u, at(i)).unwrap();
        }
        h.set_title(&plain, &PageTitle::parse("it's \\ \"q\"").unwrap())
            .unwrap();
        assert_eq!(
            h.search(&q("%"), 10).unwrap()[0].url,
            hu("https://a.example/100%25")
        );
        assert_eq!(h.search(&q("%"), 10).unwrap().len(), 1);
        assert_eq!(
            h.search(&q("_"), 10).unwrap()[0].url,
            hu("https://a.example/a_b")
        );
        assert_eq!(h.search(&q("_"), 10).unwrap().len(), 1);
        for text in ["'", "\\", "\""] {
            assert_eq!(
                h.search(&q(text), 10).unwrap()[0].url,
                hu("https://a.example/plain"),
                "{text}"
            );
        }
    }

    #[test]
    fn limit_keeps_most_recent_in_order_then_id_desc() {
        let mut h = FakeHistory::new();
        for (i, p) in (0_u64..).zip(["a", "b", "c", "d", "e"]) {
            h.record_visit(&vu(&format!("https://{p}.example/")), at(i))
                .unwrap();
        }
        let hosts: Vec<_> = h
            .search(&q(""), 3)
            .unwrap()
            .iter()
            .map(|e| e.url.host().unwrap().to_owned())
            .collect();
        assert_eq!(hosts, ["e.example", "d.example", "c.example"]);

        let mut tie = FakeHistory::new();
        tie.record_visit(&vu("https://a.example/"), at(5)).unwrap();
        tie.record_visit(&vu("https://b.example/"), at(5)).unwrap();
        assert_eq!(
            tie.search(&q(""), 10).unwrap()[0].url.host(),
            Some("b.example")
        );
    }

    #[test]
    fn remove_unknown_is_not_found_known_disappears() {
        let mut h = FakeHistory::new();
        let a = vu("https://a.example/");
        assert_eq!(
            h.remove(HistoryEntryId::from_raw(9), &hu("https://a.example/")),
            Err(HistoryError::NotFound)
        );
        h.record_visit(&a, at(1)).unwrap();
        let id = h.search(&q(""), 1).unwrap()[0].id;
        h.remove(id, &hu("https://a.example/")).unwrap();
        assert_eq!(h.search(&q(""), 10).unwrap().len(), 0);
    }

    #[test]
    fn remove_after_id_reuse_is_not_found_and_spares_the_new_entry() {
        let (a, b, c) = (
            vu("https://a.example/"),
            vu("https://b.example/"),
            vu("https://c.example/"),
        );
        let mut h = FakeHistory::new();
        h.record_visit(&a, at(1)).unwrap();
        h.record_visit(&b, at(2)).unwrap();
        let id_b = h.search(&q("b.example"), 1).unwrap()[0].id;
        h.remove(id_b, &hu("https://b.example/")).unwrap();
        h.record_visit(&c, at(3)).unwrap();
        let id_c = h.search(&q("c.example"), 1).unwrap()[0].id;
        assert_eq!(id_c, id_b, "the fake reuses ids like SQLite");
        assert_eq!(
            h.remove(id_b, &hu("https://b.example/")),
            Err(HistoryError::NotFound)
        );
        assert_eq!(h.search(&q("c.example"), 10).unwrap().len(), 1);
    }

    #[test]
    fn remove_across_clear_is_not_found_and_spares_the_new_entry() {
        let (a, b) = (vu("https://a.example/"), vu("https://b.example/"));
        let mut h = FakeHistory::new();
        h.record_visit(&a, at(1)).unwrap();
        let id_a = h.search(&q(""), 1).unwrap()[0].id;
        h.clear().unwrap();
        h.record_visit(&b, at(2)).unwrap();
        assert_eq!(
            h.remove(id_a, &hu("https://a.example/")),
            Err(HistoryError::NotFound)
        );
        assert_eq!(h.search(&q(""), 10).unwrap().len(), 1);
    }

    #[test]
    fn clear_empties_and_is_ok_on_empty() {
        let mut h = FakeHistory::new();
        h.clear().unwrap();
        h.record_visit(&vu("https://a.example/"), at(1)).unwrap();
        h.clear().unwrap();
        assert_eq!(h.search(&q(""), 10).unwrap().len(), 0);
    }

    #[test]
    fn fail_next_fails_once_and_calls_are_logged() {
        let mut h = FakeHistory::new();
        h.fail_next(HistoryError::Busy);
        assert_eq!(
            h.record_visit(&vu("https://a.example/"), at(1)),
            Err(HistoryError::Busy)
        );
        h.record_visit(&vu("https://a.example/"), at(1)).unwrap();
        h.fail_next(HistoryError::DiskFull);
        assert_eq!(h.search(&q(""), 1).unwrap_err(), HistoryError::DiskFull);
        assert_eq!(
            h.calls(),
            [
                HistoryCall::RecordVisit,
                HistoryCall::RecordVisit,
                HistoryCall::Search
            ]
        );
    }

    #[test]
    fn remove_honours_fail_next() {
        let mut h = FakeHistory::new();
        h.fail_next(HistoryError::Busy);
        assert_eq!(
            h.remove(HistoryEntryId::from_raw(1), &hu("https://a.example/")),
            Err(HistoryError::Busy)
        );
    }

    #[test]
    fn after_remove_is_armed_only_by_a_remove_that_passed_enter() {
        let mut h = FakeHistory::new();
        let a = vu("https://a.example/");
        h.record_visit(&a, at(1)).unwrap();
        h.fail_after_remove(HistoryError::DiskFull);
        h.fail_next(HistoryError::Busy);
        assert_eq!(
            h.remove(HistoryEntryId::from_raw(1), &hu("https://a.example/")),
            Err(HistoryError::Busy)
        );
        h.remove(HistoryEntryId::from_raw(1), &hu("https://a.example/"))
            .unwrap();
        assert_eq!(h.search(&q(""), 1).unwrap_err(), HistoryError::DiskFull);
    }
}
