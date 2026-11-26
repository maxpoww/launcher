//! Where the AI stands on this computer: what the system put here
//! (`/etc/golem/ai.json`, Golem's `base/ai.nix`), the owner's own switch
//! (`~/.config/golem/ai.json`), the model's file and its two units. Read
//! from files and links only, as the Golem page reads the machine: no
//! program is asked (systemd keeps `/run/systemd/units/invocation:<unit>`
//! for as long as a unit is up).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What the system wrote for the owner's programs.
#[derive(Debug, Clone, Deserialize)]
pub struct Facts {
    pub model: ModelFacts,
    pub socket: PathBuf,
    #[serde(default)]
    pub units: Units,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ModelFacts {
    #[allow(dead_code)]
    pub id: String,
    pub name: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Units {
    pub model: String,
    pub fetch: String,
}

impl Default for Units {
    fn default() -> Self {
        Self { model: "golem-model.service".into(), fetch: "golem-model-fetch.service".into() }
    }
}

/// `/` on a machine; a made-up one in the tests (`GOLEM_FACTS_ROOT`).
pub fn root() -> PathBuf {
    std::env::var_os("GOLEM_FACTS_ROOT").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// Under the root: `at(root, "/etc/golem/ai.json")`.
pub fn at(root: &Path, path: &str) -> PathBuf {
    root.join(path.trim_start_matches('/'))
}

/// The system's facts, or None where the AI is not on this computer.
pub fn facts(root: &Path) -> Option<Facts> {
    let path = std::env::var_os("GOLEM_AI_FACTS").map_or_else(|| at(root, "/etc/golem/ai.json"), PathBuf::from);
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// The owner's switch: `~/.config/golem/ai.json`, `{"on": true}`.
pub fn switch_file() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"));
    config.join("golem").join("ai.json")
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Switch {
    #[serde(default)]
    on: bool,
}

/// Off unless the owner turned it on.
pub fn is_on(file: &Path) -> bool {
    std::fs::read_to_string(file).ok().and_then(|t| serde_json::from_str::<Switch>(&t).ok()).is_some_and(|s| s.on)
}

/// Turn the owner's switch: written whole, then put in place.
pub fn set_on(file: &Path, on: bool) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(&Switch { on }).unwrap_or_default() + "\n")?;
    std::fs::rename(tmp, file)
}

/// How the model stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    NotInstalled,
    Off,
    NotDownloaded,
    Downloading,
    Ready,
    Running,
}

/// The whole answer to `golem-gate status`.
#[derive(Debug, Serialize)]
pub struct Status {
    pub installed: bool,
    pub on: bool,
    pub state: State,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<f64>,
}

/// A unit is up while systemd keeps its invocation link.
pub fn unit_up(root: &Path, unit: &str) -> bool {
    std::fs::symlink_metadata(at(root, "/run/systemd/units").join(format!("invocation:{unit}"))).is_ok()
}

/// The model's file is here, and root verified it against the catalogue.
pub fn verified(facts: &Facts, root: &Path) -> bool {
    let path = at(root, &facts.model.path.to_string_lossy());
    let mark = PathBuf::from(format!("{}.verified", path.display()));
    path.is_file() && std::fs::read_to_string(mark).is_ok_and(|t| t.trim() == facts.model.sha256)
}

/// How far a download has come (0 to 1).
fn progress(facts: &Facts, root: &Path) -> f64 {
    let dir = at(root, &facts.model.path.to_string_lossy());
    let part = dir.parent().map(|d| d.join(".partial").join(&facts.model.file));
    let have = part.and_then(|p| std::fs::metadata(p).ok()).map_or(0, |m| m.len());
    if facts.model.size == 0 {
        return 0.0;
    }
    (have as f64 / facts.model.size as f64).clamp(0.0, 1.0)
}

pub fn status(root: &Path, switch: &Path) -> Status {
    let Some(facts) = facts(root) else {
        return Status { installed: false, on: false, state: State::NotInstalled, model: None, size_bytes: None, progress: None };
    };
    let on = is_on(switch);
    let mut progress_now = None;
    let state = if !on {
        State::Off
    } else if unit_up(root, &facts.units.fetch) {
        progress_now = Some((progress(&facts, root) * 1000.0).round() / 1000.0);
        State::Downloading
    } else if !verified(&facts, root) {
        State::NotDownloaded
    } else if unit_up(root, &facts.units.model) {
        State::Running
    } else {
        State::Ready
    };
    Status { installed: true, on, state, model: Some(facts.model.name.clone()), size_bytes: Some(facts.model.size), progress: progress_now }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rig::Rig;

    #[test]
    fn the_states_one_after_another() {
        let rig = Rig::new("states");
        let switch = rig.root.join("home/.config/golem/ai.json");
        assert_eq!(status(&rig.root, &switch).state, State::NotInstalled);
        rig.facts();
        assert_eq!(status(&rig.root, &switch).state, State::Off);
        set_on(&switch, true).unwrap();
        assert!(is_on(&switch));
        assert_eq!(status(&rig.root, &switch).state, State::NotDownloaded);
        rig.up("golem-model-fetch.service");
        rig.write("/var/lib/golem/models/.partial/tiny.gguf", "12345");
        let s = status(&rig.root, &switch);
        assert_eq!(s.state, State::Downloading);
        assert_eq!(s.progress, Some(0.5));
        rig.down("golem-model-fetch.service");
        rig.write("/var/lib/golem/models/tiny.gguf", "0123456789");
        rig.write("/var/lib/golem/models/tiny.gguf.verified", "not-it\n");
        assert_eq!(status(&rig.root, &switch).state, State::NotDownloaded, "a mark for another fingerprint is no mark");
        rig.write("/var/lib/golem/models/tiny.gguf.verified", "abc\n");
        assert_eq!(status(&rig.root, &switch).state, State::Ready);
        rig.up("golem-model.service");
        let s = status(&rig.root, &switch);
        assert_eq!(s.state, State::Running);
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""state":"running""#) && json.contains(r#""model":"Tiny""#) && !json.contains("progress"), "{json}");
        set_on(&switch, false).unwrap();
        assert_eq!(status(&rig.root, &switch).state, State::Off);
    }
}
