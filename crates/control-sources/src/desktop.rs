//! freedesktop `.desktop` entries: launchers, autostart, AppImage integration.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// "foo" for foo.desktop.
    pub id: String,
    pub name: String,
    pub comment: String,
    pub exec: String,
    pub icon: String,
    pub kind: String,
    pub no_display: bool,
    pub hidden: bool,
    pub terminal: bool,
    pub wm_class: String,
    pub categories: Vec<String>,
    pub fields: BTreeMap<String, String>,
}

/// Parses the `[Desktop Entry]` group (other groups, like actions, are ignored).
pub fn parse(path: &Path, text: &str) -> Entry {
    let mut e = Entry { path: path.to_path_buf(), id: path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_string(), ..Default::default() };
    let mut in_main = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main = line == "[Desktop Entry]";
            continue;
        }
        if !in_main || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let (k, v) = (k.trim(), v.trim());
        e.fields.insert(k.to_string(), v.to_string());
        match k {
            "Name" => e.name = v.into(),
            "Comment" => e.comment = v.into(),
            "Exec" => e.exec = v.into(),
            "Icon" => e.icon = v.into(),
            "Type" => e.kind = v.into(),
            "NoDisplay" => e.no_display = v.eq_ignore_ascii_case("true"),
            "Hidden" => e.hidden = v.eq_ignore_ascii_case("true"),
            "Terminal" => e.terminal = v.eq_ignore_ascii_case("true"),
            "StartupWMClass" => e.wm_class = v.into(),
            "Categories" => e.categories = v.split(';').filter(|c| !c.is_empty()).map(String::from).collect(),
            _ => {}
        }
    }
    e
}

pub fn read(path: &Path) -> Option<Entry> {
    std::fs::read_to_string(path).ok().map(|t| parse(path, &t))
}

/// The program an `Exec=` line runs (first word, quotes removed, `env VAR=x` skipped).
pub fn exec_program(exec: &str) -> String {
    let words = split_exec(exec);
    let mut it = words.into_iter().peekable();
    if it.peek().is_some_and(|w| w == "env" || w.ends_with("/env")) {
        it.next();
        while it.peek().is_some_and(|w| w.contains('=') && !w.starts_with('/')) {
            it.next();
        }
    }
    it.next().unwrap_or_default()
}

/// Splits an Exec line by the spec's quoting rules (double quotes, backslash escapes).
pub fn split_exec(exec: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => q = !q,
            '\\' if q => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ' ' | '\t' if !q => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `.desktop` files directly in `dir`.
pub fn list(dir: &Path) -> Vec<Entry> {
    let mut v: Vec<Entry> = std::fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "desktop")).filter_map(|p| read(&p)).collect())
        .unwrap_or_default();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_main_group_only() {
        let t = "[Desktop Entry]\nName=T3 Code\nExec=\"/home/u/Applications/T3 Code.AppImage\" %U\nIcon=t3code\nType=Application\nStartupWMClass=t3code\n\n[Desktop Action new]\nName=New Window\nExec=other\n";
        let e = parse(Path::new("/x/appimagekit_t3.desktop"), t);
        assert_eq!(e.name, "T3 Code");
        assert_eq!(e.id, "appimagekit_t3");
        assert_eq!(exec_program(&e.exec), "/home/u/Applications/T3 Code.AppImage");
        assert_eq!(e.wm_class, "t3code");
    }

    #[test]
    fn exec_forms() {
        assert_eq!(exec_program("env GDK_BACKEND=x11 /opt/app/bin/app --flag"), "/opt/app/bin/app");
        assert_eq!(exec_program("/usr/bin/flatpak run --branch=stable com.discordapp.Discord"), "/usr/bin/flatpak");
        assert_eq!(split_exec(r#"sh -c "echo \"hi\"""#), vec!["sh", "-c", "echo \"hi\""]);
    }
}
