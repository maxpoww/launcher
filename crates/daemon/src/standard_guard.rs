//! THE STANDARD's "no loose numbers" (design standard 0.1, D13), for the
//! rates: every exponential approach — `ease_toward`'s rate, a `Glide`'s —
//! takes one of the three tempos (`tokens::TEMPO_QUICK`, `TEMPO_STANDARD`,
//! `TEMPO_CALM`) or a named constant made from one, never a number written at
//! the call. The sources are read as text, the way a reviewer would.
//!
//! Skipped: `tokens.rs` (where the numbers live), `animation.rs` (the
//! primitives and their own tests) and `card/` (Max: "never change the card").

use std::path::{Path, PathBuf};

/// Files that may still pass a number, and why. Keep it small: a deliberate
/// physics, or a surface another pass converts.
const ALLOWED: &[(&str, &str)] = &[];

/// Every `.rs` under `dir`, as paths relative to `root`.
fn sources(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(root, &path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let rel = path.strip_prefix(root).unwrap_or(&path).to_string_lossy().replace('\\', "/");
            if let Ok(text) = std::fs::read_to_string(&path) {
                out.push((rel, text));
            }
        }
    }
}

fn src_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("src")
}

/// The top-level arguments of the call whose `(` is at `open`.
fn call_args(text: &str, open: usize) -> Vec<String> {
    let mut depth = 0usize;
    let mut args = Vec::new();
    let mut cur = String::new();
    for c in text[open..].chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    args.push(cur);
                    return args;
                }
            }
            ',' if depth == 1 => {
                args.push(std::mem::take(&mut cur));
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    args
}

/// A bare number: `14.0`, `20`, `16_f32`, `-3.5`.
fn is_number(arg: &str) -> bool {
    let a = arg.trim().trim_start_matches('-').replace('_', "");
    let a = a.strip_suffix("f32").unwrap_or(&a);
    !a.is_empty() && a.chars().next().is_some_and(|c| c.is_ascii_digit()) && a.parse::<f32>().is_ok()
}

/// `(line, what)` of every number passed as a rate in `text`.
fn loose_rates(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let line_of = |at: usize| text[..at].matches('\n').count() + 1;
    // `ease_toward(current, target, dt, RATE, snap)`.
    for (at, _) in text.match_indices("ease_toward(") {
        let args = call_args(text, at + "ease_toward".len());
        if let Some(rate) = args.get(3).filter(|a| is_number(a)) {
            found.push((line_of(at), format!("ease_toward rate {}", rate.trim())));
        }
    }
    // A Glide's `step(target, dt, RATE, snap)` (the other steps take no rate).
    for (at, _) in text.match_indices(".step(") {
        let args = call_args(text, at + ".step".len());
        if args.len() == 4 && is_number(&args[2]) {
            found.push((line_of(at), format!("step rate {}", args[2].trim())));
        }
    }
    found
}

#[test]
fn no_loose_rates() {
    let root = src_root();
    let mut files = Vec::new();
    sources(&root, &root, &mut files);
    assert!(files.len() > 50, "the daemon's sources were not found under {}", root.display());
    let mut loose = Vec::new();
    for (rel, text) in &files {
        let skipped = rel == "tokens.rs" || rel == "animation.rs" || rel == "standard_guard.rs" || rel.starts_with("card/");
        if skipped || ALLOWED.iter().any(|(f, _)| f == rel) {
            continue;
        }
        for (line, what) in loose_rates(text) {
            loose.push(format!("{rel}:{line}: {what}"));
        }
    }
    assert!(
        loose.is_empty(),
        "a rate is a tempo of THE STANDARD (tokens::TEMPO_QUICK / TEMPO_STANDARD / TEMPO_CALM), not a number:\n{}",
        loose.join("\n")
    );
}

#[test]
fn the_allowed_files_still_need_it() {
    // An allowance that is no longer used is taken out (the list stays small).
    let root = src_root();
    for (file, why) in ALLOWED {
        let text = std::fs::read_to_string(root.join(file)).unwrap_or_default();
        assert!(!loose_rates(&text).is_empty(), "{file} ({why}) passes no number now: take it off ALLOWED");
    }
}

#[test]
fn the_guard_reads_a_call_as_a_call() {
    assert_eq!(loose_rates("let (v, m) = ease_toward(a, f(b, c), dt, 14.0, 0.5);").len(), 1);
    assert!(loose_rates("ease_toward(a, b, dt, crate::tokens::TEMPO_CALM, 0.5)").is_empty());
    assert_eq!(loose_rates("g.step(1.0, dt, 13.0, 0.001)").len(), 1);
    assert!(loose_rates("m.step(true, 0.016); f.step(target, dt);").is_empty());
}

#[test]
fn box_radius_is_written_once() {
    let root = src_root();
    let mut files = Vec::new();
    sources(&root, &root, &mut files);
    let defined: Vec<&str> = files
        .iter()
        .filter(|(rel, _)| rel != "standard_guard.rs")
        // clipboard.rs keeps the card's own corner: card/view.rs imports it,
        // and the card is never changed (Max's rule).
        .filter(|(rel, _)| rel != "clipboard.rs")
        .filter(|(_, text)| text.lines().any(|l| l.contains("const BOX_RADIUS:")))
        .map(|(rel, _)| rel.as_str())
        .collect();
    assert_eq!(defined.len(), 1, "BOX_RADIUS must be defined once (THE KIT's): found in {defined:?}");
}
