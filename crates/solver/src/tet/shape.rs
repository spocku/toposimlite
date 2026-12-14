//! The final shape: a smoothed result, its body-following mesh, loads and supports on it, and
//! an analysis on two meshes.
use super::fem::{Dmat, Elastic, Model, Sym};
use super::mesh::{fill, TetMesh};
use crate::recover::{principals, von_mises};
use crate::surface::Surface;
use rayon::prelude::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use topo_core::design::{
    Design, Faces, Load, LoadKind, Locus, Place, Region, Support, SupportKind,
};
use topo_core::mesh::Tri;
use topo_core::{Cell, Problem};

/// Smoothed density cut by the drawn geometry: positive inside the part, about one per cell.
pub struct ShapeField {
    design: Design,
    n: [usize; 3],
    /// Cell size along each axis, m.
    cell: [f64; 3],
    /// Smoothed density of cells, carried a little past the edge of the part.
    rho: Vec<f32>,
    pub iso: f64,
    /// Density plays no part: the drawn shape itself.
    plain: bool,
}

impl ShapeField {
    /// `density` is per cell of the problem's grid; none means the whole drawn part.
    pub fn new(design: &Design, problem: &Problem, density: Option<&[f32]>) -> Self {
        let g = problem.grid;
        let n = [g.nx, g.ny, g.nz];
        let cell = std::array::from_fn(|a| design.size[a] / n[a] as f64);
        let Some(density) = density else {
            return Self {
                design: design.clone(),
                n,
                cell,
                rho: vec![],
                iso: 0.5,
                plain: true,
            };
        };
        let at = |p: [isize; 3]| -> Option<usize> {
            (0..3)
                .all(|a| p[a] >= 0 && p[a] < n[a] as isize)
                .then(|| g.elem(p[0] as usize, p[1] as usize, p[2] as usize))
        };
        // One pass of a 1-2-1 average over the part's own cells.
        let mut rho: Vec<f32> = (0..g.elements())
            .into_par_iter()
            .map(|e| match problem.cells[e] {
                Cell::Void => f32::NAN,
                Cell::Keep => 1.0,
                Cell::Design => {
                    let p = g.elem_ijk(e).map(|v| v as isize);
                    let (mut s, mut w) = (0.0, 0.0);
                    for k in -1..=1isize {
                        for j in -1..=1isize {
                            for i in -1..=1isize {
                                if let Some(f) = at([p[0] + i, p[1] + j, p[2] + k]) {
                                    if problem.active(f) {
                                        let c = (1 << (3 - i.abs() - j.abs() - k.abs())) as f32;
                                        s += c * density[f];
                                        w += c;
                                    }
                                }
                            }
                        }
                    }
                    s / w
                }
            })
            .collect();
        // Carried outwards, so the drawn outline alone decides where the part ends.
        for _ in 0..2 {
            let old = rho.clone();
            rho.par_iter_mut().enumerate().for_each(|(e, v)| {
                if !v.is_nan() {
                    return;
                }
                let p = g.elem_ijk(e).map(|v| v as isize);
                let (mut s, mut w) = (0.0, 0.0);
                for k in -1..=1isize {
                    for j in -1..=1isize {
                        for i in -1..=1isize {
                            if let Some(f) = at([p[0] + i, p[1] + j, p[2] + k]) {
                                if !old[f].is_nan() {
                                    s += old[f];
                                    w += 1.0;
                                }
                            }
                        }
                    }
                }
                if w > 0.0 {
                    *v = s / w;
                }
            });
        }
        rho.iter_mut().for_each(|v| {
            if v.is_nan() {
                *v = 0.0;
            }
        });
        let mut f = Self {
            design: design.clone(),
            n,
            cell,
            rho,
            iso: 0.5,
            plain: false,
        };
        // Threshold that keeps the amount of material.
        let want: f64 = (0..g.elements())
            .filter(|&e| problem.active(e))
            .map(|e| density[e] as f64)
            .sum();
        let mut samples: Vec<f32> = (0..g.elements())
            .into_par_iter()
            .filter(|&e| problem.active(e))
            .flat_map_iter(|e| {
                let p = g.elem_ijk(e);
                let f = &f;
                (0..8).map(move |c| {
                    f.smooth(std::array::from_fn(|a| {
                        (p[a] as f64 + if c >> a & 1 == 1 { 0.75 } else { 0.25 }) * f.cell[a]
                    })) as f32
                })
            })
            .collect();
        samples.par_sort_unstable_by(|a, b| b.total_cmp(a));
        if !samples.is_empty() {
            let k = ((want * 8.0) as usize).min(samples.len() - 1);
            f.iso = (samples[k] as f64).clamp(0.2, 0.8);
        }
        f
    }

    fn smooth(&self, x: [f64; 3]) -> f64 {
        let mut lo = [0; 3];
        let mut t = [0.0; 3];
        for a in 0..3 {
            let q = (x[a] / self.cell[a] - 0.5).clamp(0.0, (self.n[a] - 1) as f64);
            lo[a] = (q as usize).min(self.n[a].saturating_sub(2));
            t[a] = q - lo[a] as f64;
        }
        let mut s = 0.0;
        for c in 0..8usize {
            let mut w = 1.0;
            let mut i = [0; 3];
            for a in 0..3 {
                let up = c >> a & 1;
                w *= if up == 1 { t[a] } else { 1.0 - t[a] };
                i[a] = (lo[a] + up).min(self.n[a] - 1);
            }
            if w > 0.0 {
                s += w * self.rho[i[0] + self.n[0] * (i[1] + self.n[1] * i[2])] as f64;
            }
        }
        s
    }

    pub fn value(&self, x: [f64; 3]) -> f64 {
        let h = self.cell[0].min(self.cell[1]);
        let d = self.design.depth_at(x);
        if self.plain {
            return d;
        }
        if d < -h {
            return d;
        }
        d.min(2.0 * h * (self.smooth(x) - self.iso))
    }

    pub fn mesh(&self, spacing: f64) -> TetMesh {
        fill([0.0; 3], self.design.size, spacing, &|x| self.value(x))
    }
}

/// Why a final shape cannot be analysed.
#[derive(Clone, Debug, PartialEq)]
pub enum ShapeError {
    Empty,
    /// Support or load that does not touch the final shape.
    Misses(String),
    Loose,
    TooLarge {
        tets: usize,
    },
    NotConverged {
        rel_residual: f64,
    },
    Cancelled,
}

impl std::fmt::Display for ShapeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => f.write_str("The final shape is empty."),
            Self::Misses(n) => write!(f, "\"{n}\" no longer touches the final shape."),
            Self::Loose => f.write_str("The final shape can still move or spin freely."),
            Self::TooLarge { tets } => write!(
                f,
                "The final-shape mesh would need {tets} elements, which is more than this PC's memory allows. Use fewer cells."
            ),
            Self::NotConverged { rel_residual } => write!(
                f,
                "The final-shape solve did not converge (error {rel_residual:.1e})."
            ),
            Self::Cancelled => f.write_str("Cancelled."),
        }
    }
}
impl std::error::Error for ShapeError {}

/// One load case on a body-following mesh.
pub struct CaseLoad {
    pub name: String,
    pub force: Vec<f64>,
}

/// The mesh of the final shape, with the design's supports and loads on it.
pub struct Part {
    pub mesh: TetMesh,
    pub model: Model,
    pub fixed: Vec<bool>,
    /// Points held by each support, by support number.
    pub supports: Vec<Vec<usize>>,
    pub cases: Vec<CaseLoad>,
    /// Points on loaded faces.
    pub loaded: Vec<bool>,
    /// Pieces nothing held, which were left out.
    pub dropped: usize,
    pub cell: f64,
}

/// Rank of the rigid motions stopped by held directions.
pub fn held_rank(points: &[[f64; 3]], used: impl Iterator<Item = usize>, fixed: &[bool]) -> usize {
    let nodes: Vec<usize> = used.collect();
    let n = nodes.len().max(1) as f64;
    let mid: [f64; 3] =
        std::array::from_fn(|a| nodes.iter().map(|i| points[*i][a]).sum::<f64>() / n);
    let big = nodes
        .iter()
        .flat_map(|i| (0..3).map(move |a| (points[*i][a] - mid[a]).abs()))
        .fold(1e-300, f64::max);
    let mut m = vec![vec![0.0; 6]; 6];
    for i in nodes {
        let x: [f64; 3] = std::array::from_fn(|a| (points[i][a] - mid[a]) / big);
        for d in (0..3).filter(|d| fixed[3 * i + d]) {
            let mut row = [0.0; 6];
            row[d] = 1.0;
            for a in 0..3 {
                let (b, c) = ((a + 1) % 3, (a + 2) % 3);
                if d == b {
                    row[3 + a] = -x[c];
                } else if d == c {
                    row[3 + a] = x[b];
                }
            }
            for p in 0..6 {
                for q in 0..6 {
                    m[p][q] += row[p] * row[q];
                }
            }
        }
    }
    let scale = (0..6).map(|i| m[i][i]).fold(0.0, f64::max);
    let mut rank = 0;
    let mut used = [false; 6];
    while let Some(p) = (0..6)
        .filter(|&i| !used[i])
        .max_by(|&a, &b| m[a][a].total_cmp(&m[b][b]))
    {
        if scale == 0.0 || m[p][p] <= 1e-9 * scale {
            break;
        }
        used[p] = true;
        rank += 1;
        let pivot = m[p].clone();
        for (r, row) in m.iter_mut().enumerate() {
            if !used[r] {
                let f = row[p] / pivot[p];
                row.iter_mut().zip(&pivot).for_each(|(v, q)| *v -= f * q);
            }
        }
    }
    rank
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The region in the true size of a plate, which its 2D form ignores in depth.
pub fn full_depth(design: &Design, r: &Region) -> Region {
    let mut r = *r;
    if design.two_d {
        r.min[2] = 0.0;
        r.max[2] = design.size[2];
    }
    r
}

impl Part {
    /// Puts the design's supports and loads on a mesh. Pieces nothing holds are left out.
    pub fn new(
        design: &Design,
        mesh: TetMesh,
        field: &(dyn Fn([f64; 3]) -> f64 + Sync),
        cell: f64,
    ) -> Result<Self, ShapeError> {
        let mut mesh = mesh;
        if mesh.tets.is_empty() {
            return Err(ShapeError::Empty);
        }
        let hold = |model: &Model| -> Result<(Vec<bool>, Vec<Vec<usize>>), ShapeError> {
            let mut fixed = vec![false; model.dofs()];
            let mut of = vec![];
            for s in &design.supports {
                let nodes = support_points(design, model, cell, s);
                if nodes.is_empty() {
                    return Err(ShapeError::Misses(s.name.clone()));
                }
                // What each group of points holds: a roller holds the axis nearest each
                // picked place's normal, as on the grid.
                let one = |axis: usize| -> [bool; 3] { std::array::from_fn(|a| a == axis) };
                let groups: Vec<(Vec<usize>, [bool; 3])> = match s.kind {
                    SupportKind::Fixed | SupportKind::Pin => vec![(nodes.clone(), s.fix)],
                    SupportKind::Roller if s.picks.is_empty() => {
                        vec![(nodes.clone(), one(design.face_axis(s)))]
                    }
                    SupportKind::Roller => s
                        .picks
                        .iter()
                        .map(|q| {
                            let at = place_points(design, model, cell, q);
                            (at, one(design.place_axis(q)))
                        })
                        .collect(),
                };
                for (at, fix) in groups {
                    for n in at {
                        for a in 0..3 {
                            // A plate keeps its freedom to thin out.
                            fixed[3 * n + a] |= fix[a] && !(design.two_d && a == 2);
                        }
                    }
                }
                of.push(nodes);
            }
            if design.two_d {
                // Held against drifting in depth at the plate's middle.
                let z = design.size[2] / 2.0;
                for (n, p) in model.points.iter().enumerate() {
                    if (p[2] - z).abs() < 0.26 * model.spacing {
                        fixed[3 * n + 2] = true;
                    }
                }
            }
            Ok((fixed, of))
        };
        let mut model = Model::new(&mesh);
        model.bend(field);
        let (mut fixed, mut supports) = hold(&model)?;
        let (of, count) = mesh.pieces();
        let mut dropped = 0;
        if count > 1 {
            let keep: Vec<bool> = (0..count)
                .map(|k| {
                    let nodes = (0..model.tets.len())
                        .filter(|&t| of[t] as usize == k)
                        .flat_map(|t| model.tets[t].map(|n| n as usize));
                    held_rank(&model.points, nodes, &fixed) == 6
                })
                .collect();
            dropped = keep.iter().filter(|k| !**k).count();
            if dropped == count {
                return Err(ShapeError::Loose);
            }
            if dropped > 0 {
                mesh.retain(|t| keep[of[t] as usize]);
                model = Model::new(&mesh);
                model.bend(field);
                (fixed, supports) = hold(&model)?;
            }
        } else if held_rank(&model.points, 0..model.points.len(), &fixed) < 6 {
            return Err(ShapeError::Loose);
        }
        let mut loaded = vec![false; model.points.len()];
        let mut cases: Vec<CaseLoad> = design
            .cases
            .iter()
            .map(|c| CaseLoad {
                name: c.name.clone(),
                force: vec![0.0; model.dofs()],
            })
            .collect();
        for l in &design.loads {
            let f = part_load(design, &model, cell, l)?;
            if !f.1.is_empty() {
                for i in &f.1 {
                    for n in model.faces[*i].nodes {
                        loaded[n as usize] = true;
                    }
                }
            }
            super::sparse::add(&mut cases[l.case].force, 1.0, &f.0);
        }
        let used: Vec<bool> = (0..cases.len())
            .map(|c| design.loads.iter().any(|l| l.case == c))
            .collect();
        let mut it = used.iter();
        cases.retain(|_| *it.next().unwrap());
        Ok(Self {
            mesh,
            model,
            fixed,
            supports,
            cases,
            loaded,
            dropped,
            cell,
        })
    }
}

/// How near a mesh point must be to a picked face, edge or flat patch.
fn reach(m: &Model, cell: f64) -> f64 {
    0.6 * m.spacing.max(cell)
}

/// The triangles of a picked face of a part, with their unit normals.
fn face_patch(design: &Design, f: &Faces) -> Vec<(Tri, [f64; 3])> {
    let Some(solid) = design.solids.get(f.solid) else {
        return vec![];
    };
    let tris = solid.part.triangles();
    topo_core::mesh::patch(tris, f.seed, f.angle, f.spread)
        .into_iter()
        .map(|i| {
            let t = tris[i];
            let n = cross(
                std::array::from_fn(|k| t[1][k] - t[0][k]),
                std::array::from_fn(|k| t[2][k] - t[0][k]),
            );
            let l = n.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
            (t, n.map(|v| v / l))
        })
        .collect()
}

/// The nearest of `patch` to `x`: its distance and normal.
fn nearest_on(patch: &[(Tri, [f64; 3])], x: [f64; 3]) -> (f64, [f64; 3]) {
    patch
        .iter()
        .map(|(t, n)| (topo_core::mesh::distance(x, t), *n))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap_or((f64::INFINITY, [0.0; 3]))
}

fn inside(r: &Region, x: [f64; 3], pad: f64) -> bool {
    (0..3).all(|k| x[k] >= r.min[k].min(r.max[k]) - pad && x[k] <= r.min[k].max(r.max[k]) + pad)
}

/// Mesh points of one picked place.
fn place_points(design: &Design, m: &Model, cell: f64, place: &Place) -> Vec<usize> {
    let reach = reach(m, cell);
    let flat = design.two_d;
    match place {
        Place::Region(r) => {
            let r = full_depth(design, r);
            m.points_in(r.min, r.max, cell)
        }
        Place::Faces(f) => {
            let patch = face_patch(design, f);
            let Some(b) = design.faces_box(f) else {
                return vec![];
            };
            (0..m.points.len())
                .filter(|&n| inside(&b, m.points[n], reach))
                .filter(|&n| nearest_on(&patch, m.points[n]).0 <= reach)
                .collect()
        }
        Place::Edge { .. } | Place::Plane { .. } => {
            let Some(l) = Locus::of(place) else {
                return vec![];
            };
            let b = full_depth(design, &l.bounds(reach));
            (0..m.points.len())
                .filter(|&n| inside(&b, m.points[n], 0.0))
                .filter(|&n| l.distance(m.points[n], flat) <= reach)
                .collect()
        }
    }
}

/// Mesh points a support holds: every picked place together, or else its box.
fn support_points(design: &Design, m: &Model, cell: f64, s: &Support) -> Vec<usize> {
    if s.picks.is_empty() {
        let r = full_depth(design, &s.region);
        return m.points_in(r.min, r.max, cell);
    }
    let mut out: Vec<usize> = s
        .picks
        .iter()
        .flat_map(|p| place_points(design, m, cell, p))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Surface faces of one picked place.
fn place_faces(design: &Design, m: &Model, cell: f64, place: &Place) -> Vec<usize> {
    let reach = reach(m, cell);
    let flat = design.two_d;
    match place {
        Place::Region(r) => {
            let r = full_depth(design, r);
            m.faces_in(r.min, r.max, cell)
        }
        Place::Faces(f) => {
            let patch = face_patch(design, f);
            let Some(b) = design.faces_box(f) else {
                return vec![];
            };
            (0..m.faces.len())
                .filter(|&i| inside(&b, m.faces[i].centre, reach))
                .filter(|&i| {
                    let (d, n) = nearest_on(&patch, m.faces[i].centre);
                    let along = (0..3).map(|k| n[k] * m.faces[i].normal[k]).sum::<f64>();
                    d <= reach && along > 0.5
                })
                .collect()
        }
        Place::Edge { .. } | Place::Plane { .. } => {
            let Some(l) = Locus::of(place) else {
                return vec![];
            };
            let b = full_depth(design, &l.bounds(reach));
            (0..m.faces.len())
                .filter(|&i| inside(&b, m.faces[i].centre, 0.0))
                .filter(|&i| l.distance(m.faces[i].centre, flat) <= reach)
                .filter(|&i| match place {
                    Place::Plane { normal, .. } => {
                        let n = m.faces[i].normal;
                        let len = normal.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-300);
                        (0..3).map(|k| n[k] * normal[k]).sum::<f64>().abs() / len > 0.8
                    }
                    _ => true,
                })
                .collect()
        }
    }
}

/// Surface faces a load acts on: every picked place together, or else its box.
fn load_faces(design: &Design, m: &Model, cell: f64, l: &Load) -> Vec<usize> {
    if l.picks.is_empty() {
        let r = full_depth(design, &l.region);
        return m.faces_in(r.min, r.max, cell);
    }
    let mut out: Vec<usize> = l
        .picks
        .iter()
        .flat_map(|p| place_faces(design, m, cell, p))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Nodal forces of one load, and the faces it acts on.
fn part_load(
    design: &Design,
    m: &Model,
    cell: f64,
    l: &topo_core::design::Load,
) -> Result<(Vec<f64>, Vec<usize>), ShapeError> {
    let mut f = vec![0.0; m.dofs()];
    let rho = design.material.density.value;
    match l.kind {
        LoadKind::Gravity(mut g) => {
            if design.two_d {
                g[2] = 0.0;
            }
            return Ok((m.body_force(rho, |_| g), vec![]));
        }
        LoadKind::Spin { axis, point, rpm } => {
            let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
            let s = topo_core::Spin {
                axis: axis.map(|v| v / length),
                point,
                omega: rpm * std::f64::consts::TAU / 60.0,
            };
            return Ok((m.body_force(rho, |x| s.at(x)), vec![]));
        }
        _ => {}
    }
    let faces = load_faces(design, m, cell, l);
    let area: f64 = faces.iter().map(|i| m.faces[*i].area).sum();
    if faces.is_empty() || area <= 0.0 {
        return Err(ShapeError::Misses(l.name.clone()));
    }
    match l.kind {
        LoadKind::Force(_) | LoadKind::Mass { .. } => {
            let v = match l.kind {
                LoadKind::Mass { kg } => {
                    // Weighs its mass times the gravity of its case.
                    let mut g = [0.0; 3];
                    for o in design.loads.iter().filter(|o| o.case == l.case) {
                        if let LoadKind::Gravity(x) = o.kind {
                            (0..3).for_each(|a| g[a] += x[a]);
                        }
                    }
                    g.map(|x| kg * x)
                }
                LoadKind::Force(v) => v,
                _ => unreachable!(),
            };
            let flat = design.two_d;
            m.traction(&mut f, &faces, |_| {
                std::array::from_fn(|a| if flat && a == 2 { 0.0 } else { v[a] / area })
            });
        }
        LoadKind::Pressure(p) => m.traction(&mut f, &faces, |x| x.normal.map(|n| -p * n)),
        LoadKind::Torque(t) => {
            // Same rule as on cubes: a turning traction k x r with the wanted moment.
            let mut c = [0.0; 3];
            for i in &faces {
                for a in 0..3 {
                    c[a] += m.faces[*i].area * m.faces[*i].centre[a] / area;
                }
            }
            let mut inertia = vec![vec![0.0; 4]; 3];
            let mut share: std::collections::BTreeMap<u32, f64> = Default::default();
            for i in &faces {
                for n in &m.faces[*i].nodes[3..] {
                    *share.entry(*n).or_default() += m.faces[*i].area / 3.0;
                }
            }
            for (n, w) in &share {
                let x: [f64; 3] = std::array::from_fn(|a| m.points[*n as usize][a] - c[a]);
                let rr: f64 = x.iter().map(|v| v * v).sum();
                for a in 0..3 {
                    for b in 0..3 {
                        inertia[a][b] += w * (if a == b { rr } else { 0.0 } - x[a] * x[b]);
                    }
                }
            }
            let top = (0..3).map(|a| inertia[a][a]).fold(0.0, f64::max);
            for a in 0..3 {
                inertia[a][3] = t[a];
                inertia[a][a] += 1e-12 * top;
            }
            let k = crate::mma::gauss(inertia);
            let k = [k[0], k[1], k[2]];
            for (n, w) in &share {
                let x: [f64; 3] = std::array::from_fn(|a| m.points[*n as usize][a] - c[a]);
                let v = cross(k, x);
                for a in 0..3 {
                    f[3 * *n as usize + a] += w * v[a];
                }
            }
            // The centre of the edge middles is not quite the faces'; take out the net push.
            let net: [f64; 3] =
                std::array::from_fn(|a| f.iter().skip(a).step_by(3).sum::<f64>() / area);
            for (n, w) in &share {
                for a in 0..3 {
                    f[3 * *n as usize + a] -= w * net[a];
                }
            }
        }
        _ => unreachable!("body loads returned above"),
    }
    Ok((f, faces))
}

/// Results of one load case on one mesh.
#[derive(Clone)]
pub struct CaseResult {
    pub name: String,
    pub displacement: Vec<f64>,
    /// At corners.
    pub stress: Vec<Sym>,
    pub von_mises: Vec<f64>,
    /// Force times movement, J.
    pub compliance: f64,
    pub peak: f64,
    pub peak_at: [f64; 3],
    pub rel_residual: f64,
    pub iterations: usize,
}

pub fn analyse_case(
    model: &Model,
    el: &Elastic,
    name: &str,
    force: &[f64],
    tolerance: f64,
    cancel: &AtomicBool,
) -> Result<CaseResult, ShapeError> {
    let mut u = vec![0.0; model.dofs()];
    let r = el.solve(model, force, &mut u, tolerance, cancel);
    if r.cancelled {
        return Err(ShapeError::Cancelled);
    }
    if !r.converged {
        return Err(ShapeError::NotConverged {
            rel_residual: r.rel_residual,
        });
    }
    Ok(case_result(
        model,
        &el.d,
        name,
        force,
        u,
        r.rel_residual,
        r.iterations,
    ))
}

pub fn case_result(
    model: &Model,
    d: &Dmat,
    name: &str,
    force: &[f64],
    u: Vec<f64>,
    rel_residual: f64,
    iterations: usize,
) -> CaseResult {
    let stress = model.corner_average(|t| model.elastic_stress(d, &u, t));
    let vm: Vec<f64> = stress.par_iter().map(von_mises).collect();
    let (at, peak) = vm
        .iter()
        .enumerate()
        .fold((0, 0.0), |m, (i, v)| if *v > m.1 { (i, *v) } else { m });
    CaseResult {
        name: name.into(),
        compliance: super::sparse::dot(force, &u),
        peak_at: model.points[at],
        displacement: u,
        stress,
        von_mises: vm,
        peak,
        rel_residual,
        iterations,
    }
}

/// A sharp inward edge, where stress has no highest value.
#[derive(Clone, Debug)]
pub struct Corner {
    pub at: [f64; 3],
    /// Largest stress near it on the fine mesh and on the coarse one, Pa.
    pub fine: f64,
    pub coarse: f64,
    pub length: f64,
}

impl Corner {
    /// The stress still grows noticeably when the mesh gets finer.
    pub fn growing(&self) -> bool {
        self.fine > 1.08 * self.coarse
    }
}

/// Groups of edges whose faces meet in a notch sharper than 45 degrees.
pub fn corners(model: &Model) -> Vec<Vec<u32>> {
    let mut edges: Vec<(u64, u32)> = vec![];
    for (i, f) in model.faces.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (f.nodes[k], f.nodes[(k + 1) % 3]);
            edges.push((((a.min(b) as u64) << 32) | a.max(b) as u64, i as u32));
        }
    }
    edges.sort_unstable();
    let mut sharp: Vec<[u32; 2]> = vec![];
    for p in edges.chunk_by(|a, b| a.0 == b.0) {
        let [x, y] = p else { continue };
        let (f, g) = (&model.faces[x.1 as usize], &model.faces[y.1 as usize]);
        let cos: f64 = (0..3).map(|a| f.normal[a] * g.normal[a]).sum();
        if cos > 0.5f64.sqrt() + 1e-9 {
            continue;
        }
        // Inward when one face's outside looks at the other face.
        let towards: f64 = (0..3)
            .map(|a| f.normal[a] * (g.centre[a] - f.centre[a]))
            .sum();
        if towards > 0.0 {
            sharp.push([(x.0 >> 32) as u32, x.0 as u32]);
        }
    }
    // Join edges that share a point.
    let mut parent: std::collections::BTreeMap<u32, u32> = Default::default();
    fn root(p: &mut std::collections::BTreeMap<u32, u32>, i: u32) -> u32 {
        let up = *p.entry(i).or_insert(i);
        if up == i {
            return i;
        }
        let r = root(p, up);
        p.insert(i, r);
        r
    }
    for [a, b] in &sharp {
        let (x, y) = (root(&mut parent, *a), root(&mut parent, *b));
        parent.insert(x, y);
    }
    let keys: Vec<u32> = parent.keys().copied().collect();
    let mut groups: std::collections::BTreeMap<u32, Vec<u32>> = Default::default();
    for k in keys {
        let r = root(&mut parent, k);
        groups.entry(r).or_default().push(k);
    }
    // A single short edge is a wrinkle of the mesh rather than a corner of the part.
    groups.into_values().filter(|g| g.len() >= 3).collect()
}

pub struct Verified {
    pub part: Arc<Part>,
    pub cases: Vec<CaseResult>,
    pub coarse: Vec<CaseResult>,
    pub coarse_elements: usize,
    pub corners: Vec<Corner>,
    pub surface: Surface,
    /// Mesh corner of every surface point.
    pub surface_from: Vec<u32>,
    pub volume: f64,
    pub smallest_angle: f64,
    pub warnings: Vec<String>,
    pub seconds: f64,
    /// Highest stress away from supports, loads and sharp corners, per case, on the fine and
    /// the coarse mesh.
    pub clear: Vec<(f64, f64)>,
    pub clear_distance: f64,
}

/// Places near which stress depends on the mesh, for quick look-up.
struct Near {
    bins: std::collections::HashMap<[i64; 3], Vec<[f64; 3]>>,
    reach: f64,
}

impl Near {
    fn new(points: impl Iterator<Item = [f64; 3]>, reach: f64) -> Self {
        let mut bins: std::collections::HashMap<[i64; 3], Vec<[f64; 3]>> = Default::default();
        for p in points {
            bins.entry(p.map(|v| (v / reach).floor() as i64))
                .or_default()
                .push(p);
        }
        Self { bins, reach }
    }
    fn has(&self, x: [f64; 3]) -> bool {
        let b = x.map(|v| (v / self.reach).floor() as i64);
        (0..27).any(|k| {
            let q = [b[0] + k % 3 - 1, b[1] + k / 3 % 3 - 1, b[2] + k / 9 - 1];
            self.bins.get(&q).is_some_and(|l| {
                l.iter().any(|p| {
                    (0..3).map(|a| (p[a] - x[a]).powi(2)).sum::<f64>() < self.reach * self.reach
                })
            })
        })
    }
}

impl Verified {
    /// Difference between the two meshes, as a share of the fine one: (stiffness, peak stress).
    pub fn error(&self, case: usize) -> (f64, f64) {
        let (f, c) = (&self.cases[case], &self.coarse[case]);
        let share = |a: f64, b: f64| ((a - b) / a.abs().max(1e-300)).abs();
        (share(f.compliance, c.compliance), share(f.peak, c.peak))
    }

    /// Where the highest stress sits: at a support, a load or a sharp corner.
    pub fn peak_place(&self, case: usize) -> Option<&'static str> {
        let p = &self.part;
        let at = self.cases[case].peak_at;
        let near =
            |x: [f64; 3], r: f64| (0..3).map(|a| (x[a] - at[a]).powi(2)).sum::<f64>().sqrt() < r;
        let r = 1.6 * p.model.spacing;
        if p.supports
            .iter()
            .flatten()
            .any(|n| near(p.model.points[*n], r))
        {
            return Some("at a support");
        }
        if (0..p.model.points.len()).any(|n| p.loaded[n] && near(p.model.points[n], r)) {
            return Some("at a load");
        }
        if self.corners.iter().any(|c| near(c.at, 2.0 * r)) {
            return Some("at a sharp inward corner");
        }
        None
    }
}

/// Elements the final-shape mesh aims for.
pub const BUDGET: usize = 220_000;

fn spacing_for(field: &ShapeField, cell: f64, budget: usize) -> (f64, f64) {
    // Measured on a coarse trial; twelve elements per lattice cell.
    let volume = field.mesh(2.0 * cell).volume();
    let s = (12.5 * volume / budget as f64).cbrt();
    (s.max(0.5 * cell), volume)
}

/// Notes on how the supports and loads are put on the mesh, the same as the grid's.
fn held_notes(design: &Design) -> Vec<String> {
    let mut out = vec![];
    if design
        .supports
        .iter()
        .any(|s| s.kind == SupportKind::Roller)
    {
        out.push("Roller supports hold the nearest axis to the face normal on the grid.".into());
    }
    for l in &design.loads {
        if let LoadKind::Mass { .. } = l.kind {
            let mut g = [0.0; 3];
            for o in design.loads.iter().filter(|o| o.case == l.case) {
                if let LoadKind::Gravity(x) = o.kind {
                    for a in 0..3 {
                        g[a] += if design.two_d && a == 2 { 0.0 } else { x[a] };
                    }
                }
            }
            if g == [0.0; 3] {
                out.push(format!("Point mass {} has no gravity in its case.", l.name));
            }
        }
    }
    out
}

/// Builds the final shape of a result and analyses it on two meshes.
pub fn verify(
    design: &Design,
    problem: &Problem,
    density: Option<&[f32]>,
    budget: usize,
    cancel: &AtomicBool,
    progress: &(dyn Fn(&str, f32) + Sync),
) -> Result<Verified, ShapeError> {
    let start = std::time::Instant::now();
    let stop = || cancel.load(Ordering::Relaxed);
    progress("Smoothing the shape", 0.02);
    let cell = problem.grid.h;
    let field = ShapeField::new(design, problem, density);
    let (fine, _) = spacing_for(&field, cell, budget);
    let mut warnings = held_notes(design);
    let (e, nu) = (problem.e0, problem.nu);
    let run = |s: f64, from: f32, name: &str| -> Result<(Part, Vec<CaseResult>), ShapeError> {
        if stop() {
            return Err(ShapeError::Cancelled);
        }
        progress(&format!("Meshing ({name})"), from);
        let part = Part::new(design, field.mesh(s), &|x| field.value(x), cell)?;
        if stop() {
            return Err(ShapeError::Cancelled);
        }
        progress(&format!("Preparing the solve ({name})"), from + 0.1);
        let el = Elastic::new(&part.model, e, nu, part.fixed.clone());
        let mut cases = vec![];
        for (i, c) in part.cases.iter().enumerate() {
            progress(
                &format!("Solving {} ({name})", c.name),
                from + 0.2 + 0.2 * i as f32 / part.cases.len() as f32,
            );
            cases.push(analyse_case(
                &part.model,
                &el,
                &c.name,
                &c.force,
                1e-7,
                cancel,
            )?);
        }
        Ok((part, cases))
    };
    let (rough, coarse) = run(1.5 * fine, 0.1, "coarse mesh")?;
    let (part, cases) = run(fine, 0.5, "fine mesh")?;
    progress("Checking corners", 0.95);
    if part.dropped > 0 {
        warnings.push(format!(
            "{} loose piece(s) were left out of the final shape.",
            part.dropped
        ));
    }
    let found = corners(&part.model);
    let mut list: Vec<Corner> = found
        .iter()
        .map(|g| {
            let mut best = (0.0, g[0]);
            for &n in g {
                for c in &cases {
                    let v = c.von_mises[n as usize];
                    if v > best.0 {
                        best = (v, n);
                    }
                }
            }
            let at = part.model.points[best.1 as usize];
            let reach = 1.2 * rough.model.spacing;
            let near = (0..rough.model.corners)
                .filter(|&n| {
                    let p = rough.model.points[n];
                    (0..3).map(|a| (p[a] - at[a]).powi(2)).sum::<f64>() < reach * reach
                })
                .flat_map(|n| coarse.iter().map(move |c| c.von_mises[n]))
                .fold(0.0, f64::max);
            Corner {
                at,
                fine: best.0,
                coarse: near,
                length: g.len() as f64 * part.model.spacing,
            }
        })
        .collect();
    list.sort_by(|a, b| b.fine.total_cmp(&a.fine));
    let reach = 2.0 * rough.model.spacing;
    let near = Near::new(
        part.supports
            .iter()
            .flatten()
            .copied()
            .chain((0..part.loaded.len()).filter(|n| part.loaded[*n]))
            .chain(found.iter().flatten().map(|n| *n as usize))
            .map(|n| part.model.points[n]),
        reach,
    );
    let highest = |m: &Model, c: &CaseResult| {
        (0..m.corners)
            .into_par_iter()
            .filter(|n| !near.has(m.points[*n]))
            .map(|n| c.von_mises[n])
            .reduce(|| 0.0, f64::max)
    };
    let clear = cases
        .iter()
        .zip(&coarse)
        .map(|(f, c)| (highest(&part.model, f), highest(&rough.model, c)))
        .collect();
    let (surface, surface_from) = part.mesh.surface();
    let smallest_angle = part.mesh.angles().0;
    Ok(Verified {
        volume: part.model.volume(),
        coarse_elements: rough.model.tets.len(),
        part: Arc::new(part),
        cases,
        coarse,
        corners: list,
        surface,
        surface_from,
        smallest_angle,
        warnings,
        clear,
        clear_distance: reach,
        seconds: start.elapsed().as_secs_f64(),
    })
}

/// Largest and smallest principal stress.
pub fn extremes(s: &Sym) -> (f64, f64) {
    let p = principals(s);
    (p[0], p[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use topo_core::design::{Geometry, Load, Role, Shape, Support};

    fn quiet() -> (AtomicBool, impl Fn(&str, f32) + Sync) {
        (AtomicBool::new(false), |_: &str, _: f32| {})
    }

    #[test]
    fn every_example_verifies_as_drawn() {
        for d in Design::examples() {
            let mut d = d;
            d.cells = if d.two_d { 60 } else { 32 };
            let p = d.build(1_000_000).unwrap().problem;
            let (c, q) = quiet();
            let v =
                verify(&d, &p, None, 40_000, &c, &q).unwrap_or_else(|e| panic!("{} {e}", d.name));
            assert_eq!(v.surface.check().problem(), None, "{}", d.name);
            let (stiff, _) = v.error(0);
            assert!(stiff < 0.15, "{} {stiff}", d.name);
            assert!(v.smallest_angle > 5.0);
        }
    }

    #[test]
    fn plate_with_a_hole_shows_the_textbook_peak() {
        // Finite-width plate in tension: net-section factor for d/W = 0.2 is 2.51 (Peterson).
        let (w, r) = (0.1, 0.01);
        let mut d = Design::examples().remove(0);
        d.size = [0.2, w, 0.01];
        d.cells = 80;
        d.shapes.push(Shape {
            geometry: Geometry::Circle {
                center: [0.1, w / 2.0],
                radius: r,
            },
            role: Role::Hole,
            z: None,
        });
        d.supports = vec![Support {
            name: "End".into(),
            region: Region {
                min: [0.0; 3],
                max: [0.0, w, 0.01],
            },
            fix: [true; 3],
            kind: topo_core::design::SupportKind::Fixed,
            faces: None,
            picks: vec![],
        }];
        d.loads = vec![Load {
            name: "Pull".into(),
            region: Region {
                min: [0.2, 0.0, 0.0],
                max: [0.2, w, 0.01],
            },
            kind: LoadKind::Force([10_000.0, 0.0, 0.0]),
            case: 0,
            faces: None,
            picks: vec![],
        }];
        let p = d.build(1_000_000).unwrap().problem;
        let (c, q) = quiet();
        let v = verify(&d, &p, None, 150_000, &c, &q).unwrap();
        // Highest pull at the hole's edge, away from the clamped end.
        let part = &v.part;
        let top = part
            .model
            .points
            .iter()
            .zip(&v.cases[0].stress)
            .filter(|(p, _)| (p[0] - 0.1).abs() < 0.02)
            .map(|(_, s)| s[0])
            .fold(0.0, f64::max);
        let nominal = 10_000.0 / ((w - 2.0 * r) * 0.01);
        let factor = top / nominal;
        assert!((factor / 2.51 - 1.0).abs() < 0.06, "{factor}");
        assert!(v.corners.is_empty(), "a round hole is not a sharp corner");
    }

    #[test]
    fn inward_corner_is_flagged_and_grows() {
        let mut d = Design::examples().remove(1);
        d.cells = 40;
        let p = d.build(1_000_000).unwrap().problem;
        let (c, q) = quiet();
        let v = verify(&d, &p, None, 60_000, &c, &q).unwrap();
        assert!(!v.corners.is_empty());
        let k = &v.corners[0];
        assert!((k.at[0] - 0.04).abs() < 2e-3 && (k.at[1] - 0.04).abs() < 2e-3);
        assert!(k.growing(), "{k:?}");
    }

    #[test]
    fn a_fixture_picked_on_both_ends_holds_only_the_ends() {
        use topo_core::design::Place;
        let mut d = Design::examples().remove(0);
        d.cells = 32;
        let end = |x: f64| {
            Place::Region(Region {
                min: [x, 0.0, 0.0],
                max: [x, 0.1, 0.05],
            })
        };
        d.supports[0].picks = vec![end(0.0), end(0.2)];
        // What the form writes: the box around both, which is the whole part.
        d.supports[0].region = Region {
            min: [0.0; 3],
            max: [0.2, 0.1, 0.05],
        };
        // A load on a diagonal edge of the top, shared like on the grid.
        d.loads[0].picks = vec![Place::Edge {
            a: [0.05, 0.1, 0.0],
            b: [0.15, 0.1, 0.05],
        }];
        let p = d.build(1_000_000).unwrap().problem;
        let f = ShapeField::new(&d, &p, None);
        let part = Part::new(&d, f.mesh(p.grid.h), &|x| f.value(x), p.grid.h).unwrap();
        let h = p.grid.h;
        for (n, x) in part.model.points.iter().enumerate() {
            if part.fixed[3 * n] {
                assert!(x[0] < 0.6 * h || x[0] > 0.2 - 0.6 * h, "{x:?} is held");
            }
        }
        assert!(part
            .model
            .points
            .iter()
            .enumerate()
            .any(|(n, x)| part.fixed[3 * n] && x[0] < 1e-9));
        assert!(part
            .model
            .points
            .iter()
            .enumerate()
            .any(|(n, x)| part.fixed[3 * n] && x[0] > 0.2 - 1e-9));
        // The load's total is kept, on faces near the edge only.
        let total: f64 = (0..part.model.points.len())
            .map(|n| part.cases[0].force[3 * n + 1])
            .sum();
        assert!((total + 2500.0).abs() < 1e-6 * 2500.0, "{total}");
        for n in (0..part.model.points.len()).filter(|&n| part.cases[0].force[3 * n + 1] != 0.0) {
            let x = part.model.points[n];
            assert!(x[1] > 0.1 - 1.5 * h, "{x:?}");
            let off = ((x[0] - 0.05) * 0.05 - (x[2]) * 0.1).abs()
                / (0.05f64.powi(2) + 0.1f64.powi(2)).sqrt();
            assert!(off < 1.5 * h, "{x:?} is {off} from the edge");
        }
    }

    #[test]
    fn a_roller_holds_only_the_direction_into_its_face() {
        use topo_core::design::{Place, SupportKind};
        let mut d = Design::examples().remove(0);
        d.cells = 32;
        let end = |x: f64| Region {
            min: [x, 0.0, 0.0],
            max: [x, 0.1, 0.05],
        };
        // A roller on the far end (picked) and one on the top (its box): fix says all three,
        // as a support turned into a roller keeps it.
        let roller = |name: &str, picks, region| Support {
            name: name.into(),
            region,
            fix: [true; 3],
            kind: SupportKind::Roller,
            faces: None,
            picks,
        };
        let top = Region {
            min: [0.08, 0.1, 0.0],
            max: [0.12, 0.1, 0.05],
        };
        d.supports
            .push(roller("End", vec![Place::Region(end(0.2))], end(0.2)));
        d.supports.push(roller("Top", vec![], top));
        let p = d.build(1_000_000).unwrap().problem;
        let f = ShapeField::new(&d, &p, None);
        let part = Part::new(&d, f.mesh(p.grid.h), &|x| f.value(x), p.grid.h).unwrap();
        let h = p.grid.h;
        let (mut end_held, mut top_held) = (0, 0);
        for (n, x) in part.model.points.iter().enumerate() {
            let held = [0, 1, 2].map(|a| part.fixed[3 * n + a]);
            if x[0] < 0.6 * h {
                continue; // the wall
            }
            if x[0] > 0.2 - 0.6 * h && held[0] {
                end_held += 1;
            }
            if x[1] > 0.1 - 0.6 * h && held[1] {
                top_held += 1;
            }
            let on_end = x[0] > 0.2 - 0.6 * h;
            let on_top = x[1] > 0.1 - 0.6 * h;
            assert!(!held[2], "{x:?} is held in z");
            assert!(!held[0] || on_end, "{x:?} is held in x off the end");
            assert!(!held[1] || on_top, "{x:?} is held in y off the top");
        }
        assert!(end_held > 0 && top_held > 0, "{end_held} {top_held}");
        // The final-shape analysis says how a roller is held.
        let (c, q) = quiet();
        let v = verify(&d, &p, None, 30_000, &c, &q).unwrap();
        assert!(
            v.warnings.iter().any(|w| w.contains("Roller")),
            "{:?}",
            v.warnings
        );
    }

    #[test]
    fn a_point_mass_without_gravity_is_warned_about() {
        let mut d = Design::examples().remove(0);
        d.cells = 32;
        d.loads.push(Load {
            name: "Motor".into(),
            region: d.loads[0].region,
            kind: LoadKind::Mass { kg: 2.0 },
            case: 0,
            faces: None,
            picks: vec![],
        });
        let p = d.build(1_000_000).unwrap().problem;
        let (c, q) = quiet();
        let v = verify(&d, &p, None, 30_000, &c, &q).unwrap();
        assert!(
            v.warnings
                .iter()
                .any(|w| w == "Point mass Motor has no gravity in its case."),
            "{:?}",
            v.warnings
        );
    }

    #[test]
    fn only_inward_edges_count_as_sharp_corners() {
        // The bracket's outer edges are just as sharp, but they point outwards.
        let mut d = Design::examples().remove(1);
        d.cells = 40;
        let p = d.build(1_000_000).unwrap().problem;
        let f = ShapeField::new(&d, &p, None);
        let part = Part::new(&d, f.mesh(p.grid.h), &|x| f.value(x), p.grid.h).unwrap();
        let groups = corners(&part.model);
        assert_eq!(groups.len(), 1, "{} groups", groups.len());
        for &n in &groups[0] {
            let x = part.model.points[n as usize];
            assert!(
                (x[0] - 0.04).abs() < 1e-6 && (x[1] - 0.04).abs() < 1e-6,
                "{x:?} is not on the inward edge"
            );
        }
    }

    #[test]
    fn volume_of_a_result_is_kept_by_smoothing() {
        let mut d = Design::examples().remove(0);
        d.cells = 32;
        let p = d.build(1_000_000).unwrap().problem;
        let g = p.grid;
        // A round bar of density along x.
        let rho: Vec<f32> = (0..g.elements())
            .map(|e| {
                let [_, j, k] = g.elem_ijk(e);
                let r = (j as f32 + 0.5 - 8.0).hypot(k as f32 + 0.5 - 4.0);
                (3.2 - r + 0.5).clamp(0.0, 1.0)
            })
            .collect();
        let f = ShapeField::new(&d, &p, Some(&rho));
        let m = f.mesh(g.h / 2.0);
        let want = rho.iter().map(|v| *v as f64).sum::<f64>() * g.h.powi(3);
        assert!(
            (m.volume() / want - 1.0).abs() < 0.03,
            "{} {want}",
            m.volume()
        );
    }

    #[test]
    fn torque_load_has_the_right_moment_and_no_push() {
        let mut d = Design::examples().remove(2);
        d.cells = 24;
        let p = d.build(1_000_000).unwrap().problem;
        let f = ShapeField::new(&d, &p, None);
        let part = Part::new(&d, f.mesh(p.grid.h), &|x| f.value(x), p.grid.h).unwrap();
        let force = &part.cases[0].force;
        let mut moment = [0.0; 3];
        let mut push = [0.0; 3];
        for (x, f) in part.model.points.iter().zip(force.chunks(3)) {
            let m = cross(*x, [f[0], f[1], f[2]]);
            for a in 0..3 {
                moment[a] += m[a];
                push[a] += f[a];
            }
        }
        assert!(
            (moment[0] - 60.0).abs() < 0.01 && moment[1].abs() < 0.01,
            "{moment:?}"
        );
        assert!(push.iter().all(|v| v.abs() < 1e-6));
    }
}
