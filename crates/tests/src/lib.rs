//! Virtual tests. Each registers here once; the interface builds its form and its results page
//! from what the test says about itself.
// Index loops read more clearly than iterator chains in this much small linear algebra.
#![allow(clippy::needless_range_loop)]
pub mod fatigue;
pub mod fracture;
pub mod impact;
pub mod pull;
pub mod rig;
pub mod statics;

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use topo_core::mesh::Tri;
use topo_core::{Design, Material, Problem, Quantity, Units};
use topo_solver::tet::fem::Model;
use topo_solver::tet::shape::ShapeField;

/// What is tested: the drawn part, or the shape an optimization left.
pub struct Input {
    pub design: Design,
    pub problem: Arc<Problem>,
    /// Density of every cell; none means the part as drawn.
    pub density: Option<Vec<f32>>,
}

impl Input {
    pub fn field(&self) -> ShapeField {
        ShapeField::new(&self.design, &self.problem, self.density.as_deref())
    }
    pub fn cell(&self) -> f64 {
        self.problem.grid.h
    }
    pub fn material(&self) -> &Material {
        &self.design.material
    }
}

pub struct Ctl<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: &'a (dyn Fn(&str, f32) + Sync),
    /// The graphics card, for the tests that can run on it (impacts).
    pub gpu: Option<std::sync::Arc<topo_solver::gpu::GpuContext>>,
    /// Curve index and point, called as each point of a curve is worked out, so the curves
    /// can be drawn while the test runs.
    pub live: &'a (dyn Fn(usize, [f64; 2]) + Sync),
}

impl Ctl<'_> {
    pub fn stop(&self) -> bool {
        self.cancel.load(std::sync::atomic::Ordering::Relaxed)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// A number in the unit of the quantity, with the lowest allowed value.
    Number(Quantity, f64),
    Choice(Vec<String>),
    Switch,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub key: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// SI value, choice number, or 0/1.
    pub default: f64,
    pub hint: &'static str,
}

pub fn number(
    key: &'static str,
    label: &'static str,
    q: Quantity,
    default: f64,
    hint: &'static str,
) -> Param {
    Param {
        key,
        label,
        kind: Kind::Number(q, 0.0),
        default,
        hint,
    }
}

pub fn choice(
    key: &'static str,
    label: &'static str,
    list: &[&str],
    default: usize,
    hint: &'static str,
) -> Param {
    Param {
        key,
        label,
        kind: Kind::Choice(list.iter().map(|s| s.to_string()).collect()),
        default: default as f64,
        hint,
    }
}

/// Chosen values by key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values(pub BTreeMap<String, f64>);

impl Values {
    pub fn defaults(test: &dyn Test, design: &Design) -> Self {
        Self(
            test.params(design)
                .into_iter()
                .map(|p| (p.key.to_owned(), p.default))
                .collect(),
        )
    }
    pub fn get(&self, key: &str) -> f64 {
        self.0.get(key).copied().unwrap_or(0.0)
    }
    pub fn pick(&self, key: &str) -> usize {
        self.get(key).max(0.0) as usize
    }
    pub fn set(&mut self, key: &str, v: f64) {
        self.0.insert(key.to_owned(), v);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Si(f64, Quantity),
    Text(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub label: String,
    pub value: Value,
    /// How far to trust it, or where it comes from.
    pub note: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Axis {
    pub label: String,
    pub quantity: Quantity,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Curve {
    pub title: String,
    pub x: Axis,
    pub y: Axis,
    /// Several lines may share a plot.
    pub lines: Vec<(String, Vec<[f64; 2]>)>,
    pub marks: Vec<(String, [f64; 2])>,
    pub log: [bool; 2],
}

impl Curve {
    pub fn new(title: &str, x: (&str, Quantity), y: (&str, Quantity)) -> Self {
        let axis = |a: (&str, Quantity)| Axis {
            label: a.0.into(),
            quantity: a.1,
        };
        Self {
            title: title.into(),
            x: axis(x),
            y: axis(y),
            lines: vec![],
            marks: vec![],
            log: [false; 2],
        }
    }
}

/// Values on the corners of a mesh, for colouring.
#[derive(Clone)]
pub struct Layer {
    pub name: String,
    pub quantity: Quantity,
    pub values: Vec<f64>,
    pub signed: bool,
}

/// A line in space with one value per point, such as a crack path.
#[derive(Clone, Debug)]
pub struct Path {
    pub points: Vec<[f64; 3]>,
    pub value: f64,
}

/// What the times of a test's frames mean.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Timeline {
    /// A static answer shown growing from no load (t = 0) to the full load (t = 1): a load
    /// ramp, not a history in time.
    #[default]
    Ramp,
    /// Snapshots of a run in time, in seconds (impacts and drops).
    Time,
    /// Snapshots of a slow run by the share of it done, from 0 to 1 (Test to Failure), not
    /// seconds.
    Share,
}

/// A rigid part of the test machine (grip, anvil, hammer, floor) in its rest pose.
#[derive(Clone)]
pub struct Body {
    pub name: String,
    pub tris: Arc<Vec<Tri>>,
}

/// One moment of a test, for playing it back.
///
/// On a `Timeline::Ramp` the frames carry no copies: `displacement` is empty and `values` is
/// none. The player draws `View::displacement` scaled by `t`; it scales `View::layers[0]` by `t`
/// only when `View::linear_layer` is true, and otherwise shows the final layer throughout.
#[derive(Clone)]
pub struct Frame {
    /// Load share for a ramp; seconds, or share of the run, for a history.
    pub t: f64,
    /// Same layout as `View::displacement`; empty on a ramp.
    pub displacement: Vec<f64>,
    /// Values for `View::layers[0]` at this moment, when known.
    pub values: Option<Vec<f64>>,
    /// Which elements of `View::model` are still there (one per `model.tets`); none when all
    /// are. Frames with the same set share one list.
    pub alive: Option<Arc<Vec<bool>>>,
    /// Per body: 3 x 3 rotation (row by row), then translation. A body point `x` is drawn at
    /// `R x + t`.
    pub poses: Vec<[f64; 12]>,
}

/// The pose of a body that has not moved.
pub const REST: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
/// Frames of a load ramp.
pub const RAMP_FRAMES: usize = 24;
/// Most snapshots a run keeps.
pub const MAX_FRAMES: usize = 120;

#[derive(Clone)]
pub struct View {
    pub model: Arc<Model>,
    pub surface: Arc<topo_solver::surface::Surface>,
    /// Mesh corner of every surface point.
    pub from: Vec<u32>,
    /// Per mesh point, m.
    pub displacement: Vec<f64>,
    pub layers: Vec<Layer>,
    pub paths: Vec<Path>,
    pub bodies: Arc<Vec<Body>>,
    /// Empty when the test has nothing to play back.
    pub frames: Arc<Vec<Frame>>,
    pub timeline: Timeline,
    /// Whether `layers[0]` grows in step with the load, so a load ramp may scale it by `t`
    /// (linear stress). False for safety factors, buckling and plastic results.
    pub linear_layer: bool,
}

/// What a test found.
#[derive(Clone)]
pub struct Outcome {
    pub test: String,
    pub rows: Vec<Row>,
    pub curves: Vec<Curve>,
    pub view: Option<View>,
    pub warnings: Vec<String>,
    /// Stated so a reader can judge the result.
    pub assumptions: Vec<String>,
    /// False when the result must not be used; the reason is in the warnings.
    pub valid: bool,
    pub seconds: f64,
}

impl Outcome {
    pub fn new(test: &str) -> Self {
        Self {
            test: test.into(),
            rows: vec![],
            curves: vec![],
            view: None,
            warnings: vec![],
            assumptions: vec![],
            valid: true,
            seconds: 0.0,
        }
    }
    pub fn row(&mut self, label: impl Into<String>, v: f64, q: Quantity, note: impl Into<String>) {
        self.rows.push(Row {
            label: label.into(),
            value: Value::Si(v, q),
            note: note.into(),
        });
    }
    pub fn text(
        &mut self,
        label: impl Into<String>,
        v: impl Into<String>,
        note: impl Into<String>,
    ) {
        self.rows.push(Row {
            label: label.into(),
            value: Value::Text(v.into()),
            note: note.into(),
        });
    }
    /// Rows, warnings and curves as comma-separated text, in the given units.
    pub fn csv(&self, units: Units) -> String {
        let cell = |s: &str| {
            if s.contains([',', '"', '\n']) {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };
        let label = |a: &Axis| {
            let (u, _) = units.unit(a.quantity);
            if u.is_empty() {
                a.label.clone()
            } else {
                format!("{} ({u})", a.label)
            }
        };
        let mut out = format!("{}\nQuantity,Value,Unit,Note\n", cell(&self.test));
        for r in &self.rows {
            match &r.value {
                Value::Si(v, q) => {
                    let (u, k) = units.unit(*q);
                    out.push_str(&format!(
                        "{},{},{},{}\n",
                        cell(&r.label),
                        v / k,
                        cell(u),
                        cell(&r.note)
                    ));
                }
                Value::Text(t) => {
                    out.push_str(&format!(
                        "{},{},,{}\n",
                        cell(&r.label),
                        cell(t),
                        cell(&r.note)
                    ));
                }
            }
        }
        for w in &self.warnings {
            out.push_str(&format!("Warning,{},,\n", cell(w)));
        }
        out.push_str(&format!(
            "Valid,{},,\n",
            if self.valid { "yes" } else { "no" }
        ));
        for c in &self.curves {
            let (_, kx) = units.unit(c.x.quantity);
            let (_, ky) = units.unit(c.y.quantity);
            for (name, points) in &c.lines {
                out.push_str(&format!(
                    "\n{}: {}\n{},{}\n",
                    cell(&c.title),
                    cell(name),
                    cell(&label(&c.x)),
                    cell(&label(&c.y))
                ));
                for p in points {
                    out.push_str(&format!("{},{}\n", p[0] / kx, p[1] / ky));
                }
            }
        }
        out
    }

    /// The value of a row, for checks and comparisons.
    pub fn value(&self, label: &str) -> Option<f64> {
        self.rows
            .iter()
            .find(|r| r.label == label)
            .and_then(|r| match r.value {
                Value::Si(v, _) => Some(v),
                Value::Text(_) => None,
            })
    }
}

pub trait Test: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn hint(&self) -> &'static str;
    fn params(&self, design: &Design) -> Vec<Param>;
    /// Why this material or design cannot be tested, if so.
    fn missing(&self, design: &Design) -> Option<String>;
    fn run(&self, input: &Input, values: &Values, ctl: &Ctl) -> Result<Outcome, String>;
}

pub fn registry() -> Vec<Box<dyn Test>> {
    vec![
        Box::new(pull::Tension),
        Box::new(pull::Compression),
        Box::new(statics::Suspended),
        Box::new(statics::Rotation),
        Box::new(statics::Buckling),
        Box::new(fatigue::Fatigue),
        Box::new(fracture::Fracture),
        Box::new(impact::FreeFall),
        Box::new(impact::Charpy),
        Box::new(impact::Izod),
        Box::new(impact::Failure),
    ]
}

/// Runs a test after checking it can be run, and times it.
pub fn run(test: &dyn Test, input: &Input, values: &Values, ctl: &Ctl) -> Result<Outcome, String> {
    if let Some(m) = test.missing(&input.design) {
        return Err(m);
    }
    let start = std::time::Instant::now();
    let mut o = test.run(input, values, ctl)?;
    o.seconds = start.elapsed().as_secs_f64();
    if let Some(w) = &input.material().warning {
        o.warnings.push(w.clone());
    }
    Ok(o)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;
    use topo_core::design::{Geometry, Role, Shape};

    /// A plain steel block as drawn.
    pub fn block(size: [f64; 3], cells: usize) -> Input {
        let mut d = Design::examples().remove(0);
        d.size = size;
        d.cells = cells;
        d.shapes = vec![Shape {
            geometry: Geometry::Rect {
                min: [0.0; 2],
                max: [size[0], size[1]],
            },
            role: Role::Design,
            z: None,
        }];
        d.supports[0].region.min = [0.0; 3];
        d.supports[0].region.max = [0.0, size[1], size[2]];
        d.loads[0].region.min = [size[0], 0.0, 0.0];
        d.loads[0].region.max = [size[0], size[1], size[2]];
        let problem = Arc::new(d.build(1_000_000).unwrap().problem);
        Input {
            design: d,
            problem,
            density: None,
        }
    }

    pub fn go(t: &dyn Test, i: &Input, f: impl Fn(&mut Values)) -> Result<Outcome, String> {
        let mut v = Values::defaults(t, &i.design);
        f(&mut v);
        let cancel = AtomicBool::new(false);
        run(
            t,
            i,
            &v,
            &Ctl {
                cancel: &cancel,
                progress: &|_, _| {},
                gpu: None,
                live: &|_, _| {},
            },
        )
    }

    /// Live samples with their curve index.
    pub type Samples = Vec<(usize, [f64; 2])>;

    /// As `go`, and every live sample with its curve index.
    pub fn go_live(
        t: &dyn Test,
        i: &Input,
        f: impl Fn(&mut Values),
    ) -> (Result<Outcome, String>, Samples) {
        let mut v = Values::defaults(t, &i.design);
        f(&mut v);
        let cancel = AtomicBool::new(false);
        let seen = std::sync::Mutex::new(vec![]);
        let live = |c: usize, p: [f64; 2]| seen.lock().unwrap().push((c, p));
        let o = run(
            t,
            i,
            &v,
            &Ctl {
                cancel: &cancel,
                progress: &|_, _| {},
                gpu: None,
                live: &live,
            },
        );
        (o, seen.into_inner().unwrap())
    }

    #[test]
    fn ids_are_unique_and_every_form_has_defaults() {
        let d = Design::empty();
        let r = registry();
        for (i, a) in r.iter().enumerate() {
            assert!(!a.name().is_empty() && !a.hint().is_empty());
            for b in &r[i + 1..] {
                assert_ne!(a.id(), b.id());
            }
            let v = Values::defaults(a.as_ref(), &d);
            for p in a.params(&d) {
                assert!(v.0.contains_key(p.key));
                if let Kind::Choice(list) = &p.kind {
                    assert!((p.default as usize) < list.len());
                }
            }
        }
    }

    #[test]
    fn csv_shows_rows_in_the_chosen_units_and_quotes_commas() {
        let mut o = Outcome::new("Tension");
        o.row(
            "Highest load",
            1500.0,
            Quantity::Force,
            "within the run, roughly",
        );
        o.text("How it ended", "Reached the end.", "");
        let mut c = Curve::new(
            "Load",
            ("Movement", Quantity::Length),
            ("Load", Quantity::Force),
        );
        c.lines.push(("Part".into(), vec![[0.001, 1000.0]]));
        o.curves.push(c);
        let text = o.csv(Units::SiMm);
        assert!(
            text.contains("Highest load,1500,N,\"within the run, roughly\""),
            "{text}"
        );
        assert!(text.contains("Movement (mm),Load (N)"), "{text}");
        assert!(text.contains("\n1,1000\n"), "{text}");
    }

    #[test]
    fn missing_data_switches_a_test_off() {
        let mut i = block([0.1, 0.02, 0.02], 20);
        i.design.material.basquin = None;
        i.design.material.toughness = None;
        i.design.material.yield_strength = None;
        i.design.material.hardening = None;
        for t in registry() {
            let needs = [
                "fatigue",
                "fracture",
                "tension",
                "compression",
                "free-fall",
                "charpy",
                "izod",
                "failure",
            ]
            .contains(&t.id());
            assert_eq!(t.missing(&i.design).is_some(), needs, "{}", t.id());
            if needs {
                assert!(go(t.as_ref(), &i, |_| {}).is_err());
            }
        }
    }
}
