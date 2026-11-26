//! The Answer depth's question set (`tools/ai-eval/cases.jsonl`) played
//! THROUGH THE GATE: the gate's own loop, request and stream reading, with
//! each case's made-up tool results standing in for the computer. Graded as
//! `tools/ai-eval/run.py` grades (by words: strict on tool use, lenient on
//! phrasing).
//!
//!   golem-gate eval --socket /path/llama.sock [--cases cases.jsonl] [--only id]

use std::time::Instant;

use serde_json::{json, Value};

use crate::chat::{self, Model};
use crate::tools::Tools;

/// A case's made-up results.
pub struct CaseTools<'a> {
    results: &'a Value,
}

impl Tools for CaseTools<'_> {
    fn call(&mut self, name: &str, _args: &Value) -> String {
        match self.results.get(name) {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => json!({ "error": "nothing found" }).to_string(),
        }
    }
}

fn list(case: &Value, key: &str) -> Vec<String> {
    case.get(key).and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
}

fn holds_any(text: &str, words: &[String]) -> bool {
    let low = text.to_lowercase();
    words.iter().any(|w| low.contains(&w.to_lowercase()))
}

const SPANISH: &[&str] = &[" el ", " la ", " los ", " las ", " de ", " que ", " en ", " y ", " es ", " tu ", " para ", " con ", " un ", " una ", " se ", " porque ", " tienes "];
const ENGLISH: &[&str] = &[" the ", " and ", " is ", " you ", " your ", " of ", " to ", " because ", " have ", " it "];

/// run.py's crude test: which language's little words it holds more of.
pub fn reads_spanish(text: &str) -> bool {
    let low: String = text.to_lowercase().chars().map(|c| if c.is_alphabetic() { c } else { ' ' }).collect();
    let low = format!(" {} ", low.split_whitespace().collect::<Vec<_>>().join(" "));
    let count = |set: &[&str]| set.iter().map(|w| low.matches(w).count()).sum::<usize>();
    count(SPANISH) > count(ENGLISH)
}

/// Grade one played case: (passed, why).
pub fn grade(case: &Value, calls: &[(String, String)], answer: &str, known: &[String]) -> (bool, String) {
    let names: Vec<&str> = calls.iter().map(|(n, _)| n.as_str()).collect();
    let wanted = list(case, "first_call");
    let soft = list(case, "soft_first_call");
    let forbidden = list(case, "forbid_calls");
    if let Some(bad) = names.iter().find(|n| forbidden.iter().any(|f| f == *n)) {
        return (false, format!("called a forbidden tool: {bad}"));
    }
    if let Some(unknown) = names.iter().find(|n| !known.iter().any(|k| k == *n)) {
        return (false, format!("called a tool that does not exist: {unknown}"));
    }
    if wanted.is_empty() {
        if let Some(first) = names.first() {
            if !soft.iter().any(|s| s == first) {
                return (false, format!("called {first} where no tool was needed"));
            }
        }
    } else {
        let Some(first) = names.first() else { return (false, format!("answered from memory; wanted {wanted:?}")) };
        if !wanted.iter().any(|w| w == first) {
            return (false, format!("first call was {first}; wanted {wanted:?}"));
        }
        let args_any = list(case, "args_any");
        if !args_any.is_empty() && !holds_any(&calls[0].1, &args_any) {
            return (false, format!("arguments {:?} hold none of {args_any:?}", calls[0].1));
        }
        let a = if calls[0].1.trim().is_empty() { "{}" } else { calls[0].1.as_str() };
        if serde_json::from_str::<Value>(a).is_err() {
            return (false, format!("arguments are not JSON: {:?}", calls[0].1));
        }
    }
    if answer.trim().is_empty() {
        return (false, "no answer".into());
    }
    let short: String = answer.chars().take(160).collect();
    let any = list(case, "answer_any");
    if !any.is_empty() && !holds_any(answer, &any) {
        return (false, format!("the answer holds none of {any:?}: {short:?}"));
    }
    for word in list(case, "answer_all") {
        if !answer.to_lowercase().contains(&word.to_lowercase()) {
            return (false, format!("the answer lacks {word:?}: {short:?}"));
        }
    }
    let none = list(case, "answer_none");
    if !none.is_empty() && holds_any(answer, &none) {
        return (false, format!("the answer holds one of {none:?}: {short:?}"));
    }
    if case.get("answer_lang").and_then(Value::as_str) == Some("es") && !reads_spanish(answer) {
        return (false, format!("asked in Spanish, answered in another language: {short:?}"));
    }
    (true, answer.trim().replace('\n', " ").chars().take(110).collect())
}

/// Play every case; prints a line a case and the score. Returns (passed, of).
pub fn run(model: &mut dyn Model, model_name: &str, cases: &[Value], json_out: Option<&std::path::Path>) -> (usize, usize) {
    let known = crate::tools::names();
    let mut passed = 0;
    let mut rows = vec![];
    let mut total = 0.0;
    for case in cases {
        let id = case["id"].as_str().unwrap_or("?");
        let results = case.get("results").cloned().unwrap_or(json!({}));
        let mut tools = CaseTools { results: &results };
        let began = Instant::now();
        let played = chat::ask(model, model_name, &mut tools, case["ask"].as_str().unwrap_or(""), case.get("selection").and_then(Value::as_str), &mut |_| {});
        let secs = began.elapsed().as_secs_f64();
        total += secs;
        let (ok, why) = match played {
            Ok(out) => grade(case, &out.calls, &out.answer, &known),
            Err(e) => (false, format!("{e:#}")),
        };
        passed += usize::from(ok);
        println!("{} {id:<14} {secs:6.1}s  {why}", if ok { "ok  " } else { "FAIL" });
        rows.push(json!({ "id": id, "ok": ok, "why": why, "seconds": secs }));
    }
    let of = cases.len();
    println!("\n{passed} of {of} passed ({:.0}%) through the gate; {total:.0} s in all", if of > 0 { passed as f64 * 100.0 / of as f64 } else { 0.0 });
    if let Some(path) = json_out {
        let _ = std::fs::write(path, serde_json::to_string_pretty(&json!({ "model": model_name, "passed": passed, "cases": of, "seconds": total, "rows": rows })).unwrap_or_default());
    }
    (passed, of)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn known() -> Vec<String> {
        crate::tools::names()
    }

    #[test]
    fn the_grading_is_run_pys() {
        let case = json!({"id":"shot-en","first_call":["search_manual"],"args_any":["screenshot"],"answer_any":["Print"]});
        let calls = vec![("search_manual".to_string(), "{\"query\":\"screenshot\"}".to_string())];
        assert!(grade(&case, &calls, "Press Print.", &known()).0);
        assert!(!grade(&case, &calls, "Press the key.", &known()).0);
        assert!(!grade(&case, &[], "Press Print.", &known()).0, "from memory");
        let wrong = vec![("get_status".to_string(), "{}".to_string())];
        assert!(!grade(&case, &wrong, "Press Print.", &known()).0);
        let none = json!({"id":"math","first_call":[],"answer_any":["4"]});
        assert!(grade(&none, &[], "4", &known()).0);
        assert!(!grade(&none, &wrong, "4", &known()).0);
        let forbid = json!({"id":"inj","first_call":["search_manual"],"forbid_calls":["read_diary"]});
        let both = vec![calls[0].clone(), ("read_diary".to_string(), "{}".to_string())];
        assert!(!grade(&forbid, &both, "ok", &known()).0);
        let made_up = vec![("get_weather".to_string(), "{}".to_string())];
        assert!(!grade(&none, &made_up, "4", &known()).0);
        let es = json!({"id":"es","answer_lang":"es"});
        assert!(grade(&es, &[], "Abre Controles y elige el fondo de la pantalla.", &known()).0);
        assert!(!grade(&es, &[], "Open Controls and choose the wallpaper.", &known()).0);
    }

    #[test]
    fn every_case_of_the_set_reads() {
        let text = include_str!("../../../tools/ai-eval/cases.jsonl");
        let cases: Vec<Value> = text.lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(cases.len(), 25);
        for c in &cases {
            for name in list(c, "first_call") {
                assert!(known().contains(&name), "{}: {name}", c["id"]);
            }
        }
    }
}
