//! Onglets et barre d'onglets.

use crate::{PageTitle, WebUrl};

/// Identifier of a tab, unique within one [`TabStrip`].
///
/// It can be rebuilt from a `u64` with [`TabId::from_raw`]; a rebuilt id does not prove
/// that the tab exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TabId(u64);

impl TabId {
    /// Rebuilds an id from its integer (for example one received from the interface).
    ///
    /// A rebuilt id is not a proof of existence. It may name no tab, and the operation
    /// then returns [`TabStripError::NotFound`]. It may also name a different live tab,
    /// because every [`TabStrip`] starts numbering at the same value.
    #[must_use]
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Entier sous-jacent, tel qu'attendu par [`TabId::from_raw`].
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Un onglet ouvert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    id: TabId,
    content: TabContent,
}

/// A title only exists next to an address, so a blank tab cannot carry one.
#[derive(Debug, Clone, PartialEq, Eq)]
enum TabContent {
    Blank,
    Page {
        url: WebUrl,
        title: Option<PageTitle>,
    },
}

impl Tab {
    /// Identifiant de l'onglet.
    #[must_use]
    pub const fn id(&self) -> TabId {
        self.id
    }

    /// Adresse affichée par l'onglet, `None` tant qu'il est vide.
    #[must_use]
    pub const fn url(&self) -> Option<&WebUrl> {
        match &self.content {
            TabContent::Blank => None,
            TabContent::Page { url, .. } => Some(url),
        }
    }

    /// Titre de la page, `None` tant que le moteur n'en a pas signalé.
    #[must_use]
    pub const fn title(&self) -> Option<&PageTitle> {
        match &self.content {
            TabContent::Page { title, .. } => title.as_ref(),
            TabContent::Blank => None,
        }
    }
}

/// Operations that a [`TabStrip`] refuses.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TabStripError {
    /// No tab carries this identifier.
    #[error("onglet {0:?} introuvable")]
    NotFound(TabId),
    /// Every possible identifier has been assigned.
    #[error("plus aucun identifiant d'onglet disponible")]
    IdSpaceExhausted,
    /// The tab has no page yet, so it cannot have a title.
    #[error("tab {0:?} has no page")]
    Blank(TabId),
}

/// Barre d'onglets ordonnée, avec au plus un onglet actif.
///
/// Invariant : si `active` est `Some(id)`, un onglet `id` existe.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabStrip {
    tabs: Vec<Tab>,
    active: Option<TabId>,
    next_id: u64,
}

impl TabStrip {
    /// Barre vide.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Ouvre un onglet en dernière position et l'active.
    ///
    /// # Errors
    ///
    /// [`TabStripError::IdSpaceExhausted`] si plus aucun identifiant n'est disponible.
    pub fn open(&mut self, url: WebUrl) -> Result<TabId, TabStripError> {
        self.push(TabContent::Page { url, title: None })
    }

    /// Ouvre un onglet vide (sans URL) en dernière position et l'active.
    ///
    /// # Errors
    ///
    /// [`TabStripError::IdSpaceExhausted`] si plus aucun identifiant n'est disponible.
    pub fn open_blank(&mut self) -> Result<TabId, TabStripError> {
        self.push(TabContent::Blank)
    }

    /// Records a tab's new URL. The title is kept when the new URL is same-origin with the
    /// current one (reload, fragment, `pushState`) and cleared otherwise, so a title from one
    /// origin is never shown next to an address of another.
    ///
    /// # Errors
    ///
    /// [`TabStripError::NotFound`] if the tab does not exist.
    pub fn set_url(&mut self, id: TabId, new: WebUrl) -> Result<(), TabStripError> {
        let tab = self.tab_mut(id)?;
        tab.content = match std::mem::replace(&mut tab.content, TabContent::Blank) {
            TabContent::Page { url, title } if url.same_origin(&new) => {
                TabContent::Page { url: new, title }
            }
            TabContent::Page { .. } | TabContent::Blank => TabContent::Page {
                url: new,
                title: None,
            },
        };
        Ok(())
    }

    /// Makes a tab blank again (no address, no title); no effect on a blank tab.
    ///
    /// # Errors
    ///
    /// [`TabStripError::NotFound`] if the tab does not exist.
    pub fn clear_url(&mut self, id: TabId) -> Result<(), TabStripError> {
        self.tab_mut(id)?.content = TabContent::Blank;
        Ok(())
    }

    /// Records a tab's title and returns the URL it is attached to.
    ///
    /// # Errors
    ///
    /// [`TabStripError::NotFound`] if the tab does not exist,
    /// [`TabStripError::Blank`] if it has no page yet.
    pub fn set_title(&mut self, id: TabId, new: PageTitle) -> Result<&WebUrl, TabStripError> {
        match &mut self.tab_mut(id)?.content {
            TabContent::Page { url, title } => {
                *title = Some(new);
                Ok(url)
            }
            TabContent::Blank => Err(TabStripError::Blank(id)),
        }
    }

    /// Efface le titre d'un onglet ; sans effet sur un onglet vierge.
    ///
    /// # Errors
    ///
    /// [`TabStripError::NotFound`] si l'onglet n'existe pas.
    pub fn clear_title(&mut self, id: TabId) -> Result<(), TabStripError> {
        if let TabContent::Page { title, .. } = &mut self.tab_mut(id)?.content {
            *title = None;
        }
        Ok(())
    }

    /// Ferme un onglet. S'il était actif, son voisin de droite devient actif,
    /// à défaut celui de gauche.
    ///
    /// # Errors
    ///
    /// [`TabStripError::NotFound`] si l'onglet n'existe pas.
    pub fn close(&mut self, id: TabId) -> Result<Tab, TabStripError> {
        let position = self.position(id)?;
        let closed = self.tabs.remove(position);
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(position)
                .or_else(|| position.checked_sub(1).and_then(|left| self.tabs.get(left)))
                .map(Tab::id);
        }
        Ok(closed)
    }

    /// Active un onglet existant.
    ///
    /// # Errors
    ///
    /// [`TabStripError::NotFound`] si l'onglet n'existe pas.
    pub fn activate(&mut self, id: TabId) -> Result<(), TabStripError> {
        self.position(id)?;
        self.active = Some(id);
        Ok(())
    }

    /// Onglet actif, s'il y en a un.
    #[must_use]
    pub fn active(&self) -> Option<&Tab> {
        self.active
            .and_then(|id| self.tabs.iter().find(|tab| tab.id == id))
    }

    /// Whether a tab with this id is in the strip.
    #[must_use]
    pub fn contains(&self, id: TabId) -> bool {
        self.position(id).is_ok()
    }

    /// Onglets dans l'ordre d'affichage.
    #[must_use]
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    fn push(&mut self, content: TabContent) -> Result<TabId, TabStripError> {
        let id = TabId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(TabStripError::IdSpaceExhausted)?;
        self.tabs.push(Tab { id, content });
        self.active = Some(id);
        Ok(id)
    }

    fn tab_mut(&mut self, id: TabId) -> Result<&mut Tab, TabStripError> {
        self.tabs
            .iter_mut()
            .find(|tab| tab.id == id)
            .ok_or(TabStripError::NotFound(id))
    }

    fn position(&self, id: TabId) -> Result<usize, TabStripError> {
        self.tabs
            .iter()
            .position(|tab| tab.id == id)
            .ok_or(TabStripError::NotFound(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(path: &str) -> WebUrl {
        WebUrl::parse(&format!("https://example.com/{path}")).unwrap()
    }

    #[test]
    fn debug_hides_the_tab_url() {
        let mut strip = TabStrip::new();
        let secret =
            WebUrl::parse("https://user:pw@bank.test/cb?token=SECRETWITNESS#frag").unwrap();
        strip.open(secret).unwrap();
        let out = format!("{:?}", strip.tabs());
        for witness in ["SECRETWITNESS", "bank.test", "user", "pw", "frag"] {
            assert!(!out.contains(witness), "{witness} in {out}");
        }
    }

    #[test]
    fn contains_tells_open_from_closed_and_foreign_ids() {
        let (mut strip, ids) = strip_with(&["a", "b"]);
        assert!(ids.iter().all(|id| strip.contains(*id)));
        strip.close(ids[0]).unwrap();
        assert!(!strip.contains(ids[0]));
        assert!(!strip.contains(TabId::from_raw(999)));
    }

    fn strip_with(paths: &[&str]) -> (TabStrip, Vec<TabId>) {
        let mut strip = TabStrip::new();
        let ids = paths.iter().map(|p| strip.open(url(p)).unwrap()).collect();
        (strip, ids)
    }

    fn active_id(strip: &TabStrip) -> Option<TabId> {
        strip.active().map(Tab::id)
    }

    #[test]
    fn new_strip_is_empty() {
        let strip = TabStrip::new();
        assert_eq!(strip.tabs(), []);
        assert_eq!(active_id(&strip), None);
    }

    #[test]
    fn open_appends_and_activates_with_unique_ids() {
        let (strip, ids) = strip_with(&["a", "b"]);
        assert_ne!(ids[0], ids[1]);
        assert_eq!(strip.tabs().len(), 2);
        assert_eq!(strip.tabs()[1].url(), Some(&url("b")));
        assert_eq!(active_id(&strip), Some(ids[1]));
    }

    #[test]
    fn closing_active_tab_activates_right_neighbour() {
        let (mut strip, ids) = strip_with(&["a", "b", "c"]);
        strip.activate(ids[1]).unwrap();
        let closed = strip.close(ids[1]).unwrap();
        assert_eq!(closed.id(), ids[1]);
        assert_eq!(active_id(&strip), Some(ids[2]));
    }

    #[test]
    fn closing_last_active_tab_activates_left_neighbour() {
        let (mut strip, ids) = strip_with(&["a", "b"]);
        strip.close(ids[1]).unwrap();
        assert_eq!(active_id(&strip), Some(ids[0]));
    }

    #[test]
    fn closing_inactive_tab_keeps_active() {
        let (mut strip, ids) = strip_with(&["a", "b"]);
        strip.close(ids[0]).unwrap();
        assert_eq!(active_id(&strip), Some(ids[1]));
        assert_eq!(strip.tabs().len(), 1);
    }

    #[test]
    fn closing_only_tab_leaves_no_active() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.close(ids[0]).unwrap();
        assert_eq!(active_id(&strip), None);
    }

    #[test]
    fn unknown_tab_is_reported() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.close(ids[0]).unwrap();
        assert_eq!(strip.close(ids[0]), Err(TabStripError::NotFound(ids[0])));
        assert_eq!(strip.activate(ids[0]), Err(TabStripError::NotFound(ids[0])));
    }

    #[test]
    fn activate_switches_active_tab() {
        let (mut strip, ids) = strip_with(&["a", "b"]);
        strip.activate(ids[0]).unwrap();
        assert_eq!(active_id(&strip), Some(ids[0]));
    }

    #[test]
    fn exhausted_id_space_is_an_error_not_a_panic() {
        let mut strip = TabStrip {
            next_id: u64::MAX,
            ..TabStrip::default()
        };
        assert_eq!(strip.open(url("a")), Err(TabStripError::IdSpaceExhausted));
        assert_eq!(strip.open_blank(), Err(TabStripError::IdSpaceExhausted));
        assert_eq!(strip.tabs(), []);
    }

    fn title(raw: &str) -> PageTitle {
        PageTitle::parse(raw).unwrap()
    }

    #[test]
    fn open_blank_is_active_last_and_empty() {
        let (mut strip, _) = strip_with(&["a"]);
        let id = strip.open_blank().unwrap();
        let tab = strip.tabs().last().unwrap();
        assert_eq!(tab.id(), id);
        assert_eq!(tab.url(), None);
        assert_eq!(tab.title(), None);
        assert_eq!(active_id(&strip), Some(id));
    }

    #[test]
    fn set_url_fills_blank_tab() {
        let mut strip = TabStrip::new();
        let id = strip.open_blank().unwrap();
        strip.set_url(id, url("a")).unwrap();
        assert_eq!(strip.tabs()[0].url(), Some(&url("a")));
    }

    #[test]
    fn set_url_title_follows_origin() {
        // (new URL, title expected afterwards) for a tab on https://example.com/p titled T.
        let cases = [
            ("https://example.com/p#s", true),
            ("https://example.com/q?x=1", true),
            ("https://u:p@example.com/", true),
            ("https://other.test/p", false),
            ("http://example.com/p", false),
            ("https://example.com:8443/p", false),
        ];
        for (new, keeps) in cases {
            let (mut strip, ids) = strip_with(&["p"]);
            strip.set_title(ids[0], title("T")).unwrap();
            let new = WebUrl::parse(new).unwrap();
            strip.set_url(ids[0], new.clone()).unwrap();
            assert_eq!(strip.tabs()[0].url(), Some(&new));
            let expected = keeps.then(|| title("T"));
            assert_eq!(strip.tabs()[0].title(), expected.as_ref(), "{new:?}");
        }
    }

    #[test]
    fn set_url_keeps_title_when_unchanged() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.set_title(ids[0], title("T")).unwrap();
        strip.set_url(ids[0], url("a")).unwrap();
        assert_eq!(strip.tabs()[0].title(), Some(&title("T")));
    }

    #[test]
    fn clear_url_makes_the_tab_blank() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.set_title(ids[0], title("T")).unwrap();
        strip.clear_url(ids[0]).unwrap();
        assert_eq!(strip.tabs()[0].url(), None);
        assert_eq!(strip.tabs()[0].title(), None);
        assert_eq!(strip.clear_url(ids[0]), Ok(()));
        assert_eq!(strip.tabs()[0].url(), None);
    }

    #[test]
    fn clear_url_on_unknown_tab_is_not_found() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.close(ids[0]).unwrap();
        assert_eq!(
            strip.clear_url(ids[0]),
            Err(TabStripError::NotFound(ids[0]))
        );
    }

    #[test]
    fn set_title_returns_the_url_it_is_attached_to() {
        let (mut strip, ids) = strip_with(&["a"]);
        assert_eq!(strip.set_title(ids[0], title("T")), Ok(&url("a")));
    }

    #[test]
    fn clear_title_keeps_url() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.set_title(ids[0], title("T")).unwrap();
        strip.clear_title(ids[0]).unwrap();
        assert_eq!(strip.tabs()[0].title(), None);
        assert_eq!(strip.tabs()[0].url(), Some(&url("a")));
    }

    #[test]
    fn clear_title_on_blank_tab_is_harmless() {
        let mut strip = TabStrip::new();
        let id = strip.open_blank().unwrap();
        assert_eq!(strip.clear_title(id), Ok(()));
        assert_eq!(strip.tabs()[0].url(), None);
        assert_eq!(strip.tabs()[0].title(), None);
    }

    #[test]
    fn clear_title_on_closed_tab_is_not_found() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.close(ids[0]).unwrap();
        assert_eq!(
            strip.clear_title(ids[0]),
            Err(TabStripError::NotFound(ids[0]))
        );
    }

    #[test]
    fn set_title_keeps_url() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.set_title(ids[0], title("T")).unwrap();
        assert_eq!(strip.tabs()[0].title(), Some(&title("T")));
        assert_eq!(strip.tabs()[0].url(), Some(&url("a")));
    }

    #[test]
    fn set_on_closed_tab_is_not_found() {
        let (mut strip, ids) = strip_with(&["a"]);
        strip.close(ids[0]).unwrap();
        assert_eq!(
            strip.set_url(ids[0], url("b")),
            Err(TabStripError::NotFound(ids[0]))
        );
        assert_eq!(
            strip.set_title(ids[0], title("T")),
            Err(TabStripError::NotFound(ids[0]))
        );
    }

    #[test]
    fn set_title_on_blank_tab_is_refused() {
        let mut strip = TabStrip::new();
        let id = strip.open_blank().unwrap();
        assert_eq!(
            strip.set_title(id, title("T")),
            Err(TabStripError::Blank(id))
        );
        assert_eq!(strip.tabs()[0].url(), None);
        assert_eq!(strip.tabs()[0].title(), None);
    }

    #[test]
    fn title_is_accepted_once_blank_tab_has_a_url() {
        let mut strip = TabStrip::new();
        let id = strip.open_blank().unwrap();
        strip.set_url(id, url("a")).unwrap();
        strip.set_title(id, title("T")).unwrap();
        assert_eq!(strip.tabs()[0].url(), Some(&url("a")));
        assert_eq!(strip.tabs()[0].title(), Some(&title("T")));
    }

    #[test]
    fn editing_one_tab_leaves_the_other_untouched() {
        let (mut strip, ids) = strip_with(&["a", "b"]);
        strip.set_title(ids[0], title("A")).unwrap();
        strip.set_url(ids[1], url("c")).unwrap();
        strip.set_title(ids[1], title("C")).unwrap();
        assert_eq!(strip.tabs()[0].url(), Some(&url("a")));
        assert_eq!(strip.tabs()[0].title(), Some(&title("A")));
        assert_eq!(strip.tabs()[1].url(), Some(&url("c")));
        assert_eq!(strip.tabs()[1].title(), Some(&title("C")));
    }

    #[test]
    fn unknown_id_is_not_found_before_blank() {
        let mut strip = TabStrip::new();
        strip.open_blank().unwrap();
        let id = TabId::from_raw(99);
        assert_eq!(
            strip.set_title(id, title("T")),
            Err(TabStripError::NotFound(id))
        );
    }

    #[test]
    fn raw_round_trips_for_any_value() {
        for n in [0, 1, 2, 42, u64::from(u32::MAX), u64::MAX - 1, u64::MAX] {
            assert_eq!(TabId::from_raw(n).get(), n);
        }
    }

    #[test]
    fn from_raw_of_open_tab_equals_it() {
        let (_, ids) = strip_with(&["a", "b"]);
        for id in ids {
            assert_eq!(TabId::from_raw(id.get()), id);
        }
    }

    /// Every id-taking method must refuse a forged id with `NotFound`.
    fn assert_forged_id_refused(strip: &mut TabStrip, id: TabId) {
        let err = TabStripError::NotFound(id);
        assert_eq!(strip.activate(id), Err(err.clone()));
        assert_eq!(strip.set_title(id, title("T")), Err(err.clone()));
        assert_eq!(strip.set_url(id, url("a")), Err(err.clone()));
        assert_eq!(strip.clear_url(id), Err(err.clone()));
        assert_eq!(strip.clear_title(id), Err(err.clone()));
        assert_eq!(strip.close(id), Err(err));
    }

    #[test]
    fn forged_id_on_empty_strip_is_not_found() {
        let mut strip = TabStrip::new();
        assert_forged_id_refused(&mut strip, TabId::from_raw(42));
        assert_eq!(strip, TabStrip::new());
    }

    #[test]
    fn forged_max_id_on_populated_strip_is_not_found() {
        let (mut strip, _) = strip_with(&["a", "b"]);
        let before = strip.clone();
        assert_forged_id_refused(&mut strip, TabId::from_raw(u64::MAX));
        assert_eq!(strip, before);
    }
}
