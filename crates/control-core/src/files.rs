//! Control's own files (SPEC §8): every file carries `schema`, is written
//! atomically (FS-3), and a file from a newer version is kept, not overwritten
//! with defaults (FS-2: a downgrade keeps unknown fields or restores the backup).

use std::io;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

/// Folders under `arcade/control` in the platform folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dirs {
    pub config: PathBuf,
    pub cache: PathBuf,
    pub data: PathBuf,
}

impl Dirs {
    pub fn under(root: &Path) -> Dirs {
        Dirs { config: root.join("config"), cache: root.join("cache"), data: root.join("data") }
    }
    pub fn settings(&self) -> PathBuf {
        self.config.join("settings.json")
    }
    pub fn index(&self, source: &str) -> PathBuf {
        self.cache.join(format!("index-{source}.json"))
    }
    pub fn updates(&self) -> PathBuf {
        self.cache.join("updates.json")
    }
    pub fn storage(&self) -> PathBuf {
        self.cache.join("storage")
    }
    pub fn activity(&self) -> PathBuf {
        self.data.join("activity")
    }
    pub fn history(&self) -> PathBuf {
        self.data.join("history.bin")
    }
    pub fn logs(&self) -> PathBuf {
        self.cache.join("logs")
    }
    /// What you open and manage most (local only; Settings clears it).
    pub fn frecency(&self) -> PathBuf {
        self.data.join("frecency.json")
    }
    pub fn backups(&self) -> PathBuf {
        self.data.join("backups")
    }
}

/// Writes `bytes` to `path` through a temporary file and a rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().ok_or_else(|| io::Error::other("no parent folder"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.{}.tmp", path.file_name().and_then(|n| n.to_str()).unwrap_or("f"), std::process::id()));
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    match std::fs::rename(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// A versioned JSON document type.
pub trait Versioned: Serialize + DeserializeOwned + Default {
    const SCHEMA: u32;
    /// Moves a document from `from` to `from + 1`. The default knows no migrations.
    fn migrate(_from: u32, doc: Value) -> Result<Value, String> {
        Ok(doc)
    }
}

#[derive(Debug)]
pub enum Loaded<T> {
    /// Missing: defaults.
    Fresh(T),
    Ok(T),
    /// Migrated from an older schema; the old file was backed up next to it.
    Migrated(T, u32),
    /// Written by a newer Control: read what we understand, never write it back
    /// (the caller keeps it read-only until the user changes something).
    Newer(T, u32),
    /// Malformed: moved aside to `<name>.broken`, defaults used.
    Recovered(T, PathBuf),
}

impl<T> Loaded<T> {
    pub fn into_inner(self) -> T {
        match self {
            Loaded::Fresh(t) | Loaded::Ok(t) | Loaded::Migrated(t, _) | Loaded::Newer(t, _) | Loaded::Recovered(t, _) => t,
        }
    }
}

pub fn load<T: Versioned>(path: &Path) -> Loaded<T> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(_) => return Loaded::Fresh(T::default()),
    };
    let broken = || {
        let aside = path.with_extension("json.broken");
        let _ = std::fs::rename(path, &aside);
        Loaded::Recovered(T::default(), aside)
    };
    let Ok(mut doc) = serde_json::from_str::<Value>(&text) else { return broken() };
    let schema = doc.get("schema").and_then(Value::as_u64).unwrap_or(0) as u32;
    if schema > T::SCHEMA {
        return match serde_json::from_value::<T>(doc) {
            Ok(t) => Loaded::Newer(t, schema),
            Err(_) => Loaded::Newer(T::default(), schema),
        };
    }
    let mut v = schema;
    while v < T::SCHEMA {
        doc = match T::migrate(v, doc) {
            Ok(d) => d,
            Err(_) => return broken(),
        };
        v += 1;
    }
    if let Some(o) = doc.as_object_mut() {
        o.insert("schema".into(), Value::from(T::SCHEMA));
    }
    match serde_json::from_value::<T>(doc) {
        Ok(t) if schema < T::SCHEMA => {
            let _ = std::fs::copy(path, path.with_extension(format!("json.v{schema}.bak")));
            Loaded::Migrated(t, schema)
        }
        Ok(t) => Loaded::Ok(t),
        Err(_) => broken(),
    }
}

pub fn save<T: Versioned>(path: &Path, value: &T) -> io::Result<()> {
    let mut doc = serde_json::to_value(value).map_err(io::Error::other)?;
    if let Some(o) = doc.as_object_mut() {
        o.insert("schema".into(), Value::from(T::SCHEMA));
    }
    let mut text = serde_json::to_string_pretty(&doc).map_err(io::Error::other)?;
    text.push('\n');
    write_atomic(path, text.as_bytes())
}

#[cfg(test)]
pub(crate) fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("control-core-{tag}-{}-{:?}", std::process::id(), std::thread::current().id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
    struct Doc {
        #[serde(default)]
        name: String,
        #[serde(default)]
        count: u32,
    }
    impl Versioned for Doc {
        const SCHEMA: u32 = 2;
        fn migrate(from: u32, mut doc: Value) -> Result<Value, String> {
            if from == 1 {
                let n = doc.get("n").cloned().unwrap_or(Value::Null);
                doc["name"] = n;
            }
            Ok(doc)
        }
    }

    #[test]
    fn fresh_save_load() {
        let d = temp_dir("files1");
        let p = d.join("x.json");
        assert!(matches!(load::<Doc>(&p), Loaded::Fresh(_)));
        save(&p, &Doc { name: "a".into(), count: 2 }).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("\"schema\": 2"));
        assert!(matches!(load::<Doc>(&p), Loaded::Ok(Doc { count: 2, .. })));
    }

    #[test]
    fn migrates_with_backup() {
        let d = temp_dir("files2");
        let p = d.join("x.json");
        std::fs::write(&p, r#"{"schema":1,"n":"old"}"#).unwrap();
        match load::<Doc>(&p) {
            Loaded::Migrated(doc, 1) => assert_eq!(doc.name, "old"),
            other => panic!("{other:?}"),
        }
        assert!(d.join("x.json.v1.bak").exists());
    }

    #[test]
    fn newer_and_broken() {
        let d = temp_dir("files3");
        let p = d.join("x.json");
        std::fs::write(&p, r#"{"schema":9,"name":"future","extra":true}"#).unwrap();
        assert!(matches!(load::<Doc>(&p), Loaded::Newer(Doc { .. }, 9)));
        assert!(p.exists(), "a newer file is never moved or rewritten");
        std::fs::write(&p, "{not json").unwrap();
        assert!(matches!(load::<Doc>(&p), Loaded::Recovered(..)));
        assert!(d.join("x.json.broken").exists());
    }
}
