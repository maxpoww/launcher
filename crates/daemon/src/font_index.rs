//! The system font database, built once per process and remembered between
//! runs.
//!
//! `FontSystem::new()` scans every system font file — 231 files, 394 MB on a
//! Golem laptop — reading each one's tables to learn its names and style.
//! Every renderer (dock, OPTIONS bar, deck) did it again. On a spinning disk
//! the cold scan was the largest part of the shell's start: with the fonts
//! already cached the dock's surfaces were up 7–10 s sooner (Acer E5-573,
//! night dogfood 2026-10-03).
//!
//! Now the faces' metadata is kept in `$XDG_CACHE_HOME/waverunner/font-index.json`
//! (the `fontconfig` cache idea). A start with a valid index registers every
//! face WITHOUT opening its file; a file is mapped the first time a face is
//! actually used, so a start reads only the fonts it draws with. The index is
//! keyed by what decides the font set — the fontconfig file (a store path
//! that changes whenever the system's fonts do) and the user's font folders'
//! modification times — and rebuilt by a full scan when that changes.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use glyphon::cosmic_text::fontdb as fontdb_family;
use glyphon::cosmic_text::fontdb::{
    Database, FaceInfo, Language, Source, Stretch, Style, Weight, ID,
};
use serde::{Deserialize, Serialize};

/// 3: THE STANDARD's interface letter (D2) is chosen at the scan (the
/// generic sans-serif); every older index is scanned again once.
const FORMAT: u32 = 3;

#[derive(Serialize, Deserialize)]
struct Index {
    format: u32,
    key: String,
    /// The generic families as the scan left them (serif, sans-serif,
    /// cursive, fantasy, monospace): fontconfig's choices, not cosmic-text's.
    generic: [String; 5],
    faces: Vec<Face>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Face {
    path: PathBuf,
    index: u32,
    /// The English (US) name first, as fontdb keeps them.
    families: Vec<String>,
    post_script_name: String,
    style: u8,
    weight: u16,
    stretch: u16,
    monospaced: bool,
}

/// What the faces' index is now (its size and time), for what was measured
/// with it: other fonts, other widths.
pub(crate) fn fingerprint() -> u64 {
    let path = crate::apps::cache_base().join("waverunner/font-index.json");
    std::fs::metadata(path)
        .ok()
        .map(|m| {
            let secs = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
            m.len() ^ secs.rotate_left(20)
        })
        .unwrap_or(0)
}

/// The process-wide font database (a clone is cheap: faces are shared).
pub(crate) fn database() -> Database {
    static DB: OnceLock<Database> = OnceLock::new();
    DB.get_or_init(build).clone()
}

/// The locale cosmic-text would pick (`LC_ALL` > `LC_MESSAGES` > `LANG`, as
/// a BCP 47 tag), for `FontSystem::new_with_locale_and_db`.
pub(crate) fn locale() -> String {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
        .map(|v| {
            v.split(['.', '@'])
                .next()
                .unwrap_or("en_US")
                .replace('_', "-")
        })
        .unwrap_or_else(|| "en-US".to_string())
}

fn build() -> Database {
    let started = std::time::Instant::now();
    let path = crate::apps::cache_base().join("waverunner/font-index.json");
    let key = key();
    if let Some(db) = load(&path, &key) {
        tracing::info!(
            "fonts: {} faces from the index in {:?}",
            db.len(),
            started.elapsed()
        );
        return db;
    }
    let mut db = Database::new();
    // cosmic-text's order: its defaults FIRST, then the scan, which lets
    // fontconfig name the generic families (sans-serif → the system's
    // choice). Set after, they replaced it, and the bar's sans-serif came
    // out in another face — the clock a few pixels wider (Acer, 2026-10-03).
    defaults(&mut db);
    db.load_system_fonts();
    if let Some(sans) = interface_sans(&db) {
        db.set_sans_serif_family(sans);
    }
    tracing::info!(
        "fonts: scanned {} faces in {:?}; index saved",
        db.len(),
        started.elapsed()
    );
    save(&path, &key, &db);
    db
}

/// cosmic-text's own generic-family defaults (`FontSystem::new_with_fonts`).
fn defaults(db: &mut Database) {
    db.set_monospace_family("Fira Mono");
    db.set_sans_serif_family("Fira Sans");
    db.set_serif_family("DejaVu Serif");
}

/// THE STANDARD's interface letter (D2): [`crate::tokens::FONT_FAMILY`]
/// (Inter) where it is installed; else the family fontconfig's `sans-serif`
/// really gives ([`fontconfig_sans`]). `None`: fontdb's own choice stands.
fn interface_sans(db: &Database) -> Option<String> {
    let has = |name: &str| db.faces().any(|f| f.families.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)));
    if has(crate::tokens::FONT_FAMILY) {
        return Some(crate::tokens::FONT_FAMILY.to_owned());
    }
    let sans = fontconfig_sans(&fontconfig(), has);
    tracing::info!("fonts: {} is not installed; the words are {sans:?} (fontconfig's sans-serif)", crate::tokens::FONT_FAMILY);
    sans
}

/// The fontconfig configuration fontdb reads (`Database::load_fontconfig`'s
/// files, in its order).
fn fontconfig() -> fontconfig_parser::FontConfig {
    let mut config = fontconfig_parser::FontConfig::default();
    if let Ok(file) = std::env::var("FONTCONFIG_FILE") {
        let _ = config.merge_config(Path::new(&file));
        return config;
    }
    let config_home = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .ok()
        .or_else(|| std::env::var("HOME").ok().map(|h| PathBuf::from(h).join(".config")));
    let user = config_home.is_some_and(|c| config.merge_config(&c.join("fontconfig/fonts.conf")).is_ok());
    if !user {
        let _ = config.merge_config(Path::new("/etc/fonts/local.conf"));
    }
    let _ = config.merge_config(Path::new("/etc/fonts/fonts.conf"));
    config
}

/// The family fontconfig's `sans-serif` gives: the first INSTALLED one (`has`)
/// of every `sans-serif` alias's `<prefer>` list in the configuration's order,
/// then their `<accept>` and `<default>` lists. fontconfig puts each alias's
/// prefer list before the generic name, so the EARLIEST rule wins (NixOS's
/// `52-nixos-default-fonts.conf`, Golem's choice); fontdb takes the LAST
/// alias's first name, installed or not — on Golem that was FreeSans from
/// `69-unifont.conf`, which is not there, and the words fell through to
/// whatever cosmic-text found (2026-12-05).
fn fontconfig_sans(config: &fontconfig_parser::FontConfig, has: impl Fn(&str) -> bool) -> Option<String> {
    let sans: Vec<_> = config
        .aliases
        .iter()
        .filter(|a| matches!(a.alias.to_lowercase().as_str(), "sans-serif" | "sans serif"))
        .collect();
    let prefer = sans.iter().flat_map(|a| a.prefer.iter());
    let accept = sans.iter().flat_map(|a| a.accept.iter());
    let default = sans.iter().flat_map(|a| a.default.iter());
    prefer.chain(accept).chain(default).find(|name| has(name)).cloned()
}

/// What decides the font set: the fontconfig file fontdb reads (resolved —
/// on NixOS a store path that changes with the system's fonts), its conf.d
/// folders (on NixOS `/etc/fonts/conf.d` is a store path that changes
/// whenever the system's fonts or its default families do — the fonts.conf
/// beside it does not) and the newest modification time under each user
/// font folder.
fn key() -> String {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let config_home = std::env::var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join(".config"));
    let data_home = std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| home.join(".local/share"));
    let mut key = format!("v{}", env!("CARGO_PKG_VERSION"));
    let mut files: Vec<PathBuf> = std::env::var("FONTCONFIG_FILE")
        .map(PathBuf::from)
        .into_iter()
        .collect();
    files.push(config_home.join("fontconfig/fonts.conf"));
    files.push(config_home.join("fontconfig/conf.d"));
    files.push(PathBuf::from("/etc/fonts/fonts.conf"));
    files.push(PathBuf::from("/etc/fonts/conf.d"));
    for f in files {
        let resolved = std::fs::canonicalize(&f)
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "-".into());
        key.push_str(&format!("|{}={}@{}", f.display(), resolved, mtime(&f)));
    }
    for dir in [
        data_home.join("fonts"),
        home.join(".fonts"),
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
    ] {
        key.push_str(&format!("|{}@{}", dir.display(), newest(&dir, 4)));
    }
    key
}

fn mtime(p: &Path) -> u128 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos())
}

/// The newest modification time of `dir` and the folders under it (a font
/// added to a subfolder changes only that subfolder).
fn newest(dir: &Path, depth: u32) -> u128 {
    let mut best = mtime(dir);
    if depth == 0 {
        return best;
    }
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                best = best.max(newest(&e.path(), depth - 1));
            }
        }
    }
    best
}

/// A font system opens EVERY face flagged monospaced as it is made, to know the
/// scripts each has for the fallback of a monospaced text: 104 files on the ASUS (the
/// JetBrains families alone, 82), 5 s of a spinning disk that the dock's first frame
/// waited for (2026-10-31). The flag stays only on the generic family and this one; a
/// face asked for by name is found all the same.
const MONO_FALLBACK: &str = "DejaVu Sans Mono";

fn load(path: &Path, key: &str) -> Option<Database> {
    let index: Index = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    if index.format != FORMAT || index.key != key || index.faces.is_empty() {
        return None;
    }
    let [serif, sans, cursive, fantasy, mono] = index.generic;
    let mut db = Database::new();
    for f in index.faces.iter().cloned() {
        let data: Arc<dyn AsRef<[u8]> + Sync + Send> = Arc::new(LazyFile::new(f.path.clone()));
        let mut families = f.families.into_iter();
        let first = families.next()?;
        let monospaced = f.monospaced && (first == mono || first == MONO_FALLBACK);
        let families = std::iter::once((first, Language::English_UnitedStates))
            .chain(families.map(|n| (n, Language::Unknown)))
            .collect();
        db.push_face_info(FaceInfo {
            id: ID::dummy(),
            source: Source::SharedFile(f.path, data),
            index: f.index,
            families,
            post_script_name: f.post_script_name,
            style: match f.style {
                1 => Style::Italic,
                2 => Style::Oblique,
                _ => Style::Normal,
            },
            weight: Weight(f.weight),
            stretch: stretch_from(f.stretch),
            monospaced,
        });
    }
    db.set_serif_family(serif);
    db.set_sans_serif_family(sans);
    db.set_cursive_family(cursive);
    db.set_fantasy_family(fantasy);
    db.set_monospace_family(mono);
    Some(db)
}

fn save(path: &Path, key: &str, db: &Database) {
    let mut faces = Vec::new();
    for info in db.faces() {
        let file = match &info.source {
            Source::File(p) | Source::SharedFile(p, _) => p.clone(),
            // A font held only in memory cannot be found again from an
            // index: keep scanning instead.
            Source::Binary(_) => return,
        };
        faces.push(Face {
            path: file,
            index: info.index,
            families: info.families.iter().map(|(n, _)| n.clone()).collect(),
            post_script_name: info.post_script_name.clone(),
            style: match info.style {
                Style::Normal => 0,
                Style::Italic => 1,
                Style::Oblique => 2,
            },
            weight: info.weight.0,
            stretch: stretch_to(info.stretch),
            monospaced: info.monospaced,
        });
    }
    use fontdb_family::Family;
    let generic = [
        Family::Serif,
        Family::SansSerif,
        Family::Cursive,
        Family::Fantasy,
        Family::Monospace,
    ]
    .map(|f| db.family_name(&f).to_string());
    let index = Index {
        generic,
        format: FORMAT,
        key: key.to_string(),
        faces,
    };
    let Ok(text) = serde_json::to_vec(&index) else {
        return;
    };
    let Some(dir) = path.parent() else { return };
    let tmp = dir.join("font-index.json.tmp");
    let written = std::fs::create_dir_all(dir)
        .and_then(|_| std::fs::write(&tmp, text))
        .and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = written {
        tracing::warn!("fonts: could not save the index: {e}");
    }
}

fn stretch_to(s: Stretch) -> u16 {
    match s {
        Stretch::UltraCondensed => 1,
        Stretch::ExtraCondensed => 2,
        Stretch::Condensed => 3,
        Stretch::SemiCondensed => 4,
        Stretch::Normal => 5,
        Stretch::SemiExpanded => 6,
        Stretch::Expanded => 7,
        Stretch::ExtraExpanded => 8,
        Stretch::UltraExpanded => 9,
    }
}

fn stretch_from(n: u16) -> Stretch {
    match n {
        1 => Stretch::UltraCondensed,
        2 => Stretch::ExtraCondensed,
        3 => Stretch::Condensed,
        4 => Stretch::SemiCondensed,
        6 => Stretch::SemiExpanded,
        7 => Stretch::Expanded,
        8 => Stretch::ExtraExpanded,
        9 => Stretch::UltraExpanded,
        _ => Stretch::Normal,
    }
}

/// A font file mapped on first use. A face whose file is gone reads as
/// empty, which cosmic-text treats as a face it cannot parse (skipped).
struct LazyFile {
    path: PathBuf,
    map: OnceLock<Option<memmap2::Mmap>>,
}

impl LazyFile {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            map: OnceLock::new(),
        }
    }
}

impl AsRef<[u8]> for LazyFile {
    fn as_ref(&self) -> &[u8] {
        let map = self.map.get_or_init(|| {
            let file = std::fs::File::open(&self.path).ok()?;
            // SAFETY: store paths and font folders are not rewritten in
            // place; a font replaced on disk keeps the old mapping (as
            // fontdb's own memmap loading does).
            unsafe { memmap2::Mmap::map(&file) }.ok()
        });
        map.as_deref().unwrap_or(&[])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_gives_back_the_scanned_faces() {
        let mut scanned = Database::new();
        defaults(&mut scanned);
        scanned.load_system_fonts();
        if scanned.is_empty() {
            return; // no fonts in this build environment
        }
        let dir = std::env::temp_dir().join(format!("font-index-test-{}", std::process::id()));
        let path = dir.join("font-index.json");
        save(&path, "k", &scanned);
        assert!(
            load(&path, "other key").is_none(),
            "a different key must miss"
        );
        let loaded = load(&path, "k").expect("the index loads");
        let sig = |db: &Database| {
            let mut v: Vec<_> = db
                .faces()
                .map(|f| {
                    (
                        f.post_script_name.clone(),
                        f.families[0].0.clone(),
                        f.index,
                        f.weight.0,
                        stretch_to(f.stretch),
                    )
                })
                .collect();
            v.sort();
            v
        };
        assert_eq!(sig(&scanned), sig(&loaded));
        use fontdb_family::Family;
        for f in [Family::Serif, Family::SansSerif, Family::Monospace] {
            assert_eq!(
                scanned.family_name(&f),
                loaded.family_name(&f),
                "generic family {f:?}"
            );
        }
        // A font system opens what is flagged monospaced: only these two families.
        let mono = loaded.family_name(&Family::Monospace).to_owned();
        assert!(loaded
            .faces()
            .filter(|f| f.monospaced)
            .all(|f| f.families[0].0 == mono || f.families[0].0 == MONO_FALLBACK));
        // A face from the index reads its file on first use.
        let id = loaded.faces().next().expect("a face").id;
        assert!(loaded
            .with_face_data(id, |data, _| !data.is_empty())
            .unwrap_or(false));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn sans_serif_is_the_earliest_rule_s_first_installed_family() {
        let dir = std::env::temp_dir().join(format!("font-conf-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a folder");
        let conf = dir.join("fonts.conf");
        let alias = |names: &[&str]| {
            let names: String = names.iter().map(|n| format!("<family>{n}</family>")).collect();
            format!("<alias><family>sans-serif</family><prefer>{names}</prefer></alias>")
        };
        let text = format!(
            "<?xml version=\"1.0\"?><fontconfig>{}{}{}</fontconfig>",
            alias(&["Inter"]),
            alias(&["Noto Sans", "DejaVu Sans"]),
            alias(&["FreeSans"]),
        );
        std::fs::write(&conf, text).expect("written");
        let mut config = fontconfig_parser::FontConfig::default();
        config.merge_config(&conf).expect("parsed");
        let installed = |set: &'static [&'static str]| move |n: &str| set.iter().any(|s| *s == n);
        // The earliest rule wins (fontdb took the last: FreeSans).
        assert_eq!(fontconfig_sans(&config, installed(&["Inter", "DejaVu Sans", "FreeSans"])).as_deref(), Some("Inter"));
        // Not installed: the next name in fontconfig's order.
        assert_eq!(fontconfig_sans(&config, installed(&["DejaVu Sans", "FreeSans"])).as_deref(), Some("DejaVu Sans"));
        assert_eq!(fontconfig_sans(&config, installed(&[])), None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
