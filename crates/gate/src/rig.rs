//! A made-up `/` for the tests: files written under a folder of its own,
//! taken away after.

use std::path::PathBuf;

use crate::state::at;

pub struct Rig {
    pub root: PathBuf,
}

impl Rig {
    pub fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("golem-gate-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Self { root }
    }
    pub fn write(&self, path: &str, text: &str) {
        let p = at(&self.root, path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    pub fn facts(&self) {
        self.write(
            "/etc/golem/ai.json",
            r#"{"version":1,"model":{"id":"tiny","name":"Tiny","file":"tiny.gguf","size":10,"sha256":"abc","path":"/var/lib/golem/models/tiny.gguf"},"socket":"/run/golem-model/llama.sock","models_dir":"/var/lib/golem/models","units":{"model":"golem-model.service","fetch":"golem-model-fetch.service"}}"#,
        );
    }
    pub fn up(&self, unit: &str) {
        let dir = at(&self.root, "/run/systemd/units");
        std::fs::create_dir_all(&dir).unwrap();
        let _ = std::os::unix::fs::symlink("x", dir.join(format!("invocation:{unit}")));
    }
    pub fn down(&self, unit: &str) {
        let _ = std::fs::remove_file(at(&self.root, "/run/systemd/units").join(format!("invocation:{unit}")));
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
