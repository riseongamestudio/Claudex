//! Signs such as ⋯ or ⇒ belong to no script of their own, so a missing one is
//! looked up in the fallback of the words around it. For Latin words the system
//! names an ordinary text font there, and the sign is drawn as an empty gap.
use slint::fontique_012::{
    fontique::{FallbackKey, FamilyId, Script},
    shared_collection,
};

const SIGNS: [&str; 6] = [
    "Segoe UI Symbol",
    "Cambria Math",
    "Apple Symbols",
    "STIX Two Math",
    "Noto Sans Symbols",
    "Noto Sans Symbols2",
];

/// Adds the fonts of signs behind the ones the system already falls back to.
pub fn install() {
    let mut fonts = shared_collection();
    let signs: Vec<FamilyId> = SIGNS.iter().filter_map(|n| fonts.family_id(n)).collect();
    if signs.is_empty() {
        return;
    }
    for script in [*b"Latn", *b"Zyyy", *b"Zinh"] {
        let key = FallbackKey::new(Script::from_bytes(script), None);
        let mut families: Vec<FamilyId> = fonts.fallback_families(key).collect();
        families.extend(
            signs
                .iter()
                .filter(|id| !families.contains(id))
                .copied()
                .collect::<Vec<_>>(),
        );
        fonts.set_fallbacks(key, families.into_iter());
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn latin_text_falls_back_to_a_font_of_signs() {
        install();
        let mut fonts = shared_collection();
        let symbol = fonts.family_id("Segoe UI Symbol").unwrap();
        let key = FallbackKey::new(Script::from_bytes(*b"Latn"), None);
        assert!(fonts.fallback_families(key).any(|id| id == symbol));
    }
}
