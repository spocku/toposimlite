//! Recent work: the projects opened or saved lately, for the home screen. Kept in
//! `%APPDATA%\toposimlite\recent.json`, newest first, at most [`MAX`] of them.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The most projects remembered.
pub const MAX: usize = 24;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub name: String,
    /// The day it was last opened or saved, `YYYY-MM-DD`.
    pub opened: String,
    /// Names of the tests run on it, oldest first.
    #[serde(default)]
    pub tests: Vec<String>,
    /// A small picture of the part: a PNG file in the settings folder.
    #[serde(default)]
    pub thumbnail_png: Option<String>,
}

impl Entry {
    /// The project file is still there.
    pub fn exists(&self) -> bool {
        std::path::Path::new(&self.path).is_file()
    }
}

fn file() -> Option<PathBuf> {
    Some(crate::state::settings_dir()?.join("recent.json"))
}

/// `entry` first, any older entry for the same file dropped (its tests and picture kept when
/// the new one has none), and the list cut to [`MAX`].
pub fn merged(mut list: Vec<Entry>, mut entry: Entry) -> Vec<Entry> {
    if let Some(i) = list.iter().position(|e| e.path == entry.path) {
        let old = list.remove(i);
        if entry.tests.is_empty() {
            entry.tests = old.tests;
        }
        if entry.thumbnail_png.is_none() {
            entry.thumbnail_png = old.thumbnail_png;
        }
    }
    list.insert(0, entry);
    list.truncate(MAX);
    list
}

pub fn parse(text: &str) -> Vec<Entry> {
    let mut list: Vec<Entry> = serde_json::from_str(text).unwrap_or_default();
    list.truncate(MAX);
    list
}

pub fn to_text(list: &[Entry]) -> String {
    serde_json::to_string_pretty(list).unwrap_or_else(|_| "[]".into())
}

pub fn load() -> Vec<Entry> {
    file()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .map(|t| parse(&t))
        .unwrap_or_default()
}

fn save(list: &[Entry]) {
    if let Some(f) = file() {
        let _ = crate::state::write_safely(&f, to_text(list).as_bytes());
    }
}

/// The saved list, each with whether its file is still there. Read once when the list
/// changes, never every frame.
pub fn checked() -> Vec<(Entry, bool)> {
    load()
        .into_iter()
        .map(|e| {
            let ok = e.exists();
            (e, ok)
        })
        .collect()
}

/// Puts `entry` at the front of the saved list.
pub fn touch(entry: Entry) {
    save(&merged(load(), entry));
}

/// Forgets a project (the file itself is left alone).
pub fn remove(path: &str) {
    let mut list = load();
    list.retain(|e| e.path != path);
    save(&list);
}

/// Changes the saved entry for `path`, if there is one.
pub fn update(path: &str, change: impl FnOnce(&mut Entry)) {
    let mut list = load();
    if let Some(e) = list.iter_mut().find(|e| e.path == path) {
        change(e);
        save(&list);
    }
}

/// Where a project's picture goes.
pub fn thumbnail_path(project: &str) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    project.hash(&mut h);
    let dir = crate::state::settings_dir()?.join("thumbnails");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join(format!("{:016x}.png", h.finish())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str) -> Entry {
        Entry {
            path: path.into(),
            name: path.trim_end_matches(".topo").into(),
            opened: "2026-12-12".into(),
            tests: vec![],
            thumbnail_png: None,
        }
    }

    #[test]
    fn recent_list_is_capped_and_most_recent_first() {
        let mut list = vec![];
        for i in 0..30 {
            list = merged(list, entry(&format!("p{i}.topo")));
        }
        assert_eq!(list.len(), MAX);
        assert_eq!(list[0].path, "p29.topo");
        assert_eq!(list[MAX - 1].path, "p6.topo");
        // Opening one again moves it to the front without a copy, and keeps its tests.
        list[5].tests.push("Tension".into());
        let again = list[5].path.clone();
        let list = merged(list, entry(&again));
        assert_eq!(list.len(), MAX);
        assert_eq!(list[0].path, again);
        assert_eq!(list[0].tests, vec!["Tension".to_string()]);
        assert_eq!(list.iter().filter(|e| e.path == again).count(), 1);
        // Read back from text.
        let back = parse(&to_text(&list));
        assert_eq!(back, list);
        assert!(parse("not json").is_empty());
    }
}
