//! The installed system fonts and the chosen ones for the UI and the inspector.
//!
//! egui always starts with its own bundled fonts; this module lets a family the
//! user picked in Options go first in the proportional (whole UI) or monospace
//! (inspector preview) family, keeping egui's defaults behind it as fallback for
//! missing glyphs and emoji. Reading a whole system's fonts is slow, so it runs
//! off the UI thread both for the list of families ([`Catalogue`]) and for
//! applying the chosen ones ([`install_in_background`]).

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, TryRecvError};

use eframe::egui;

/// The most curated families a font list shows, even when more of its list is
/// installed.
pub const CURATED_LIMIT: usize = 10;

/// The interface families the Font row offers first, in priority order: the
/// ones most Windows machines have. Only the installed ones show, up to
/// [`CURATED_LIMIT`].
#[cfg(windows)]
pub const UI_FAMILIES: &[&str] = &["Segoe UI", "Segoe UI Variable Text", "Arial", "Calibri", "Verdana", "Tahoma", "Trebuchet MS", "Inter", "Roboto", "Open Sans", "Noto Sans"];

/// The same on Linux, where most desktops have these.
#[cfg(not(windows))]
pub const UI_FAMILIES: &[&str] = &["Inter", "Noto Sans", "Ubuntu", "Ubuntu Sans", "Cantarell", "Roboto", "Open Sans", "DejaVu Sans", "Liberation Sans", "Fira Sans", "Source Sans 3"];

/// The monospace families the Inspector Font row offers first, in priority
/// order (the same on every platform).
pub const MONOSPACE_FAMILIES: &[&str] = &["JetBrains Mono", "Fira Code", "Cascadia Code", "Cascadia Mono", "Consolas", "Source Code Pro", "Hack", "DejaVu Sans Mono", "Ubuntu Mono", "Noto Sans Mono", "Liberation Mono"];

/// The families a font row offers first, in priority order: the interface's
/// own for the Font row, the monospace ones for the Inspector Font row.
pub fn curated(for_ui: bool) -> &'static [&'static str] {
    if for_ui { UI_FAMILIES } else { MONOSPACE_FAMILIES }
}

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
/// list. A test never scans the machine, so this is left out of test builds.
#[cfg(not(test))]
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

/// `chosen` in `ctx`, from `db`: egui's fonts, with the chosen families first
/// in theirs. The names it cannot load are left out, so those keep egui's
/// bundled font.
#[cfg(test)]
fn install_with(ctx: &egui::Context, chosen: &Fonts, db: &fontdb::Database) {
    let (defs, _missing) = definitions(chosen, db);
    ctx.set_fonts(defs);
}

/// The font requests and the fonts built for the latest one, waiting for the
/// UI thread. Only the UI thread sets fonts, once a frame ([`land`]): egui's
/// `set_fonts` does nothing when the fonts equal the active ones, so two sets
/// in one frame could let the first win (an older choice queued, then the
/// newer Default dropped as "no change").
struct Requests {
    latest: u64,
    ready: Option<egui::FontDefinitions>,
}

impl Requests {
    const fn new() -> Self {
        Self { latest: 0, ready: None }
    }

    /// A new request: it wins over every one before it, and what an older
    /// one left waiting is dropped.
    fn request(&mut self) -> u64 {
        self.latest += 1;
        self.ready = None;
        self.latest
    }

    /// Leaves `defs` for the UI thread if `generation` is still the latest
    /// request; false (nothing left) when a newer one came meanwhile.
    fn offer(&mut self, generation: u64, defs: egui::FontDefinitions) -> bool {
        if generation != self.latest {
            return false;
        }
        self.ready = Some(defs);
        true
    }

    /// Sets what waits, if anything: called once a frame on the UI thread.
    fn land(&mut self, ctx: &egui::Context) {
        if let Some(defs) = self.ready.take() {
            ctx.set_fonts(defs);
            // egui takes the fonts at the start of a pass: make sure there is one.
            ctx.request_repaint();
        }
    }
}

static REQUESTS: Mutex<Requests> = Mutex::new(Requests::new());

fn requests() -> std::sync::MutexGuard<'static, Requests> {
    REQUESTS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sets the fonts the latest request built, if they are ready. Call it once a
/// frame, from the UI thread only.
pub fn land(ctx: &egui::Context) {
    requests().land(ctx);
}

/// Applies `chosen` to `ctx`: the fonts are built off the UI thread and [`land`]
/// sets them (the frames until then keep the fonts in use; one or two is
/// enough). A family that is missing falls back to egui's fonts silently.
pub fn install_in_background(ctx: &egui::Context, chosen: Fonts) {
    // Every request wins over the scans still running.
    let generation = requests().request();
    if chosen == Fonts::default() {
        // Back to egui's own fonts: no scan needs to run for that.
        requests().offer(generation, egui::FontDefinitions::default());
        ctx.request_repaint();
        return;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        // Chosen again while this ran: that choice has its own scan.
        let (defs, _missing) = definitions(&chosen, &db);
        if requests().offer(generation, defs) {
            ctx.request_repaint();
        }
    });
}

/// The installed families, read once per session by a background thread.
/// `Idle` until a font list opens, then `Loading` while the scan runs, then
/// `Ready` with the families (injected instead under test, which must not
/// crawl the machine).
#[derive(Debug, Default)]
pub enum Catalogue {
    #[default]
    Idle,
    Loading(Receiver<Vec<String>>),
    Ready(Vec<String>),
}

impl Catalogue {
    /// The families, once the scan landed.
    pub fn ready(families: Vec<String>) -> Self {
        Self::Ready(families)
    }

    /// The families, or `None` while the scan runs.
    pub fn families(&self) -> Option<&[String]> {
        match self {
            Self::Ready(families) => Some(families),
            Self::Idle | Self::Loading(_) => None,
        }
    }

    /// Whether the scan is still running.
    pub fn loading(&self) -> bool {
        matches!(self, Self::Loading(_))
    }

    /// Starts the scan on its own thread, unless it has started or landed.
    pub fn start(&mut self) {
        if !matches!(self, Self::Idle) {
            return;
        }
        let (sender, receiver) = std::sync::mpsc::channel();
        #[cfg(not(test))]
        std::thread::spawn(move || {
            let _ = sender.send(installed());
        });
        // A test must not crawl the machine: it sets the families itself.
        #[cfg(test)]
        drop(sender);
        *self = Self::Loading(receiver);
    }

    /// Takes the families when the scan just landed; true when it did.
    pub fn poll(&mut self) -> bool {
        let Self::Loading(receiver) = self else { return false };
        match receiver.try_recv() {
            Ok(families) => {
                *self = Self::ready(families);
                true
            }
            // The thread is gone without a list: the fonts stay egui's own.
            Err(TryRecvError::Disconnected) => {
                *self = Self::ready(Vec::new());
                true
            }
            Err(TryRecvError::Empty) => false,
        }
    }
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
    fn the_curated_lists_are_in_priority_order_without_repeats() {
        for families in [UI_FAMILIES, MONOSPACE_FAMILIES] {
            assert!(families.len() > CURATED_LIMIT, "more than the cap, so the cap can bite: {families:?}");
            for (index, name) in families.iter().enumerate() {
                assert!(!families[..index].iter().any(|earlier| earlier.eq_ignore_ascii_case(name)), "{name:?} is listed twice");
                assert_eq!(name.trim(), *name, "{name:?} has spaces around it");
            }
        }
        assert_eq!(curated(true), UI_FAMILIES, "the interface's own families");
        assert_eq!(curated(false), MONOSPACE_FAMILIES, "the inspector's");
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

    /// A context that has run once (egui builds its fonts then) with a frame.
    fn a_context_with_fonts() -> egui::Context {
        let ctx = egui::Context::default();
        crate::ui::testing::frame(&ctx, vec![], |_| {});
        ctx
    }

    #[test]
    fn installing_puts_the_chosen_families_first_in_the_context() {
        let ctx = a_context_with_fonts();
        let db = test_db();
        let mut names = families(&db).into_iter();
        let (ui, inspector) = (names.next().expect("a family"), names.next().expect("another"));
        let chosen = Fonts { ui: Some(ui.clone()), inspector: Some(inspector.clone()) };

        install_with(&ctx, &chosen, &db);
        crate::ui::testing::frame(&ctx, vec![], |_| {});

        let defs = ctx.fonts(|fonts| fonts.definitions().clone());
        assert_eq!(defs.families[&FontFamily::Proportional].first(), Some(&format!("{ui} (Lumen)")));
        assert_eq!(defs.families[&FontFamily::Monospace].first(), Some(&format!("{inspector} (Lumen)")));
        // Back to egui's own fonts.
        install_with(&ctx, &Fonts::default(), &db);
        crate::ui::testing::frame(&ctx, vec![], |_| {});
        assert_eq!(ctx.fonts(|fonts| fonts.definitions().clone()).families, egui::FontDefinitions::default().families);
    }

    #[test]
    fn fonts_built_for_an_older_choice_never_replace_a_newer_one() {
        let ctx = a_context_with_fonts();
        let db = test_db();
        let ui = families(&db).into_iter().next().expect("a family");
        let (older, _) = definitions(&Fonts { ui: Some(ui), inspector: None }, &db);
        let mut requests = Requests::new();
        let first = requests.request();
        // Back to Default meanwhile: that newer request is offered first.
        let second = requests.request();
        assert!(requests.offer(second, egui::FontDefinitions::default()));
        assert!(!requests.offer(first, older), "the older fonts are dropped");
        requests.land(&ctx);
        crate::ui::testing::frame(&ctx, vec![], |_| {});
        assert_eq!(ctx.fonts(|fonts| fonts.definitions().clone()).families, egui::FontDefinitions::default().families);
    }

    /// The verifier's B1: the older pick is set in a frame, the newer Default
    /// comes in that same frame; the Default must win from the next frame on.
    #[test]
    fn older_fonts_set_in_a_frame_never_win_over_a_newer_default() {
        let ctx = a_context_with_fonts();
        let db = test_db();
        let ui = families(&db).into_iter().next().expect("a family");
        let (older, _) = definitions(&Fonts { ui: Some(ui.clone()), inspector: None }, &db);
        let mut requests = Requests::new();
        let first = requests.request();
        assert!(requests.offer(first, older), "the older pick lands while it is the latest");
        crate::ui::testing::frame(&ctx, vec![], |ui| requests.land(ui.ctx()));
        let second = requests.request();
        assert!(requests.offer(second, egui::FontDefinitions::default()));
        for _ in 0..3 {
            crate::ui::testing::frame(&ctx, vec![], |ui| requests.land(ui.ctx()));
        }
        assert_eq!(ctx.fonts(|f| f.definitions().clone()).families, egui::FontDefinitions::default().families, "the older {ui:?} stayed after the newer Default");
    }

    #[test]
    fn a_new_request_drops_what_an_older_one_left_waiting() {
        let db = test_db();
        let ui = families(&db).into_iter().next().expect("a family");
        let (older, _) = definitions(&Fonts { ui: Some(ui), inspector: None }, &db);
        let ctx = a_context_with_fonts();
        let mut requests = Requests::new();
        let first = requests.request();
        assert!(requests.offer(first, older));
        requests.request();
        requests.land(&ctx);
        crate::ui::testing::frame(&ctx, vec![], |_| {});
        assert_eq!(ctx.fonts(|f| f.definitions().clone()).families, egui::FontDefinitions::default().families, "nothing set: the newer request has no fonts yet");
    }

    #[test]
    fn the_catalogue_runs_once_and_keeps_what_it_found() {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut catalogue = Catalogue::Loading(rx);
        catalogue.start(); // already running: nothing to start
        assert!(catalogue.loading());
        assert_eq!(catalogue.families(), None, "nothing until it lands");
        tx.send(vec!["Hack".to_owned()]).unwrap();
        assert!(catalogue.poll(), "it landed");
        assert!(!catalogue.loading());
        assert_eq!(catalogue.families(), Some(&["Hack".to_owned()][..]));
        assert!(!catalogue.poll(), "a second look changes nothing");
        assert_eq!(Catalogue::ready(vec!["Hack".to_owned()]).families(), catalogue.families());
    }

    #[test]
    fn older_fonts_landed_in_a_frame_never_win_over_a_newer_default_in_it() {
        let ctx = a_context_with_fonts();
        let db = test_db();
        let family = families(&db).into_iter().next().expect("a family");
        let (older, _) = definitions(&Fonts { ui: Some(family.clone()), inspector: None }, &db);
        let mut requests = Requests::new();
        let first = requests.request();
        assert!(requests.offer(first, older), "the older pick is the latest when it lands");
        crate::ui::testing::frame(&ctx, vec![], |ui| {
            // LumenApp::ui lands here; the user picks Default later in the frame.
            requests.land(ui.ctx());
            let second = requests.request();
            assert!(requests.offer(second, egui::FontDefinitions::default()));
        });
        for _ in 0..3 {
            crate::ui::testing::frame(&ctx, vec![], |ui| requests.land(ui.ctx()));
        }
        assert_eq!(ctx.fonts(|f| f.definitions().clone()).families, egui::FontDefinitions::default().families, "the older {family:?} stayed after the newer Default");
    }

    #[test]
    fn an_inspector_pick_landed_in_a_frame_never_wins_over_a_newer_default_in_it() {
        let ctx = a_context_with_fonts();
        let db = test_db();
        let family = families(&db).into_iter().next().expect("a family");
        let (older, _) = definitions(&Fonts { ui: None, inspector: Some(family.clone()) }, &db);
        let mut requests = Requests::new();
        let first = requests.request();
        assert!(requests.offer(first, older));
        crate::ui::testing::frame(&ctx, vec![], |ui| {
            requests.land(ui.ctx());
            let second = requests.request();
            assert!(requests.offer(second, egui::FontDefinitions::default()));
        });
        for _ in 0..3 {
            crate::ui::testing::frame(&ctx, vec![], |ui| requests.land(ui.ctx()));
        }
        assert_eq!(ctx.fonts(|f| f.definitions().clone()).families, egui::FontDefinitions::default().families, "the older inspector {family:?} stayed after the newer Default");
    }

    #[test]
    fn a_multi_pass_frame_lands_the_fonts_of_the_latest_request() {
        let ctx = a_context_with_fonts();
        let db = test_db();
        let family = families(&db).into_iter().next().expect("a family");
        let (older, _) = definitions(&Fonts { ui: Some(family.clone()), inspector: None }, &db);
        let mut requests = Requests::new();
        let first = requests.request();
        assert!(requests.offer(first, older));
        let mut passes = 0;
        let input = egui::RawInput { screen_rect: Some(crate::ui::testing::SCREEN), ..Default::default() };
        ctx.run_ui(input, |ui| {
            passes += 1;
            requests.land(ui.ctx());
            if passes == 1 {
                let second = requests.request();
                assert!(requests.offer(second, egui::FontDefinitions::default()));
                ui.ctx().request_discard("the same frame runs again");
            }
        })
        .drop_without_applying_deltas();
        assert!(passes >= 2, "egui ran a second pass (ran {passes})");
        for _ in 0..3 {
            crate::ui::testing::frame(&ctx, vec![], |ui| requests.land(ui.ctx()));
        }
        assert_eq!(ctx.fonts(|f| f.definitions().clone()).families, egui::FontDefinitions::default().families, "the older {family:?} stayed after the newer Default in a multi-pass frame");
    }

    #[test]
    fn scans_finishing_in_any_order_leave_only_the_latest_generation_waiting() {
        use std::sync::{Arc, Barrier, Mutex as Shared};
        let ctx = a_context_with_fonts();
        let db = test_db();
        let family = families(&db).into_iter().next().expect("a family");
        let (older, _) = definitions(&Fonts { ui: Some(family), inspector: None }, &db);
        let newest = egui::FontDefinitions::default();
        let requests = Arc::new(Shared::new(Requests::new()));
        // A pick per frame; each scan (one thread each) finishes later, in any order.
        let generations: Vec<u64> = (0..24).map(|_| requests.lock().unwrap().request()).collect();
        let accepted = Arc::new(Shared::new(Vec::new()));
        let gate = Arc::new(Barrier::new(generations.len()));
        let threads: Vec<_> = generations
            .iter()
            .enumerate()
            .map(|(i, &generation)| {
                let (requests, accepted, gate) = (requests.clone(), accepted.clone(), gate.clone());
                let defs = if i % 2 == 0 { older.clone() } else { newest.clone() };
                std::thread::spawn(move || {
                    gate.wait();
                    if requests.lock().unwrap().offer(generation, defs) {
                        accepted.lock().unwrap().push((generation, i));
                    }
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let accepted = accepted.lock().unwrap().clone();
        assert_eq!(accepted.len(), 1, "only the latest generation is kept: {accepted:?}");
        assert_eq!(accepted[0].0, *generations.last().unwrap());
        let expected = if accepted[0].1 % 2 == 0 { older } else { newest };
        requests.lock().unwrap().land(&ctx);
        crate::ui::testing::frame(&ctx, vec![], |_| {});
        assert_eq!(ctx.fonts(|f| f.definitions().clone()).families, expected.families, "the newest offered fonts are the ones active");
    }
}
