//! The 3D model in the app: rebuilding on a worker (latest change wins), the model's rows in
//! the Feature tree, the feature forms in Properties, picking edges, faces and points in the
//! view, and the reference planes drawn in it.
use crate::icons::Icon;
use crate::pick;
use crate::shell::{Editing, FeatureKind, FormResult, Panel, Ribbon};
use crate::sketcher::{self, Editor};
use crate::state::Doc;
use crate::theme::color;
use crate::view::Mark;
use crate::{App, Level, Tab};
use eframe::egui::{self, Color32, Rect, RichText, Ui, Vec2};
use std::sync::{Arc, Condvar, Mutex};
use topo_cad::{Built, Status};
use topo_core::cad::{EndCondition, Entity, Feature, HoleKind, Model, Node, Plane};
use topo_core::{Design, Quantity, Units};

type V = [f64; 3];

fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: V, b: V) -> V {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V, k: f64) -> V {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V) -> V {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        scale(a, 1.0 / l)
    } else {
        a
    }
}

// ---------------------------------------------------------------- rebuild worker

type Slot = Arc<(Mutex<Option<(u64, Model)>>, Condvar)>;
type Latest = Arc<Mutex<Option<(u64, Arc<Built>)>>>;

/// Rebuilds models on a worker thread; a newer model replaces one still waiting.
pub struct Rebuilder {
    slot: Slot,
    latest: Latest,
}

impl Rebuilder {
    pub fn spawn(wake: impl Fn() + Send + 'static) -> Self {
        let slot: Slot = Arc::default();
        let latest: Latest = Arc::default();
        let (s, out) = (slot.clone(), latest.clone());
        std::thread::spawn(move || {
            topo_solver::optimize::lower_priority();
            loop {
                let (n, model) = {
                    let mut g = s.0.lock().unwrap();
                    loop {
                        match g.take() {
                            Some(j) => break j,
                            None => g = s.1.wait(g).unwrap(),
                        }
                    }
                };
                // One model that breaks the kernel must not end the thread.
                let built =
                    std::panic::catch_unwind(|| topo_cad::rebuild(&model)).unwrap_or_else(|_| {
                        Built {
                            errors: vec![(
                                model.features.len().saturating_sub(1),
                                "The part could not be rebuilt.".into(),
                            )],
                            ..Default::default()
                        }
                    });
                *out.lock().unwrap() = Some((n, Arc::new(built)));
                wake();
            }
        });
        Self { slot, latest }
    }

    pub fn submit(&self, serial: u64, model: Model) {
        *self.slot.0.lock().unwrap() = Some((serial, model));
        self.slot.1.notify_one();
    }

    pub fn latest(&self) -> Option<(u64, Arc<Built>)> {
        self.latest.lock().unwrap().clone()
    }
}

/// Puts a built part into the design: the model's solid is replaced and the design box fits
/// it with a margin of 10 % (at least two cells) on each side.
pub fn apply(d: &mut Design, built: &Built) {
    topo_cad::apply(d, built);
}

// ---------------------------------------------------------------- the model as a list

/// Features a feature is made from.
pub fn uses(f: &Feature) -> Vec<usize> {
    match f {
        Feature::Extrude { sketch, .. } | Feature::Revolve { sketch, .. } => vec![*sketch],
        Feature::Sweep { profile, path, .. } => vec![*profile, *path],
        Feature::Loft { profiles, .. } => profiles.clone(),
        Feature::LinearPattern { features, .. }
        | Feature::CircularPattern { features, .. }
        | Feature::Mirror { features, .. } => features.clone(),
        _ => vec![],
    }
}

/// Features that use feature `i`, directly or through others, in order.
pub fn users(m: &Model, i: usize) -> Vec<usize> {
    let mut out: Vec<usize> = vec![];
    for (j, n) in m.features.iter().enumerate().skip(i + 1) {
        if uses(&n.feature).iter().any(|k| *k == i || out.contains(k)) {
            out.push(j);
        }
    }
    out
}

/// Passes every reference through `map`; a lost single reference points nowhere (its feature
/// then reports an error), lost list entries are dropped.
fn map_refs(f: &mut Feature, map: &dyn Fn(usize) -> Option<usize>) {
    let one = |k: &mut usize| *k = map(*k).unwrap_or(usize::MAX);
    let many = |v: &mut Vec<usize>| *v = v.iter().filter_map(|k| map(*k)).collect();
    match f {
        Feature::Extrude { sketch, .. } | Feature::Revolve { sketch, .. } => one(sketch),
        Feature::Sweep { profile, path, .. } => {
            one(profile);
            one(path);
        }
        Feature::Loft { profiles, .. } => many(profiles),
        Feature::LinearPattern { features, .. }
        | Feature::CircularPattern { features, .. }
        | Feature::Mirror { features, .. } => many(features),
        _ => {}
    }
}

/// Deletes the sketch editor's selection, or the selected feature. Returns the feature and
/// its users when the user must be asked first.
pub fn delete_selected(
    d: &mut Design,
    editor: &mut Option<Editor>,
    selected: Option<Sel>,
) -> Option<(usize, Vec<usize>)> {
    let m = d.cad.as_mut()?;
    if let Some(ed) = editor.as_mut() {
        if let Some(Feature::Sketch(s)) = m.features.get_mut(ed.feature).map(|n| &mut n.feature) {
            ed.delete_selection(s);
        }
        return None;
    }
    match selected {
        Some(Sel::Feature(i)) if i < m.features.len() => request_delete(m, i).map(|u| (i, u)),
        _ => None,
    }
}

/// Removes features, keeping the references of the rest pointing at the same features.
pub fn remove(m: &mut Model, list: &[usize]) {
    let n = m.features.len();
    let mut map = vec![None; n];
    let mut k = 0;
    for (i, slot) in map.iter_mut().enumerate() {
        if !list.contains(&i) {
            *slot = Some(k);
            k += 1;
        }
    }
    let f = |i: usize| map.get(i).copied().flatten();
    let mut kept = vec![];
    for (i, mut node) in std::mem::take(&mut m.features).into_iter().enumerate() {
        if !list.contains(&i) {
            map_refs(&mut node.feature, &f);
            kept.push(node);
        }
    }
    m.features = kept;
}

/// Deletes a feature that nothing uses; otherwise leaves the model alone and returns the
/// features that use it, so the user can be asked.
pub fn request_delete(m: &mut Model, i: usize) -> Option<Vec<usize>> {
    let u = users(m, i);
    if u.is_empty() {
        remove(m, &[i]);
        None
    } else {
        Some(u)
    }
}

/// Moves a feature one place up or down, if what it uses still comes before it.
pub fn move_feature(m: &mut Model, i: usize, up: bool) -> Result<(), String> {
    let j = if up {
        i.checked_sub(1).ok_or("It is first already.")?
    } else {
        i + 1
    };
    if j >= m.features.len() || i >= m.features.len() {
        return Err("It is last already.".into());
    }
    let (early, late) = (i.min(j), i.max(j));
    if uses(&m.features[late].feature).contains(&early) {
        return Err(format!(
            "\"{}\" uses \"{}\", so it has to stay after it.",
            m.features[late].name, m.features[early].name
        ));
    }
    m.features.swap(i, j);
    let map = |k: usize| {
        Some(if k == i {
            j
        } else if k == j {
            i
        } else {
            k
        })
    };
    for n in &mut m.features {
        map_refs(&mut n.feature, &map);
    }
    Ok(())
}

pub fn kind_of(f: &Feature) -> FeatureKind {
    match f {
        Feature::Sketch(_) => FeatureKind::Sketch,
        Feature::Plane(_) => FeatureKind::Plane,
        Feature::Extrude { cut: false, .. } => FeatureKind::Extrude,
        Feature::Extrude { cut: true, .. } => FeatureKind::Cut,
        Feature::Revolve { cut: false, .. } => FeatureKind::Revolve,
        Feature::Revolve { cut: true, .. } => FeatureKind::RevolvedCut,
        Feature::Sweep { .. } => FeatureKind::Sweep,
        Feature::Loft { .. } => FeatureKind::Loft,
        Feature::Fillet { .. } => FeatureKind::Fillet,
        Feature::Chamfer { .. } => FeatureKind::Chamfer,
        Feature::Shell { .. } => FeatureKind::Shell,
        Feature::Hole { .. } => FeatureKind::Hole,
        Feature::LinearPattern { .. } => FeatureKind::LinearPattern,
        Feature::CircularPattern { .. } => FeatureKind::CircularPattern,
        Feature::Mirror { .. } => FeatureKind::Mirror,
    }
}

pub fn icon_of(k: FeatureKind) -> Icon {
    match k {
        FeatureKind::Sketch => Icon::Sketch,
        FeatureKind::Extrude => Icon::Extrude,
        FeatureKind::Cut => Icon::Cut,
        FeatureKind::Revolve => Icon::Revolve,
        FeatureKind::RevolvedCut => Icon::RevolvedCut,
        FeatureKind::Sweep => Icon::Sweep,
        FeatureKind::Loft => Icon::Loft,
        FeatureKind::Fillet => Icon::Fillet,
        FeatureKind::Chamfer => Icon::Chamfer,
        FeatureKind::Shell => Icon::Shell,
        FeatureKind::Hole => Icon::Hole,
        FeatureKind::LinearPattern => Icon::LinearPattern,
        FeatureKind::CircularPattern => Icon::CircularPattern,
        FeatureKind::Mirror => Icon::Mirror,
        FeatureKind::Plane => Icon::Plane,
    }
}

pub fn kind_name(k: FeatureKind) -> &'static str {
    match k {
        FeatureKind::Sketch => "Sketch",
        FeatureKind::Extrude => "Extrude",
        FeatureKind::Cut => "Cut",
        FeatureKind::Revolve => "Revolve",
        FeatureKind::RevolvedCut => "Revolved cut",
        FeatureKind::Sweep => "Sweep",
        FeatureKind::Loft => "Loft",
        FeatureKind::Fillet => "Fillet",
        FeatureKind::Chamfer => "Chamfer",
        FeatureKind::Shell => "Shell",
        FeatureKind::Hole => "Hole",
        FeatureKind::LinearPattern => "Linear pattern",
        FeatureKind::CircularPattern => "Circular pattern",
        FeatureKind::Mirror => "Mirror",
        FeatureKind::Plane => "Plane",
    }
}

/// "Extrude 2" when there is one extrude already.
pub fn next_name(m: &Model, k: FeatureKind) -> String {
    let base = kind_name(k);
    let mut n = 1;
    while m.features.iter().any(|f| f.name == format!("{base} {n}")) {
        n += 1;
    }
    format!("{base} {n}")
}

fn is_solid(f: &Feature) -> bool {
    matches!(
        f,
        Feature::Extrude { .. }
            | Feature::Revolve { .. }
            | Feature::Sweep { .. }
            | Feature::Loft { .. }
            | Feature::Hole { .. }
    )
}

/// The three standard planes.
pub fn standard_plane(i: usize) -> (Plane, &'static str) {
    match i {
        0 => (Plane::front(), "Front plane"),
        1 => (Plane::top(), "Top plane"),
        _ => (Plane::right(), "Right plane"),
    }
}

/// A plane on a flat face: level faces read like the Top plane, others stand upright. Its
/// origin is the part's origin dropped onto the face, so sketch numbers stay familiar.
pub fn face_plane(point: V, normal: V) -> Plane {
    let n = unit(normal.map(|v| {
        // Faces of a meshed part are flat to within the mesh; snap near-axis normals.
        if v.abs() < 1e-3 {
            0.0
        } else if (v.abs() - 1.0).abs() < 1e-3 {
            v.signum()
        } else {
            v
        }
    }));
    let (x, y) = if n[1].abs() < 0.9 {
        let y = unit(sub([0.0, 1.0, 0.0], scale(n, n[1])));
        (cross(y, n), y)
    } else {
        let x = unit(sub([1.0, 0.0, 0.0], scale(n, n[0])));
        (x, cross(n, x))
    };
    Plane {
        origin: scale(n, dot(point, n)),
        x,
        y,
    }
}

/// A new feature of a kind, filled with useful starting values.
pub fn new_feature(
    k: FeatureKind,
    m: &Model,
    built: Option<&Built>,
    chosen: Option<usize>,
    face: Option<(V, V)>,
) -> Result<Feature, String> {
    let sketches: Vec<usize> = (0..m.features.len())
        .filter(|&i| matches!(m.features[i].feature, Feature::Sketch(_)))
        .collect();
    let used: Vec<usize> = m.features.iter().flat_map(|n| uses(&n.feature)).collect();
    let pick_sketch = || -> Result<usize, String> {
        chosen
            .filter(|c| sketches.contains(c))
            .or_else(|| sketches.iter().rev().find(|s| !used.contains(s)).copied())
            .or_else(|| sketches.last().copied())
            .ok_or_else(|| {
                "Draw a sketch first: click Sketch, pick a plane and draw a closed shape.".into()
            })
    };
    let solids: Vec<usize> = (0..m.features.len())
        .filter(|&i| is_solid(&m.features[i].feature))
        .collect();
    let last_solid = || -> Result<Vec<usize>, String> {
        chosen
            .filter(|c| solids.contains(c))
            .or_else(|| solids.last().copied())
            .map(|i| vec![i])
            .ok_or_else(|| "Make a feature to repeat first.".into())
    };
    let middle = built
        .filter(|b| !b.tris.is_empty())
        .map(|b| scale(add(b.lo, b.hi), 0.5));
    let sketch_of = |i: usize| match &m.features[i].feature {
        Feature::Sketch(s) => Some(s),
        _ => None,
    };
    Ok(match k {
        FeatureKind::Extrude | FeatureKind::Cut => {
            let sketch = pick_sketch()?;
            let cut = k == FeatureKind::Cut;
            // A cut goes into the part.
            let reverse = cut
                && match (middle, sketch_of(sketch)) {
                    (Some(c), Some(s)) => dot(sub(c, s.plane.origin), s.plane.normal()) < 0.0,
                    _ => false,
                };
            Feature::Extrude {
                sketch,
                depth: 0.01,
                end: if cut {
                    EndCondition::ThroughAll
                } else {
                    EndCondition::Blind
                },
                reverse,
                draft_deg: 0.0,
                cut,
            }
        }
        FeatureKind::Revolve | FeatureKind::RevolvedCut => {
            let sketch = pick_sketch()?;
            let axis = sketch_of(sketch)
                .and_then(|s| {
                    let lines = || {
                        s.entities
                            .iter()
                            .enumerate()
                            .filter(|(_, e)| matches!(e, Entity::Line { .. }))
                    };
                    lines()
                        .find(|(_, e)| {
                            matches!(
                                e,
                                Entity::Line {
                                    construction: true,
                                    ..
                                }
                            )
                        })
                        .or_else(|| lines().next())
                        .map(|(i, _)| i)
                })
                .unwrap_or(0);
            Feature::Revolve {
                sketch,
                axis,
                degrees: 360.0,
                cut: k == FeatureKind::RevolvedCut,
            }
        }
        FeatureKind::Sweep => {
            if sketches.len() < 2 {
                return Err("A sweep needs two sketches: a closed profile and a path.".into());
            }
            Feature::Sweep {
                profile: sketches[sketches.len() - 2],
                path: sketches[sketches.len() - 1],
                cut: false,
            }
        }
        FeatureKind::Loft => {
            if sketches.len() < 2 {
                return Err("A loft needs two or more sketches on parallel planes.".into());
            }
            Feature::Loft {
                profiles: sketches[sketches.len() - 2..].to_vec(),
                cut: false,
            }
        }
        FeatureKind::Fillet => Feature::Fillet {
            edges: vec![],
            radius: 0.002,
        },
        FeatureKind::Chamfer => Feature::Chamfer {
            edges: vec![],
            distance: 0.001,
        },
        FeatureKind::Shell => Feature::Shell {
            open_faces: face.map(|f| vec![f.0]).unwrap_or_default(),
            thickness: 0.002,
        },
        FeatureKind::Hole => {
            let (at, normal) = face.unwrap_or_else(|| match built.filter(|b| !b.tris.is_empty()) {
                Some(b) => (
                    [
                        (b.lo[0] + b.hi[0]) / 2.0,
                        b.hi[1],
                        (b.lo[2] + b.hi[2]) / 2.0,
                    ],
                    [0.0, 1.0, 0.0],
                ),
                None => ([0.0; 3], [0.0, 1.0, 0.0]),
            });
            if solids.is_empty() {
                return Err("Make the part first; a hole is cut into it.".into());
            }
            Feature::Hole {
                at,
                normal,
                diameter: 0.006,
                depth: None,
                kind: HoleKind::Simple,
            }
        }
        FeatureKind::LinearPattern => Feature::LinearPattern {
            features: last_solid()?,
            dir: [1.0, 0.0, 0.0],
            count: 3,
            spacing: 0.02,
        },
        FeatureKind::CircularPattern => Feature::CircularPattern {
            features: last_solid()?,
            point: [0.0; 3],
            axis: [0.0, 1.0, 0.0],
            count: 4,
            degrees: 360.0,
        },
        FeatureKind::Mirror => Feature::Mirror {
            features: last_solid()?,
            plane: Plane::right(),
        },
        FeatureKind::Plane => Feature::Plane(match face {
            Some((p, n)) => face_plane(p, n).offset(0.01),
            None => Plane::front().offset(0.02),
        }),
        FeatureKind::Sketch => return Err("A sketch is started on a plane.".into()),
    })
}

// ---------------------------------------------------------------- app state

/// What is selected in the tree or the view, for the next command to use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sel {
    Plane(usize),
    Feature(usize),
    /// A face of the part: a point on it and its outward normal, model coordinates.
    Face(V, V),
}

/// What a click in the 3D view fills in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickFor {
    Edges,
    Faces,
    HolePoint,
    SketchFace,
    PlaneFace,
    Direction,
    Axis,
}

impl PickFor {
    fn wants_edges(self) -> bool {
        matches!(self, PickFor::Edges | PickFor::Direction | PickFor::Axis)
    }
}

/// What is under the pointer in the 3D view, in model coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hover {
    Face(V, V),
    Edge(usize, V),
}

pub struct Modeler {
    rebuilder: Rebuilder,
    /// The model last sent to be rebuilt, with its number.
    submitted: Option<(u64, Model)>,
    serial: u64,
    /// The number of the build last put into the design.
    applied: u64,
    /// The design was opened with its solid already built; its model's first submission is
    /// not sent yet.
    opened: bool,
    /// The number of that first submission: its build is checked against the saved solid.
    fresh: Option<u64>,
    pub selected: Option<Sel>,
    pub pick: Option<PickFor>,
    pub hover: Option<Hover>,
    /// A plane whose tree row is under the pointer.
    pub hover_plane: Option<usize>,
    pub editor: Option<Editor>,
    /// A feature to delete that others use, and those others.
    pub deleting: Option<(usize, Vec<usize>)>,
    pub renaming: Option<(usize, String)>,
}

impl Modeler {
    pub fn new(wake: impl Fn() + Send + 'static) -> Self {
        Self {
            rebuilder: Rebuilder::spawn(wake),
            submitted: None,
            serial: 0,
            applied: 0,
            opened: false,
            fresh: None,
            selected: None,
            pick: None,
            hover: None,
            hover_plane: None,
            editor: None,
            deleting: None,
            renaming: None,
        }
    }

    /// A rebuild is on its way.
    pub fn busy(&self) -> bool {
        self.submitted
            .as_ref()
            .is_some_and(|(n, _)| self.applied != *n)
    }

    /// Whether the design's model `cad` has a build not yet in the design: it is not sent
    /// yet, or sent and not back. Analyses and tests wait for it, so they never run on, or
    /// get recorded against, the part as it was before the edit.
    pub fn waiting(&self, cad: Option<&Model>) -> bool {
        let Some(cad) = cad else {
            return false;
        };
        match &self.submitted {
            Some((n, m)) => *n != self.applied || m != cad,
            None => true,
        }
    }

    /// Builds again even if nothing changed.
    pub fn force(&mut self) {
        self.submitted = None;
    }

    /// A new design was opened: forget what was built for the old one, so even the same
    /// model is built again. `built` says the design already holds its model's solid.
    pub fn reset(&mut self, built: bool) {
        self.submitted = None;
        self.opened = built;
        self.fresh = None;
        self.editor = None;
        self.pick = None;
        self.hover = None;
        self.hover_plane = None;
        self.selected = None;
        self.deleting = None;
        self.renaming = None;
    }

    /// Sends a changed model to be rebuilt and puts each finished build into the design.
    /// True when a build arrived that only the view needs (its edges): the build of the model
    /// as it was opened, when it matches the solid saved with it. The design and its revision
    /// are then left alone, so results asked for meanwhile are kept. A build that differs from
    /// the saved solid (an old or edited file), or of a model edited since, is applied.
    pub fn follow(&mut self, doc: &mut Doc, out: &mut Option<Arc<Built>>) -> bool {
        let Some(model) = doc.design.cad.as_ref() else {
            *out = None;
            self.submitted = None;
            self.editor = None;
            return false;
        };
        let same = self.submitted.as_ref().is_some_and(|(_, m)| m == model);
        if !same {
            self.serial += 1;
            let n = self.serial;
            self.rebuilder.submit(n, model.clone());
            self.submitted = Some((n, model.clone()));
            if std::mem::take(&mut self.opened) {
                self.fresh = Some(n);
            }
        }
        let want = self.submitted.as_ref().map(|s| s.0);
        if let Some((n, built)) = self.rebuilder.latest() {
            if Some(n) == want && n != self.applied {
                self.applied = n;
                *out = Some(built.clone());
                let as_opened = self.fresh.take() == Some(n);
                let mut after = doc.design.clone();
                apply(&mut after, &built);
                if as_opened && same_solid(&doc.design, &after) {
                    // The saved solid is this build; only the scene needs the edges.
                    return true;
                }
                if after != doc.design {
                    doc.design = after;
                    doc.revision += 1;
                }
            }
        }
        false
    }
}

/// Whether two designs hold the same model solid and box, to the 32-bit precision project
/// files keep triangles in.
fn same_solid(a: &Design, b: &Design) -> bool {
    let tol = 1e-6
        * a.size
            .iter()
            .chain(&b.size)
            .fold(0.0f64, |m, v| m.max(v.abs()));
    let near = |x: &[f64; 3], y: &[f64; 3]| (0..3).all(|k| (x[k] - y[k]).abs() <= tol);
    a.solids.len() == b.solids.len()
        && near(&a.size, &b.size)
        && near(&a.model_offset, &b.model_offset)
        && a.solids.iter().zip(&b.solids).all(|(s, t)| {
            s.from_model == t.from_model
                && s.role == t.role
                && if s.from_model {
                    let (p, q) = (s.part.triangles(), t.part.triangles());
                    p.len() == q.len()
                        && p.iter()
                            .zip(q)
                            .all(|(u, v)| (0..3).all(|k| near(&u[k], &v[k])))
                } else {
                    s.part == t.part
                }
        })
}

/// Labels of an index list, for forms.
struct Info {
    sketches: Vec<(usize, String)>,
    solids: Vec<(usize, String)>,
    planes: Vec<(String, Plane)>,
    /// Lines of each sketch, for revolve axes: (sketch, entity, label).
    lines: Vec<(usize, usize, String)>,
    error: Option<String>,
    /// One meshing cell of the part, metres.
    cell: f64,
}

impl App {
    /// A new, empty part: the three planes about the origin, ready to sketch.
    pub fn new_part(&mut self) {
        let mut d = Design::empty();
        d.name = "Part 1".into();
        d.cad = Some(Model::default());
        d.size = [0.12; 3];
        d.model_offset = [0.06; 3];
        self.load(d);
        self.set_ribbon(Ribbon::Features);
        self.camera
            .look(crate::viewtools::ISO.0, crate::viewtools::ISO.1);
        self.say(
            Level::Info,
            "New part: click Sketch, pick a plane, and draw a closed shape.",
        );
    }

    /// Sends a changed model to be rebuilt and puts each finished build into the design.
    /// Runs before the frame's undo snapshot, so a build is part of the change that caused it.
    pub fn model_follow(&mut self) {
        if self.modeler.follow(&mut self.doc, &mut self.model_built) {
            // Draw the part again with its edges; the design itself did not change.
            self.submitted = None;
        }
    }

    fn info(&self, i: usize) -> Info {
        let mut out = Info {
            sketches: vec![],
            solids: vec![],
            planes: (0..3)
                .map(|k| {
                    let (p, n) = standard_plane(k);
                    (n.to_string(), p)
                })
                .collect(),
            lines: vec![],
            error: None,
            cell: 0.0,
        };
        let Some(m) = self.doc.design.cad.as_ref() else {
            return out;
        };
        for (k, n) in m.features.iter().enumerate().take(i) {
            match &n.feature {
                Feature::Sketch(s) => {
                    out.sketches.push((k, n.name.clone()));
                    let mut count = 0;
                    for (e, ent) in s.entities.iter().enumerate() {
                        if let Entity::Line { construction, .. } = ent {
                            count += 1;
                            let what = if *construction { "Centre line" } else { "Line" };
                            out.lines.push((k, e, format!("{what} {count}")));
                        }
                    }
                }
                Feature::Plane(p) => out.planes.push((n.name.clone(), p.clone())),
                f if is_solid(f) => out.solids.push((k, n.name.clone())),
                _ => {}
            }
        }
        if let Some(b) = &self.model_built {
            out.error = b
                .errors
                .iter()
                .find(|(k, _)| *k == i)
                .map(|(_, e)| e.clone());
            let ext = sub(b.hi, b.lo);
            let big = ext.iter().fold(0.0f64, |a, v| a.max(*v));
            out.cell = big / m.resolution.clamp(8, 400) as f64;
        }
        out
    }

    // ------------------------------------------------------------ commands

    /// The Features commands: a sketch starts on the chosen plane or face, or asks for one;
    /// other features are added with starting values and opened in Properties.
    pub fn start_feature(&mut self, k: FeatureKind) {
        if self.doc.design.cad.is_none() {
            self.say(Level::Warn, "Start a new part (File, New) to model in 3D.");
            return;
        }
        self.show_tab(Tab::Model);
        if self.modeler.editor.is_some() {
            self.close_properties(FormResult::Ok);
        }
        if k == FeatureKind::Sketch {
            let plane =
                match self.modeler.selected {
                    Some(Sel::Plane(i)) => Some(standard_plane(i)).map(|(p, n)| (p, n.to_string())),
                    Some(Sel::Face(p, n)) => Some((face_plane(p, n), "Face".to_string())),
                    Some(Sel::Feature(i)) => self.doc.design.cad.as_ref().and_then(|m| {
                        match &m.features.get(i)?.feature {
                            Feature::Plane(p) => Some((p.clone(), m.features[i].name.clone())),
                            _ => None,
                        }
                    }),
                    None => None,
                };
            match plane {
                Some((p, on)) => self.sketch_on(p, &on),
                None => {
                    self.open_properties(Editing::NewFeature(FeatureKind::Sketch));
                    self.modeler.pick = Some(PickFor::SketchFace);
                }
            }
            return;
        }
        let chosen = match self.modeler.selected {
            Some(Sel::Feature(i)) => Some(i),
            _ => None,
        };
        let face = match self.modeler.selected {
            Some(Sel::Face(p, n)) => Some((p, n)),
            _ => None,
        };
        let m = self.doc.design.cad.as_ref().expect("checked");
        match new_feature(k, m, self.model_built.as_deref(), chosen, face) {
            Ok(f) => {
                let before = self.doc.design.clone();
                let m = self.doc.design.cad.as_mut().expect("checked");
                let name = next_name(m, k);
                m.features.push(Node {
                    name,
                    suppressed: false,
                    feature: f,
                });
                let i = m.features.len() - 1;
                self.open_properties_from(Editing::Feature(i), before);
                self.modeler.selected = Some(Sel::Feature(i));
                self.modeler.pick = match k {
                    FeatureKind::Fillet | FeatureKind::Chamfer => Some(PickFor::Edges),
                    FeatureKind::Shell => Some(PickFor::Faces),
                    FeatureKind::Hole => Some(PickFor::HolePoint),
                    _ => None,
                };
            }
            Err(e) => self.say(Level::Warn, e),
        }
    }

    /// Adds a sketch on a plane and opens it.
    pub fn sketch_on(&mut self, plane: Plane, on: &str) {
        let before = self.doc.design.clone();
        let Some(m) = self.doc.design.cad.as_mut() else {
            return;
        };
        let name = next_name(m, FeatureKind::Sketch);
        m.features.push(Node {
            name,
            suppressed: false,
            feature: Feature::Sketch(sketcher::new_sketch(plane, on)),
        });
        let i = m.features.len() - 1;
        self.panel = Panel::Tree;
        self.open_properties_from(Editing::Sketch(i), before);
        self.open_editor(i);
    }

    /// Opens sketch `i` in the sketch editor.
    pub fn edit_sketch(&mut self, i: usize) {
        if self.modeler.editor.as_ref().is_some_and(|e| e.feature == i) {
            return;
        }
        if self.panel != Panel::Tree {
            self.close_properties(FormResult::Ok);
        }
        self.open_properties(Editing::Sketch(i));
        self.open_editor(i);
    }

    fn open_editor(&mut self, i: usize) {
        let Some(Feature::Sketch(s)) = self
            .doc
            .design
            .cad
            .as_mut()
            .and_then(|m| m.features.get_mut(i))
            .map(|n| &mut n.feature)
        else {
            return;
        };
        self.modeler.editor = Some(Editor::new(i, s));
        self.modeler.pick = None;
        self.show_tab(Tab::Model);
        self.ribbon = Ribbon::Sketch;
    }

    /// The Properties panel closed: leave the sketch, stop picking.
    pub fn model_closed(&mut self, r: FormResult) {
        self.modeler.pick = None;
        self.modeler.hover_plane = None;
        if let Some(ed) = self.modeler.editor.take() {
            if self.ribbon == Ribbon::Sketch {
                self.ribbon = Ribbon::Features;
            }
            if r == FormResult::Ok {
                // An empty new sketch is not worth keeping.
                let empty = self.doc.design.cad.as_ref().is_some_and(|m| {
                    matches!(m.features.get(ed.feature), Some(Node { feature: Feature::Sketch(s), .. }) if s.entities.is_empty())
                });
                let used = self
                    .doc
                    .design
                    .cad
                    .as_ref()
                    .is_some_and(|m| !users(m, ed.feature).is_empty());
                if empty && !used {
                    if let Some(m) = self.doc.design.cad.as_mut() {
                        remove(m, &[ed.feature]);
                    }
                    self.say(Level::Info, "The sketch was empty, so it was not kept.");
                } else {
                    self.modeler.selected = Some(Sel::Feature(ed.feature));
                }
            }
        }
    }

    /// After undo or redo: the open sketch may have lost points the editor was holding, so
    /// the editor drops what was half done; if the sketch itself is gone, it closes.
    pub fn sketch_after_undo(&mut self) {
        let Some(i) = self.modeler.editor.as_ref().map(|e| e.feature) else {
            return;
        };
        let sketch = self
            .doc
            .design
            .cad
            .as_mut()
            .and_then(|m| m.features.get_mut(i))
            .and_then(|n| match &mut n.feature {
                Feature::Sketch(s) => Some(s),
                _ => None,
            });
        match (sketch, self.modeler.editor.as_mut()) {
            (Some(s), Some(ed)) => ed.reset(s),
            _ => {
                self.modeler.editor = None;
                self.editing_before = None;
                self.panel = Panel::Tree;
                if self.ribbon == Ribbon::Sketch {
                    self.ribbon = Ribbon::Features;
                }
            }
        }
    }

    /// Changes the open sketch from code (scripted walks), then solves it.
    pub fn edit_current_sketch(&mut self, f: impl FnOnce(&mut topo_core::cad::Sketch)) {
        let Some(i) = self.modeler.editor.as_ref().map(|e| e.feature) else {
            return;
        };
        if let Some(Feature::Sketch(s)) = self
            .doc
            .design
            .cad
            .as_mut()
            .and_then(|m| m.features.get_mut(i))
            .map(|n| &mut n.feature)
        {
            f(s);
            self.modeler.editor = Some(Editor::new(i, s));
        }
    }

    /// Changes the last feature from code (scripted walks).
    pub fn set_last_feature(&mut self, f: impl FnOnce(&mut Feature)) {
        if let Some(n) = self
            .doc
            .design
            .cad
            .as_mut()
            .and_then(|m| m.features.last_mut())
        {
            f(&mut n.feature);
        }
    }

    /// The sketch canvas, in place of the 3D view while a sketch is open.
    pub fn sketch_view(&mut self, ui: &mut Ui) {
        let Some(mut ed) = self.modeler.editor.take() else {
            return;
        };
        let i = ed.feature;
        let edges = self
            .model_built
            .as_ref()
            .map(|b| b.edges.clone())
            .unwrap_or_default();
        let name = self
            .doc
            .design
            .cad
            .as_ref()
            .and_then(|m| m.features.get(i))
            .map(|n| n.name.clone())
            .unwrap_or_default();
        let units = self.doc.design.units;
        let theme = self.themes[self.theme_index].clone();
        let Some(Feature::Sketch(s)) = self
            .doc
            .design
            .cad
            .as_mut()
            .and_then(|m| m.features.get_mut(i))
            .map(|n| &mut n.feature)
        else {
            // The sketch is gone (undone): nothing to edit.
            self.close_properties(FormResult::Cancel);
            return;
        };
        let cx = sketcher::Cx {
            theme: &theme,
            units,
            edges: &edges,
            name: &name,
        };
        let out = ed.show(ui, s, &cx);
        self.modeler.editor = Some(ed);
        match out {
            sketcher::Out::Exit => self.close_properties(FormResult::Ok),
            sketcher::Out::Cancel => self.close_properties(FormResult::Cancel),
            sketcher::Out::Stay => {}
        }
    }

    /// The sketch's Properties: how defined it is, tool settings, relations for the selection.
    pub fn sketch_form(&mut self, ui: &mut Ui, i: usize) -> FormResult {
        if self.modeler.editor.as_ref().is_none_or(|e| e.feature != i) {
            self.open_editor(i);
        }
        let units = self.doc.design.units;
        let ink = self.ink();
        let light = {
            let bg = color(&self.theme().card[1]);
            (bg.r() as u32 + bg.g() as u32 + bg.b() as u32) > 3 * 128
        };
        let theme = self.theme().clone();
        let Some(ed) = self.modeler.editor.as_mut() else {
            return FormResult::Cancel;
        };
        let Some(node) = self
            .doc
            .design
            .cad
            .as_mut()
            .and_then(|m| m.features.get_mut(i))
        else {
            return FormResult::Cancel;
        };
        ui.label("Name");
        ui.text_edit_singleline(&mut node.name);
        let Feature::Sketch(s) = &mut node.feature else {
            return FormResult::Cancel;
        };
        ui.label(RichText::new(format!("On {}", s.on)).color(ink.dim));
        let (text, c) = sketcher::status_text(&ed.status, light, &theme);
        ui.label(RichText::new(text).color(c).strong());
        if let Status::Over { conflicts } = &ed.status {
            ui.label(
                RichText::new(format!(
                    "Delete or change the red ones ({} listed): select them in the sketch and press Delete.",
                    conflicts.len()
                ))
                .color(ink.dim),
            );
        }
        ui.add_space(6.0);
        use sketcher::Tool as T;
        let o = &mut ed.options;
        let mut apply = false;
        match ed.tool {
            T::Polygon => {
                ui.horizontal(|ui| {
                    ui.label("Sides");
                    ui.add(egui::DragValue::new(&mut o.sides).range(3..=64));
                });
            }
            T::Offset => {
                ui.horizontal(|ui| {
                    ui.label("Distance");
                    length(ui, units, &mut o.offset, f64::MIN);
                });
                ui.label(RichText::new("Positive goes outward.").color(ink.dim));
                apply = ui.button("Apply offset").clicked();
            }
            T::Fillet => {
                ui.horizontal(|ui| {
                    ui.label("Radius");
                    length(ui, units, &mut o.fillet, 1e-6);
                });
            }
            T::LinearPattern => {
                ui.horizontal(|ui| {
                    ui.label("Direction");
                    ui.add(
                        egui::DragValue::new(&mut o.dir_deg)
                            .speed(1.0)
                            .suffix(" deg"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Copies");
                    ui.add(egui::DragValue::new(&mut o.count).range(2..=50));
                });
                ui.horizontal(|ui| {
                    ui.label("Spacing");
                    length(ui, units, &mut o.spacing, 1e-6);
                });
                apply = ui.button("Apply pattern").clicked();
            }
            T::CircularPattern => {
                ui.horizontal(|ui| {
                    ui.label("Copies");
                    ui.add(egui::DragValue::new(&mut o.turn_count).range(2..=72));
                });
                ui.horizontal(|ui| {
                    ui.label("Angle");
                    ui.add(
                        egui::DragValue::new(&mut o.turn_deg)
                            .range(1.0..=360.0)
                            .suffix(" deg"),
                    );
                });
                ui.label(
                    RichText::new(
                        "About the origin, or a selected point. 360 spreads them evenly.",
                    )
                    .color(ink.dim),
                );
                apply = ui.button("Apply pattern").clicked();
            }
            _ => {}
        }
        if apply {
            ed.apply_tool(s);
        }
        // Relations that fit what is selected.
        let rel = ed.relations(s);
        if !ed.selection.is_empty() {
            ui.add_space(6.0);
            ui.label(RichText::new(format!("{} selected", ed.selection.len())).color(ink.dim));
            ui.horizontal_wrapped(|ui| {
                for (label, add) in rel {
                    if ui.button(label).clicked() {
                        ed.add_relation(s, add);
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Construction").on_hover_text("Turn construction geometry on or off: it guides but does not make the shape").clicked() {
                    ed.toggle_construction(s);
                }
                if ui.button("Delete").clicked() {
                    ed.delete_selection(s);
                }
            });
        } else if matches!(ed.tool, T::Select | T::Relations) {
            ui.label(
                RichText::new("Select lines, circles or points to add relations between them.")
                    .color(ink.dim),
            );
        }
        if let Some(m) = &ed.message {
            ui.add_space(4.0);
            ui.label(RichText::new(m).color(color(&theme.warning)));
        }
        ui.add_space(6.0);
        let dims = s
            .constraints
            .iter()
            .filter(|c| sketcher::dimension_value(c).is_some())
            .count();
        ui.label(
            RichText::new(format!(
                "{} curves, {} relations, {} dimensions",
                s.entities.len(),
                s.constraints.len() - dims,
                dims
            ))
            .color(ink.dim),
        );
        FormResult::Open
    }

    // ------------------------------------------------------------ tree

    /// The planes, origin and features in the Feature tree.
    pub fn model_rows(&mut self, ui: &mut Ui) {
        let ink = self.ink();
        self.modeler.hover_plane = None;
        for k in 0..3 {
            let (_, name) = standard_plane(k);
            let on = self.modeler.selected == Some(Sel::Plane(k));
            let r = self
                .tree_row(ui, 0, Icon::Plane, name, on, ink.text)
                .on_hover_text(
                    "Click to select (Sketch then draws on it); double-click to look at it",
                );
            if r.hovered() {
                self.modeler.hover_plane = Some(k);
            }
            if r.clicked() {
                self.modeler.selected = if on { None } else { Some(Sel::Plane(k)) };
            }
            if r.double_clicked() {
                self.look_at_plane(k);
            }
            r.context_menu(|ui| {
                if ui.button("Sketch on this plane").clicked() {
                    let (p, n) = standard_plane(k);
                    self.sketch_on(p, n);
                    ui.close();
                }
                if ui.button("Look at it").clicked() {
                    self.look_at_plane(k);
                    ui.close();
                }
            });
        }
        self.tree_row(ui, 0, Icon::Origin, "Origin", false, ink.text)
            .on_hover_text("The part's origin: where the three planes meet");
        let Some(m) = self.doc.design.cad.as_ref() else {
            return;
        };
        let built = self.model_built.clone();
        let rows: Vec<(String, bool, FeatureKind)> = m
            .features
            .iter()
            .map(|n| (n.name.clone(), n.suppressed, kind_of(&n.feature)))
            .collect();
        let danger = color(&self.theme().danger);
        for (i, (name, suppressed, kind)) in rows.into_iter().enumerate() {
            if let Some((j, text)) = self.modeler.renaming.clone() {
                if j == i {
                    let mut text = text;
                    let r = ui.text_edit_singleline(&mut text);
                    r.request_focus();
                    let done = r.lost_focus();
                    if done {
                        if ui.input(|x| !x.key_pressed(egui::Key::Escape))
                            && !text.trim().is_empty()
                        {
                            if let Some(n) = self
                                .doc
                                .design
                                .cad
                                .as_mut()
                                .and_then(|m| m.features.get_mut(i))
                            {
                                n.name = text.trim().to_string();
                            }
                        }
                        self.modeler.renaming = None;
                    } else {
                        self.modeler.renaming = Some((i, text));
                    }
                    continue;
                }
            }
            let error = built.as_ref().and_then(|b| {
                b.errors
                    .iter()
                    .find(|(k, _)| *k == i)
                    .map(|(_, e)| e.clone())
            });
            let status = built.as_ref().and_then(|b| {
                b.statuses
                    .iter()
                    .find(|(k, _)| *k == i)
                    .map(|(_, s)| s.clone())
            });
            let on = self.modeler.selected == Some(Sel::Feature(i))
                || self.panel == Panel::Properties(Editing::Feature(i))
                || self.panel == Panel::Properties(Editing::Sketch(i));
            let c = if suppressed {
                ink.dim.gamma_multiply(0.7)
            } else {
                ink.text
            };
            let shown = if suppressed {
                format!("{name}  (suppressed)")
            } else {
                name.clone()
            };
            let r = self.tree_row(ui, 0, icon_of(kind), &shown, on, c);
            // A mark at the end of the row: red for an error, blue for an under-defined sketch.
            let mark = r.rect.right_center() - Vec2::new(12.0, 0.0);
            let tip = match (&error, &status) {
                (Some(e), _) => {
                    ui.painter().circle_filled(mark, 6.0, danger);
                    ui.painter().text(
                        mark,
                        egui::Align2::CENTER_CENTER,
                        "!",
                        egui::FontId::proportional(10.0),
                        Color32::WHITE,
                    );
                    Some(e.clone())
                }
                (None, Some(Status::Over { .. })) => {
                    ui.painter().circle_filled(mark, 6.0, danger);
                    Some("Over defined: some relations or dimensions conflict.".into())
                }
                (None, Some(Status::Under { free })) => {
                    ui.painter()
                        .circle_stroke(mark, 4.0, egui::Stroke::new(1.5, sketcher::UNDER));
                    Some(format!("Under defined: {free} ways left to move."))
                }
                _ => None,
            };
            let r = match tip {
                Some(t) => r.on_hover_text(t),
                None => r.on_hover_text(match kind {
                    FeatureKind::Sketch => "Double-click to edit the sketch; right-click for more",
                    _ => "Double-click to edit; right-click for more",
                }),
            };
            if r.clicked() {
                self.modeler.selected = if self.modeler.selected == Some(Sel::Feature(i)) {
                    None
                } else {
                    Some(Sel::Feature(i))
                };
            }
            if r.double_clicked() {
                self.edit_feature(i);
            }
            r.context_menu(|ui| self.feature_menu(ui, i, kind, suppressed));
        }
        if self.modeler.busy() {
            ui.label(RichText::new("Rebuilding...").color(ink.dim).italics());
        }
        if let Some(b) = &built {
            if b.tris.is_empty()
                && !self
                    .doc
                    .design
                    .cad
                    .as_ref()
                    .is_some_and(|m| m.features.is_empty())
            {
                ui.label(RichText::new("No solid yet.").color(ink.dim));
            }
        }
        self.delete_dialog(ui);
    }

    fn look_at_plane(&mut self, k: usize) {
        let (yaw, pitch) = match k {
            0 => (0.0, 0.0),
            1 => (0.0, 1.5),
            _ => (std::f32::consts::FRAC_PI_2, 0.0),
        };
        self.show_tab(Tab::Model);
        self.camera.look(yaw, pitch);
    }

    /// Opens a feature's form, or a sketch in the sketch editor.
    pub fn edit_feature(&mut self, i: usize) {
        let is_sketch = self.doc.design.cad.as_ref().is_some_and(|m| {
            matches!(
                m.features.get(i),
                Some(Node {
                    feature: Feature::Sketch(_),
                    ..
                })
            )
        });
        if is_sketch {
            self.edit_sketch(i);
        } else {
            if self.panel != Panel::Tree {
                self.close_properties(FormResult::Ok);
            }
            self.open_properties(Editing::Feature(i));
            self.modeler.pick =
                self.doc
                    .design
                    .cad
                    .as_ref()
                    .and_then(|m| match m.features.get(i)?.feature {
                        Feature::Fillet { .. } | Feature::Chamfer { .. } => Some(PickFor::Edges),
                        Feature::Shell { .. } => Some(PickFor::Faces),
                        _ => None,
                    });
        }
    }

    fn feature_menu(&mut self, ui: &mut Ui, i: usize, kind: FeatureKind, suppressed: bool) {
        if kind != FeatureKind::Sketch && ui.button("Edit").clicked() {
            self.edit_feature(i);
            ui.close();
        }
        let sketch = match kind {
            FeatureKind::Sketch => Some(i),
            _ => self
                .doc
                .design
                .cad
                .as_ref()
                .and_then(|m| match m.features.get(i)?.feature {
                    Feature::Extrude { sketch, .. } | Feature::Revolve { sketch, .. } => {
                        Some(sketch)
                    }
                    _ => None,
                }),
        };
        if let Some(s) = sketch {
            if ui.button("Edit sketch").clicked() {
                self.edit_sketch(s);
                ui.close();
            }
        }
        let label = if suppressed { "Unsuppress" } else { "Suppress" };
        if ui
            .button(label)
            .on_hover_text("Leave the feature out of the part without deleting it")
            .clicked()
        {
            if let Some(n) = self
                .doc
                .design
                .cad
                .as_mut()
                .and_then(|m| m.features.get_mut(i))
            {
                n.suppressed = !n.suppressed;
            }
            ui.close();
        }
        for (label, up) in [("Move up", true), ("Move down", false)] {
            if ui.button(label).clicked() {
                if let Some(m) = self.doc.design.cad.as_mut() {
                    match move_feature(m, i, up) {
                        Ok(()) => {
                            let j = if up { i - 1 } else { i + 1 };
                            self.modeler.selected = Some(Sel::Feature(j));
                        }
                        Err(e) => self.say(Level::Warn, e),
                    }
                }
                ui.close();
            }
        }
        if ui.button("Rename").clicked() {
            let name = self
                .doc
                .design
                .cad
                .as_ref()
                .and_then(|m| m.features.get(i))
                .map(|n| n.name.clone())
                .unwrap_or_default();
            self.modeler.renaming = Some((i, name));
            ui.close();
        }
        ui.separator();
        if ui.button("Delete").clicked() {
            self.delete_feature(i);
            ui.close();
        }
    }

    /// Something of the model is selected that Delete would remove.
    pub fn model_can_delete(&self) -> bool {
        match &self.modeler.editor {
            Some(e) => !e.selection.is_empty(),
            None => {
                self.panel == Panel::Tree && matches!(self.modeler.selected, Some(Sel::Feature(_)))
            }
        }
    }

    /// Delete: the sketch editor's selection, or the feature selected in the tree. One undo
    /// step.
    pub fn model_delete(&mut self) {
        if self.panel != Panel::Tree && self.modeler.editor.is_none() {
            self.close_properties(FormResult::Ok);
        }
        let before = self.doc.design.clone();
        if let Some(u) = delete_selected(
            &mut self.doc.design,
            &mut self.modeler.editor,
            self.modeler.selected,
        ) {
            self.modeler.deleting = Some(u);
        } else if self.modeler.editor.is_none() {
            self.modeler.selected = None;
        }
        self.doc.commit(before, true);
    }

    /// Deletes a feature, asking first when others use it.
    pub fn delete_feature(&mut self, i: usize) {
        if self.panel != Panel::Tree {
            self.close_properties(FormResult::Ok);
        }
        let Some(m) = self.doc.design.cad.as_mut() else {
            return;
        };
        if let Some(u) = request_delete(m, i) {
            self.modeler.deleting = Some((i, u));
        } else {
            self.modeler.selected = None;
        }
    }

    fn delete_dialog(&mut self, ui: &mut Ui) {
        let Some((i, users_)) = self.modeler.deleting.clone() else {
            return;
        };
        let Some(m) = self.doc.design.cad.as_ref() else {
            self.modeler.deleting = None;
            return;
        };
        let name = |k: usize| {
            m.features
                .get(k)
                .map(|n| n.name.clone())
                .unwrap_or_default()
        };
        let title = name(i);
        let list: Vec<String> = users_.iter().map(|k| name(*k)).collect();
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("delete feature")).show(ui.ctx(), |ui| {
            ui.set_max_width(360.0);
            ui.heading(format!("Delete \"{title}\"?"));
            ui.label(format!("These features use it: {}.", list.join(", ")));
            ui.label("Also delete features that use it?");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Delete them too").clicked() {
                    choice = Some(true);
                }
                if ui
                    .button("Only this one")
                    .on_hover_text("The features that used it will show an error until they are given something else")
                    .clicked()
                {
                    choice = Some(false);
                }
                if ui.button("Cancel").clicked() {
                    self.modeler.deleting = None;
                }
            });
        });
        if let Some(all) = choice {
            if let Some(m) = self.doc.design.cad.as_mut() {
                let mut list = vec![i];
                if all {
                    list.extend(users_);
                }
                remove(m, &list);
            }
            self.modeler.deleting = None;
            self.modeler.selected = None;
        }
    }

    // ------------------------------------------------------------ forms

    /// The form of a feature being made or edited.
    pub fn feature_form(&mut self, ui: &mut Ui, i: usize) -> FormResult {
        let info = self.info(i);
        let u = self.doc.design.units;
        let ink = self.ink();
        let warn = color(&self.theme().warning);
        let danger = color(&self.theme().danger);
        let mut pick = self.modeler.pick;
        let Some(m) = self.doc.design.cad.as_mut() else {
            return FormResult::Cancel;
        };
        let Some(node) = m.features.get_mut(i) else {
            return FormResult::Cancel;
        };
        ui.label("Name");
        ui.text_edit_singleline(&mut node.name);
        ui.checkbox(&mut node.suppressed, "Suppressed")
            .on_hover_text("Leave this feature out of the part without deleting it");
        ui.add_space(6.0);
        let dim = |ui: &mut Ui, t: &str| {
            ui.label(RichText::new(t).color(ink.dim));
        };
        let thin_hint = |ui: &mut Ui, t: f64| {
            if info.cell > 0.0 && t < 2.0 * info.cell {
                ui.label(
                    RichText::new(format!(
                        "Thinner than two mesh cells ({}): it may vanish. Raise the resolution or make it thicker.",
                        u.text(Quantity::Length, 2.0 * info.cell)
                    ))
                    .color(warn),
                );
            }
        };
        let grid = |ui: &mut Ui, id: &str, add: &mut dyn FnMut(&mut Ui)| {
            egui::Grid::new((id, i))
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, add);
        };
        match &mut node.feature {
            Feature::Sketch(_) => {}
            Feature::Extrude {
                sketch,
                depth,
                end,
                reverse,
                draft_deg,
                cut,
            } => {
                grid(ui, "extrude", &mut |ui| {
                    ui.label("Sketch");
                    choose(ui, ("sketch", i), sketch, &info.sketches);
                    ui.end_row();
                    ui.label("End");
                    egui::ComboBox::from_id_salt(("end", i))
                        .selected_text(match end {
                            EndCondition::Blind => "Blind",
                            EndCondition::ThroughAll => "Through all",
                            EndCondition::MidPlane => "Mid-plane",
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(end, EndCondition::Blind, "Blind")
                                .on_hover_text("A set depth from the sketch plane");
                            ui.selectable_value(end, EndCondition::ThroughAll, "Through all")
                                .on_hover_text("Right through the part");
                            ui.selectable_value(end, EndCondition::MidPlane, "Mid-plane")
                                .on_hover_text("Half the depth each side of the sketch plane");
                        });
                    ui.end_row();
                    if *end != EndCondition::ThroughAll {
                        ui.label("Depth");
                        length(ui, u, depth, 1e-6);
                        ui.end_row();
                    }
                    ui.label("Draft");
                    ui.add(
                        egui::DragValue::new(draft_deg)
                            .range(-60.0..=60.0)
                            .speed(0.2)
                            .suffix(" deg"),
                    )
                    .on_hover_text("Taper the sides; positive narrows away from the sketch");
                    ui.end_row();
                });
                ui.checkbox(reverse, "Reverse direction");
                ui.checkbox(cut, "Remove material (cut)");
                if !*cut && *end != EndCondition::ThroughAll {
                    thin_hint(ui, *depth);
                }
            }
            Feature::Revolve {
                sketch,
                axis,
                degrees,
                cut,
            } => {
                let lines: Vec<(usize, String)> = info
                    .lines
                    .iter()
                    .filter(|(s, _, _)| s == sketch)
                    .map(|(_, e, l)| (*e, l.clone()))
                    .collect();
                grid(ui, "revolve", &mut |ui| {
                    ui.label("Sketch");
                    choose(ui, ("sketch", i), sketch, &info.sketches);
                    ui.end_row();
                    ui.label("Axis");
                    choose(ui, ("axis", i), axis, &lines);
                    ui.end_row();
                    ui.label("Angle");
                    ui.add(
                        egui::DragValue::new(degrees)
                            .range(1.0..=360.0)
                            .suffix(" deg"),
                    );
                    ui.end_row();
                });
                ui.checkbox(cut, "Remove material (cut)");
                dim(ui, "Draw a centre line in the sketch to turn about.");
            }
            Feature::Sweep { profile, path, cut } => {
                grid(ui, "sweep", &mut |ui| {
                    ui.label("Profile");
                    choose(ui, ("profile", i), profile, &info.sketches);
                    ui.end_row();
                    ui.label("Path");
                    choose(ui, ("path", i), path, &info.sketches);
                    ui.end_row();
                });
                ui.checkbox(cut, "Remove material (cut)");
                dim(
                    ui,
                    "The profile is a closed sketch; the path a chain of lines and arcs.",
                );
            }
            Feature::Loft { profiles, cut } => {
                ui.label("Profiles, in the order ticked");
                for (k, name) in &info.sketches {
                    let mut on = profiles.contains(k);
                    let label = match profiles.iter().position(|x| x == k) {
                        Some(at) => format!("{}. {name}", at + 1),
                        None => name.clone(),
                    };
                    if ui.checkbox(&mut on, label).changed() {
                        if on {
                            profiles.push(*k);
                        } else {
                            profiles.retain(|x| x != k);
                        }
                    }
                }
                ui.checkbox(cut, "Remove material (cut)");
                dim(
                    ui,
                    "Profiles must be on parallel planes (use reference planes).",
                );
            }
            Feature::Fillet { edges, radius } => {
                grid(ui, "fillet", &mut |ui| {
                    ui.label("Radius");
                    length(ui, u, radius, 1e-6);
                    ui.end_row();
                });
                edge_list(ui, edges, &mut pick, ink);
                dim(
                    ui,
                    "A picked edge rounds the whole edge loop between its two faces.",
                );
            }
            Feature::Chamfer { edges, distance } => {
                grid(ui, "chamfer", &mut |ui| {
                    ui.label("Distance");
                    length(ui, u, distance, 1e-6);
                    ui.end_row();
                });
                edge_list(ui, edges, &mut pick, ink);
                dim(
                    ui,
                    "A picked edge bevels the whole edge loop between its two faces.",
                );
            }
            Feature::Shell {
                open_faces,
                thickness,
            } => {
                grid(ui, "shell", &mut |ui| {
                    ui.label("Wall");
                    length(ui, u, thickness, 1e-6);
                    ui.end_row();
                });
                thin_hint(ui, *thickness);
                ui.label(format!("Open faces: {}", open_faces.len()));
                ui.horizontal(|ui| {
                    pick_toggle(ui, &mut pick, PickFor::Faces, "Click faces to leave open");
                    if !open_faces.is_empty() && ui.button("Clear").clicked() {
                        open_faces.clear();
                    }
                });
            }
            Feature::Hole {
                at,
                normal,
                diameter,
                depth,
                kind,
            } => {
                let mut k = match kind {
                    HoleKind::Simple => 0,
                    HoleKind::Counterbore { .. } => 1,
                    HoleKind::Countersink { .. } => 2,
                };
                let before = k;
                grid(ui, "hole", &mut |ui| {
                    ui.label("Type");
                    egui::ComboBox::from_id_salt(("hole kind", i))
                        .selected_text(["Simple", "Counterbore", "Countersink"][k])
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut k, 0, "Simple");
                            ui.selectable_value(&mut k, 1, "Counterbore");
                            ui.selectable_value(&mut k, 2, "Countersink");
                        });
                    ui.end_row();
                    ui.label("Diameter");
                    length(ui, u, diameter, 1e-6);
                    ui.end_row();
                });
                if k != before {
                    *kind = match k {
                        1 => HoleKind::Counterbore {
                            diameter: *diameter * 1.8,
                            depth: *diameter * 0.6,
                        },
                        2 => HoleKind::Countersink {
                            diameter: *diameter * 2.0,
                            degrees: 90.0,
                        },
                        _ => HoleKind::Simple,
                    };
                }
                grid(ui, "hole more", &mut |ui| {
                    match kind {
                        HoleKind::Simple => {}
                        HoleKind::Counterbore {
                            diameter: cd,
                            depth: cdep,
                        } => {
                            ui.label("Bore dia.");
                            length(ui, u, cd, 1e-6);
                            ui.end_row();
                            ui.label("Bore depth");
                            length(ui, u, cdep, 1e-6);
                            ui.end_row();
                        }
                        HoleKind::Countersink {
                            diameter: sd,
                            degrees,
                        } => {
                            ui.label("Sink dia.");
                            length(ui, u, sd, 1e-6);
                            ui.end_row();
                            ui.label("Angle");
                            ui.add(
                                egui::DragValue::new(degrees)
                                    .range(10.0..=170.0)
                                    .suffix(" deg"),
                            );
                            ui.end_row();
                        }
                    }
                    let mut through = depth.is_none();
                    ui.label("Depth");
                    ui.checkbox(&mut through, "Through all");
                    ui.end_row();
                    if through {
                        *depth = None;
                    } else {
                        let mut d = depth.unwrap_or(*diameter * 2.0);
                        ui.label("");
                        length(ui, u, &mut d, 1e-6);
                        ui.end_row();
                        *depth = Some(d);
                    }
                });
                ui.add_space(4.0);
                ui.label("Position (on the face)");
                point3(ui, u, at);
                ui.label(
                    RichText::new(format!(
                        "Into the face: {}",
                        axis_name(scale(*normal, -1.0))
                    ))
                    .color(ink.dim),
                );
                pick_toggle(
                    ui,
                    &mut pick,
                    PickFor::HolePoint,
                    "Click a face to place it",
                );
            }
            Feature::LinearPattern {
                features,
                dir,
                count,
                spacing,
            } => {
                feature_checks(ui, features, &info.solids);
                grid(ui, "linear", &mut |ui| {
                    ui.label("Direction");
                    direction(ui, ("dir", i), dir);
                    ui.end_row();
                    ui.label("Copies");
                    ui.add(egui::DragValue::new(count).range(2..=50))
                        .on_hover_text("How many in all, the original included");
                    ui.end_row();
                    ui.label("Spacing");
                    length(ui, u, spacing, 1e-6);
                    ui.end_row();
                });
                pick_toggle(
                    ui,
                    &mut pick,
                    PickFor::Direction,
                    "Click an edge for the direction",
                );
            }
            Feature::CircularPattern {
                features,
                point,
                axis,
                count,
                degrees,
            } => {
                feature_checks(ui, features, &info.solids);
                grid(ui, "circular", &mut |ui| {
                    ui.label("Axis");
                    direction(ui, ("axis", i), axis);
                    ui.end_row();
                    ui.label("Copies");
                    ui.add(egui::DragValue::new(count).range(2..=72))
                        .on_hover_text("How many in all, the original included");
                    ui.end_row();
                    ui.label("Angle");
                    ui.add(
                        egui::DragValue::new(degrees)
                            .range(1.0..=360.0)
                            .suffix(" deg"),
                    )
                    .on_hover_text("360 spreads the copies evenly round");
                    ui.end_row();
                });
                ui.label("Through the point");
                point3(ui, u, point);
                pick_toggle(ui, &mut pick, PickFor::Axis, "Click an edge for the axis");
            }
            Feature::Mirror { features, plane } => {
                feature_checks(ui, features, &info.solids);
                plane_choice(ui, ("mirror plane", i), plane, &info.planes);
                pick_toggle(
                    ui,
                    &mut pick,
                    PickFor::PlaneFace,
                    "Click a flat face to mirror about",
                );
            }
            Feature::Plane(plane) => {
                let n = plane.normal();
                let base_offset = dot(plane.origin, n);
                let mut base = Plane {
                    origin: sub(plane.origin, scale(n, base_offset)),
                    ..plane.clone()
                };
                let parallel: Vec<(String, Plane)> = info.planes.iter().take(3).cloned().collect();
                let mut off = base_offset;
                plane_choice(ui, ("plane base", i), &mut base, &parallel);
                ui.horizontal(|ui| {
                    ui.label("Offset");
                    length(ui, u, &mut off, f64::MIN);
                });
                let bn = base.normal();
                *plane = Plane {
                    origin: add(
                        sub(base.origin, scale(bn, dot(base.origin, bn))),
                        scale(bn, off),
                    ),
                    ..base
                };
                pick_toggle(
                    ui,
                    &mut pick,
                    PickFor::PlaneFace,
                    "Click a flat face to start from",
                );
            }
        }
        if let Some(e) = &info.error {
            ui.add_space(6.0);
            ui.label(RichText::new(e).color(danger));
        }
        self.modeler.pick = pick;
        FormResult::Open
    }

    /// The new-sketch form: pick a plane or a face.
    pub fn new_sketch_form(&mut self, ui: &mut Ui) -> FormResult {
        let ink = self.ink();
        ui.label("Pick a plane to sketch on:");
        let mut chosen = None;
        for k in 0..3 {
            let (p, name) = standard_plane(k);
            let r = ui.add_sized([ui.available_width(), 28.0], egui::Button::new(name));
            if r.hovered() {
                self.modeler.hover_plane = Some(k);
            }
            if r.clicked() {
                chosen = Some((p, name.to_string()));
            }
        }
        if let Some(m) = self.doc.design.cad.as_ref() {
            for n in &m.features {
                if let Feature::Plane(p) = &n.feature {
                    if ui
                        .add_sized([ui.available_width(), 28.0], egui::Button::new(&n.name))
                        .clicked()
                    {
                        chosen = Some((p.clone(), n.name.clone()));
                    }
                }
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new("or click a flat face of the part in the view.").color(ink.dim));
        self.modeler.pick = Some(PickFor::SketchFace);
        if let Some((p, on)) = chosen {
            self.close_properties(FormResult::Cancel);
            self.sketch_on(p, &on);
        }
        FormResult::Open
    }

    // ------------------------------------------------------------ the 3D view

    /// Hover and clicks on the part in the 3D view: picks for the open form, or selecting a
    /// face for the next sketch or feature.
    pub fn model_pointer(&mut self, ui: &Ui, resp: &egui::Response, rect: Rect) {
        self.modeler.hover = None;
        if self.doc.design.cad.is_none() || self.tab != Tab::Model {
            return;
        }
        let pick = self.modeler.pick;
        let picking_ok = pick.is_some() || self.panel == Panel::Tree;
        let Some(q) = resp.hover_pos().filter(|_| picking_ok) else {
            return;
        };
        let size = self.scene.size;
        let tris: Vec<&topo_core::design::Solid> = self
            .doc
            .design
            .solids
            .iter()
            .filter(|s| s.from_model)
            .collect();
        let Some(solid) = tris.first() else {
            return;
        };
        let tris = solid.part.triangles();
        let off = self.doc.design.model_offset;
        let hover = if pick.is_some_and(|p| p.wants_edges()) {
            let edges: Vec<[V; 2]> = self
                .model_built
                .as_ref()
                .map(|b| {
                    b.edges
                        .iter()
                        .map(|e| [add(e[0], off), add(e[1], off)])
                        .collect()
                })
                .unwrap_or_default();
            pick::edge_at(&self.camera, size, rect, q, &edges, tris, 9.0)
                .map(|(k, p)| Hover::Edge(k, sub(p, off)))
        } else {
            let (o, d) = pick::ray(&self.camera, size, rect, q);
            pick::hit_mesh(tris, o, d).map(|(p, n)| Hover::Face(sub(p, off), n))
        };
        self.modeler.hover = hover;
        if hover.is_some() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.clicked() {
            self.model_click(hover);
        }
    }

    fn model_click(&mut self, hit: Option<Hover>) {
        let pick = self.modeler.pick;
        let editing = match self.panel {
            Panel::Properties(Editing::Feature(i)) => Some(i),
            _ => None,
        };
        let cell = self.info(0).cell.max(1e-5);
        match (pick, hit) {
            (Some(PickFor::SketchFace), Some(Hover::Face(p, n))) => {
                self.close_properties(FormResult::Cancel);
                self.sketch_on(face_plane(p, n), "Face");
            }
            (Some(_), Some(h)) => {
                let Some(i) = editing else {
                    return;
                };
                let built = self.model_built.clone();
                let Some(node) = self
                    .doc
                    .design
                    .cad
                    .as_mut()
                    .and_then(|m| m.features.get_mut(i))
                else {
                    return;
                };
                match (&mut node.feature, h) {
                    (
                        Feature::Fillet { edges, .. } | Feature::Chamfer { edges, .. },
                        Hover::Edge(k, p),
                    ) => {
                        // Clicking a picked edge again takes it off.
                        let seg = built.as_ref().and_then(|b| b.edges.get(k).copied());
                        let before = edges.len();
                        if let Some(s) = seg {
                            edges.retain(|e| {
                                let c = pick::closest_on(*e, s[0], s[1]);
                                dot(sub(c, *e), sub(c, *e)).sqrt() > 0.5 * cell
                            });
                        }
                        if edges.len() == before {
                            edges.push(p);
                        }
                    }
                    (Feature::Shell { open_faces, .. }, Hover::Face(p, _)) => {
                        let before = open_faces.len();
                        open_faces.retain(|f| dot(sub(*f, p), sub(*f, p)).sqrt() > 2.0 * cell);
                        if open_faces.len() == before {
                            open_faces.push(p);
                        }
                    }
                    (Feature::Hole { at, normal, .. }, Hover::Face(p, n)) => {
                        *at = p;
                        *normal = face_plane(p, n).normal();
                    }
                    (Feature::LinearPattern { dir, .. }, Hover::Edge(k, _)) => {
                        if let Some(s) = built.as_ref().and_then(|b| b.edges.get(k)) {
                            *dir = unit(sub(s[1], s[0]));
                        }
                    }
                    (Feature::CircularPattern { axis, point, .. }, Hover::Edge(k, _)) => {
                        if let Some(s) = built.as_ref().and_then(|b| b.edges.get(k)) {
                            *axis = unit(sub(s[1], s[0]));
                            *point = s[0];
                        }
                    }
                    (Feature::Mirror { plane, .. }, Hover::Face(p, n)) => {
                        *plane = face_plane(p, n);
                        plane.origin = p;
                    }
                    (Feature::Plane(plane), Hover::Face(p, n)) => {
                        let fp = face_plane(p, n);
                        *plane = fp.offset(0.01);
                    }
                    _ => {}
                }
            }
            (None, Some(Hover::Face(p, n))) if self.panel == Panel::Tree => {
                self.modeler.selected = Some(Sel::Face(p, n));
            }
            (None, None) if self.panel == Panel::Tree => self.modeler.selected = None,
            _ => {}
        }
    }

    /// Planes, picked edges and faces, and what is under the pointer, as view lines.
    pub fn model_marks(&self) -> Vec<Mark> {
        let mut out = vec![];
        let d = &self.doc.design;
        let Some(m) = d.cad.as_ref() else {
            return out;
        };
        let off = d.model_offset;
        let t = self.theme();
        let accent = crate::theme::rgb(&t.accent);
        let sel = [0.94, 0.55, 0.0];
        // Planes are drawn faintly: half way between dim text and the view's background.
        let back = crate::theme::rgb(t.viewport.as_ref().map(|v| &v[0]).unwrap_or(&t.background));
        let dim = crate::theme::rgb(&t.text_dim);
        let faint: [f32; 3] = std::array::from_fn(|k| dim[k] * 0.55 + back[k] * 0.45);
        let built = self.model_built.as_deref();
        let empty = built.is_none_or(|b| b.tris.is_empty());
        let big = built
            .filter(|b| !b.tris.is_empty())
            .map(|b| sub(b.hi, b.lo).iter().fold(0.0f64, |a, v| a.max(*v)))
            .unwrap_or(0.08);
        let half = 0.6 * big;
        let plane = |p: &Plane, c: [f32; 3], out: &mut Vec<Mark>| {
            let corner =
                |u: f64, v: f64| -> [f32; 3] { add(p.to_world([u, v]), off).map(|x| x as f32) };
            let q = [
                corner(-half, -half),
                corner(half, -half),
                corner(half, half),
                corner(-half, half),
            ];
            for k in 0..4 {
                out.push(Mark {
                    a: q[k],
                    b: q[(k + 1) % 4],
                    color: c,
                });
            }
        };
        let choosing = self.panel == Panel::Properties(Editing::NewFeature(FeatureKind::Sketch));
        for k in 0..3 {
            let (p, _) = standard_plane(k);
            let on =
                self.modeler.selected == Some(Sel::Plane(k)) || self.modeler.hover_plane == Some(k);
            if on {
                plane(&p, sel, &mut out);
            } else if empty || choosing {
                plane(&p, faint, &mut out);
            }
        }
        for (i, n) in m.features.iter().enumerate() {
            if let Feature::Plane(p) = &n.feature {
                let on = self.modeler.selected == Some(Sel::Feature(i))
                    || self.panel == Panel::Properties(Editing::Feature(i));
                if on || choosing {
                    plane(p, if on { sel } else { faint }, &mut out);
                }
            }
            if self.panel == Panel::Properties(Editing::Feature(i)) {
                if let Feature::Mirror { plane: p, .. } = &n.feature {
                    plane(p, sel, &mut out);
                }
            }
        }
        // The origin's three short axes.
        let o = off.map(|v| v as f32);
        let r = (0.12 * big) as f32;
        for (a, c) in [
            (0, [0.8, 0.25, 0.25]),
            (1, [0.25, 0.65, 0.3]),
            (2, [0.25, 0.4, 0.85]),
        ] {
            let mut b = o;
            b[a] += r;
            out.push(Mark { a: o, b, color: c });
        }
        // What the open form has picked.
        let cell = big / m.resolution.max(8) as f64;
        let cross = |p: V, c: [f32; 3], s: f64, out: &mut Vec<Mark>| {
            for a in 0..3 {
                let mut lo = add(p, off);
                let mut hi = lo;
                lo[a] -= s;
                hi[a] += s;
                out.push(Mark {
                    a: lo.map(|x| x as f32),
                    b: hi.map(|x| x as f32),
                    color: c,
                });
            }
        };
        if let Panel::Properties(Editing::Feature(i)) = self.panel {
            match m.features.get(i).map(|n| &n.feature) {
                Some(Feature::Fillet { edges, .. } | Feature::Chamfer { edges, .. }) => {
                    for e in edges {
                        if let Some(seg) =
                            built.and_then(|b| topo_cad::edge_near(b, *e, 2.0 * cell))
                        {
                            self.edge_run(seg, sel, &mut out);
                        }
                        cross(*e, sel, 2.0 * cell, &mut out);
                    }
                }
                Some(Feature::Shell { open_faces, .. }) => {
                    for f in open_faces {
                        cross(*f, sel, 4.0 * cell, &mut out);
                    }
                }
                Some(Feature::Hole { at, normal, .. }) => {
                    cross(*at, sel, 3.0 * cell, &mut out);
                    let tip = add(add(*at, off), scale(unit(*normal), -0.15 * big));
                    out.push(Mark {
                        a: add(*at, off).map(|x| x as f32),
                        b: tip.map(|x| x as f32),
                        color: sel,
                    });
                }
                _ => {}
            }
        }
        if let Some(Sel::Face(p, n)) = self.modeler.selected {
            cross(p, sel, 3.0 * cell, &mut out);
            let tip = add(add(p, off), scale(unit(n), 0.12 * big));
            out.push(Mark {
                a: add(p, off).map(|x| x as f32),
                b: tip.map(|x| x as f32),
                color: sel,
            });
        }
        match self.modeler.hover {
            Some(Hover::Edge(k, _)) => {
                if let Some(seg) = built.and_then(|b| b.edges.get(k)) {
                    self.edge_run(*seg, accent, &mut out);
                }
            }
            Some(Hover::Face(p, n)) => {
                cross(p, accent, 2.0 * cell, &mut out);
                let tip = add(add(p, off), scale(unit(n), 0.08 * big));
                out.push(Mark {
                    a: add(p, off).map(|x| x as f32),
                    b: tip.map(|x| x as f32),
                    color: accent,
                });
            }
            None => {}
        }
        out
    }

    /// A sharp edge and the straight run of sharp edges it continues, so a picked edge
    /// lights up end to end.
    fn edge_run(&self, seg: [V; 2], c: [f32; 3], out: &mut Vec<Mark>) {
        let off = self.doc.design.model_offset;
        let Some(b) = self.model_built.as_deref() else {
            return;
        };
        let dir = unit(sub(seg[1], seg[0]));
        let tol = 1e-6 + 1e-3 * dot(sub(b.hi, b.lo), sub(b.hi, b.lo)).sqrt();
        for e in &b.edges {
            let d = unit(sub(e[1], e[0]));
            if dot(d, dir).abs() < 0.999 {
                continue;
            }
            // On the same line as the picked piece.
            let w = sub(e[0], seg[0]);
            let off_line = sub(w, scale(dir, dot(w, dir)));
            if dot(off_line, off_line).sqrt() > tol {
                continue;
            }
            out.push(Mark {
                a: add(e[0], off).map(|x| x as f32),
                b: add(e[1], off).map(|x| x as f32),
                color: c,
            });
        }
    }

    /// Plane names in the view, beside their outlines.
    pub fn plane_labels(&self, ui: &Ui, rect: Rect) {
        let d = &self.doc.design;
        if d.cad.is_none() {
            return;
        }
        let built = self.model_built.as_deref();
        let empty = built.is_none_or(|b| b.tris.is_empty());
        let choosing = self.panel == Panel::Properties(Editing::NewFeature(FeatureKind::Sketch));
        let big = built
            .filter(|b| !b.tris.is_empty())
            .map(|b| sub(b.hi, b.lo).iter().fold(0.0f64, |a, v| a.max(*v)))
            .unwrap_or(0.08);
        let half = 0.6 * big;
        let ink = self.ink();
        for k in 0..3 {
            let on =
                self.modeler.selected == Some(Sel::Plane(k)) || self.modeler.hover_plane == Some(k);
            if !(on || empty || choosing) {
                continue;
            }
            let (p, name) = standard_plane(k);
            let at = add(p.to_world([-half, half]), d.model_offset);
            if let Some(q) = pick::project(&self.camera, self.scene.size, rect, at) {
                if rect.contains(q) {
                    ui.painter().text(
                        q + Vec2::new(4.0, 2.0),
                        egui::Align2::LEFT_TOP,
                        name.trim_end_matches(" plane"),
                        egui::FontId::proportional(12.0),
                        if on {
                            Color32::from_rgb(0xF0, 0x8C, 0x00)
                        } else {
                            ink.dim
                        },
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------- form widgets

/// A length box in display units for a value kept in metres.
fn length(ui: &mut Ui, u: Units, v: &mut f64, min: f64) -> egui::Response {
    let (label, k) = u.unit(Quantity::Length);
    let mut shown = *v / k;
    let speed = (shown.abs() * 0.01).max(0.01);
    let r = ui.add(
        egui::DragValue::new(&mut shown)
            .speed(speed)
            .range(min / k..=f64::MAX)
            .max_decimals(4)
            .suffix(format!(" {label}")),
    );
    if r.changed() && shown.is_finite() {
        *v = shown * k;
    }
    r
}

fn point3(ui: &mut Ui, u: Units, p: &mut V) {
    ui.horizontal(|ui| {
        for (a, name) in ["X", "Y", "Z"].iter().enumerate() {
            ui.label(*name);
            length(ui, u, &mut p[a], f64::MIN);
        }
    });
}

fn choose(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    v: &mut usize,
    list: &[(usize, String)],
) {
    let shown = list
        .iter()
        .find(|(k, _)| k == v)
        .map(|(_, n)| n.clone())
        .unwrap_or_else(|| "(pick one)".into());
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (k, n) in list {
                ui.selectable_value(v, *k, n);
            }
        });
}

fn feature_checks(ui: &mut Ui, features: &mut Vec<usize>, solids: &[(usize, String)]) {
    ui.label("Features to copy");
    if solids.is_empty() {
        ui.label("(none before this one)");
    }
    for (k, name) in solids {
        let mut on = features.contains(k);
        if ui.checkbox(&mut on, name).changed() {
            if on {
                features.push(*k);
                features.sort_unstable();
            } else {
                features.retain(|x| x != k);
            }
        }
    }
}

fn axis_name(d: V) -> String {
    for (a, n) in ["X", "Y", "Z"].iter().enumerate() {
        if (d[a].abs() - 1.0).abs() < 1e-6 {
            return format!("{}{n}", if d[a] > 0.0 { "+" } else { "-" });
        }
    }
    format!("({:.2}, {:.2}, {:.2})", d[0], d[1], d[2])
}

fn direction(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, d: &mut V) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(axis_name(*d))
        .show_ui(ui, |ui| {
            for (name, v) in [
                ("+X", [1.0, 0.0, 0.0]),
                ("-X", [-1.0, 0.0, 0.0]),
                ("+Y", [0.0, 1.0, 0.0]),
                ("-Y", [0.0, -1.0, 0.0]),
                ("+Z", [0.0, 0.0, 1.0]),
                ("-Z", [0.0, 0.0, -1.0]),
            ] {
                if ui.selectable_label(*d == v, name).clicked() {
                    *d = v;
                }
            }
        });
}

fn plane_choice(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    plane: &mut Plane,
    list: &[(String, Plane)],
) {
    let shown = list
        .iter()
        .find(|(_, p)| {
            let (n, m) = (p.normal(), plane.normal());
            dot(n, m).abs() > 0.999 && (dot(sub(plane.origin, p.origin), n)).abs() < 1e-9
        })
        .map(|(n, _)| n.clone())
        .unwrap_or_else(|| "Picked face".into());
    ui.horizontal(|ui| {
        ui.label("Plane");
        egui::ComboBox::from_id_salt(id)
            .selected_text(shown)
            .show_ui(ui, |ui| {
                for (n, p) in list {
                    if ui.selectable_label(false, n).clicked() {
                        *plane = p.clone();
                    }
                }
            });
    });
}

fn pick_toggle(ui: &mut Ui, pick: &mut Option<PickFor>, what: PickFor, label: &str) {
    let on = *pick == Some(what);
    if ui
        .selectable_label(
            on,
            if on {
                format!("{label} (on)")
            } else {
                label.to_string()
            },
        )
        .on_hover_text("Click in the 3D view to pick; click again here to stop")
        .clicked()
    {
        *pick = if on { None } else { Some(what) };
    }
}

fn edge_list(ui: &mut Ui, edges: &mut Vec<V>, pick: &mut Option<PickFor>, ink: crate::shell::Ink) {
    ui.label(format!(
        "Edges: {}",
        if edges.is_empty() {
            "none yet".to_string()
        } else {
            edges.len().to_string()
        }
    ));
    ui.horizontal(|ui| {
        pick_toggle(ui, pick, PickFor::Edges, "Click edges in the view");
        if !edges.is_empty() && ui.button("Clear").clicked() {
            edges.clear();
        }
    });
    if edges.is_empty() {
        ui.label(
            RichText::new("Hover the part: the edge under the pointer lights up.").color(ink.dim),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use topo_core::cad::{Constraint, Sketch};

    fn rect_sketch(w: f64, h: f64) -> Feature {
        let mut s = sketcher::new_sketch(Plane::front(), "Front plane");
        s.points = vec![[0.0, 0.0], [w, 0.0], [w, h], [0.0, h]];
        for k in 0..4 {
            s.entities.push(Entity::Line {
                a: k,
                b: (k + 1) % 4,
                construction: false,
            });
        }
        s.constraints = vec![Constraint::Fixed(0)];
        Feature::Sketch(s)
    }

    fn node(name: &str, f: Feature) -> Node {
        Node {
            name: name.into(),
            suppressed: false,
            feature: f,
        }
    }

    fn extrude(sketch: usize, depth: f64) -> Feature {
        Feature::Extrude {
            sketch,
            depth,
            end: EndCondition::Blind,
            reverse: false,
            draft_deg: 0.0,
            cut: false,
        }
    }

    #[test]
    fn apply_puts_the_mesh_in_the_design_box() {
        let model = Model {
            features: vec![
                node("Sketch 1", rect_sketch(0.04, 0.02)),
                node("Extrude 1", extrude(0, 0.01)),
            ],
            resolution: 160,
        };
        let built = topo_cad::rebuild(&model);
        assert!(built.errors.is_empty(), "{:?}", built.errors);
        let mut d = Design::empty();
        d.cad = Some(model);
        apply(&mut d, &built);
        let from: Vec<_> = d.solids.iter().filter(|s| s.from_model).collect();
        assert_eq!(from.len(), 1);
        assert_eq!(d.solids.len(), 1);
        let ext = sub(built.hi, built.lo);
        assert!(
            (ext[0] - 0.04).abs() < 1e-3
                && (ext[1] - 0.02).abs() < 1e-3
                && (ext[2] - 0.01).abs() < 1e-3,
            "{ext:?}"
        );
        // 10 % each side, at least two cells (64 cells along the longest side).
        let h = d.size.iter().fold(0.0f64, |a, v| a.max(*v)) / d.cells as f64;
        for a in 0..3 {
            let margin = (0.1 * ext[a]).max(2.0 * h);
            let want = ext[a] + 2.0 * margin;
            assert!(
                (d.size[a] - want).abs() < 1e-3 * want,
                "axis {a}: {} vs {want}",
                d.size[a]
            );
        }
        assert!((d.size[0] - 1.2 * ext[0]).abs() < 1e-9);
        // The part sits inside the box with its margin.
        let (lo, hi) = topo_core::mesh::bounds(from[0].part.triangles());
        for a in 0..3 {
            assert!(lo[a] > 0.0 && hi[a] < d.size[a], "axis {a}");
        }
    }

    #[test]
    fn deleting_a_sketch_used_by_an_extrude_asks_first() {
        let mut m = Model {
            features: vec![
                node("Sketch 1", rect_sketch(0.04, 0.02)),
                node("Extrude 1", extrude(0, 0.01)),
            ],
            resolution: 64,
        };
        let keep = m.clone();
        // Asks: the extrude uses the sketch; nothing is deleted yet.
        assert_eq!(request_delete(&mut m, 0), Some(vec![1]));
        assert_eq!(m, keep);
        // The extrude itself is used by nothing: it goes at once.
        let mut n = m.clone();
        assert_eq!(request_delete(&mut n, 1), None);
        assert_eq!(n.features.len(), 1);
        // "Delete them too".
        let mut all = m.clone();
        remove(&mut all, &[0, 1]);
        assert!(all.features.is_empty());
        // "Only this one": the extrude stays and says what is wrong.
        remove(&mut m, &[0]);
        assert_eq!(m.features.len(), 1);
        let b = topo_cad::rebuild(&m);
        assert!(b.errors.iter().any(|(k, _)| *k == 0), "{:?}", b.errors);
    }

    fn part() -> Design {
        let mut d = Design::empty();
        d.cad = Some(Model {
            features: vec![
                node("Sketch 1", rect_sketch(0.04, 0.02)),
                node("Extrude 1", extrude(0, 0.01)),
            ],
            resolution: 48,
        });
        d
    }

    #[test]
    fn deleting_a_feature_is_one_undo_step() {
        let mut doc = Doc::new(part());
        let original = doc.design.clone();
        // As App::model_delete does it.
        let before = doc.design.clone();
        let ask = delete_selected(&mut doc.design, &mut None, Some(Sel::Feature(1)));
        doc.commit(before, true);
        assert!(ask.is_none());
        assert_eq!(doc.design.cad.as_ref().unwrap().features.len(), 1);
        assert!(doc.can_undo());
        doc.undo();
        assert_eq!(doc.design, original);
        // The sketch is used: nothing goes until the user answers.
        let before = doc.design.clone();
        let ask = delete_selected(&mut doc.design, &mut None, Some(Sel::Feature(0)));
        doc.commit(before, true);
        assert_eq!(ask, Some((0, vec![1])));
        assert_eq!(doc.design, original);
        // In the sketch editor Delete removes the selection, also as one undo step.
        let mut s = match &doc.design.cad.as_ref().unwrap().features[0].feature {
            Feature::Sketch(s) => s.clone(),
            _ => unreachable!(),
        };
        let mut ed = Editor::new(0, &mut s);
        ed.selection = vec![sketcher::Item::Entity(0)];
        let mut ed = Some(ed);
        let before = doc.design.clone();
        delete_selected(&mut doc.design, &mut ed, None);
        doc.commit(before, true);
        match &doc.design.cad.as_ref().unwrap().features[0].feature {
            Feature::Sketch(s) => assert_eq!(s.entities.len(), 3),
            _ => unreachable!(),
        }
        doc.undo();
        assert_eq!(doc.design, original);
    }

    fn wait_built(m: &mut Modeler, doc: &mut Doc, out: &mut Option<Arc<Built>>) {
        let t = std::time::Instant::now();
        while out.is_none() {
            m.follow(doc, out);
            assert!(t.elapsed().as_secs() < 30, "no build");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn a_pending_rebuild_is_waited_for() {
        let mut m = Modeler::new(|| {});
        let mut doc = Doc::new(part());
        // Not yet sent, then sent and not back: both wait.
        assert!(m.waiting(doc.design.cad.as_ref()));
        let mut out = None;
        m.follow(&mut doc, &mut out);
        wait_built(&mut m, &mut doc, &mut out);
        assert!(!m.waiting(doc.design.cad.as_ref()));
        // An edit not yet sent waits again, until its build is in the design.
        if let Some(Feature::Extrude { depth, .. }) =
            doc.design.cad.as_mut().map(|c| &mut c.features[1].feature)
        {
            *depth = 0.02;
        }
        assert!(m.waiting(doc.design.cad.as_ref()));
        out = None;
        wait_built(&mut m, &mut doc, &mut out);
        assert!(!m.waiting(doc.design.cad.as_ref()));
        // A design with no model never waits.
        assert!(!m.waiting(None));
    }

    #[test]
    fn reopening_the_same_part_builds_it_again() {
        let mut m = Modeler::new(|| {});
        let mut doc = Doc::new(part());
        let mut out = None;
        wait_built(&mut m, &mut doc, &mut out);
        let saved = doc.design.clone();
        // Open the same file again, as App::load does.
        doc.replace(saved.clone(), None);
        m.reset(true);
        out = None;
        wait_built(&mut m, &mut doc, &mut out);
        // The next edit is built and put into the design.
        if let Some(Feature::Extrude { depth, .. }) =
            doc.design.cad.as_mut().map(|c| &mut c.features[1].feature)
        {
            *depth = 0.02;
        }
        let t = std::time::Instant::now();
        loop {
            m.follow(&mut doc, &mut out);
            let (lo, hi) = topo_core::mesh::bounds(
                doc.design
                    .solids
                    .iter()
                    .find(|s| s.from_model)
                    .unwrap()
                    .part
                    .triangles(),
            );
            if (hi[2] - lo[2] - 0.02).abs() < 2e-3 {
                break;
            }
            assert!(t.elapsed().as_secs() < 30, "the edit was not built");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    #[test]
    fn opening_a_built_part_keeps_its_revision() {
        // A model example comes with its solid made: its first build only adds the edges, so
        // an analysis asked for before that build finishes is not cleared by it.
        let d = topo_cad::examples().remove(0);
        let mut m = Modeler::new(|| {});
        let mut doc = Doc::new(d.clone());
        m.reset(true);
        let (design, revision) = (doc.design.clone(), doc.revision);
        let mut out = None;
        let t = std::time::Instant::now();
        let mut view_only = false;
        while out.is_none() {
            view_only |= m.follow(&mut doc, &mut out);
            assert!(t.elapsed().as_secs() < 30, "no build");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(view_only, "the first build is for the view only");
        assert_eq!(doc.revision, revision);
        assert_eq!(doc.design, design);
        assert!(!m.busy());
        // A later edit still changes the design and its revision.
        if let Some(Feature::Extrude { depth, .. }) =
            doc.design.cad.as_mut().map(|c| &mut c.features[1].feature)
        {
            *depth = 0.04;
        }
        let t = std::time::Instant::now();
        while doc.revision == revision {
            assert!(!m.follow(&mut doc, &mut out));
            assert!(t.elapsed().as_secs() < 30, "the edit was not built");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Follows until a build of the current model is in, saying whether any was view-only.
    fn follow_until_built(m: &mut Modeler, doc: &mut Doc, out: &mut Option<Arc<Built>>) -> bool {
        let t = std::time::Instant::now();
        let mut view_only = false;
        loop {
            view_only |= m.follow(doc, out);
            if out.is_some() && !m.busy() {
                return view_only;
            }
            assert!(t.elapsed().as_secs() < 30, "no build");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn model_depth(d: &Design) -> f64 {
        let s = d.solids.iter().find(|s| s.from_model).unwrap();
        let (lo, hi) = topo_core::mesh::bounds(s.part.triangles());
        hi[2] - lo[2]
    }

    #[test]
    fn a_reopened_file_is_view_only() {
        // Saved triangles come back as 32-bit numbers: still the same solid.
        let d = topo_cad::examples().remove(0);
        let reopened = Design::from_json(&d.to_json()).unwrap();
        let mut m = Modeler::new(|| {});
        let mut doc = Doc::new(reopened);
        m.reset(true);
        let (design, revision) = (doc.design.clone(), doc.revision);
        let mut out = None;
        assert!(follow_until_built(&mut m, &mut doc, &mut out));
        assert_eq!(doc.revision, revision);
        assert_eq!(doc.design, design);
    }

    #[test]
    fn an_edit_before_the_first_build_is_not_lost() {
        let d = topo_cad::examples().remove(0);
        let mut m = Modeler::new(|| {});
        let mut doc = Doc::new(d);
        m.reset(true);
        let revision = doc.revision;
        let mut out = None;
        // The opened model is sent; before its build lands the user changes the depth.
        assert!(!m.follow(&mut doc, &mut out));
        if let Some(Feature::Extrude { depth, .. }) =
            doc.design.cad.as_mut().map(|c| &mut c.features[1].feature)
        {
            *depth = 0.045;
        }
        assert!(!follow_until_built(&mut m, &mut doc, &mut out));
        assert_ne!(doc.revision, revision, "the edit reached the design");
        assert!((model_depth(&doc.design) - 0.045).abs() < 1e-3);
    }

    #[test]
    fn a_saved_solid_that_does_not_match_its_model_is_replaced() {
        // A file whose solid is not what its model builds (old or edited by hand).
        let mut d = topo_cad::examples().remove(0);
        let i = d.solids.iter().position(|s| s.from_model).unwrap();
        let squashed: Vec<_> = d.solids[i]
            .part
            .triangles()
            .iter()
            .map(|t| t.map(|p| [p[0], p[1], p[2] * 0.5]))
            .collect();
        d.solids[i].part = topo_core::mesh::Part::new(d.name.clone(), squashed);
        let mut m = Modeler::new(|| {});
        let mut doc = Doc::new(d);
        m.reset(true);
        let revision = doc.revision;
        let mut out = None;
        assert!(!follow_until_built(&mut m, &mut doc, &mut out));
        assert_ne!(doc.revision, revision);
        assert!((model_depth(&doc.design) - 0.03).abs() < 1e-3);
    }

    #[test]
    fn moving_features_keeps_references() {
        let mut m = Model {
            features: vec![
                node("Sketch 1", rect_sketch(0.04, 0.02)),
                node("Sketch 2", rect_sketch(0.01, 0.01)),
                node("Extrude 1", extrude(0, 0.01)),
            ],
            resolution: 64,
        };
        // The extrude cannot go above its sketch... but sketch 2 can move below the extrude.
        move_feature(&mut m, 1, false).unwrap();
        assert_eq!(m.features[1].name, "Extrude 1");
        assert!(matches!(
            m.features[1].feature,
            Feature::Extrude { sketch: 0, .. }
        ));
        assert!(move_feature(&mut m, 1, true).is_err());
        assert_eq!(users(&m, 0), vec![1]);
    }

    #[test]
    fn new_features_start_from_the_last_sketch() {
        let mut m = Model::default();
        assert!(new_feature(FeatureKind::Extrude, &m, None, None, None).is_err());
        m.features.push(node("Sketch 1", rect_sketch(0.04, 0.02)));
        let f = new_feature(FeatureKind::Extrude, &m, None, None, None).unwrap();
        assert!(matches!(
            f,
            Feature::Extrude {
                sketch: 0,
                cut: false,
                ..
            }
        ));
        m.features.push(node("Extrude 1", f));
        let built = topo_cad::rebuild(&m);
        // A cut on the front plane goes into the part (+Z), through all.
        let mut s2 = rect_sketch(0.01, 0.01);
        if let Feature::Sketch(Sketch { plane, .. }) = &mut s2 {
            *plane = Plane::front().offset(0.01);
        }
        m.features.push(node("Sketch 2", s2));
        let cut = new_feature(FeatureKind::Cut, &m, Some(&built), None, None).unwrap();
        assert!(
            matches!(
                cut,
                Feature::Extrude {
                    sketch: 2,
                    cut: true,
                    reverse: true,
                    end: EndCondition::ThroughAll,
                    ..
                }
            ),
            "{cut:?}"
        );
        assert_eq!(next_name(&m, FeatureKind::Extrude), "Extrude 2");
    }

    #[test]
    fn face_planes_read_like_the_standard_ones() {
        let top = face_plane([0.01, 0.02, 0.03], [0.0, 1.0, 0.0]);
        assert_eq!(top.x, Plane::top().x);
        assert_eq!(top.y, Plane::top().y);
        assert!((top.origin[1] - 0.02).abs() < 1e-12);
        let front = face_plane([0.0, 0.0, 0.01], [0.0, 0.0, 1.0]);
        assert_eq!(front.normal(), [0.0, 0.0, 1.0]);
        let right = face_plane([0.05, 0.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!(right.x, Plane::right().x);
        for p in [top, front, right] {
            let n = p.normal();
            assert!((dot(n, n) - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn rebuild_worker_returns_the_latest_model() {
        let r = Rebuilder::spawn(|| {});
        let mut m = Model {
            features: vec![
                node("Sketch 1", rect_sketch(0.04, 0.02)),
                node("Extrude 1", extrude(0, 0.01)),
            ],
            resolution: 48,
        };
        r.submit(1, m.clone());
        m.features[1].feature = extrude(0, 0.02);
        r.submit(2, m);
        let t = std::time::Instant::now();
        loop {
            if let Some((n, b)) = r.latest() {
                if n == 2 {
                    assert!((b.hi[2] - b.lo[2] - 0.02).abs() < 2e-3);
                    break;
                }
            }
            assert!(t.elapsed().as_secs() < 20, "no build");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
