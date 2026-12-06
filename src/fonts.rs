//! The installed system fonts and the chosen ones for the UI and the inspector.
//!
//! egui always starts with its own bundled fonts; this module lets a family the
//! user picked in Options go first in the proportional (whole UI) or monospace
//! (inspector preview) family, keeping egui's defaults behind it as fallback for
//! missing glyphs and emoji.

// The Options window wires this in next; until then nothing calls it.
#![allow(dead_code)]

use eframe::egui;

/// The family names chosen in Options. `None` is egui's bundled font.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Fonts {
    /// The whole UI. Applied to `FontFamily::Proportional`.
    pub ui: Option<String>,
    /// The inspector's preview text. Applied to `FontFamily::Monospace`.
    pub inspector: Option<String>,
}

/// The family names of the installed system fonts, in their English name,
/// deduplicated and sorted case-insensitively.
///
/// Loading a whole system's fonts reads every font file on the disk, so it
/// takes a while: callers run it off the UI thread and only come back with the
/// list.
pub fn installed() -> Vec<String> {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    families(&db)
}

/// The distinct family names in `db`, sorted case-insensitively.
fn families(db: &fontdb::Database) -> Vec<String> {
    let mut names: Vec<String> = db.faces().filter_map(english_family).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by(|name, twin| name.eq_ignore_ascii_case(twin));
    names
}

/// The English family name of a face. fontdb puts the English name first when
/// the font has one; the first name is the fallback when it does not.
fn english_family(face: &fontdb::FaceInfo) -> Option<String> {
    face.families
        .iter()
        .find(|(_, language)| *language == fontdb::Language::English_UnitedStates)
        .or_else(|| face.families.first())
        .map(|(name, _)| name.clone())
}

/// egui's fonts with `chosen` first in their family, and the names of the
/// chosen families that could not be found or loaded (those fall back to
/// egui's bundled font, so the UI never breaks).
///
/// The chosen family goes first and egui's defaults stay behind it, as the
/// fallback for the glyphs it does not have (emoji, mostly).
pub fn definitions(
    chosen: &Fonts,
    db: &fontdb::Database,
) -> (egui::FontDefinitions, Vec<String>) {
    let mut defs = egui::FontDefinitions::default();
    let mut missing: Vec<String> = Vec::new();
    // The family name and the `font_data` key it was loaded under: a family
    // chosen for both the UI and the inspector is loaded once.
    let mut loaded: Vec<(String, String)> = Vec::new();

    let slots = [
        (chosen.ui.as_deref(), egui::FontFamily::Proportional),
        (chosen.inspector.as_deref(), egui::FontFamily::Monospace),
    ];
    for (family, slot) in slots {
        let Some(family) = family else {
            continue;
        };
        let Some((bytes, index)) = face_data(db, family) else {
            if !missing.iter().any(|name| name == family) {
                missing.push(family.to_owned());
            }
            continue;
        };

        let key = match loaded.iter().find(|(name, _)| name == family) {
            Some((_, key)) => key.clone(),
            None => {
                let key = format!("{family} (Lumen)");
                let mut data = egui::FontData::from_owned(bytes);
                // Fonts in a collection share one file: the index picks the face.
                data.index = index;
                defs.font_data.insert(key.clone(), std::sync::Arc::new(data));
                loaded.push((family.to_owned(), key.clone()));
                key
            }
        };
        if let Some(names) = defs.families.get_mut(&slot) {
            names.insert(0, key);
        }
    }

    (defs, missing)
}

/// Loads the system fonts and applies `chosen` to `ctx`. As slow as
/// [`installed`], so callers run it off the UI thread too. Names it cannot load
/// are ignored: those families keep egui's bundled font.
pub fn install(ctx: &egui::Context, chosen: &Fonts) {
    let mut db = fontdb::Database::new();
    db.load_system_fonts();
    let (defs, _missing) = definitions(chosen, &db);
    ctx.set_fonts(defs);
}

/// The bytes and face index of `family`'s Regular face, or of its first face
/// when it has no Regular one.
fn face_data(db: &fontdb::Database, family: &str) -> Option<(Vec<u8>, u32)> {
    let families = [fontdb::Family::Name(family)];
    let query = fontdb::Query {
        families: &families,
        weight: fontdb::Weight::NORMAL,
        stretch: fontdb::Stretch::Normal,
        style: fontdb::Style::Normal,
    };
    let id = db.query(&query).or_else(|| {
        db.faces()
            .find(|face| face.families.iter().any(|(name, _)| name.as_str() == family))
            .map(|face| face.id)
    })?;
    db.with_face_data(id, |data, index| (data.to_vec(), index))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::FontFamily;

    /// A database with egui's own bundled fonts, so the tests never depend on
    /// the fonts installed on the machine that runs them.
    fn test_db() -> fontdb::Database {
        let bundled = egui::FontDefinitions::default();
        let mut db = fontdb::Database::new();
        for name in ["Ubuntu-Light", "Hack"] {
            db.load_font_data(bundled.font_data[name].font.to_vec());
        }
        db
    }

    #[test]
    fn families_are_listed_deduped_and_sorted() {
        let mut db = test_db();
        // The same font twice: fontdb keeps both faces, there is one family.
        db.load_font_data(egui::FontDefinitions::default().font_data["Hack"].font.to_vec());

        let names = families(&db);

        assert_eq!(names.len(), 2, "{names:?}");
        let mut sorted = names.clone();
        sorted.sort_by_key(|name| name.to_lowercase());
        assert_eq!(names, sorted, "families are sorted case-insensitively");
        for name in &names {
            let chosen = Fonts {
                ui: Some(name.clone()),
                inspector: None,
            };
            let (_, missing) = definitions(&chosen, &db);
            assert!(missing.is_empty(), "'{name}' is listed but does not load");
        }
    }

    #[test]
    fn chosen_ui_family_goes_first_in_proportional() {
        let db = test_db();
        let defaults = egui::FontDefinitions::default();
        let ui = families(&db)
            .pop()
            .expect("the test database has families");
        let chosen = Fonts {
            ui: Some(ui),
            inspector: None,
        };

        let (defs, missing) = definitions(&chosen, &db);

        assert!(missing.is_empty(), "{missing:?}");
        let proportional = &defs.families[&FontFamily::Proportional];
        let default_proportional = &defaults.families[&FontFamily::Proportional];
        assert_eq!(proportional.len(), default_proportional.len() + 1);
        assert_eq!(&proportional[1..], &default_proportional[..]);
        let first = &proportional[0];
        let data = &defs.font_data[first];
        assert!(!data.font.is_empty());
        assert_eq!(data.index, 0);
        // egui's fonts stay behind it, as fallback for missing glyphs.
        for name in defaults.font_data.keys() {
            assert!(defs.font_data.contains_key(name), "'{name}' was dropped");
        }
        // The inspector family is untouched.
        assert_eq!(
            defs.families[&FontFamily::Monospace],
            defaults.families[&FontFamily::Monospace]
        );
    }

    #[test]
    fn chosen_inspector_family_goes_first_in_monospace() {
        let db = test_db();
        let defaults = egui::FontDefinitions::default();
        let inspector = families(&db)
            .pop()
            .expect("the test database has families");
        let chosen = Fonts {
            ui: None,
            inspector: Some(inspector),
        };

        let (defs, missing) = definitions(&chosen, &db);

        assert!(missing.is_empty(), "{missing:?}");
        let monospace = &defs.families[&FontFamily::Monospace];
        let default_monospace = &defaults.families[&FontFamily::Monospace];
        assert_eq!(monospace.len(), default_monospace.len() + 1);
        assert_eq!(&monospace[1..], &default_monospace[..]);
        assert!(!defs.font_data[&monospace[0]].font.is_empty());
        // The UI family is untouched.
        assert_eq!(
            defs.families[&FontFamily::Proportional],
            defaults.families[&FontFamily::Proportional]
        );
    }

    #[test]
    fn unknown_families_are_reported_and_change_nothing() {
        let db = test_db();
        let defaults = egui::FontDefinitions::default();
        let chosen = Fonts {
            ui: Some("No Such Font".to_owned()),
            inspector: Some("Neither This One".to_owned()),
        };

        let (defs, missing) = definitions(&chosen, &db);

        assert_eq!(missing, vec!["No Such Font", "Neither This One"]);
        assert_eq!(defs.families, defaults.families);
        assert_eq!(defs.font_data.len(), defaults.font_data.len());
    }

    #[test]
    fn default_fonts_are_egui_defaults() {
        let db = test_db();
        let defaults = egui::FontDefinitions::default();
        let chosen = Fonts::default();
        assert!(chosen.ui.is_none());
        assert!(chosen.inspector.is_none());

        let (defs, missing) = definitions(&chosen, &db);

        assert!(missing.is_empty());
        assert_eq!(defs.families, defaults.families);
        assert_eq!(defs.font_data.len(), defaults.font_data.len());
    }
}
