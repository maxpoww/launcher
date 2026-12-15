//! THE APPS' OWN NAMES, in the shell's language, for the Install section (Max,
//! 2026-12-13, a 2 GB VM in Spanish: "buscaminas" found cargo-c, rdiff-backup
//! and bingo — its letters scattered through their English descriptions — and
//! never GNOME Mines). The nixpkgs index knows each package's English pname and
//! description only. What an app is CALLED in each language, and the words its
//! translators gave a search ("buscaminas", "démineur", "campo minado"), are
//! its .desktop file's and its metainfo's, gathered by AppStream:
//! `tools/pkg-names/gen-pkg-names.sh` matches Flathub's and Debian's catalogues
//! to nixpkgs by the desktop file both launch — the well-known apps no desktop
//! file finds by a curated table (`aliases.tsv`: firefox is org.mozilla.firefox,
//! and "navegador" finds it) — and vendors the result
//! (`assets/pkg-names.tsv`), as the popularity table is — the dock goes on no
//! network. A package found there is SHOWN by that name (the one the grid shows
//! once it is installed) and FOUND by it and by those words, in the shell's
//! language and in English (`nix::fit_of`, `nix::name_pool`).

use std::collections::HashMap;
use std::sync::Mutex;

/// `attr <TAB> lang <TAB> name <TAB> keyword;keyword;…` under a header line;
/// a language's empty name is English's.
const TABLE: &str = include_str!("../assets/pkg-names.tsv");
const HEADER: &str = "golem-pkg-names-v1";

/// One package's name and search words in one language.
#[derive(Debug, Default)]
pub(crate) struct Named {
    /// What the app is called in that language (English's name when it has
    /// none of its own).
    pub name: String,
    /// That language's own name, folded (`i18n::fold`) for a search; empty in
    /// English, or when it is English's.
    pub local: String,
    /// The words a search finds it by, folded, one word each: its keywords in
    /// that language and in English, its names'.
    pub words: Vec<String>,
}

impl Named {
    /// Every word typed (`typed`, as [`typed`] makes them) is one of its words
    /// — or begins one, from three letters: typing ahead, "busca" is on its
    /// way to "buscaminas". Never letters scattered: that is what found
    /// rdiff-backup for "buscaminas".
    pub(crate) fn says(&self, typed: &[String]) -> bool {
        !typed.is_empty()
            && typed.iter().all(|t| self.words.iter().any(|w| w == t || (t.chars().count() >= 3 && w.starts_with(t.as_str()))))
    }
}

/// What was typed as [`Named::says`] compares it: folded, a word each.
pub(crate) fn typed(query: &str) -> Vec<String> {
    words_of(query)
}

/// `text` folded (no case, no accents) and cut into its words.
fn words_of(text: &str) -> Vec<String> {
    crate::i18n::fold(text).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

/// The table's languages to read for the shell's: its own catalogue's tag,
/// then its language's ("es_ES" → es_ES, es; "pt_PT" → pt_PT, pt — the shell's
/// catalogues are laid over their language's the same way). None: English.
fn langs_of(lang: Option<&str>) -> Vec<&str> {
    let Some(tag) = lang.filter(|t| !t.is_empty() && *t != "en") else {
        return Vec::new();
    };
    let primary = tag.split('_').next().unwrap_or(tag);
    if primary == tag {
        vec![tag]
    } else {
        vec![tag, primary]
    }
}

/// The table read for `lang` (see [`langs_of`]): attr → its [`Named`].
fn build(table: &str, lang: Option<&str>) -> HashMap<String, Named> {
    let mut lines = table.lines();
    if !lines.next().is_some_and(|h| h.starts_with(HEADER)) {
        tracing::warn!("pkg names: the table's header is not {HEADER}: no app names");
        return HashMap::new();
    }
    let wanted = langs_of(lang);
    // attr → (English's name and words, the wanted languages' rows by rank)
    type Rows<'a> = (Option<(&'a str, &'a str)>, Vec<(usize, &'a str, &'a str)>);
    let mut by_attr: HashMap<&str, Rows> = HashMap::new();
    for line in lines {
        let mut cols = line.split('\t');
        let (Some(attr), Some(tag), Some(name)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        let words = cols.next().unwrap_or("");
        let rows = by_attr.entry(attr).or_default();
        if tag == "en" {
            rows.0 = Some((name, words));
        } else if let Some(rank) = wanted.iter().position(|w| *w == tag) {
            rows.1.push((rank, name, words));
        }
    }
    by_attr
        .into_iter()
        .filter_map(|(attr, (english, mut own))| {
            let (en_name, en_words) = english.filter(|(n, _)| !n.is_empty())?;
            own.sort_by_key(|r| r.0);
            let local = own.iter().map(|r| r.1).find(|n| !n.is_empty());
            let mut words: Vec<String> = Vec::new();
            for text in own.iter().flat_map(|r| [r.1, r.2]).chain([en_name, en_words]) {
                for w in words_of(text) {
                    if !words.contains(&w) {
                        words.push(w);
                    }
                }
            }
            let named = Named { name: local.unwrap_or(en_name).to_owned(), local: local.map(crate::i18n::fold).unwrap_or_default(), words };
            Some((attr.to_owned(), named))
        })
        .collect()
}

/// One language's table: attr → its [`Named`].
type Table = HashMap<String, Named>;

/// A table read, by the language it was read for.
type Kept = (Option<String>, &'static Table);

/// The table in `lang` (a catalogue tag as `i18n::lang` gives it; None:
/// English), read the first time it is asked for and kept: a handful of
/// languages at most, a few hundred kilobytes each.
pub(crate) fn in_lang(lang: Option<&str>) -> &'static Table {
    static TABLES: Mutex<Vec<Kept>> = Mutex::new(Vec::new());
    let key = lang.filter(|l| !l.is_empty()).map(str::to_owned);
    let mut tables = TABLES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, t)) = tables.iter().find(|(k, _)| *k == key) {
        return t;
    }
    let t: &'static Table = Box::leak(Box::new(build(TABLE, key.as_deref())));
    tables.push((key, t));
    t
}

/// No names at all (what the tests rank with).
#[cfg(test)]
pub(crate) fn none() -> &'static HashMap<String, Named> {
    static NONE: std::sync::OnceLock<HashMap<String, Named>> = std::sync::OnceLock::new();
    NONE.get_or_init(HashMap::new)
}

/// The name package `attr` (pname `pname`) is SHOWN by — its Install cell,
/// its page, its tile while it installs: what the app is called in the
/// shell's language now (Mines is "Minas" in Spanish), the name the grid
/// gives it once installed; its pname when the table does not know it.
pub(crate) fn shown(attr: &str, pname: &str) -> String {
    shown_in(crate::i18n::lang().as_deref(), attr, pname)
}

fn shown_in(lang: Option<&str>, attr: &str, pname: &str) -> String {
    in_lang(lang).get(attr).map_or_else(|| pname.to_owned(), |n| n.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MADE_UP: &str = "golem-pkg-names-v1\t2026-12-15\n\
        gnome-mines\ten\tMines\tminesweeper\n\
        gnome-mines\tes\tMinas\tbuscaminas\n\
        gnome-mines\tfr\t\tdémineur\n\
        gnome-mines\tpt\tMinas\tcampo minado\n\
        gnome-mines\tpt_PT\tMinas\t\n\
        nautilus\ten\tFiles\tfolder;filesystem\n\
        nautilus\tes\tArchivos\tcarpeta;sistema de archivos\n";

    /// Max, 2026-12-13: in Spanish, GNOME Mines is "Minas", and "buscaminas"
    /// finds it (its Spanish translators' word, not its English description).
    #[test]
    fn an_app_is_called_and_found_in_the_shells_language() {
        let es = build(MADE_UP, Some("es"));
        let mines = &es["gnome-mines"];
        assert_eq!(mines.name, "Minas");
        assert_eq!(mines.local, "minas");
        assert!(mines.says(&typed("buscaminas")), "{:?}", mines.words);
        assert!(mines.says(&typed("Busca")), "typing ahead, any case");
        assert!(mines.says(&typed("minesweeper")), "English's words too");
        assert!(mines.says(&typed("bus")) && !mines.says(&typed("bu")), "three letters at least begin a word");
        assert!(!mines.says(&typed("bscmns")), "never letters scattered");
        // Accents are optional, both ways.
        let es_nautilus = &es["nautilus"];
        assert_eq!(es_nautilus.name, "Archivos");
        assert!(es_nautilus.says(&typed("sistema de archivos")));
        assert!(es_nautilus.says(&typed("árchivos")));
        // Spain's Spanish is Spanish; Portugal's falls back to Brazil's words.
        assert_eq!(build(MADE_UP, Some("es_ES"))["gnome-mines"].name, "Minas");
        let pt_pt = build(MADE_UP, Some("pt_PT"));
        assert_eq!(pt_pt["gnome-mines"].name, "Minas");
        assert!(pt_pt["gnome-mines"].says(&typed("campo minado")));
        // French says Mines as English does: no name of its own to match by.
        let fr = build(MADE_UP, Some("fr"));
        assert_eq!((fr["gnome-mines"].name.as_str(), fr["gnome-mines"].local.as_str()), ("Mines", ""));
        assert!(fr["gnome-mines"].says(&typed("démineur")));
        // English: its English name, nothing local.
        let en = build(MADE_UP, None);
        assert_eq!((en["nautilus"].name.as_str(), en["nautilus"].local.as_str()), ("Files", ""));
        assert!(!en["nautilus"].says(&typed("carpeta")), "Spanish's words are Spanish's");
        // A table that is not this one gives no names.
        assert!(build("something else\nx\ten\tX\t\n", None).is_empty());
    }

    /// The vendored table reads, and holds what the Spanish VM missed.
    #[test]
    fn the_shipped_table_names_gnome_mines_minas() {
        let es = in_lang(Some("es"));
        assert!(es.len() > 1000, "{} apps", es.len());
        let mines = es.get("gnome-mines").expect("gnome-mines is in the table");
        assert_eq!(mines.name, "Minas");
        assert!(mines.says(&typed("buscaminas")));
        assert_eq!(in_lang(None).get("gnome-mines").map(|n| n.name.as_str()), Some("Mines"));
        // A library's demo is never its name (gtk4 ships "GTK Demo").
        assert!(in_lang(None).get("gtk4").is_none());
        assert!(in_lang(None).get("libadwaita").is_none());
        // The well-known apps no desktop file finds are in by the curated
        // table (`tools/pkg-names/aliases.tsv`): "navegador" is Firefox.
        let firefox = es.get("firefox").expect("firefox is in the table");
        assert_eq!(firefox.name, "Firefox");
        assert!(firefox.says(&typed("navegador")));
        assert_eq!(in_lang(None).get("google-chrome").map(|n| n.name.as_str()), Some("Google Chrome"));
        // The same table is kept, not read again.
        assert!(std::ptr::eq(in_lang(Some("es")), es));
    }

    /// An Install cell shows the app's name in the shell's language — the
    /// grid's once it is installed —, its pname where none is known.
    #[test]
    fn a_package_is_shown_by_its_apps_name() {
        assert_eq!(shown_in(Some("es"), "gnome-mines", "gnome-mines"), "Minas");
        assert_eq!(shown_in(Some("es_ES"), "gnome-mines", "gnome-mines"), "Minas");
        assert_eq!(shown_in(None, "gnome-mines", "gnome-mines"), "Mines");
        assert_eq!(shown_in(Some("es"), "cowsay", "cowsay"), "cowsay");
        // (Tests speak English: the shell's language is none.)
        assert_eq!(shown("gnome-mines", "gnome-mines"), "Mines");
    }
}
