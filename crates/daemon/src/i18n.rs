//! Shell-string i18n: every user-visible string the daemon renders or sends
//! as a notification goes through [`tr`], gettext-style — the English literal
//! at the call site is both the displayed fallback and the lookup key. That
//! makes the catalogue extractable with no build step:
//!
//! ```sh
//! grep -rhoE 'i18n::tr\("[^"]+"\)' crates/daemon/src | sort -u
//! ```
//!
//! One family of keys escapes that grep: the month abbreviations
//! ("Jan".."Dec"), which reach [`tr`] through `clipboard::fmt_datetime`'s
//! `MON` array rather than as literal arguments.
//!
//! Translations are data, not code, mirroring the dictionary (`dict.rs`):
//! a flat JSON object `{"English source": "translation"}` looked up from
//! `$WAVERUNNER_I18N` (a file path override) or `<data-dir>/i18n/<tag>.json`,
//! where `<tag>` is tried as the full locale ("es_BO") then its language
//! ("es"), taken from `LC_ALL` → `LC_MESSAGES` → `LANG`. English ships in the
//! literals, so no `en.json` exists; a missing file, a malformed file, or a
//! missing key all fall back to the English literal. Templates keep their
//! `{placeholder}` markers through translation and callers substitute with
//! `str::replace`, so word order is the translator's to choose.
//!
//! [`init`] runs once in `main` before any worker thread spawns; [`tr`] after
//! that is a lock-free read. Tests never call `init`, so they see English.

use std::collections::HashMap;
use std::sync::atomic::{AtomicPtr, Ordering};

use tracing::{info, warn};

/// The table in use. Swapped whole when the language changes; a replaced
/// table is leaked on purpose, because `tr` hands out `&'static str`s into
/// it (a language change is a handful of kilobytes, a handful of times).
static TABLE: AtomicPtr<HashMap<String, String>> = AtomicPtr::new(std::ptr::null_mut());

/// The catalogues that ship inside the binary: a language works on every
/// machine the shell runs on, with nothing to install beside it. A file in
/// the data directory with the same tag wins over these (a translator's
/// working copy).
///
/// Every language is whole and the tests hold it so: each string handed to
/// `tr` is in each of the six (since 2026-12-15; before, only Spanish was,
/// and the others — 2026-11-09: the installer's languages — were topped up in
/// batches; `tools/i18n/README.md`). Portuguese is Brazil's; Portugal's own wording
/// stands beside it as `pt_PT`, tried first for a `pt_PT` locale. Spanish is
/// Latin America's ("computadora"); `es_ES` holds only what Spain says
/// otherwise ("computador", Max 2026-11-11) and is laid over it: a country's
/// catalogue is always laid over its language's (`load_table`).
const EMBEDDED: [(&str, &str); 7] = [
    ("es", include_str!("../assets/i18n/es.json")),
    ("es_ES", include_str!("../assets/i18n/es_ES.json")),
    ("de", include_str!("../assets/i18n/de.json")),
    ("fr", include_str!("../assets/i18n/fr.json")),
    ("it", include_str!("../assets/i18n/it.json")),
    ("pt", include_str!("../assets/i18n/pt.json")),
    ("pt_PT", include_str!("../assets/i18n/pt_PT.json")),
];

/// The catalogues a language is read from whole, each holding every string
/// the shell says (`es_ES` is not one: it holds only what Spain says
/// otherwise, laid over Spanish) — for the tests, this module's and those of
/// the tables translated where they are drawn.
#[cfg(test)]
pub(crate) const WHOLE: [&str; 6] = ["es", "fr", "de", "it", "pt", "pt_PT"];

/// A built-in catalogue by its tag (tests).
#[cfg(test)]
pub(crate) fn catalogue_of(tag: &str) -> HashMap<String, String> {
    let (_, text) = EMBEDDED.iter().find(|(t, _)| *t == tag).unwrap_or_else(|| panic!("{tag} is not built in"));
    serde_json::from_str(text).unwrap_or_else(|e| panic!("{tag}.json does not parse: {e}"))
}

/// The tag of the language whose catalogue is loaded (none: English).
static LANG: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The language the shell speaks now, by its tag (`None`: English) — for
/// what other programs say in many languages (a kind of file's name).
pub fn lang() -> Option<String> {
    LANG.lock().ok().and_then(|l| l.clone())
}

fn table() -> Option<&'static HashMap<String, String>> {
    // SAFETY: the pointer is null or a leaked `Box`, never freed.
    unsafe { TABLE.load(Ordering::Acquire).as_ref() }
}

/// Load the translation table for the session's language. Called once at
/// start, and again whenever the owner picks another language.
pub fn init() {
    // The apps' names follow a language picked in the panel at once (the
    // session's own arrives with the next login).
    let chosen = crate::display::GolemSettings::load().language;
    waverunner_core::index::set_locale(chosen.as_deref());
    let map = load_table();
    let ptr = if map.is_empty() { std::ptr::null_mut() } else { Box::into_raw(Box::new(map)) };
    TABLE.store(ptr, Ordering::Release);
}

/// The display form of an English source string: its translation when the
/// loaded table has one, the literal itself otherwise.
pub fn tr(en: &'static str) -> &'static str {
    match table().and_then(|t| t.get(en)) {
        Some(s) => s.as_str(),
        None if pseudo() => marked(en),
        None => en,
    }
}

/// `tr` for an English word the shell uses in two senses that another
/// language says differently ("Light": a colour scheme, or the lighter
/// effects; "Open": the verb, or a network without a password). The key
/// carries its sense after a `|`, which a translator sees and the English
/// never shows: `trc("Light|effects")` is "Light" until a catalogue says
/// otherwise.
pub fn trc(key: &'static str) -> &'static str {
    match table().and_then(|t| t.get(key)) {
        Some(s) => s.as_str(),
        None => {
            let en = key.split('|').next().unwrap_or(key);
            if pseudo() { marked(en) } else { en }
        }
    }
}

/// `WAVERUNNER_I18N=pseudo`: no language, but every string that goes through
/// the translator comes back between « and ». What is on the screen without
/// them is a string a translator would never be shown — the test of how
/// much of the shell is translatable (`tools/i18n/README.md`).
fn pseudo() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("WAVERUNNER_I18N").is_ok_and(|v| v == "pseudo"))
}

fn marked(en: &str) -> &'static str {
    static SEEN: std::sync::Mutex<Option<HashMap<String, &'static str>>> = std::sync::Mutex::new(None);
    let Ok(mut seen) = SEEN.lock() else {
        return "«?»";
    };
    let seen = seen.get_or_insert_with(HashMap::new);
    if let Some(s) = seen.get(en) {
        return s;
    }
    let s: &'static str = Box::leak(format!("«{en}»").into_boxed_str());
    seen.insert(en.to_owned(), s);
    s
}

/// A translated template with its `{name}` holes filled: the display form of
/// what was a `format!`. The template is looked up whole, so the translator
/// decides where each value goes in the sentence:
///
/// ```ignore
/// fill(tr("Connected to {name}"), &[("name", &ssid)])
/// ```
///
/// A hole with no value stays as written; a value with no hole is unused.
/// A text as a search compares it: lowercase, its letters without their
/// accents — "energia" finds "Energía", "reglages" "Réglages", "grosse"
/// "Größe". Whoever types in a language seldom types every accent of it.
pub fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        match c {
            'á' | 'à' | 'ä' | 'â' | 'ã' | 'å' | 'ā' => out.push('a'),
            'é' | 'è' | 'ë' | 'ê' | 'ē' | 'ę' | 'ė' => out.push('e'),
            'í' | 'ì' | 'ï' | 'î' | 'ī' => out.push('i'),
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' | 'ø' | 'ō' => out.push('o'),
            'ú' | 'ù' | 'ü' | 'û' | 'ū' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'ñ' => out.push('n'),
            'ç' => out.push('c'),
            'ß' => out.push_str("ss"),
            'œ' => out.push_str("oe"),
            'æ' => out.push_str("ae"),
            c => out.push(c),
        }
    }
    out
}

pub fn fill(template: &str, values: &[(&str, &(dyn std::fmt::Display + Send + Sync))]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) => {
                let name = &after[..close];
                match values.iter().find(|(k, _)| *k == name) {
                    Some((_, v)) => {
                        use std::fmt::Write;
                        let _ = write!(out, "{v}");
                    }
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// [`tr`] for strings that aren't literals in this crate — offer titles
/// arrive from the options engine as `String`s, and they are user-visible
/// (the pill tooltips), so they must hit the same table. The English text
/// is the key exactly as with [`tr`]; a translation (being `'static`)
/// happily outlives any input lifetime.
pub fn tr_dyn(en: &str) -> &str {
    match table().and_then(|t| t.get(en)) {
        Some(s) => s.as_str(),
        None if pseudo() => marked(en),
        None => en,
    }
}

fn load_table() -> HashMap<String, String> {
    // Explicit file override wins (the dictionary's `$WAVERUNNER_DICT` shape).
    if let Ok(path) = std::env::var("WAVERUNNER_I18N") {
        if !path.is_empty() && path != "pseudo" {
            return read_file(std::path::Path::new(&path)).unwrap_or_default();
        }
    }
    // The language chosen in the control panel, then the session's.
    let chosen = crate::display::GolemSettings::load().language;
    let Some(tags) = locale_tags(
        chosen.or_else(|| std::env::var("LC_ALL").ok()),
        std::env::var("LC_MESSAGES").ok(),
        std::env::var("LANG").ok(),
    ) else {
        set_lang(None);
        return HashMap::new();
    };
    // The language's catalogue first, its country's laid over it (es, then
    // es_ES): a country's file says only what that country says otherwise.
    let mut table = HashMap::new();
    let mut spoken = None;
    for tag in tags.iter().rev() {
        if let Some(map) = catalogue(tag) {
            table.extend(map);
            spoken = Some(tag.clone());
        }
    }
    set_lang(spoken.as_deref());
    table
}

/// One tag's catalogue: a file in the data directory, else the built-in one.
fn catalogue(tag: &str) -> Option<HashMap<String, String>> {
    let path = crate::persist::data_path(&format!("i18n/{tag}.json"));
    if let Some(map) = read_file(&path) {
        info!("i18n: loaded {} strings from {}", map.len(), path.display());
        return Some(map);
    }
    let (_, text) = EMBEDDED.iter().find(|(t, _)| *t == tag)?;
    match serde_json::from_str::<HashMap<String, String>>(text) {
        Ok(map) => {
            info!("i18n: {} strings of the built-in {tag} catalogue", map.len());
            Some(map)
        }
        Err(e) => {
            warn!("i18n: the built-in {tag} catalogue does not parse: {e}");
            None
        }
    }
}

fn set_lang(tag: Option<&str>) {
    if let Ok(mut l) = LANG.lock() {
        *l = tag.map(str::to_owned);
    }
}

/// The languages there is a catalogue for (their tags), besides English.
pub fn catalogues() -> Vec<String> {
    let mut tags: Vec<String> = EMBEDDED.iter().map(|(t, _)| (*t).to_owned()).collect();
    let dir = crate::persist::data_path("i18n");
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(tag) = name.strip_suffix(".json") {
            // `es_BO.json` is a country's wording of `es`, not another language.
            if !tag.contains('_') && !tags.iter().any(|t| t == tag) {
                tags.push(tag.to_owned());
            }
        }
    }
    tags.sort();
    tags
}

/// A language's name as its speakers write it.
pub fn language_name(tag: &str) -> String {
    match tag {
        "en" => "English",
        "es" => "Español (Latinoamérica)",
        "es_ES" => "Español (España)",
        "pt" => "Português (Brasil)",
        "pt_PT" => "Português (Portugal)",
        "fr" => "Français",
        "de" => "Deutsch",
        "it" => "Italiano",
        "nl" => "Nederlands",
        "pl" => "Polski",
        "tr" => "Türkçe",
        "ru" => "Русский",
        "ja" => "日本語",
        "zh" => "中文",
        other => other,
    }
    .to_owned()
}

fn read_file(path: &std::path::Path) -> Option<HashMap<String, String>> {
    let bytes = std::fs::read(path).ok()?;
    match serde_json::from_slice(&bytes) {
        Ok(map) => Some(map),
        Err(e) => {
            warn!(
                "i18n: {} is not a flat string map ({e}) — ignoring",
                path.display()
            );
            None
        }
    }
}

/// The locale tags to try, most specific first: for `es_BO.UTF-8` that is
/// `["es_BO", "es"]`. `C`/`POSIX` and English mean "no table" (`None`) —
/// English is the source language, there is nothing to load.
fn locale_tags(
    lc_all: Option<String>,
    lc_messages: Option<String>,
    lang: Option<String>,
) -> Option<Vec<String>> {
    let raw = [lc_all, lc_messages, lang]
        .into_iter()
        .flatten()
        .find(|v| !v.is_empty())?;
    let tag = raw.split(['.', '@']).next().unwrap_or("");
    let primary = tag.split('_').next().unwrap_or("");
    if matches!(primary, "" | "C" | "POSIX" | "en") {
        return None;
    }
    let mut tags = vec![tag.to_owned()];
    if primary != tag {
        tags.push(primary.to_owned());
    }
    Some(tags)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The string literals handed to `tr(…)` / `tr_dyn(…)` in a source text.
    fn tr_literals(src: &str) -> Vec<String> {
        let mut found = Vec::new();
        for marker in ["tr(", "tr_dyn(", "trc("] {
            let mut rest = src;
            while let Some(at) = rest.find(marker) {
                // (`str(`, `attr(`…: only the whole word.)
                let whole = !rest[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                // The literal may stand on the next line: rustfmt breaks a
                // long call (`tr(⏎ "…",⏎ )`), and a key written so was never
                // seen here (2026-12-08: the phone's camera line had no
                // Spanish, and this test passed).
                let Some(body) = rest[at + marker.len()..].trim_start().strip_prefix('"') else {
                    rest = &rest[at + marker.len()..];
                    continue;
                };
                let mut text = String::new();
                let mut chars = body.chars();
                let mut closed = false;
                while let Some(c) = chars.next() {
                    match c {
                        '"' => {
                            closed = true;
                            break;
                        }
                        '\\' => match chars.next() {
                            Some('n') => text.push('\n'),
                            Some('t') => text.push('\t'),
                            Some(other) => text.push(other),
                            None => break,
                        },
                        c => text.push(c),
                    }
                }
                // Only `tr("…")` with nothing after the literal: a call that
                // goes on (`tr("a" …`) is not a plain key.
                // (…and its own comma before the closing parenthesis, as
                // rustfmt leaves it on a broken call.)
                let after = chars.as_str().trim_start();
                let after = after.strip_prefix(',').map_or(after, str::trim_start);
                if whole && closed && after.starts_with(')') && !text.contains("\\u{") {
                    found.push(text);
                }
                rest = &rest[at + marker.len()..];
            }
        }
        // `tr(if c { "a" } else { "b" })`: each branch's literal is a key
        // as well (2026-11-08: the quick box's microphone line was English
        // in every language, its two strings never seen here).
        for marker in ["tr(if ", "trc(if "] {
            let mut rest = src;
            while let Some(at) = rest.find(marker) {
                let whole = !rest[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                if whole {
                    let mut chars = rest[at + marker.len() - "if ".len()..].chars();
                    let mut depth = 1;
                    while depth > 0 {
                        match chars.next() {
                            Some('(') => depth += 1,
                            Some(')') => depth -= 1,
                            Some('"') => found.push(rest_of_literal(&mut chars)),
                            Some(_) => {}
                            None => break,
                        }
                    }
                }
                rest = &rest[at + marker.len()..];
            }
        }
        // `tr(match x { A => "a", B => "b" })`: each arm's literal is a key
        // too — only what follows a `=>`: a pattern is none (2026-12-15: the
        // launcher's three "Stay away" hints were never seen here).
        for marker in ["tr(match ", "trc(match "] {
            let mut rest = src;
            while let Some(at) = rest.find(marker) {
                let whole = !rest[..at].ends_with(|c: char| c.is_alphanumeric() || c == '_');
                if whole {
                    let mut chars = rest[at + marker.len()..].chars();
                    let (mut depth, mut arm) = (1, false);
                    while depth > 0 {
                        match chars.next() {
                            Some('(') => (depth, arm) = (depth + 1, false),
                            Some(')') => (depth, arm) = (depth - 1, false),
                            Some('=') if chars.as_str().starts_with('>') => {
                                chars.next();
                                arm = true;
                            }
                            Some('"') => {
                                let text = rest_of_literal(&mut chars);
                                if arm {
                                    found.push(text);
                                }
                                arm = false;
                            }
                            Some(c) if c.is_whitespace() || c == '{' => {}
                            Some(_) => arm = false,
                            None => break,
                        }
                    }
                }
                rest = &rest[at + marker.len()..];
            }
        }
        found
    }

    /// What is left of a string literal whose opening quote was just read:
    /// its text (`\n`, `\t` and an escaped character as they stand for).
    fn rest_of_literal(chars: &mut std::str::Chars) -> String {
        let mut text = String::new();
        loop {
            match chars.next() {
                Some('"') | None => break,
                Some('\\') => match chars.next() {
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some(other) => text.push(other),
                    None => break,
                },
                Some(c) => text.push(c),
            }
        }
        text
    }

    /// `src` without what is there for the tests alone: each item under a
    /// `#[cfg(test)]` of the file's own (its tests, a helper or a constant
    /// of theirs) — the rest of the file is read, wherever they stand.
    fn without_tests(src: &str) -> String {
        let mut out = String::new();
        let mut lines = src.lines();
        while let Some(line) = lines.next() {
            if line.trim_end() != "#[cfg(test)]" {
                out.push_str(line);
                out.push('\n');
                continue;
            }
            // The item it covers: past its own attributes and words, to its
            // `;`, or to the `}` that closes it (the file's own items close at
            // the left edge).
            for item in lines.by_ref() {
                let item = item.trim_end();
                if item.starts_with("#[") || item.starts_with("///") || item.starts_with("//") {
                    continue;
                }
                if item.ends_with(';') && !item.contains('{') {
                    break;
                }
                if item.contains('{') && !item.ends_with('}') {
                    for inner in lines.by_ref() {
                        if inner.trim_end() == "}" {
                            break;
                        }
                    }
                }
                break;
            }
        }
        out
    }

    #[test]
    fn the_scan_leaves_out_test_items_only() {
        let src = "fn a() { tr(\"A\"); }\n#[cfg(test)]\nconst W: f32 = 1.0;\nfn b() { tr(\"B\"); }\n\
                   #[cfg(test)]\n/// helper\npub fn h() {\n    tr(\"T\");\n}\nfn c() { tr(\"C\"); }\n\
                   #[cfg(test)]\nmod tests {\n    fn t() { tr(\"U\"); }\n}\n";
        assert_eq!(tr_literals(&without_tests(src)), ["A", "B", "C"]);
    }

    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                sources(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }

    #[test]
    fn the_scan_reads_every_branch_and_every_arm() {
        let src = "fn a(s: S) -> &'static str { tr(match s { S::A => \"A\", S::B => { \"B\" } }) }\n\
                   fn b(x: &str) { tr(match x { \"pattern\" => \"C\", _ => \"D\" }); }\n\
                   fn c(y: bool) { trc(if y { \"E|e\" } else { \"F|f\" }); tr(\n    \"G\",\n); }\n";
        let mut found = tr_literals(src);
        found.sort();
        assert_eq!(found, ["A", "B", "C", "D", "E|e", "F|f", "G"]);
    }

    /// Every string the shell hands the translator is in every language: a
    /// new `tr("…")` — or `trc`, `tr_dyn` of a literal, a branch of a
    /// `tr(if …)`, an arm of a `tr(match …)` — without its entry in each of
    /// the six whole catalogues fails here, with the strings each one lacks.
    /// (Until 2026-12-15 only Spanish was held so, and Portugal's had fallen
    /// 71 strings behind: they showed in Brazil's words. The other half — a
    /// visible string that never reaches `tr` — is `tools/i18n/scan.py`'s to
    /// find, and `WAVERUNNER_I18N=pseudo`'s to show.)
    #[test]
    fn every_translated_string_is_in_every_language() {
        let mut files = Vec::new();
        sources(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        assert!(files.len() > 50, "the daemon's sources were not found");
        let mut keys = std::collections::BTreeSet::new();
        for file in files {
            let src = std::fs::read_to_string(&file).unwrap_or_default();
            // (Tests hand `tr` strings of their own.)
            keys.extend(tr_literals(&without_tests(&src)));
        }
        assert!(keys.len() > 1000, "only {} strings were found", keys.len());
        let mut lacking = Vec::new();
        for tag in WHOLE {
            let table = catalogue_of(tag);
            let missing: Vec<&String> = keys.iter().filter(|k| !table.contains_key(*k)).collect();
            if !missing.is_empty() {
                lacking.push(format!("{tag}.json lacks {} string(s): {missing:#?}", missing.len()));
            }
        }
        assert!(lacking.is_empty(), "{}", lacking.join("\n"));
    }

    /// What reaches the translator through a table (a setting's name, a
    /// module's words, the Shortcuts page's lines) is no literal the test
    /// above can see; each such table's own test holds its strings to
    /// Spanish (`every_setting_and_its_words_have_their_spanish`,
    /// `every_module_word_has_its_spanish`…). So every whole catalogue has
    /// every string Spanish has: what is said in Spanish is said in each
    /// language.
    #[test]
    fn every_language_has_every_string_spanish_has() {
        let es = catalogue_of("es");
        let mut lacking = Vec::new();
        for tag in WHOLE.into_iter().filter(|t| *t != "es") {
            let table = catalogue_of(tag);
            let mut missing: Vec<&String> = es.keys().filter(|k| !table.contains_key(*k)).collect();
            missing.sort();
            if !missing.is_empty() {
                lacking.push(format!("{tag}.json lacks {} of Spanish's string(s): {missing:#?}", missing.len()));
            }
        }
        assert!(lacking.is_empty(), "{}", lacking.join("\n"));
    }

    /// A translation keeps the holes of its English: a `{name}` lost or
    /// misspelt would show the braces, or drop a value.
    #[test]
    fn a_translation_keeps_its_holes() {
        let holes = |s: &str| {
            let mut found: Vec<String> = Vec::new();
            let mut rest = s;
            while let Some(open) = rest.find('{') {
                let Some(close) = rest[open..].find('}') else { break };
                found.push(rest[open..open + close + 1].to_owned());
                rest = &rest[open + close + 1..];
            }
            found.sort();
            found
        };
        // Every catalogue built in: a file that does not parse would leave
        // its language English without a word.
        for (tag, text) in EMBEDDED {
            let table: HashMap<String, String> =
                serde_json::from_str(text).unwrap_or_else(|e| panic!("{tag}.json does not parse: {e}"));
            for (en, there) in &table {
                assert_eq!(holes(en), holes(there), "{tag}: {en:?} → {there:?}");
                assert!(!there.is_empty(), "{tag}: {en:?} has an empty translation");
            }
        }
    }

    /// Each language on the Language page is named as its speakers write it,
    /// and a country's wording is found before its language's.
    #[test]
    fn every_language_has_its_name_and_a_country_its_wording() {
        for tag in catalogues() {
            assert_ne!(language_name(&tag), tag, "{tag} has no name of its own");
        }
        assert_eq!(locale_tags(Some("pt_PT.UTF-8".into()), None, None), Some(vec!["pt_PT".to_owned(), "pt".to_owned()]));
        assert_eq!(locale_tags(Some("pt_BR.UTF-8".into()), None, None), Some(vec!["pt_BR".to_owned(), "pt".to_owned()]));
        assert_eq!(locale_tags(None, None, Some("fr_FR.UTF-8".into())), Some(vec!["fr_FR".to_owned(), "fr".to_owned()]));
    }

    /// Latin America says "computadora", Spain "computador" (Max,
    /// 2026-11-11): Spain's catalogue holds only its own words, each one a
    /// string Spanish has, and is laid over Spanish.
    #[test]
    fn spain_says_computador_over_latin_americas_computadora() {
        let table = |tag: &str| -> HashMap<String, String> {
            let (_, text) = EMBEDDED.iter().find(|(t, _)| *t == tag).expect("built in");
            serde_json::from_str(text).expect("parses")
        };
        let (es, spain) = (table("es"), table("es_ES"));
        for (en, there) in &spain {
            assert!(es.contains_key(en), "es_ES: {en:?} is not a string Spanish has");
            assert!(!there.to_lowercase().contains("computadora") || en.contains("computer name"), "es_ES: {en:?} → {there:?}");
        }
        for (en, there) in &es {
            if !en.contains("computer name") {
                assert!(!there.contains("computador ") && !there.ends_with("computador") && !there.contains("computadores"), "es: {en:?} → {there:?}");
                // …and every "computadora" has Spain's word laid over it
                // (2026-12-15: the speakers', the microphone's and two
                // pairing questions said "computadora" in Spain too).
                assert!(!there.to_lowercase().contains("computadora") || spain.contains_key(en), "es_ES: no \"computador\" for {en:?} → {there:?}");
            }
        }
        assert_eq!(es["This computer"], "Esta computadora");
        assert_eq!(spain["This computer"], "Este computador");
        let mut laid = es.clone();
        laid.extend(spain);
        assert_eq!(laid["This computer"], "Este computador");
        assert_eq!(laid["Wi-Fi"], es["Wi-Fi"]);
    }

    /// Spanish speaks with "tú", in Latin America's catalogue too (Max's
    /// decision 38, 2026-12-12: some twenty strings said "vos" — "Presioná una
    /// tecla" on the first lock — beside 2,800 that never did, and an
    /// installer that says "Selecciona"). Spain says no "acá" either, and its
    /// word is "computador", not "ordenador" (six later strings had slipped).
    /// What Spain reads, laid over Spanish, holds none of them.
    #[test]
    fn spanish_is_not_spoken_with_vos() {
        let table = |tag: &str| -> HashMap<String, String> {
            let (_, text) = EMBEDDED.iter().find(|(t, _)| *t == tag).expect("built in");
            serde_json::from_str(text).expect("parses")
        };
        let (mut laid, spain) = (table("es"), table("es_ES"));
        for (en, there) in &spain {
            // (The search words of the About page name every word for it.)
            assert!(!there.contains("ordenador") || en.contains("computer name"), "es_ES: {en:?} → {there:?}");
        }
        let latin_america = laid.clone();
        laid.extend(spain);
        let vos = [
            "Presioná", "Elegí", "Hacé", "Tocá", "tocá", "Agregá", "Preguntá", "Probá", "probá", "Subí", "Abrí",
            "iniciá", "escribí ", "escribís", "entrás", "preguntás", "Instalalo", "Formateala", "Prendela",
            "Descargalo", " acá",
        ];
        for (en, there) in &laid {
            for word in vos {
                assert!(!there.contains(word), "Spain reads {word:?}: {en:?} → {there:?}");
            }
        }
        for (en, there) in &latin_america {
            // ("acá" is Latin America's own word; only the verbs are held.)
            for word in vos.iter().filter(|w| **w != " acá") {
                assert!(!there.contains(word), "Spanish says {word:?}: {en:?} → {there:?}");
            }
        }
        assert_eq!(latin_america["Press any key to unlock"], "Presiona una tecla para desbloquear");
        assert_eq!(laid["Press any key to unlock"], "Pulsa una tecla para desbloquear");
    }

    #[test]
    fn a_search_folds_case_and_accents() {
        assert_eq!(fold("Energía"), "energia");
        assert_eq!(fold("Réglages ÉCRAN"), "reglages ecran");
        assert_eq!(fold("Größe"), "grosse");
        assert_eq!(fold("Atualização"), "atualizacao");
        assert_eq!(fold("Niño"), "nino");
        // Nothing else changes: the holes and the rest of a text stay.
        assert_eq!(fold("{n} GB · 5 GHz"), "{n} gb · 5 ghz");
    }

    #[test]
    fn fill_puts_each_value_in_its_hole() {
        assert_eq!(fill("Connected to {name}", &[("name", &"HOLA")]), "Connected to HOLA");
        // The translator's order, not the caller's.
        assert_eq!(fill("{1} de {0} en uso", &[("0", &"8 GB"), ("1", &3.5)]), "3.5 de 8 GB en uso");
        // An unknown hole and a lone brace are left as written.
        assert_eq!(fill("{x} and {y", &[("y", &1)]), "{x} and {y");
        assert_eq!(fill("no holes", &[]), "no holes");
    }

    #[test]
    fn tr_without_init_returns_the_literal() {
        // Tests never call init(); every string must survive untranslated.
        assert_eq!(tr("No results"), "No results");
    }

    #[test]
    fn tr_dyn_passes_dynamic_strings_through_untranslated() {
        // Engine-built titles (Strings, not literals) survive the same way.
        let title = String::from("Open copied files");
        assert_eq!(tr_dyn(&title), "Open copied files");
    }

    #[test]
    fn locale_tags_prefer_lc_all_and_order_specific_first() {
        assert_eq!(
            locale_tags(Some("es_BO.UTF-8".into()), Some("de_DE".into()), None),
            Some(vec!["es_BO".to_owned(), "es".to_owned()])
        );
        assert_eq!(
            locale_tags(None, None, Some("fr".into())),
            Some(vec!["fr".to_owned()])
        );
        // Empty LC_ALL falls through to the next variable.
        assert_eq!(
            locale_tags(Some(String::new()), None, Some("pt_BR".into())),
            Some(vec!["pt_BR".to_owned(), "pt".to_owned()])
        );
    }

    #[test]
    fn locale_tags_treat_c_posix_and_english_as_source() {
        assert_eq!(locale_tags(Some("C".into()), None, None), None);
        assert_eq!(locale_tags(Some("POSIX".into()), None, None), None);
        assert_eq!(locale_tags(Some("en_US.UTF-8".into()), None, None), None);
        assert_eq!(locale_tags(None, None, None), None);
    }

    #[test]
    fn read_file_parses_a_flat_map_and_rejects_junk() {
        let dir = std::env::temp_dir().join("waverunner-i18n-test");
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("es.json");
        std::fs::write(&good, br#"{"No results": "Sin resultados"}"#).unwrap();
        let map = read_file(&good).unwrap();
        assert_eq!(map.get("No results").unwrap(), "Sin resultados");
        let bad = dir.join("bad.json");
        std::fs::write(&bad, b"[1,2,3]").unwrap();
        assert!(read_file(&bad).is_none());
        assert!(read_file(&dir.join("absent.json")).is_none());
    }
}
