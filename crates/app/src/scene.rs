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
    /// A virtual test's part, coloured by one of its layers.
    Test(Arc<topo_tests::View>, usize),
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
}

/// Position, normal, value in 0..1.
pub type Vertex = [f32; 7];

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
                let made = std::panic::catch_unwind(|| build(&job));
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

pub fn build(job: &Job) -> Scene {
    let version = job.serial;
    let o = &job.options;
    let (grid, density): (Grid, Vec<f32>) = match &job.source {
        Source::Final(v) => return build_final(job, v),
        Source::Test(v, layer) => return build_test(job, v, *layer),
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
        if o.bend > 0.0 {
            let top = (0..grid.nodes())
                .map(|n| u[3 * n].hypot(u[3 * n + 1]).hypot(u[3 * n + 2]))
                .fold(0.0f32, f32::max);
            let size = scene.size.iter().fold(0.0f32, |m, v| m.max(*v));
            if top > 0.0 {
                scene.bend_factor = (o.bend * size / top) as f64;
                moved = Some([0, 1, 2].map(|a| (0..grid.nodes()).map(|n| u[3 * n + a]).collect()));
            }
        }
    }
    let normals = mesh.normals();
    let l = &scene.legend;
    let span = (l.high - l.low).max(1e-300);
    scene.vertices = mesh
        .points
        .iter()
        .zip(&normals)
        .map(|(p, n)| {
            let v = match &values {
                Some(v) => ((sample(&grid, v, *p) as f64 - l.low) / span).clamp(0.0, 1.0) as f32,
                None => 1.0,
            };
            let mut q = *p;
            if let Some(m) = &moved {
                for a in 0..3 {
                    q[a] += sample(&grid, &m[a], *p) * scene.bend_factor as f32;
                }
            }
            q[2] *= job.depth_scale as f32;
            [q[0], q[1], q[2], n[0], n[1], n[2], v]
        })
        .collect();
    scene.indices = mesh.triangles.iter().flatten().copied().collect();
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
            scene.vertices.push([
                p[0] as f32,
                p[1] as f32,
                p[2] as f32,
                n[0] as f32,
                n[1] as f32,
                n[2] as f32,
                1.0,
            ]);
            surface.points.push(p.map(|v| v as f32));
        }
        let k = 3 * i as u32;
        surface.triangles.push([k, k + 1, k + 2]);
    }
    surface.cell = vec![0; surface.points.len()];
    scene.indices = surface.triangles.iter().flatten().copied().collect();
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
    if o.bend > 0.0 && top > 0.0 {
        let big = size.iter().fold(0.0f32, |m, v| m.max(*v));
        scene.bend_factor = (o.bend * big) as f64 / top;
    }
    let span = (scene.legend.high - scene.legend.low).max(1e-300);
    let normals = v.surface.normals();
    scene.vertices = v
        .surface
        .points
        .iter()
        .zip(&normals)
        .zip(&v.surface_from)
        .map(|((p, n), m)| {
            let m = *m as usize;
            let t = match &value {
                Some(f) => ((f(m) - scene.legend.low) / span).clamp(0.0, 1.0) as f32,
                None => 1.0,
            };
            let u = moved(m);
            let q: [f32; 3] = std::array::from_fn(|a| p[a] + (u[a] * scene.bend_factor) as f32);
            [q[0], q[1], q[2], n[0], n[1], n[2], t]
        })
        .collect();
    scene.indices = v.surface.triangles.iter().flatten().copied().collect();
    scene.surface = Arc::new(v.surface.clone());
    scene
}

fn build_test(job: &Job, v: &topo_tests::View, layer: usize) -> Scene {
    let o = &job.options;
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
    let l = &v.layers[layer.min(v.layers.len() - 1)];
    let values = &l.values;
    scene.legend = spread(
        if l.signed {
            Mode::Principal
        } else {
            Mode::VonMises
        },
        values.clone(),
    );
    scene.legend.title = Some((l.name.clone(), l.quantity));
    let top = (0..m.corners)
        .map(|n| {
            (0..3)
                .map(|a| v.displacement[3 * n + a].powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .fold(0.0, f64::max);
    if o.bend > 0.0 && top > 0.0 {
        let big = size.iter().fold(0.0f32, |s, v| s.max(*v));
        scene.bend_factor = (o.bend * big) as f64 / top;
    }
    let span = (scene.legend.high - scene.legend.low).max(1e-300);
    let normals = v.surface.normals();
    scene.vertices = v
        .surface
        .points
        .iter()
        .zip(&normals)
        .zip(&v.from)
        .map(|((p, n), c)| {
            let c = *c as usize;
            let t = ((values[c] - scene.legend.low) / span).clamp(0.0, 1.0) as f32;
            let q: [f32; 3] = std::array::from_fn(|a| {
                p[a] + (v.displacement[3 * c + a] * scene.bend_factor) as f32
            });
            [q[0], q[1], q[2], n[0], n[1], n[2], t]
        })
        .collect();
    scene.indices = v.surface.triangles.iter().flatten().copied().collect();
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
    scene.surface = v.surface.clone();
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
        }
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
