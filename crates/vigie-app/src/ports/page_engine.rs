//! Port `PageEngine` : la couture derrière laquelle le moteur de rendu reste remplaçable
//! (ADR-0005). Aucun type de moteur n'apparaît ici.

use vigie_domain::{PageTitle, TabId, WebUrl};

/// Pilote les vues de pages web, une par onglet.
///
/// Tous les appels se font sur le thread principal uniquement.
pub trait PageEngine {
    /// Crée la vue d'un onglet.
    ///
    /// # Errors
    ///
    /// [`PageEngineError::ViewAlreadyExists`] si la vue existe déjà,
    /// [`PageEngineError::Engine`] si le moteur échoue.
    fn create_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;

    /// Charge une adresse dans la vue d'un onglet.
    ///
    /// # Errors
    ///
    /// [`PageEngineError::UnknownView`] si la vue n'existe pas,
    /// [`PageEngineError::Engine`] si le moteur échoue.
    fn load(&mut self, tab: TabId, url: &WebUrl) -> Result<(), PageEngineError>;

    /// Navigue d'un pas dans l'historique de la vue.
    ///
    /// # Errors
    ///
    /// [`PageEngineError::UnknownView`] si la vue n'existe pas,
    /// [`PageEngineError::Engine`] si le moteur échoue.
    fn history(&mut self, tab: TabId, step: HistoryStep) -> Result<(), PageEngineError>;

    /// Recharge la page courante de la vue.
    ///
    /// # Errors
    ///
    /// [`PageEngineError::UnknownView`] si la vue n'existe pas,
    /// [`PageEngineError::Engine`] si le moteur échoue.
    fn reload(&mut self, tab: TabId) -> Result<(), PageEngineError>;

    /// Détruit la vue d'un onglet.
    ///
    /// # Errors
    ///
    /// [`PageEngineError::UnknownView`] si la vue n'existe pas,
    /// [`PageEngineError::Engine`] si le moteur échoue.
    fn close_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;

    /// Affiche la vue d'un onglet. Une vue naît masquée : rien n'apparaît avant cet appel.
    ///
    /// # Errors
    ///
    /// [`PageEngineError::UnknownView`] si la vue n'existe pas,
    /// [`PageEngineError::Engine`] si le moteur échoue.
    fn show_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;

    /// Masque la vue d'un onglet.
    ///
    /// # Errors
    ///
    /// [`PageEngineError::UnknownView`] si la vue n'existe pas,
    /// [`PageEngineError::Engine`] si le moteur échoue.
    fn hide_view(&mut self, tab: TabId) -> Result<(), PageEngineError>;

    /// Fixe la zone occupée par les pages ; elle s'applique aux vues existantes et futures.
    ///
    /// # Errors
    ///
    /// [`PageEngineError::Engine`] si le moteur échoue.
    fn set_page_area(&mut self, area: PageArea) -> Result<(), PageEngineError>;
}

/// Rectangle occupé par les pages, en pixels. Invariant : largeur et hauteur non nulles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageArea {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

impl PageArea {
    /// # Errors
    ///
    /// [`PageAreaError::Empty`] si la largeur ou la hauteur est nulle.
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Result<Self, PageAreaError> {
        if width == 0 || height == 0 {
            return Err(PageAreaError::Empty);
        }
        Ok(Self {
            x,
            y,
            width,
            height,
        })
    }

    /// Abscisse du bord gauche.
    #[must_use]
    pub const fn x(&self) -> u32 {
        self.x
    }

    /// Ordonnée du bord haut.
    #[must_use]
    pub const fn y(&self) -> u32 {
        self.y
    }

    /// Largeur.
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Hauteur.
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }
}

/// Zone ou fenêtre inutilisable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum PageAreaError {
    /// Largeur ou hauteur nulle.
    #[error("zone vide")]
    Empty,
    /// Trop étroite pour laisser de la place aux pages à côté de la barre.
    #[error("fenêtre trop étroite : {width} px")]
    TooNarrow {
        /// Largeur fournie.
        width: u32,
    },
}

/// Pas dans l'historique. Le rechargement n'en est pas un : voir [`PageEngine::reload`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryStep {
    /// Page précédente.
    Back,
    /// Page suivante.
    Forward,
}

/// Événement émis par le moteur à propos d'une vue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageEvent {
    /// Onglet concerné.
    pub tab: TabId,
    /// Ce qui s'est passé.
    pub kind: PageEventKind,
}

/// Nature d'un [`PageEvent`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageEventKind {
    /// Un chargement commence.
    LoadStarted,
    /// Un chargement se termine.
    LoadFinished,
    /// Le titre de la page a changé.
    TitleChanged(PageTitle),
    /// The page title became empty (or empty once cleaned): fall back to the host.
    TitleCleared,
    /// The page address changed. Emitted on every main-frame load commit, so it can repeat the
    /// current address (reload); deduplicated for same-document changes.
    UrlChanged(WebUrl),
    /// The main frame committed a document whose address is not a web URL (`about:blank`): the
    /// tab has no address any more.
    UrlCleared,
    /// Le processus de rendu a été perdu.
    RendererLost,
    /// La page demande une nouvelle fenêtre (adresse éventuelle).
    NewWindowRequested(Option<WebUrl>),
    /// La vue s'est fermée d'elle-même (`window.close()`).
    ViewClosed,
}

/// Échecs du moteur de pages.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PageEngineError {
    /// Aucune vue ne porte cet identifiant.
    #[error("vue {0:?} inconnue")]
    UnknownView(TabId),
    /// Une vue existe déjà pour cet identifiant.
    #[error("vue {0:?} déjà créée")]
    ViewAlreadyExists(TabId),
    /// The view has no history entry in the requested direction (nothing to go back or forward to).
    #[error("no history entry for {1:?} on view {0:?}")]
    NoHistoryEntry(TabId, HistoryStep),
    /// Échec rapporté par le moteur.
    #[error("échec du moteur : {reason}")]
    Engine {
        /// Explication du moteur, sans donnée de page sensible.
        reason: String,
    },
}

#[cfg(test)]
mod tests {
    use vigie_domain::TabStrip;

    use super::*;
    use crate::ports::fake_page_engine::{EngineCall, FakePageEngine};

    fn url() -> WebUrl {
        WebUrl::parse("https://example.org").unwrap()
    }

    fn tab() -> TabId {
        TabStrip::new().open(url()).unwrap()
    }

    #[test]
    fn second_create_view_fails() {
        let t = tab();
        let mut fake = FakePageEngine::default();
        let engine: &mut dyn PageEngine = &mut fake;
        engine.create_view(t).unwrap();
        assert_eq!(
            engine.create_view(t),
            Err(PageEngineError::ViewAlreadyExists(t))
        );
    }

    #[test]
    fn calls_on_missing_view_fail() {
        let t = tab();
        let u = url();
        let mut fake = FakePageEngine::default();
        let unknown = Err(PageEngineError::UnknownView(t));
        assert_eq!(fake.load(t, &u), unknown);
        assert_eq!(fake.history(t, HistoryStep::Back), unknown);
        assert_eq!(fake.reload(t), unknown);
        assert_eq!(fake.close_view(t), unknown);
    }

    #[test]
    fn fake_can_refuse_a_history_step() {
        let t = tab();
        let mut fake = FakePageEngine::default();
        fake.create_view(t).unwrap();
        fake.refuse_next_history();
        assert_eq!(
            fake.history(t, HistoryStep::Forward),
            Err(PageEngineError::NoHistoryEntry(t, HistoryStep::Forward))
        );
        assert_eq!(fake.history(t, HistoryStep::Forward), Ok(()));
    }

    #[test]
    fn journal_keeps_call_order() {
        let t = tab();
        let u = url();
        let mut fake = FakePageEngine::default();
        fake.create_view(t).unwrap();
        fake.load(t, &u).unwrap();
        fake.history(t, HistoryStep::Back).unwrap();
        fake.reload(t).unwrap();
        fake.close_view(t).unwrap();
        assert_eq!(
            fake.calls,
            vec![
                EngineCall::CreateView(t),
                EngineCall::Load(t, u),
                EngineCall::History(t, HistoryStep::Back),
                EngineCall::Reload(t),
                EngineCall::CloseView(t),
            ]
        );
    }

    #[test]
    fn load_after_close_fails() {
        let t = tab();
        let u = url();
        let mut fake = FakePageEngine::default();
        fake.create_view(t).unwrap();
        fake.close_view(t).unwrap();
        assert_eq!(fake.load(t, &u), Err(PageEngineError::UnknownView(t)));
    }

    #[test]
    fn forced_error_applies_once() {
        let t = tab();
        let mut fake = FakePageEngine::default();
        fake.fail_next("boom");
        assert!(matches!(
            fake.create_view(t),
            Err(PageEngineError::Engine { .. })
        ));
        assert_eq!(fake.create_view(t), Ok(()));
    }

    #[test]
    fn show_and_hide_missing_view_fail() {
        let t = tab();
        let mut fake = FakePageEngine::default();
        let unknown = Err(PageEngineError::UnknownView(t));
        assert_eq!(fake.show_view(t), unknown);
        assert_eq!(fake.hide_view(t), unknown);
    }

    #[test]
    fn view_is_born_hidden_then_shown() {
        let t = tab();
        let mut fake = FakePageEngine::default();
        fake.create_view(t).unwrap();
        assert!(!fake.visible.contains(&t));
        fake.hide_view(t).unwrap();
        fake.show_view(t).unwrap();
        assert!(fake.visible.contains(&t));
        assert_eq!(fake.calls[1..], [EngineCall::Hide(t), EngineCall::Show(t)]);
    }

    #[test]
    fn close_view_forgets_visibility() {
        let t = tab();
        let mut fake = FakePageEngine::default();
        fake.create_view(t).unwrap();
        fake.show_view(t).unwrap();
        fake.close_view(t).unwrap();
        assert!(fake.visible.is_empty());
    }

    #[test]
    fn set_area_is_journaled() {
        let a = PageArea::new(300, 0, 724, 768).unwrap();
        let mut fake = FakePageEngine::default();
        fake.set_page_area(a).unwrap();
        assert_eq!(fake.area, Some(a));
        assert_eq!(fake.calls, vec![EngineCall::SetArea(a)]);
    }

    #[test]
    fn empty_area_is_refused() {
        assert_eq!(PageArea::new(0, 0, 0, 5), Err(PageAreaError::Empty));
        assert_eq!(PageArea::new(0, 0, 5, 0), Err(PageAreaError::Empty));
        let a = PageArea::new(7, 11, 13, 17).unwrap();
        assert_eq!((a.x(), a.y(), a.width(), a.height()), (7, 11, 13, 17));
    }
}
