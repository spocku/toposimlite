//! Turns documents and results into drawable scenes on a background thread.
use std::sync::{Arc, Condvar, Mutex};
use topo_core::{Cell, Design, Grid, Problem};
use topo_solver::oc::Simp;
use topo_solver::optimize::Snapshot;
use topo_solver::recover::{load_paths, recover, Fields};
use topo_solver::surface::{surface, Surface};
use topo_solver::tet::shape::{extremes, Verified};
use topo_solver::thickness::thin_end;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Solid,
    Density,
    VonMises,
    Principal,
    Strain,
    Displacement,
    Safety,
    LoadPaths,
}

impl Mode {
    pub const ALL: [Mode; 8] = [
        Mode::Solid,
        Mode::Density,
        Mode::VonMises,
        Mode::Principal,
        Mode::Strain,
        Mode::Displacement,
        Mode::Safety,
        Mode::LoadPaths,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Mode::Solid => "Solid",
            Mode::Density => "Density",
            Mode::VonMises => "Von Mises stress",
            Mode::Principal => "Tension / compression",
            Mode::Strain => "Strain",
            Mode::Displacement => "Displacement",
            Mode::Safety => "Safety factor",
            Mode::LoadPaths => "Load paths",
        }
    }
    pub fn needs_result(self) -> bool {
        self != Mode::Solid
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    pub mode: Mode,
    pub case: usize,
    pub threshold: f32,
    /// Exaggerated bending as a fraction of the part's size; 0 is off.
    pub bend: f32,
    /// A chosen deformation scale (1 is true size), over the automatic one, when `bend` is on.
    pub times: Option<f32>,
    /// Pa; safety factor needs it.
    pub yield_strength: Option<f64>,
    pub paths: usize,
}

#[derive(Clone)]
pub enum Source {
    Preview(Arc<Design>),
    Result {
        problem: Arc<Problem>,
        snapshot: Arc<Snapshot>,
    },
    /// The final shape on its own mesh.
    Final(Arc<Verified>),
    /// A virtual test's part, coloured by one of its layers. The outcome has a view.
    Test(Arc<topo_tests::Outcome>, usize),
    /// A modelled part: its own triangles (design box coordinates) and sharp edges.
    Model {
        design: Arc<Design>,
        edges: Arc<Vec<[f32; 6]>>,
    },
}

#[derive(Clone)]
pub struct Job {
    /// Becomes the scene's version.
    pub serial: u64,
    /// Document revision this belongs to.
    pub revision: u64,
    pub source: Source,
    pub depth_scale: f64,
    pub options: Options,
    /// For a test with frames: the moment shown, on its timeline. None shows the end.
    pub at: Option<f64>,
}

/// Position, normal, value in 0..1 (or [`BODY`]), then the deformation drawn at full swing.
pub type Vertex = [f32; 10];

/// The value of a test machine's body (grip, anvil, hammer), drawn in its own colour.
pub const BODY: f32 = -10.0;

fn vertex(p: [f32; 3], n: [f32; 3], v: f32, off: [f32; 3]) -> Vertex {
    [
        p[0], p[1], p[2], n[0], n[1], n[2], v, off[0], off[1], off[2],
    ]
}

/// The deformation scale when bending is shown: a chosen one, else the automatic one.
fn factor(o: &Options, auto: impl FnOnce() -> f64) -> f64 {
    match o.times {
        _ if o.bend <= 0.0 => 0.0,
        Some(k) => k as f64,
        None => auto(),
    }
}

/// One thick line piece: start, end, value in -1..1.
pub type Segment = [f32; 7];

#[derive(Clone, Debug, Default)]
pub struct Legend {
    pub low: f64,
    pub high: f64,
    /// Highest value anywhere shown, which may be off the colour scale.
    pub peak: f64,
    pub signed: bool,
    pub present: bool,
    /// Set for layers of a test, which have their own name and unit.
    pub title: Option<(String, topo_core::Quantity)>,
}

pub struct Scene {
    pub revision: u64,
    pub version: u64,
    pub mode: Mode,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    pub segments: Vec<Segment>,
    /// Sharp edges of a plain part, for line-drawn themes.
    pub edges: Vec<[f32; 6]>,
    pub legend: Legend,
    pub size: [f32; 3],
    pub surface: Arc<Surface>,
    pub bend_factor: f64,
    /// Load-path lines found, and how many reach a support.
    pub lines: (usize, usize),
    pub totals: Option<Totals>,
    /// Thickness in cells that nine tenths of the struts reach.
    pub thin: Option<f32>,
    /// The plotted value at each vertex of the part, in SI, for the probe; empty when none.
    pub raw: Vec<f32>,
    /// Indices of the part; machine bodies come after them.
    pub part: usize,
    /// The part's triangles in a grid, for the probe; only when `raw` has values.
    pub probe: Option<Arc<crate::probe::Grid>>,
}

/// Highest values over the shown part, for one load case.
#[derive(Clone, Copy, Debug)]
pub struct Totals {
    pub von_mises: f64,
    pub displacement: f64,
    pub strain: f64,
}

impl Scene {
    pub fn empty() -> Self {
        Scene {
            revision: 0,
            version: 0,
            mode: Mode::Solid,
            vertices: vec![],
            indices: vec![],
            segments: vec![],
            edges: vec![],
            legend: Legend::default(),
            size: [0.2, 0.1, 0.05],
            surface: Arc::default(),
            bend_factor: 0.0,
            lines: (0, 0),
            totals: None,
            thin: None,
            raw: vec![],
            part: 0,
            probe: None,
        }
    }
}

/// Latest job wins; older waiting jobs are dropped.
pub struct Builder {
    slot: Arc<(Mutex<Option<Job>>, Condvar)>,
    pub latest: Arc<Mutex<Arc<Scene>>>,
}

impl Builder {
    pub fn spawn(wake: impl Fn() + Send + 'static) -> Self {
        let slot: Arc<(Mutex<Option<Job>>, Condvar)> = Arc::default();
        let latest = Arc::new(Mutex::new(Arc::new(Scene::empty())));
        let (s, out) = (slot.clone(), latest.clone());
        std::thread::spawn(move || {
            topo_solver::optimize::lower_priority();
            let mut cache = Cache::default();
            loop {
                let job = {
                    let mut g = s.0.lock().unwrap();
                    loop {
                        match g.take() {
                            Some(j) => break j,
                            None => g = s.1.wait(g).unwrap(),
                        }
                    }
                };
                // One bad scene must not end the thread.
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    build_cached(&job, &mut cache)
                }));
                if made.is_err() {
                    cache = Cache::default();
                }
                if let Ok(scene) = made {
                    *out.lock().unwrap() = Arc::new(scene);
                    wake();
                }
            }
        });
        Self { slot, latest }
    }

    pub fn submit(&self, job: Job) {
        *self.slot.0.lock().unwrap() = Some(job);
        self.slot.1.notify_one();
    }
}

/// Averages a cell value to points, over visible cells only.
fn to_points(g: &Grid, shown: &dyn Fn(usize) -> bool, value: &dyn Fn(usize) -> f64) -> Vec<f32> {
    let mut sum = vec![0.0f64; g.nodes()];
    let mut n = vec![0u8; g.nodes()];
    for e in (0..g.elements()).filter(|&e| shown(e)) {
        let v = value(e);
        for m in g.elem_nodes(e) {
            sum[m] += v;
            n[m] += 1;
        }
    }
    sum.iter()
        .zip(n)
        .map(|(s, n)| {
            if n > 0 {
                (s / n as f64) as f32
            } else {
                f32::NAN
            }
        })
        .collect()
}

/// Trilinear value at a position, skipping points without a value.
fn sample(g: &Grid, v: &[f32], x: [f32; 3]) -> f32 {
    let n = [g.nx, g.ny, g.nz];
    let q: [f32; 3] = std::array::from_fn(|a| (x[a] / g.h as f32).clamp(0.0, n[a] as f32));
    let i: [usize; 3] = std::array::from_fn(|a| (q[a] as usize).min(n[a] - 1));
    let (mut s, mut total) = (0.0, 0.0);
    for c in 0..8usize {
        let mut w = 1.0f32;
        let mut m = [0; 3];
        for a in 0..3 {
            let t = q[a] - i[a] as f32;
            let up = c >> a & 1;
            w *= if up == 1 { t } else { 1.0 - t };
            m[a] = i[a] + up;
        }
        let p = v[g.node(m[0], m[1], m[2])];
        if p.is_finite() && w > 0.0 {
            s += w * p;
            total += w;
        }
    }
    if total > 0.0 {
        s / total
    } else {
        0.0
    }
}

/// Surfaces a test's playback needs again and again: the whole part's, and the part left at
/// each break, with their normals.
#[derive(Default)]
pub struct Cache {
    owner: Option<Arc<topo_tests::Outcome>>,
    whole: Option<Arc<Shown>>,
    /// By the address of a frame's list of living elements (frames share them).
    alive: std::collections::HashMap<usize, (Arc<Vec<bool>>, Arc<Shown>)>,
}

/// A surface to draw, the mesh corner of each of its points, and its normals.
pub struct Shown {
    pub surface: Arc<Surface>,
    pub from: Arc<Vec<u32>>,
    pub normals: Vec<[f32; 3]>,
}

impl Cache {
    fn shown(
        &mut self,
        o: &Arc<topo_tests::Outcome>,
        alive: Option<&Arc<Vec<bool>>>,
    ) -> Arc<Shown> {
        if !self.owner.as_ref().is_some_and(|w| Arc::ptr_eq(w, o)) {
            *self = Cache {
                owner: Some(o.clone()),
                ..Default::default()
            };
        }
        let v = o.view.as_ref().expect("a test scene has a view");
        let Some(alive) = alive.filter(|a| a.iter().any(|x| !x)) else {
            // `View::surface` is the part as it ended; when it broke, the part before the
            // break is the whole model's surface.
            let broke = v.frames.iter().any(|f| f.alive.is_some());
            return self
                .whole
                .get_or_insert_with(|| {
                    if broke {
                        Arc::new(Self::rebuilt(&v.model, None))
                    } else {
                        Arc::new(Shown {
                            normals: v.surface.normals(),
                            surface: v.surface.clone(),
                            from: Arc::new(v.from.clone()),
                        })
                    }
                })
                .clone();
        };
        let key = Arc::as_ptr(alive) as usize;
        if let Some((_, s)) = self.alive.get(&key) {
            return s.clone();
        }
        let shown = Arc::new(Self::rebuilt(&v.model, Some(alive)));
        self.alive.insert(key, (alive.clone(), shown.clone()));
        shown
    }

    /// The outer surface of the model's elements, or of the living ones.
    fn rebuilt(m: &topo_solver::tet::fem::Model, alive: Option<&Arc<Vec<bool>>>) -> Shown {
        let mesh = topo_solver::tet::mesh::TetMesh {
            points: m.points[..m.corners].to_vec(),
            tets: m
                .tets
                .iter()
                .enumerate()
                .filter(|(e, _)| alive.is_none_or(|a| a.get(*e).copied().unwrap_or(true)))
                .map(|(_, t)| [t[0], t[1], t[2], t[3]])
                .collect(),
            spacing: m.spacing,
        };
        let (surface, from) = mesh.surface();
        Shown {
            normals: surface.normals(),
            surface: Arc::new(surface),
            from: Arc::new(from),
        }
    }
}

#[cfg(test)]
pub fn build(job: &Job) -> Scene {
    build_cached(job, &mut Cache::default())
}

pub fn build_cached(job: &Job, cache: &mut Cache) -> Scene {
    let mut scene = build_inner(job, cache);
    if !scene.raw.is_empty() {
        let grid = crate::probe::Grid::build(&scene.vertices, &scene.indices[..scene.part]);
        scene.probe = Some(Arc::new(grid));
    }
    scene
}

fn build_inner(job: &Job, cache: &mut Cache) -> Scene {
    let version = job.serial;
    let o = &job.options;
    let (grid, density): (Grid, Vec<f32>) = match &job.source {
        Source::Final(v) => return build_final(job, v),
        Source::Test(v, layer) => return build_test(job, v, *layer, cache),
        Source::Model { design, edges } => return build_model(job, design, edges),
        Source::Preview(d) => {
            let Ok(grid) = d.grid() else {
                return Scene {
                    revision: job.revision,
                    version,
                    ..Scene::empty()
                };
            };
            let solid = |c: &Cell| (*c != Cell::Void) as u8 as f32;
            (grid, d.voxels(&grid).iter().map(solid).collect())
        }
        Source::Result { problem, snapshot } => (problem.grid, snapshot.density.clone()),
    };
    let thin = match &job.source {
        Source::Result { snapshot, .. } if snapshot.beta_last > 0.0 || snapshot.volume < 1.0 => {
            thin_end(&grid, &density, o.threshold)
        }
        _ => None,
    };
    let mesh = surface(grid, &density, o.threshold, 1.0);
    let mut scene = Scene {
        revision: job.revision,
        version,
        mode: o.mode,
        thin,
        size: [
            (grid.nx as f64 * grid.h) as f32,
            (grid.ny as f64 * grid.h) as f32,
            (grid.nz as f64 * grid.h * job.depth_scale) as f32,
        ],
        ..Scene::empty()
    };
    let mut values: Option<Vec<f32>> = None;
    let mut moved: Option<[Vec<f32>; 3]> = None;
    if let Source::Result { problem, snapshot } = &job.source {
        let case = o.case.min(problem.cases.len() - 1);
        let u = &snapshot.displacement[case];
        let shown = |e: usize| problem.active(e) && density[e] >= o.threshold;
        let f = recover(problem, u);
        let most = |v: &[f32]| {
            (0..v.len())
                .filter(|&e| shown(e))
                .fold(0.0f32, |m, e| m.max(v[e])) as f64
        };
        scene.totals = Some(Totals {
            von_mises: most(&f.von_mises),
            displacement: most(&f.displacement),
            strain: most(&f.equivalent_strain),
        });
        let (d, r) = (&density, &f);
        let field: Option<Box<dyn Fn(usize) -> f64>> = match o.mode {
            Mode::Solid => None,
            Mode::Density => Some(Box::new(move |e| d[e] as f64)),
            Mode::VonMises => Some(Box::new(move |e| r.von_mises[e] as f64)),
            Mode::Principal | Mode::LoadPaths => Some(Box::new(move |e| r.principal[e] as f64)),
            Mode::Strain => Some(Box::new(move |e| r.equivalent_strain[e] as f64)),
            Mode::Displacement => Some(Box::new(move |e| r.displacement[e] as f64)),
            Mode::Safety => o.yield_strength.map(|y| {
                Box::new(move |e: usize| y / (r.von_mises[e] as f64).max(1.0))
                    as Box<dyn Fn(usize) -> f64>
            }),
        };
        if let Some(field) = field {
            scene.legend = legend(o.mode, &grid, &shown, &*field);
            values = Some(to_points(&grid, &shown, &*field));
        }
        if o.mode == Mode::LoadPaths {
            paths(&mut scene, problem, case, &density, &f, o, job.depth_scale);
        }
        let top = (0..grid.nodes())
            .map(|n| u[3 * n].hypot(u[3 * n + 1]).hypot(u[3 * n + 2]))
            .fold(0.0f32, f32::max);
        let size = scene.size.iter().fold(0.0f32, |m, v| m.max(*v));
        if top > 0.0 {
            scene.bend_factor = factor(o, || (o.bend * size / top) as f64);
        }
        if scene.bend_factor > 0.0 {
            moved = Some([0, 1, 2].map(|a| (0..grid.nodes()).map(|n| u[3 * n + a]).collect()));
        }
    }
    let normals = mesh.normals();
    let l = &scene.legend;
    let span = (l.high - l.low).max(1e-300);
    let z = job.depth_scale as f32;
    let mut raw = Vec::with_capacity(if values.is_some() {
        mesh.points.len()
    } else {
        0
    });
    scene.vertices = mesh
        .points
        .iter()
        .zip(&normals)
        .map(|(p, n)| {
            let v = match &values {
                Some(v) => {
                    let x = sample(&grid, v, *p);
                    raw.push(x);
                    ((x as f64 - l.low) / span).clamp(0.0, 1.0) as f32
                }
                None => 1.0,
            };
            let mut off = [0.0f32; 3];
            if let Some(m) = &moved {
                for a in 0..3 {
                    off[a] = sample(&grid, &m[a], *p) * scene.bend_factor as f32;
                }
            }
            off[2] *= z;
            vertex([p[0], p[1], p[2] * z], *n, v, off)
        })
        .collect();
    scene.raw = raw;
    scene.indices = mesh.triangles.iter().flatten().copied().collect();
    scene.part = scene.indices.len();
    if matches!(job.source, Source::Preview(_)) && mesh.triangles.len() < 600_000 {
        scene.edges = sharp_edges(&mesh, job.depth_scale as f32);
    }
    let mut out = mesh;
    out.points
        .iter_mut()
        .for_each(|p| p[2] *= job.depth_scale as f32);
    scene.surface = Arc::new(out);
    scene
}

/// A modelled part drawn from its own mesh: crisp edges, smooth curved faces (normals are
/// shared across edges that turn by less than 35 degrees).
fn build_model(job: &Job, d: &Design, edges: &[[f32; 6]]) -> Scene {
    use std::collections::HashMap;
    let tris: Vec<topo_core::mesh::Tri> = d
        .solids
        .iter()
        .filter(|s| s.role != topo_core::design::Role::Hole)
        .flat_map(|s| s.part.triangles().iter().copied())
        .collect();
    let mut scene = Scene {
        revision: job.revision,
        version: job.serial,
        mode: Mode::Solid,
        size: d.size.map(|v| v as f32),
        ..Scene::empty()
    };
    let big = d.size.iter().fold(1e-9f64, |m, v| m.max(*v));
    let q = 1e-7 * big;
    let key = |p: [f64; 3]| p.map(|v| (v / q).round() as i64);
    let face: Vec<[f64; 3]> = tris
        .iter()
        .map(|t| {
            let (a, b) = (
                [t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]],
                [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]],
            );
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        })
        .collect();
    let unit = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 0.0 {
            v.map(|x| x / l)
        } else {
            v
        }
    };
    let mut at: HashMap<[i64; 3], Vec<u32>> = HashMap::with_capacity(tris.len() * 2);
    for (i, t) in tris.iter().enumerate() {
        for p in t {
            at.entry(key(*p)).or_default().push(i as u32);
        }
    }
    let crease = 35f64.to_radians().cos();
    let mut surface = Surface {
        points: Vec::with_capacity(tris.len() * 3),
        triangles: Vec::with_capacity(tris.len()),
        cell: vec![],
    };
    scene.vertices.reserve(tris.len() * 3);
    for (i, t) in tris.iter().enumerate() {
        let own = unit(face[i]);
        for p in t {
            let mut n = [0.0; 3];
            for &j in &at[&key(*p)] {
                let f = face[j as usize];
                if {
                    let u = unit(f);
                    u[0] * own[0] + u[1] * own[1] + u[2] * own[2]
                } >= crease
                {
                    for a in 0..3 {
                        n[a] += f[a];
                    }
                }
            }
            let n = unit(n);
            scene.vertices.push(vertex(
                p.map(|v| v as f32),
                n.map(|v| v as f32),
                1.0,
                [0.0; 3],
            ));
            surface.points.push(p.map(|v| v as f32));
        }
        let k = 3 * i as u32;
        surface.triangles.push([k, k + 1, k + 2]);
    }
    surface.cell = vec![0; surface.points.len()];
    scene.indices = surface.triangles.iter().flatten().copied().collect();
    scene.part = scene.indices.len();
    scene.edges = edges.to_vec();
    scene.surface = Arc::new(surface);
    scene
}

/// The final shape: its own closed surface, with values straight from its mesh.
fn build_final(job: &Job, v: &Verified) -> Scene {
    let o = &job.options;
    let case = o.case.min(v.cases.len() - 1);
    let r = &v.cases[case];
    let size = v.part.model.points.iter().fold([0.0f32; 3], |m, p| {
        std::array::from_fn(|a| m[a].max(p[a] as f32))
    });
    let mut scene = Scene {
        revision: job.revision,
        version: job.serial,
        mode: o.mode,
        size,
        ..Scene::empty()
    };
    let moved = |n: usize| -> [f64; 3] { std::array::from_fn(|a| r.displacement[3 * n + a]) };
    let length = |u: [f64; 3]| (u[0] * u[0] + u[1] * u[1] + u[2] * u[2]).sqrt();
    let top = (0..v.part.model.points.len())
        .map(|n| length(moved(n)))
        .fold(0.0, f64::max);
    scene.totals = Some(Totals {
        von_mises: r.peak,
        displacement: top,
        strain: f64::NAN,
    });
    let main = |n: usize| {
        let (hi, lo) = extremes(&r.stress[n]);
        if hi.abs() >= lo.abs() {
            hi
        } else {
            lo
        }
    };
    let value: Option<Box<dyn Fn(usize) -> f64>> = match o.mode {
        Mode::VonMises => Some(Box::new(|n| r.von_mises[n])),
        Mode::Principal | Mode::LoadPaths => Some(Box::new(main)),
        Mode::Displacement => Some(Box::new(|n| length(moved(n)))),
        Mode::Safety => o.yield_strength.map(|y| {
            Box::new(move |n: usize| y / r.von_mises[n].max(1.0)) as Box<dyn Fn(usize) -> f64>
        }),
        Mode::Solid | Mode::Density | Mode::Strain => None,
    };
    if let Some(f) = &value {
        scene.legend = spread(o.mode, (0..v.part.model.corners).map(f).collect());
    }
    if top > 0.0 {
        let big = size.iter().fold(0.0f32, |m, v| m.max(*v));
        scene.bend_factor = factor(o, || (o.bend * big) as f64 / top);
    }
    let span = (scene.legend.high - scene.legend.low).max(1e-300);
    let normals = v.surface.normals();
    let mut raw = vec![];
    scene.vertices = v
        .surface
        .points
        .iter()
        .zip(&normals)
        .zip(&v.surface_from)
        .map(|((p, n), m)| {
            let m = *m as usize;
            let t = match &value {
                Some(f) => {
                    let x = f(m);
                    raw.push(x as f32);
                    ((x - scene.legend.low) / span).clamp(0.0, 1.0) as f32
                }
                None => 1.0,
            };
            let u = moved(m);
            let off: [f32; 3] = std::array::from_fn(|a| (u[a] * scene.bend_factor) as f32);
            vertex(*p, *n, t, off)
        })
        .collect();
    scene.raw = raw;
    scene.indices = v.surface.triangles.iter().flatten().copied().collect();
    scene.part = scene.indices.len();
    scene.surface = Arc::new(v.surface.clone());
    scene
}

/// What a test looks like at one moment of its playback.
struct Moment {
    displacement: Vec<f64>,
    values: Vec<f64>,
    alive: Option<Arc<Vec<bool>>>,
    poses: Vec<[f64; 12]>,
    /// Whether `values` belong to this moment. When not, they are the end of the run's,
    /// shown only as such.
    own: bool,
}

/// What the legend says after the layer's name when the colours are the end of the run's.
pub const END_OF_RUN: &str = " (end of run)";

fn moment(v: &topo_tests::View, layer: usize, at: Option<f64>) -> Moment {
    use crate::player::{lerp, lerp_pose, locate};
    use topo_tests::{Timeline, REST};
    let finals = &v.layers[layer].values;
    let rest = || vec![REST; v.bodies.len()];
    let frames = &v.frames;
    let Some(t) = at.filter(|_| !frames.is_empty()) else {
        let last = frames.last();
        return Moment {
            displacement: v.displacement.clone(),
            values: finals.clone(),
            alive: last.and_then(|f| f.alive.clone()),
            poses: last.map_or_else(rest, |f| f.poses.clone()),
            own: true,
        };
    };
    let at_end = t >= frames[frames.len() - 1].t;
    let (i, j, f) = locate(frames, t);
    let (a, b) = (&frames[i], &frames[j]);
    let poses: Vec<[f64; 12]> = (0..v.bodies.len())
        .map(|k| match (a.poses.get(k), b.poses.get(k)) {
            (Some(p), Some(q)) => lerp_pose(p, q, f),
            (Some(p), None) => *p,
            _ => REST,
        })
        .collect();
    if v.timeline == Timeline::Ramp {
        let s = t.clamp(0.0, 1.0);
        let linear = layer == 0 && v.linear_layer;
        let values = if linear {
            finals.iter().map(|x| x * s).collect()
        } else {
            finals.clone()
        };
        return Moment {
            displacement: v.displacement.iter().map(|x| x * s).collect(),
            values,
            alive: None,
            poses,
            own: linear || at_end || s >= 1.0,
        };
    }
    let displacement = if a.displacement.is_empty() {
        v.displacement.clone()
    } else {
        lerp(&a.displacement, &b.displacement, f)
    };
    let (values, own) = match (layer, &a.values, &b.values) {
        (0, Some(x), Some(y)) => (lerp(x, y, f), true),
        (0, Some(x), None) if f <= 0.0 => (x.clone(), true),
        _ => (finals.clone(), at_end),
    };
    Moment {
        displacement,
        values,
        own,
        // The crack opens at the frame it opened in.
        alive: if f >= 1.0 {
            b.alive.clone()
        } else {
            a.alive.clone()
        },
        poses,
    }
}

fn build_test(job: &Job, o: &Arc<topo_tests::Outcome>, layer: usize, cache: &mut Cache) -> Scene {
    let opt = &job.options;
    let v = o.view.as_ref().expect("a test scene has a view");
    let m = &v.model;
    let size = m.points.iter().fold([0.0f32; 3], |s, p| {
        std::array::from_fn(|a| s[a].max(p[a] as f32))
    });
    let mut scene = Scene {
        revision: job.revision,
        version: job.serial,
        mode: Mode::VonMises,
        size,
        ..Scene::empty()
    };
    let layer = layer.min(v.layers.len() - 1);
    let l = &v.layers[layer];
    // The colours keep the end's scale all through the playback.
    scene.legend = spread(
        if l.signed {
            Mode::Principal
        } else {
            Mode::VonMises
        },
        l.values.clone(),
    );
    scene.legend.title = Some((l.name.clone(), l.quantity));
    let now = moment(v, layer, job.at);
    if !now.own {
        // Colours from the end of the run on an earlier moment: say so, and keep the probe
        // from reading them as this moment's values.
        if let Some(t) = &mut scene.legend.title {
            t.0.push_str(END_OF_RUN);
        }
    }
    let top = (0..m.corners)
        .map(|n| {
            (0..3)
                .map(|a| v.displacement[3 * n + a].powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .fold(0.0, f64::max);
    let ramp = v.timeline == topo_tests::Timeline::Ramp;
    if ramp {
        if top > 0.0 {
            let big = size.iter().fold(0.0f32, |s, v| s.max(*v));
            scene.bend_factor = factor(opt, || (opt.bend * big) as f64 / top);
        }
    } else {
        // A run in time moves for real: true size unless a scale is chosen.
        scene.bend_factor = opt.times.map_or(1.0, |k| k as f64);
    }
    let shown = cache.shown(o, now.alive.as_ref());
    let span = (scene.legend.high - scene.legend.low).max(1e-300);
    let k = scene.bend_factor;
    let mut raw = Vec::with_capacity(shown.surface.points.len());
    scene.vertices = shown
        .surface
        .points
        .iter()
        .zip(&shown.normals)
        .zip(shown.from.iter())
        .map(|((p, n), c)| {
            let c = *c as usize;
            let x = now.values.get(c).copied().unwrap_or(0.0);
            raw.push(x as f32);
            let t = ((x - scene.legend.low) / span).clamp(0.0, 1.0) as f32;
            let off: [f32; 3] = std::array::from_fn(|a| {
                (now.displacement.get(3 * c + a).copied().unwrap_or(0.0) * k) as f32
            });
            vertex(*p, *n, t, off)
        })
        .collect();
    scene.raw = if now.own { raw } else { vec![] };
    scene.indices = shown.surface.triangles.iter().flatten().copied().collect();
    scene.part = scene.indices.len();
    // The machine: on a load ramp its movement is drawn at the part's scale, so grips stay on
    // the ends they hold.
    for (b, pose) in v.bodies.iter().zip(&now.poses) {
        let mut pose = *pose;
        if ramp {
            for t in &mut pose[9..12] {
                *t *= k;
            }
        }
        let put = |x: [f64; 3]| -> [f32; 3] {
            std::array::from_fn(|r| {
                (pose[3 * r] * x[0] + pose[3 * r + 1] * x[1] + pose[3 * r + 2] * x[2] + pose[9 + r])
                    as f32
            })
        };
        for tri in b.tris.iter() {
            let q = tri.map(put);
            let (e, f): ([f32; 3], [f32; 3]) = (
                std::array::from_fn(|a| q[1][a] - q[0][a]),
                std::array::from_fn(|a| q[2][a] - q[0][a]),
            );
            let n = [
                e[1] * f[2] - e[2] * f[1],
                e[2] * f[0] - e[0] * f[2],
                e[0] * f[1] - e[1] * f[0],
            ];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-30);
            let n = n.map(|x| x / len);
            let first = scene.vertices.len() as u32;
            for p in q {
                scene.vertices.push(vertex(p, n, BODY, [0.0; 3]));
            }
            scene.indices.extend([first, first + 1, first + 2]);
        }
    }
    let high = v
        .paths
        .iter()
        .map(|p| p.value)
        .fold(0.0, f64::max)
        .max(1e-300);
    for p in &v.paths {
        for w in p.points.windows(2) {
            let (a, b) = (w[0].map(|x| x as f32), w[1].map(|x| x as f32));
            let t = (p.value / high) as f32;
            scene.segments.push([a[0], a[1], a[2], b[0], b[1], b[2], t]);
        }
    }
    scene.surface = shown.surface.clone();
    scene
}

/// Edges whose two faces meet at more than 30 degrees.
fn sharp_edges(s: &Surface, depth: f32) -> Vec<[f32; 6]> {
    let normal = |t: &[u32; 3]| {
        let [a, b, c] = t.map(|i| s.points[i as usize]);
        let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
        let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
        let n = [
            u[1] * v[2] - u[2] * v[1],
            u[2] * v[0] - u[0] * v[2],
            u[0] * v[1] - u[1] * v[0],
        ];
        let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-30);
        n.map(|x| x / l)
    };
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(3 * s.triangles.len());
    for (i, t) in s.triangles.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edges.push((((a.min(b) as u64) << 32) | a.max(b) as u64, i as u32));
        }
    }
    edges.sort_unstable();
    let mut out = vec![];
    for pair in edges.chunk_by(|a, b| a.0 == b.0) {
        let [x, y] = pair else { continue };
        let (n, m) = (
            normal(&s.triangles[x.1 as usize]),
            normal(&s.triangles[y.1 as usize]),
        );
        if n[0] * m[0] + n[1] * m[1] + n[2] * m[2] < 0.866 {
            let a = s.points[(x.0 >> 32) as usize];
            let b = s.points[(x.0 & 0xffff_ffff) as usize];
            out.push([a[0], a[1], a[2] * depth, b[0], b[1], b[2] * depth]);
        }
    }
    out
}

fn legend(
    mode: Mode,
    g: &Grid,
    shown: &dyn Fn(usize) -> bool,
    field: &dyn Fn(usize) -> f64,
) -> Legend {
    spread(
        mode,
        (0..g.elements()).filter(|&e| shown(e)).map(field).collect(),
    )
}

fn spread(mode: Mode, mut v: Vec<f64>) -> Legend {
    if v.is_empty() {
        return Legend::default();
    }
    v.sort_by(f64::total_cmp);
    // Peaks sit on single cells at loads and corners; the 99th percentile shows the part.
    let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    let (lowest, highest) = (v[0], v[v.len() - 1]);
    let mut l = Legend {
        low: 0.0,
        high: at(0.99),
        peak: highest,
        signed: false,
        present: true,
        title: None,
    };
    match mode {
        Mode::Density => l.high = 1.0,
        Mode::Principal | Mode::LoadPaths => {
            let m = at(0.99).abs().max(at(0.01).abs());
            l = Legend {
                low: -m,
                high: m,
                peak: if highest.abs() > lowest.abs() {
                    highest
                } else {
                    lowest
                },
                signed: true,
                present: true,
                title: None,
            };
        }
        Mode::Safety => {
            l.high = 5.0;
            l.peak = lowest; // the lowest safety factor is the one that matters
        }
        _ => {}
    }
    if l.high <= l.low {
        l.high = l.low + 1.0;
    }
    l
}

fn paths(
    scene: &mut Scene,
    problem: &Problem,
    case: usize,
    density: &[f32],
    f: &Fields,
    o: &Options,
    depth_scale: f64,
) {
    let lines = load_paths(
        problem,
        case,
        density,
        Simp::default(),
        f,
        o.threshold,
        o.paths,
    );
    let top = scene.legend.high.max(1e-300) as f32;
    scene.lines = (lines.len(), lines.iter().filter(|l| l.arrived).count());
    let z = depth_scale as f32;
    for l in &lines {
        for i in 0..l.points.len() - 1 {
            let (a, b) = (l.points[i], l.points[i + 1]);
            let v = (l.stress[i] / top).clamp(-1.0, 1.0);
            scene
                .segments
                .push([a[0], a[1], a[2] * z, b[0], b[1], b[2] * z, v]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use topo_core::Design;

    fn options(mode: Mode) -> Options {
        Options {
            mode,
            case: 0,
            threshold: 0.5,
            bend: 0.0,
            times: None,
            yield_strength: None,
            paths: 20,
        }
    }
    fn result(mode: Mode) -> Job {
        use topo_solver::cpu::CpuSolver;
        use topo_solver::optimize::{Optimizer, Settings};
        let mut d = Design::examples().remove(0);
        d.cells = 16;
        let p = d.build(100_000).unwrap().problem;
        let s = Settings {
            analyze_only: true,
            ..Default::default()
        };
        let h = Optimizer::spawn(p.clone(), s, Box::new(CpuSolver));
        while h.latest().is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        Job {
            serial: 1,
            revision: 7,
            source: Source::Result {
                problem: Arc::new(p),
                snapshot: h.latest().unwrap(),
            },
            depth_scale: 1.0,
            options: options(mode),
            at: None,
        }
    }

    /// Two tetrahedra, one body, and frames: a run in time that breaks, or a load ramp.
    fn played(timeline: topo_tests::Timeline) -> Arc<topo_tests::Outcome> {
        played_with(timeline, true)
    }

    fn played_with(timeline: topo_tests::Timeline, linear: bool) -> Arc<topo_tests::Outcome> {
        use topo_solver::tet::{fem::Model, mesh::TetMesh};
        use topo_tests::{Body, Frame, Layer, View, REST};
        let points = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
        ];
        let tets4 = vec![[0, 1, 2, 3], [1, 2, 3, 4]];
        let mesh = TetMesh {
            points: points.clone(),
            tets: tets4.clone(),
            spacing: 1.0,
        };
        // As a run that broke leaves it: the view's surface is of the piece left.
        let (surface, from) = TetMesh {
            tets: if timeline == topo_tests::Timeline::Ramp {
                tets4.clone()
            } else {
                vec![tets4[0]]
            },
            ..mesh
        }
        .surface();
        let model = Model {
            points,
            corners: 5,
            tets: tets4
                .iter()
                .map(|t| [t[0], t[1], t[2], t[3], 0, 0, 0, 0, 0, 0])
                .collect(),
            spacing: 1.0,
            ..Default::default()
        };
        let moved = |k: f64| (0..15).map(|i| if i % 3 == 0 { k } else { 0.0 }).collect();
        let shift = |x: f64| {
            let mut p = REST;
            p[9] = x;
            p
        };
        let ramp = timeline == topo_tests::Timeline::Ramp;
        let frames = vec![
            Frame {
                t: 0.0,
                displacement: if ramp { vec![] } else { moved(0.0) },
                values: None,
                alive: None,
                poses: vec![shift(0.0)],
            },
            Frame {
                t: 1.0,
                displacement: if ramp { vec![] } else { moved(0.2) },
                values: None,
                alive: (!ramp).then(|| Arc::new(vec![true, false])),
                poses: vec![shift(2.0)],
            },
        ];
        let mut o = topo_tests::Outcome::new("played");
        o.view = Some(View {
            model: Arc::new(model),
            surface: Arc::new(surface),
            from,
            displacement: moved(0.2),
            layers: vec![Layer {
                name: "Stress".into(),
                quantity: topo_core::Quantity::Stress,
                values: vec![0.0, 1.0, 2.0, 3.0, 4.0],
                signed: false,
            }],
            paths: vec![],
            bodies: Arc::new(vec![Body {
                name: "Grip".into(),
                tris: Arc::new(vec![[[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]]),
            }]),
            frames: Arc::new(frames),
            timeline,
            linear_layer: linear,
        });
        Arc::new(o)
    }

    fn test_job(o: &Arc<topo_tests::Outcome>, at: Option<f64>) -> Job {
        let mut options = options(Mode::VonMises);
        options.bend = 0.08;
        Job {
            serial: 1,
            revision: 1,
            source: Source::Test(o.clone(), 0),
            depth_scale: 1.0,
            options,
            at,
        }
    }

    #[test]
    fn test_playback_moves_breaks_and_poses_bodies() {
        let o = played(topo_tests::Timeline::Time);
        let mut cache = Cache::default();
        let mid = build_cached(&test_job(&o, Some(0.5)), &mut cache);
        // Before the break both pieces are drawn: 6 outer faces, then the body's one.
        assert_eq!(mid.part, 18);
        assert_eq!(mid.indices.len(), 21);
        // A run in time is drawn at true size, half way between the frames.
        assert_eq!(mid.bend_factor, 1.0);
        assert!((mid.vertices[0][7] - 0.1).abs() < 1e-6);
        let body = &mid.vertices[mid.vertices.len() - 2];
        assert_eq!(body[6], BODY);
        assert!((body[0] - 2.0).abs() < 1e-6, "grip half way: {}", body[0]);
        // At the end one element is gone: its faces close over the one left.
        let end = build_cached(&test_job(&o, Some(1.0)), &mut cache);
        assert_eq!(end.part, 12);
        assert_eq!(cache.alive.len(), 1);
        // The probe's values follow the drawn surface.
        assert_eq!(end.raw.len(), end.surface.points.len());
    }

    #[test]
    fn end_of_run_colours_are_labelled_and_not_probed() {
        let title = |s: &Scene| s.legend.title.as_ref().unwrap().0.clone();
        // A load ramp whose layer does not grow with the load (plastic stress, safety).
        let o = played_with(topo_tests::Timeline::Ramp, false);
        let mut cache = Cache::default();
        let half = build_cached(&test_job(&o, Some(0.5)), &mut cache);
        assert_eq!(title(&half), format!("Stress{END_OF_RUN}"));
        assert!(half.raw.is_empty(), "no probe on end values at half load");
        let end = build_cached(&test_job(&o, Some(1.0)), &mut cache);
        assert_eq!(title(&end), "Stress");
        assert!(!end.raw.is_empty());
        // A linear layer is this moment's own.
        let o = played(topo_tests::Timeline::Ramp);
        let half = build_cached(&test_job(&o, Some(0.5)), &mut cache);
        assert_eq!(title(&half), "Stress");
        assert!(!half.raw.is_empty());
        // A run in time without values per frame: only its end is its own.
        let o = played(topo_tests::Timeline::Time);
        let mid = build_cached(&test_job(&o, Some(0.5)), &mut cache);
        assert!(title(&mid).ends_with(END_OF_RUN) && mid.raw.is_empty());
        let end = build_cached(&test_job(&o, Some(1.0)), &mut cache);
        assert_eq!(title(&end), "Stress");
    }

    #[test]
    fn load_ramp_scales_the_answer() {
        let o = played(topo_tests::Timeline::Ramp);
        let mut cache = Cache::default();
        let half = build_cached(&test_job(&o, Some(0.5)), &mut cache);
        let end = build_cached(&test_job(&o, Some(1.0)), &mut cache);
        let k = end.bend_factor as f32;
        // Auto: the largest movement drawn at 8 % of the part (0.08 x 1 / 0.2).
        assert!((k - 0.4).abs() < 1e-6, "{k}");
        let i = half
            .vertices
            .iter()
            .position(|v| v[7] > 0.0)
            .expect("something moves");
        assert!((half.vertices[i][7] - 0.5 * end.vertices[i][7]).abs() < 1e-5);
        // Linear stress grows with the load; the probe reads the shown value.
        assert!((half.raw[i] - 0.5 * end.raw[i]).abs() < 1e-5);
        // The grip moves with the part's own exaggeration, so it stays on its end.
        let grip = |s: &Scene| s.vertices[s.vertices.len() - 3][0];
        assert!((grip(&end) - 2.0 * k).abs() < 1e-3);
        assert!((grip(&half) - 1.0 * k).abs() < 1e-3);
    }

    #[test]
    fn every_mode_builds_finite_scenes() {
        for mode in Mode::ALL {
            let mut j = result(mode);
            j.options.yield_strength = Some(250e6);
            j.options.bend = 0.05;
            let s = build(&j);
            assert!(!s.vertices.is_empty(), "{mode:?}");
            assert!(
                s.vertices.iter().flatten().all(|v| v.is_finite()),
                "{mode:?}"
            );
            assert_eq!(s.legend.present, mode != Mode::Solid, "{mode:?}");
            assert_eq!(s.segments.is_empty(), mode != Mode::LoadPaths);
            assert_eq!(s.revision, 7);
        }
    }

    #[test]
    fn probe_grid_matches_a_full_scan_on_a_result() {
        let s = build(&result(Mode::VonMises));
        let g = s.probe.as_ref().expect("a plotted result has a probe grid");
        let tris: Vec<[[f64; 3]; 3]> = (0..s.part / 3).map(|i| g.tri(i)).collect();
        let c = s.size.map(|v| v as f64 / 2.0);
        let mut met = 0;
        for k in 0..300 {
            let a = k as f64 * 0.917;
            let from = [
                c[0] + 0.4 * a.cos(),
                c[1] + 0.3 * (1.7 * a).sin(),
                c[2] + 0.4 * a.sin(),
            ];
            // Aim at a vertex of the part, as the walk's probe does.
            let v = s.vertices[(k * 7919) % s.surface.points.len()];
            let to = [v[0] as f64, v[1] as f64, v[2] as f64];
            let d = crate::pick::unit(crate::pick::sub(to, from));
            let want = crate::pick::hit_tri(&tris, from, d).map(|h| h.0);
            let got = g
                .hit(from, d)
                .map(|(t, _)| [from[0] + d[0] * t, from[1] + d[1] * t, from[2] + d[2] * t]);
            match (want, got) {
                (Some(p), Some(q)) => {
                    let e = crate::pick::sub(p, q);
                    assert!(crate::pick::dot(e, e).sqrt() < 1e-6, "ray {k}");
                    met += 1;
                }
                (None, None) => {}
                (w, g) => panic!("ray {k}: scan {w:?}, grid {g:?}"),
            }
        }
        assert!(met > 250, "{met}");
    }

    #[test]
    fn probe_finds_the_pinned_peak() {
        use eframe::egui::{Pos2, Rect};
        let mut j = result(Mode::VonMises);
        j.options.bend = 0.0;
        let s = build(&j);
        let g = s.probe.as_ref().unwrap();
        let tris: Vec<[[f64; 3]; 3]> = (0..s.part / 3).map(|i| g.tri(i)).collect();
        let rect = Rect::from_min_max(Pos2::new(334.0, 145.8), Pos2::new(780.5, 523.8));
        let cam = crate::view::Camera::default();
        let i = (0..s.raw.len())
            .max_by(|&a, &b| s.raw[a].total_cmp(&s.raw[b]))
            .unwrap();
        let v = s.vertices[i];
        let p = [v[0] as f64, v[1] as f64, v[2] as f64];
        let at = crate::pick::project(&cam, s.size, rect, p).unwrap();
        let (o, d) = crate::pick::ray(&cam, s.size, rect, at);
        let scan = crate::pick::hit_tri(&tris, o, d);
        let grid = g.hit(o, d);
        assert_eq!(
            scan.is_some(),
            grid.is_some(),
            "scan {scan:?} grid {grid:?} at {p:?}"
        );
    }

    #[test]
    fn safety_factor_is_off_without_a_yield_strength() {
        assert!(!build(&result(Mode::Safety)).legend.present);
    }

    #[test]
    fn latest_job_wins() {
        let b = Builder::spawn(|| {});
        let mut j = result(Mode::Solid);
        for r in 1..=20 {
            j.revision = r;
            b.submit(j.clone());
        }
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while b.latest.lock().unwrap().revision != 20 {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}
