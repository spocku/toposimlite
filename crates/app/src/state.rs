//! The open project: undo, saving and autosave.
use std::path::{Path, PathBuf};
use topo_core::Design;

const UNDO_LIMIT: usize = 200;

pub struct Doc {
    pub design: Design,
    pub path: Option<PathBuf>,
    /// Goes up whenever something that affects results changes.
    pub revision: u64,
    saved: Design,
    undo: Vec<Design>,
    redo: Vec<Design>,
    /// The state before a change still in progress, such as a drag.
    pending: Option<Design>,
}

/// Everything results depend on. Names, units, optimizer settings and the saved studies do not
/// invalidate them.
fn key(d: &Design) -> Design {
    let empty = Design::empty();
    Design {
        name: String::new(),
        units: empty.units,
        optimize: empty.optimize,
        history: vec![],
        ..d.clone()
    }
}

impl Doc {
    pub fn new(design: Design) -> Self {
        Self {
            saved: design.clone(),
            design,
            path: None,
            revision: 1,
            undo: vec![],
            redo: vec![],
            pending: None,
        }
    }

    pub fn dirty(&self) -> bool {
        self.design != self.saved
    }

    /// The design without its saved studies, to hand back to `commit` after a frame: cheap
    /// to copy and compare however many study pictures the project holds.
    pub fn snapshot(&mut self) -> Design {
        let history = std::mem::take(&mut self.design.history);
        let d = self.design.clone();
        self.design.history = history;
        d
    }

    /// Call after the interface may have changed the design. `settled` is false during a drag,
    /// so one drag becomes one undo step.
    pub fn commit(&mut self, mut before: Design, settled: bool) {
        // Saved studies are a record of what was run, not an edit: undo never takes them away,
        // so undo steps do not hold them, and comparisons leave them out.
        before.history = vec![];
        let history = std::mem::take(&mut self.design.history);
        if self.design != before {
            if key(&self.design) != key(&before) {
                self.revision += 1;
            }
            self.pending.get_or_insert(before);
        }
        if settled {
            if let Some(p) = self.pending.take() {
                if p != self.design {
                    self.undo.push(p);
                    if self.undo.len() > UNDO_LIMIT {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                }
            }
        }
        self.design.history = history;
    }

    /// Puts `to` in place of the design, keeping the studies; the old design comes back
    /// without them.
    fn swap(&mut self, mut to: Design) -> Design {
        to.history = std::mem::take(&mut self.design.history);
        if key(&to) != key(&self.design) {
            self.revision += 1;
        }
        std::mem::replace(&mut self.design, to)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(d) = self.undo.pop() {
            let old = self.swap(d);
            self.redo.push(old);
        }
    }
    pub fn redo(&mut self) {
        if let Some(d) = self.redo.pop() {
            let old = self.swap(d);
            self.undo.push(old);
        }
    }

    /// Replaces the project with another document. Undo and redo start afresh, so undo can
    /// never bring back the old design under the new one's file name and studies.
    pub fn replace(&mut self, d: Design, path: Option<PathBuf>) {
        self.design = d;
        self.undo.clear();
        self.redo.clear();
        self.pending = None;
        self.saved = self.design.clone();
        self.path = path;
        self.revision += 1;
    }

    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("Cannot open: {e}"))?;
        let d = Design::from_json(&text).map_err(|e| e.to_string())?;
        self.replace(d, Some(path.to_owned()));
        Ok(())
    }

    pub fn save(&mut self, path: &Path) -> Result<(), String> {
        write_safely(path, self.design.to_json().as_bytes())?;
        self.saved = self.design.clone();
        self.path = Some(path.to_owned());
        Ok(())
    }
}

/// Writes beside the target first, so a crash never leaves a half-written file.
pub fn write_safely(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".part");
    let temp = PathBuf::from(temp);
    std::fs::write(&temp, data).map_err(|e| format!("Cannot save: {e}"))?;
    std::fs::rename(&temp, path).map_err(|e| format!("Cannot save: {e}"))
}

pub fn settings_dir() -> Option<PathBuf> {
    let d = PathBuf::from(std::env::var_os("APPDATA")?).join("toposimlite");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use topo_core::Units;

    fn change(doc: &mut Doc, settled: bool, f: impl FnOnce(&mut Design)) {
        let before = doc.design.clone();
        f(&mut doc.design);
        doc.commit(before, settled);
    }

    #[test]
    fn a_drag_is_one_undo_step() {
        let mut doc = Doc::new(Design::empty());
        for i in 0..10 {
            change(&mut doc, false, |d| d.size[0] = 0.1 + i as f64 * 0.01);
        }
        change(&mut doc, true, |_| {});
        assert!(doc.can_undo() && doc.dirty());
        doc.undo();
        assert_eq!(doc.design, Design::empty());
        assert!(!doc.can_undo());
        doc.redo();
        assert!((doc.design.size[0] - 0.19).abs() < 1e-12);
    }

    #[test]
    fn only_changes_that_matter_clear_results() {
        let mut doc = Doc::new(Design::empty());
        let r = doc.revision;
        change(&mut doc, true, |d| d.units = Units::Imperial);
        change(&mut doc, true, |d| d.name = "x".into());
        change(&mut doc, true, |d| d.optimize.volume_fraction = 0.2);
        assert_eq!(doc.revision, r);
        change(&mut doc, true, |d| d.cells = 40);
        assert!(doc.revision > r);
        let r = doc.revision;
        doc.undo();
        assert!(doc.revision > r, "undo must clear results too");
    }

    #[test]
    fn a_new_change_drops_redo() {
        let mut doc = Doc::new(Design::empty());
        change(&mut doc, true, |d| d.cells = 40);
        doc.undo();
        change(&mut doc, true, |d| d.cells = 50);
        assert!(!doc.can_redo());
    }

    #[test]
    fn files_save_open_and_bad_files_change_nothing() {
        let dir = std::env::temp_dir().join(format!("topo-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.topo");
        let mut doc = Doc::new(Design::examples().remove(1));
        doc.save(&file).unwrap();
        let mut other = Doc::new(Design::empty());
        other.open(&file).unwrap();
        assert_eq!(other.design, doc.design);
        assert!(!other.dirty());
        std::fs::write(&file, "not a project").unwrap();
        let (before, r) = (other.design.clone(), other.revision);
        assert!(other.open(&file).is_err());
        assert_eq!((other.design, other.revision), (before, r));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn undo_never_crosses_an_open() {
        let dir = std::env::temp_dir().join(format!("topo-undo-open-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (fa, fb) = (dir.join("a.topo"), dir.join("b.topo"));
        let mut a = Design::empty();
        a.name = "A".into();
        std::fs::write(&fa, a.to_json()).unwrap();
        let mut b = Design::empty();
        b.name = "B".into();
        b.cells = 33;
        b.history.push(with_a_study("B"));
        std::fs::write(&fb, b.to_json()).unwrap();

        let mut doc = Doc::new(Design::empty());
        doc.open(&fa).unwrap();
        change(&mut doc, true, |d| d.cells = 44);
        doc.open(&fb).unwrap();
        let opened = doc.design.clone();
        let revision = doc.revision;
        doc.undo();
        assert_eq!(doc.design, opened, "undo must not bring back A");
        assert_eq!(doc.revision, revision);
        assert_eq!(doc.path.as_deref(), Some(fb.as_path()));
        assert_eq!(doc.design.history.len(), 1);
        assert!(!doc.can_undo() && !doc.can_redo() && !doc.dirty());
        // B's own edits still undo, and only back to B.
        change(&mut doc, true, |d| d.cells = 50);
        doc.undo();
        assert_eq!(doc.design, opened);
        assert!(!doc.can_undo());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn with_a_study(picture: &str) -> topo_core::cad::Study {
        topo_core::cad::Study {
            kind: "test".into(),
            title: "Pull".into(),
            when: "now".into(),
            inputs: vec![],
            rows: vec![],
            curves: vec![],
            warnings: vec![],
            assumptions: vec![],
            valid: true,
            picture_png: Some(picture.into()),
        }
    }

    #[test]
    fn undo_steps_hold_no_study_pictures() {
        let mut doc = Doc::new(Design::empty());
        doc.design.history.push(with_a_study(&"A".repeat(100_000)));
        for i in 0..5 {
            change(&mut doc, false, |d| d.cells = 40 + i);
            change(&mut doc, true, |d| d.size[0] = 0.1 + i as f64 * 0.01);
        }
        doc.undo();
        doc.undo();
        assert!(!doc.undo.is_empty() && !doc.redo.is_empty());
        for d in doc.undo.iter().chain(&doc.redo).chain(&doc.pending) {
            assert!(
                d.history.is_empty(),
                "an undo step holds {} studies",
                d.history.len()
            );
        }
        // Undo and redo still never take studies away.
        assert_eq!(doc.design.history.len(), 1);
        doc.redo();
        assert_eq!(doc.design.history.len(), 1);
        // A snapshot for comparing a frame's changes holds none either, and changes nothing.
        let before = doc.design.clone();
        let snap = doc.snapshot();
        assert!(snap.history.is_empty());
        assert_eq!(doc.design, before);
        doc.commit(snap, true);
        assert_eq!(doc.design, before);
    }
}
