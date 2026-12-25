//! How wide the writing's page is: a share of the space beside the panels.
//!
//! Below `NARROWEST` a share would leave too little room for the text, so the
//! page takes that much instead, or all there is. Full also keeps its text
//! clear of the contents rail, which floats over the page's right edge.

use crate::store::{Store, key};

const NARROWEST: f32 = 640.;
const RAIL_CLEARANCE: f32 = 44.;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PageWidth {
    Narrow,
    #[default]
    Default,
    Full,
}

impl PageWidth {
    pub const ALL: [Self; 3] = [Self::Narrow, Self::Default, Self::Full];

    pub fn from_store(store: &Store) -> Self {
        let saved = store.get(key::PAGE_WIDTH);
        Self::ALL
            .into_iter()
            .find(|width| saved == Some(width.id()))
            .unwrap_or_default()
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Narrow => "narrow",
            Self::Default => "default",
            Self::Full => "full",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Narrow => "60%",
            Self::Default => "80%",
            Self::Full => "100%",
        }
    }

    pub fn share(self) -> f32 {
        match self {
            Self::Narrow => 0.6,
            Self::Default => 0.8,
            Self::Full => 1.,
        }
    }

    pub fn narrowest(available: f32) -> f32 {
        NARROWEST.min(available)
    }

    pub fn fit(self, available: f32) -> f32 {
        (available * self.share()).max(Self::narrowest(available))
    }

    pub fn padding(self, usual: f32) -> f32 {
        match self {
            Self::Narrow | Self::Default => usual,
            Self::Full => usual.max(RAIL_CLEARANCE),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PageWidth;

    #[test]
    fn a_page_takes_its_share_of_the_window() {
        for available in [1200., 2560.] {
            assert_eq!(PageWidth::Narrow.fit(available), available * 0.6);
            assert_eq!(PageWidth::Default.fit(available), available * 0.8);
            assert_eq!(PageWidth::Full.fit(available), available);
        }
    }

    #[test]
    fn a_small_window_keeps_the_page_readable() {
        for width in PageWidth::ALL {
            assert_eq!(width.fit(500.), 500.);
        }
        assert_eq!(PageWidth::Narrow.fit(800.), 640.);
    }
}
