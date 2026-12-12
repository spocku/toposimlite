//! Shared pieces of the tests: a mesh without the design's own supports, sections, and views.
use crate::{Body, Ctl, Frame, Input, Layer, Timeline, View, RAMP_FRAMES, REST};
use rayon::prelude::*;
use std::sync::Arc;
use topo_core::mesh::Tri;
use topo_solver::recover::{principals, von_mises};
use topo_solver::tet::fem::{Model, Sym};
use topo_solver::tet::mesh::TetMesh;

/// A free part on its own mesh.
pub struct Rig {
    pub mesh: TetMesh,
    pub model: Arc<Model>,
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    pub volume: f64,
    pub centroid: [f64; 3],
    /// Pieces left out because they do not belong to the largest one.
    pub dropped: usize,
}

impl Rig {
    /// Meshes the part with about `budget` tetrahedra and keeps its largest piece.
    pub fn new(input: &Input, budget: usize, ctl: &Ctl) -> Result<Self, String> {
        (ctl.progress)("Meshing the part", 0.02);
        let field = input.field();
        let trial = field.mesh(2.0 * input.cell()).volume();
        if trial <= 0.0 {
            return Err("The part is empty.".into());
        }
        let s = (12.5 * trial / budget as f64)
            .cbrt()
            .max(0.4 * input.cell());
        let mut mesh = field.mesh(s);
        let (of, count) = mesh.pieces();
        if count == 0 {
            return Err("The part is empty.".into());
        }
        if count > 1 {
            let mut v = vec![0.0; count];
            for t in 0..mesh.tets.len() {
                v[of[t] as usize] += topo_solver::tet::mesh::volume(mesh.corners(t));
            }
            let top = (0..count).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap();
            mesh.retain(|t| of[t] as usize == top);
        }
        let mut model = Model::new(&mesh);
        model.bend(&|x| field.value(x));
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for p in &model.points {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        let mut volume = 0.0;
        let mut centroid = [0.0; 3];
        for t in 0..mesh.tets.len() {
            let c = mesh.corners(t);
            let v = topo_solver::tet::mesh::volume(c);
            volume += v;
            for a in 0..3 {
                centroid[a] += v * c.iter().map(|p| p[a]).sum::<f64>() / 4.0;
            }
        }
        Ok(Self {
            centroid: centroid.map(|c| c / volume),
            volume,
            model: Arc::new(model),
            mesh,
            lo,
            hi,
            dropped: count - 1,
        })
    }

    /// Points within `depth` of one end along an axis.
    pub fn end(&self, axis: usize, top: bool, depth: f64) -> Vec<usize> {
        let at = if top { self.hi[axis] } else { self.lo[axis] };
        (0..self.model.points.len())
            .filter(|n| (self.model.points[*n][axis] - at).abs() <= depth)
            .collect()
    }

    /// Area cut by the plane `n . x = d` (n of unit length), with an optional side test.
    pub fn section(&self, n: [f64; 3], d: f64, keep: &(dyn Fn([f64; 3]) -> bool + Sync)) -> f64 {
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        (0..self.mesh.tets.len())
            .into_par_iter()
            .map(|t| {
                let p = self.mesh.corners(t);
                let v = p.map(|x| dot(n, x) - d);
                let mut pts: Vec<[f64; 3]> = vec![];
                for i in 0..4 {
                    for j in i + 1..4 {
                        if (v[i] > 0.0) != (v[j] > 0.0) {
                            let s = v[i] / (v[i] - v[j]);
                            pts.push(std::array::from_fn(|a| p[i][a] + s * (p[j][a] - p[i][a])));
                        }
                    }
                }
                if pts.len() < 3 {
                    return 0.0;
                }
                let mid: [f64; 3] = std::array::from_fn(|a| {
                    pts.iter().map(|p| p[a]).sum::<f64>() / pts.len() as f64
                });
                if !keep(mid) {
                    return 0.0;
                }
                // Triangles between the cut points add up right once put in order.
                let u: [f64; 3] = std::array::from_fn(|a| pts[0][a] - mid[a]);
                let w = [
                    n[1] * u[2] - n[2] * u[1],
                    n[2] * u[0] - n[0] * u[2],
                    n[0] * u[1] - n[1] * u[0],
                ];
                pts.sort_by(|a, b| {
                    let g = |p: &[f64; 3]| {
                        let r: [f64; 3] = std::array::from_fn(|k| p[k] - mid[k]);
                        dot(r, w).atan2(dot(r, u))
                    };
                    g(a).total_cmp(&g(b))
                });
                let mut area = 0.0;
                for i in 0..pts.len() {
                    let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
                    let x: [f64; 3] = std::array::from_fn(|k| a[k] - mid[k]);
                    let y: [f64; 3] = std::array::from_fn(|k| b[k] - mid[k]);
                    let c = [
                        x[1] * y[2] - x[2] * y[1],
                        x[2] * y[0] - x[0] * y[2],
                        x[0] * y[1] - x[1] * y[0],
                    ];
                    area += 0.5 * dot(c, c).sqrt();
                }
                area
            })
            .sum()
    }

    /// Smallest cross-section along an axis between two shares of its length.
    pub fn smallest_section(&self, axis: usize, from: f64, to: f64) -> (f64, f64) {
        let mut n = [0.0; 3];
        n[axis] = 1.0;
        (0..=60)
            .map(|i| {
                let s = from + (to - from) * i as f64 / 60.0;
                let d =
                    self.lo[axis] + s * (self.hi[axis] - self.lo[axis]) + 1e-7 * self.model.spacing;
                (self.section(n, d, &|_| true), d)
            })
            .fold((f64::INFINITY, 0.0), |m, v| if v.0 < m.0 { v } else { m })
    }
}

pub fn layers(stress: &[Sym], plastic: Option<Vec<f64>>) -> Vec<Layer> {
    use topo_core::Quantity;
    let main = |s: &Sym| {
        let [hi, _, lo] = principals(s);
        if hi.abs() >= lo.abs() {
            hi
        } else {
            lo
        }
    };
    let mut out = vec![
        Layer {
            name: "Von Mises stress".into(),
            quantity: Quantity::Stress,
            values: stress.par_iter().map(von_mises).collect(),
            signed: false,
        },
        Layer {
            name: "Tension / compression".into(),
            quantity: Quantity::Stress,
            values: stress.par_iter().map(main).collect(),
            signed: true,
        },
    ];
    if let Some(p) = plastic {
        out.push(Layer {
            name: "Plastic strain".into(),
            quantity: Quantity::Strain,
            values: p,
            signed: false,
        });
    }
    out
}

pub fn view(
    mesh: &TetMesh,
    model: Arc<Model>,
    displacement: Vec<f64>,
    mut layers: Vec<Layer>,
) -> View {
    use topo_core::Quantity;
    let (surface, from) = mesh.surface();
    let size = (0..model.corners)
        .map(|n| {
            (0..3)
                .map(|a| displacement[3 * n + a].powi(2))
                .sum::<f64>()
                .sqrt()
        })
        .collect();
    layers.push(Layer {
        name: "Displacement".into(),
        quantity: Quantity::Length,
        values: size,
        signed: false,
    });
    View {
        model,
        surface: Arc::new(surface),
        from,
        displacement,
        layers,
        paths: vec![],
        bodies: vec![],
        frames: vec![],
        timeline: crate::Timeline::Ramp,
    }
}

pub const AXES: [&str; 3] = ["x", "y", "z"];

/// A closed box, faces pointing out.
pub fn box_tris(lo: [f64; 3], hi: [f64; 3]) -> Vec<Tri> {
    let c = |i: usize| -> [f64; 3] {
        std::array::from_fn(|a| if i >> a & 1 == 1 { hi[a] } else { lo[a] })
    };
    // Each face as four corners in turn, seen from outside.
    const FACES: [[usize; 4]; 6] = [
        [0, 4, 6, 2],
        [1, 3, 7, 5],
        [0, 1, 5, 4],
        [2, 6, 7, 3],
        [0, 2, 3, 1],
        [4, 5, 7, 6],
    ];
    FACES
        .iter()
        .flat_map(|f| [[c(f[0]), c(f[1]), c(f[2])], [c(f[0]), c(f[2]), c(f[3])]])
        .collect()
}

/// A closed round bar of sixteen sides along an axis, centred on `centre`.
pub fn rod_tris(centre: [f64; 3], axis: usize, radius: f64, half: f64) -> Vec<Tri> {
    let (b, c) = ((axis + 1) % 3, (axis + 2) % 3);
    let at = |k: usize, end: f64| -> [f64; 3] {
        let t = std::f64::consts::TAU * k as f64 / 16.0;
        let mut p = centre;
        p[axis] += end * half;
        p[b] += radius * t.cos();
        p[c] += radius * t.sin();
        p
    };
    let mid = |end: f64| {
        let mut p = centre;
        p[axis] += end * half;
        p
    };
    let mut out = vec![];
    for k in 0..16 {
        let (p0, p1) = (at(k, -1.0), at(k + 1, -1.0));
        let (q0, q1) = (at(k, 1.0), at(k + 1, 1.0));
        out.push([p0, p1, q1]);
        out.push([p0, q1, q0]);
        out.push([mid(-1.0), p1, p0]);
        out.push([mid(1.0), q0, q1]);
    }
    out
}

pub fn body(name: &str, tris: Vec<Tri>) -> Body {
    Body {
        name: name.into(),
        tris: Arc::new(tris),
    }
}

/// Moved without turning.
pub fn shifted(t: [f64; 3]) -> [f64; 12] {
    let mut p = REST;
    p[9..].copy_from_slice(&t);
    p
}

/// Turned by `angle` about the unit `axis` through `pivot`.
pub fn turned(axis: [f64; 3], angle: f64, pivot: [f64; 3]) -> [f64; 12] {
    let (s, c) = angle.sin_cos();
    let [x, y, z] = axis;
    let k = 1.0 - c;
    let r = [
        [c + x * x * k, x * y * k - z * s, x * z * k + y * s],
        [y * x * k + z * s, c + y * y * k, y * z * k - x * s],
        [z * x * k - y * s, z * y * k + x * s, c + z * z * k],
    ];
    let mut p = [0.0; 12];
    for i in 0..3 {
        p[3 * i..3 * i + 3].copy_from_slice(&r[i]);
        p[9 + i] = pivot[i] - (0..3).map(|j| r[i][j] * pivot[j]).sum::<f64>();
    }
    p
}

/// Box around some points, grown by `grow` on every side.
pub fn around(points: &[[f64; 3]], of: &[usize], grow: f64) -> Option<([f64; 3], [f64; 3])> {
    if of.is_empty() {
        return None;
    }
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for n in of {
        for a in 0..3 {
            lo[a] = lo[a].min(points[*n][a] - grow);
            hi[a] = hi[a].max(points[*n][a] + grow);
        }
    }
    Some((lo, hi))
}

/// The design's supports as pads over the points they hold.
pub fn support_bodies(model: &Model, supports: &[Vec<usize>], names: &[String]) -> Vec<Body> {
    supports
        .iter()
        .enumerate()
        .filter_map(|(i, nodes)| {
            let (lo, hi) = around(&model.points, nodes, 0.5 * model.spacing)?;
            let name = names.get(i).cloned().unwrap_or_else(|| "Support".into());
            Some(body(&name, box_tris(lo, hi)))
        })
        .collect()
}

/// Grips at both ends of a bar along `axis`, each holding `depth` of it and reaching past
/// the end: the near one first.
pub fn grip_bodies(lo: [f64; 3], hi: [f64; 3], axis: usize, depth: f64) -> Vec<Body> {
    let length = hi[axis] - lo[axis];
    let cross = (0..3)
        .filter(|a| *a != axis)
        .map(|a| hi[a] - lo[a])
        .fold(0.0, f64::max);
    let reach = (0.08 * length).max(0.3 * cross);
    let side = 0.15 * cross;
    let grip = |from: f64, to: f64| {
        let mut a = lo.map(|v| v - side);
        let mut b = hi.map(|v| v + side);
        a[axis] = from;
        b[axis] = to;
        box_tris(a, b)
    };
    let depth = depth.max(1e-3 * length);
    vec![
        body("Fixed grip", grip(lo[axis] - reach, lo[axis] + depth)),
        body("Moving grip", grip(hi[axis] - depth, hi[axis] + reach)),
    ]
}

/// Plays a static answer as a load ramp: `RAMP_FRAMES` frames from no load to the full one.
/// `linear` scales the first layer too (stress of a linear answer); `poses` gives the bodies'
/// poses at a load share.
pub fn ramp(
    view: &mut View,
    bodies: Vec<Body>,
    linear: bool,
    poses: impl Fn(f64) -> Vec<[f64; 12]>,
) {
    let first = linear
        .then(|| view.layers.first().map(|l| l.values.clone()))
        .flatten();
    view.frames = (0..RAMP_FRAMES)
        .map(|i| {
            let s = i as f64 / (RAMP_FRAMES - 1) as f64;
            Frame {
                t: s,
                displacement: view.displacement.iter().map(|d| d * s).collect(),
                values: first.as_ref().map(|v| v.iter().map(|x| x * s).collect()),
                poses: poses(s),
            }
        })
        .collect();
    // Exactly the answer at the end, whatever rounding the scaling did.
    if let Some(f) = view.frames.last_mut() {
        f.displacement.clone_from(&view.displacement);
        if let (Some(v), Some(l)) = (&mut f.values, view.layers.first()) {
            v.clone_from(&l.values);
        }
    }
    view.bodies = bodies;
    view.timeline = Timeline::Ramp;
}

/// Ramp for bodies that stay where they are.
pub fn still(n: usize) -> impl Fn(f64) -> Vec<[f64; 12]> {
    move |_| vec![REST; n]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::block;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn sections_and_volume_of_a_block() {
        let i = block([0.1, 0.04, 0.02], 25);
        let stop = AtomicBool::new(false);
        let ctl = Ctl {
            cancel: &stop,
            progress: &|_, _| {},
            gpu: None,
            live: &|_, _| {},
        };
        let r = Rig::new(&i, 5000, &ctl).unwrap();
        assert!((r.volume / 8e-5 - 1.0).abs() < 1e-9);
        assert!((r.centroid[0] - 0.05).abs() < 1e-9);
        let (a, _) = r.smallest_section(0, 0.1, 0.9);
        assert!((a / 8e-4 - 1.0).abs() < 1e-6, "{a}");
        // Half of a plane.
        let s = 0.5f64.sqrt();
        let half = r.section([s, -s, 0.0], s * 0.03 + 1e-9, &|x| x[1] > 0.02);
        assert!(
            (half / (0.02 * 2f64.sqrt() * 0.02) - 1.0).abs() < 0.02,
            "{half}"
        );
    }

    #[test]
    fn rig_bodies_are_closed_and_face_out() {
        // Divergence theorem: sum of (centroid . normal) area / 3 is the volume.
        let vol = |t: &[Tri]| {
            t.iter()
                .map(|[a, b, c]| {
                    let u: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
                    let w: [f64; 3] = std::array::from_fn(|k| c[k] - a[k]);
                    let n = [
                        u[1] * w[2] - u[2] * w[1],
                        u[2] * w[0] - u[0] * w[2],
                        u[0] * w[1] - u[1] * w[0],
                    ];
                    (0..3).map(|k| a[k] * n[k]).sum::<f64>() / 6.0
                })
                .sum::<f64>()
        };
        let b = box_tris([1.0, 2.0, 3.0], [2.0, 4.0, 6.0]);
        assert!((vol(&b) - 6.0).abs() < 1e-12);
        let r = rod_tris([1.0, 1.0, 1.0], 1, 0.5, 2.0);
        let want = 16.0 * 0.5 * 0.25 * (std::f64::consts::TAU / 16.0).sin() * 4.0;
        assert!((vol(&r) - want).abs() < 1e-12, "{}", vol(&r));
    }

    #[test]
    fn a_turn_keeps_its_pivot() {
        let p = turned(
            [0.0, 0.0, 1.0],
            std::f64::consts::FRAC_PI_2,
            [1.0, 1.0, 0.0],
        );
        let at = |x: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|i| (0..3).map(|j| p[3 * i + j] * x[j]).sum::<f64>() + p[9 + i])
        };
        let q = at([1.0, 1.0, 0.0]);
        assert!(q
            .iter()
            .zip([1.0, 1.0, 0.0])
            .all(|(a, b)| (a - b).abs() < 1e-12));
        let q = at([2.0, 1.0, 0.0]);
        assert!(
            q.iter()
                .zip([1.0, 2.0, 0.0])
                .all(|(a, b)| (a - b).abs() < 1e-12),
            "{q:?}"
        );
    }
}
