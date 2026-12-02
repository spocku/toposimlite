//! Ten-node tetrahedra with straight edges: linear elasticity, loads and stress recovery.
use super::mesh::{volume, TetMesh};
use super::sparse::{conjugate_gradients, Blocks, CgReport, Csr, Multigrid};
use crate::element::elasticity;
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

pub const EDGES: [[usize; 2]; 6] = [[0, 1], [1, 2], [0, 2], [0, 3], [1, 3], [2, 3]];
const GA: f64 = 0.585_410_196_624_968_5;
const GB: f64 = 0.138_196_601_125_010_5;

pub type Sym = [f64; 6];
pub type Dmat = [[f64; 6]; 6];

/// Outer face: three corners, then the middles of edges 01, 12, 20.
#[derive(Clone, Copy, Debug)]
pub struct Face {
    pub nodes: [u32; 6],
    pub tet: u32,
    pub area: f64,
    pub normal: [f64; 3],
    pub centre: [f64; 3],
}

#[derive(Clone, Default)]
pub struct Model {
    /// Corners first, then edge middles.
    pub points: Vec<[f64; 3]>,
    pub corners: usize,
    pub tets: Vec<[u32; 10]>,
    pub faces: Vec<Face>,
    pub spacing: f64,
    /// Tetrahedra with a bent edge. Empty when there are none.
    pub bent: Vec<bool>,
}

/// Derivatives of the ten functions by three of the barycentric coordinates.
fn local_gradients(l: [f64; 4]) -> [[f64; 3]; 10] {
    let by = |n: usize, i: usize| -> f64 {
        if n < 4 {
            if n == i {
                4.0 * l[n] - 1.0
            } else {
                0.0
            }
        } else {
            let [a, b] = EDGES[n - 4];
            if i == a {
                4.0 * l[b]
            } else if i == b {
                4.0 * l[a]
            } else {
                0.0
            }
        }
    };
    std::array::from_fn(|n| std::array::from_fn(|a| by(n, a + 1) - by(n, 0)))
}

/// Gradients of the ten functions in space, and the local volume factor.
pub fn mapped(p: &[[f64; 3]; 10], l: [f64; 4]) -> ([[f64; 3]; 10], f64) {
    let d = local_gradients(l);
    let mut j = [[0.0; 3]; 3];
    for n in 0..10 {
        for a in 0..3 {
            for b in 0..3 {
                j[a][b] += p[n][a] * d[n][b];
            }
        }
    }
    let c = |a: usize, b: usize| {
        let (p, q) = ((a + 1) % 3, (a + 2) % 3);
        let (r, s) = ((b + 1) % 3, (b + 2) % 3);
        j[p][r] * j[q][s] - j[p][s] * j[q][r]
    };
    let cof: [[f64; 3]; 3] = std::array::from_fn(|a| std::array::from_fn(|b| c(a, b)));
    let det = (0..3).map(|b| j[0][b] * cof[0][b]).sum::<f64>();
    let g = std::array::from_fn(|n| {
        std::array::from_fn(|a| (0..3).map(|b| cof[a][b] * d[n][b]).sum::<f64>() / det)
    });
    (g, det)
}

/// Gradients of the four linear functions, and the volume.
pub struct Shape {
    pub grad: [[f64; 3]; 4],
    pub volume: f64,
}

impl Shape {
    pub fn new(p: [[f64; 3]; 4]) -> Self {
        let v = volume(p);
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let sub = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] { std::array::from_fn(|i| a[i] - b[i]) };
        // Each gradient is the opposite face's area vector over three volumes.
        let g = |a: usize, b: usize, c: usize| {
            cross(sub(p[b], p[a]), sub(p[c], p[a])).map(|x| x / (6.0 * v))
        };
        Self {
            grad: [g(1, 3, 2), g(0, 2, 3), g(0, 3, 1), g(0, 1, 2)],
            volume: v,
        }
    }

    /// Gradients of the ten functions at barycentric position `l`.
    pub fn gradients(&self, l: [f64; 4]) -> [[f64; 3]; 10] {
        std::array::from_fn(|n| {
            if n < 4 {
                self.grad[n].map(|g| (4.0 * l[n] - 1.0) * g)
            } else {
                let [i, j] = EDGES[n - 4];
                std::array::from_fn(|a| 4.0 * (l[i] * self.grad[j][a] + l[j] * self.grad[i][a]))
            }
        })
    }
}

pub fn gauss(q: usize) -> [f64; 4] {
    std::array::from_fn(|i| if i == q { GA } else { GB })
}

/// Values of the ten functions.
pub fn values(l: [f64; 4]) -> [f64; 10] {
    std::array::from_fn(|n| {
        if n < 4 {
            l[n] * (2.0 * l[n] - 1.0)
        } else {
            4.0 * l[EDGES[n - 4][0]] * l[EDGES[n - 4][1]]
        }
    })
}

/// Strain (engineering shear; xx, yy, zz, xy, yz, zx) from nodal gradients and displacements.
pub fn strain(g: &[[f64; 3]; 10], u: &[[f64; 3]; 10]) -> Sym {
    let mut e = [0.0; 6];
    for n in 0..10 {
        let (g, u) = (&g[n], &u[n]);
        e[0] += g[0] * u[0];
        e[1] += g[1] * u[1];
        e[2] += g[2] * u[2];
        e[3] += g[1] * u[0] + g[0] * u[1];
        e[4] += g[2] * u[1] + g[1] * u[2];
        e[5] += g[2] * u[0] + g[0] * u[2];
    }
    e
}

/// Force on a node with gradient `g` from stress `s` (times weight).
pub fn pull(g: &[f64; 3], s: &Sym) -> [f64; 3] {
    [
        g[0] * s[0] + g[1] * s[3] + g[2] * s[5],
        g[0] * s[3] + g[1] * s[1] + g[2] * s[4],
        g[0] * s[5] + g[1] * s[4] + g[2] * s[2],
    ]
}

pub fn times(d: &Dmat, e: &Sym) -> Sym {
    std::array::from_fn(|r| (0..6).map(|c| d[r][c] * e[c]).sum())
}

impl Model {
    pub fn new(mesh: &TetMesh) -> Self {
        let mut points = mesh.points.clone();
        let mut mid: HashMap<(u32, u32), u32> = HashMap::with_capacity(8 * mesh.points.len());
        let mut tets = Vec::with_capacity(mesh.tets.len());
        for t in &mesh.tets {
            let mut e = [0u32; 10];
            e[..4].copy_from_slice(t);
            for (k, [i, j]) in EDGES.iter().enumerate() {
                let (a, b) = (t[*i].min(t[*j]), t[*i].max(t[*j]));
                e[4 + k] = *mid.entry((a, b)).or_insert_with(|| {
                    let (p, q) = (mesh.points[a as usize], mesh.points[b as usize]);
                    points.push(std::array::from_fn(|c| 0.5 * (p[c] + q[c])));
                    points.len() as u32 - 1
                });
            }
            tets.push(e);
        }
        let faces = mesh
            .boundary()
            .into_iter()
            .map(|(tet, f)| {
                let m = |a: u32, b: u32| mid[&(a.min(b), a.max(b))];
                let p = f.map(|i| mesh.points[i as usize]);
                let u: [f64; 3] = std::array::from_fn(|a| p[1][a] - p[0][a]);
                let v: [f64; 3] = std::array::from_fn(|a| p[2][a] - p[0][a]);
                let n = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                Face {
                    nodes: [
                        f[0],
                        f[1],
                        f[2],
                        m(f[0], f[1]),
                        m(f[1], f[2]),
                        m(f[2], f[0]),
                    ],
                    tet,
                    area: 0.5 * l,
                    normal: n.map(|v| v / l.max(1e-300)),
                    centre: std::array::from_fn(|a| (p[0][a] + p[1][a] + p[2][a]) / 3.0),
                }
            })
            .collect();
        Self {
            corners: mesh.points.len(),
            points,
            tets,
            faces,
            spacing: mesh.spacing,
            bent: vec![],
        }
    }

    /// Moves the middles of outer edges onto the true surface, where that keeps every
    /// tetrahedron healthy.
    pub fn bend(&mut self, field: &(dyn Fn([f64; 3]) -> f64 + Sync)) {
        let s = self.spacing;
        let mut mids: Vec<(u32, u32, u32)> = self
            .faces
            .iter()
            .flat_map(|f| (0..3).map(|k| (f.nodes[3 + k], f.nodes[k], f.nodes[(k + 1) % 3])))
            .collect();
        mids.sort_unstable();
        mids.dedup_by_key(|m| m.0);
        let moved: Vec<(u32, [f64; 3])> = mids
            .par_iter()
            .filter_map(|&(m, a, b)| {
                let x0 = self.points[m as usize];
                let mut x = x0;
                let e = 1e-3 * s;
                for _ in 0..4 {
                    let v = field(x);
                    if v.abs() < 1e-6 * s {
                        break;
                    }
                    let g: [f64; 3] = std::array::from_fn(|k| {
                        let (mut p, mut q) = (x, x);
                        p[k] += e;
                        q[k] -= e;
                        (field(p) - field(q)) / (2.0 * e)
                    });
                    let l: f64 = g.iter().map(|v| v * v).sum();
                    if l < 1e-6 {
                        return None;
                    }
                    x = std::array::from_fn(|k| x[k] - v * g[k] / l);
                }
                let far = |p: [f64; 3], q: [f64; 3]| {
                    (0..3).map(|k| (p[k] - q[k]).powi(2)).sum::<f64>().sqrt()
                };
                let d = far(x, x0);
                let edge = far(self.points[a as usize], self.points[b as usize]);
                (d > 1e-5 * s && d < 0.15 * edge).then_some((m, x))
            })
            .collect();
        let straight: HashMap<u32, [f64; 3]> = moved
            .iter()
            .map(|(m, _)| (*m, self.points[*m as usize]))
            .collect();
        for (m, x) in &moved {
            self.points[*m as usize] = *x;
        }
        // Undo around any tetrahedron that folds.
        for _ in 0..4 {
            let bad: Vec<u32> = (0..self.tets.len())
                .into_par_iter()
                .filter(|&t| {
                    let p = self.tets[t].map(|n| self.points[n as usize]);
                    let flat = 6.0 * volume([p[0], p[1], p[2], p[3]]);
                    let ok = |l| mapped(&p, l).1 > 0.3 * flat;
                    let corner = |c: usize| std::array::from_fn(|i| (i == c) as u8 as f64);
                    !((0..4).all(|q| ok(gauss(q))) && (0..4).all(|c| ok(corner(c))))
                })
                .flat_map_iter(|t| self.tets[t][4..].to_vec())
                .collect();
            if bad.is_empty() {
                break;
            }
            for m in bad {
                if let Some(x) = straight.get(&m) {
                    self.points[m as usize] = *x;
                }
            }
        }
        self.bent = self
            .tets
            .par_iter()
            .map(|t| {
                (0..6).any(|k| {
                    let [i, j] = EDGES[k];
                    let (p, q) = (self.points[t[i] as usize], self.points[t[j] as usize]);
                    let m = self.points[t[4 + k] as usize];
                    (0..3).any(|a| (m[a] - 0.5 * (p[a] + q[a])).abs() > 1e-9 * s)
                })
            })
            .collect();
    }

    pub fn is_bent(&self, t: usize) -> bool {
        self.bent.get(t).copied().unwrap_or(false)
    }

    /// Gradients and weight at an integration point.
    pub fn at(&self, t: usize, q: usize) -> ([[f64; 3]; 10], f64) {
        let l = gauss(q);
        if self.is_bent(t) {
            let p = self.tets[t].map(|n| self.points[n as usize]);
            let (g, det) = mapped(&p, l);
            (g, det / 24.0)
        } else {
            let s = self.shape(t);
            (s.gradients(l), s.volume / 4.0)
        }
    }

    pub fn dofs(&self) -> usize {
        3 * self.points.len()
    }

    pub fn shape(&self, t: usize) -> Shape {
        Shape::new(std::array::from_fn(|i| {
            self.points[self.tets[t][i] as usize]
        }))
    }

    pub fn local(&self, t: usize, u: &[f64]) -> [[f64; 3]; 10] {
        self.tets[t].map(|n| {
            let n = 3 * n as usize;
            [u[n], u[n + 1], u[n + 2]]
        })
    }

    pub fn volume(&self) -> f64 {
        (0..self.tets.len())
            .into_par_iter()
            .map(|t| (0..4).map(|q| self.at(t, q).1).sum::<f64>())
            .sum()
    }

    /// Stiffness with the given tangent at (tetrahedron, integration point).
    pub fn stiffness(&self, d: impl Fn(usize, usize) -> Dmat + Sync) -> Blocks {
        let mut m = Blocks::pattern(self.points.len(), &self.tets);
        assemble(&mut m, &self.tets, self.corners, |t| {
            let mut k = [[[0.0; 9]; 10]; 10];
            for q in 0..4 {
                let (g, w) = self.at(t, q);
                add_stiffness(&mut k, &g, &d(t, q), w);
            }
            k
        });
        m
    }

    /// Stiffness of the same corners with four-node tetrahedra.
    fn vertex_stiffness(&self, d: &Dmat) -> Blocks {
        self.vertex_stiffness_with(|_| *d)
    }

    /// Four-node stiffness with one tangent per tetrahedron.
    pub fn vertex_stiffness_with(&self, d: impl Fn(usize) -> Dmat + Sync) -> Blocks {
        let tets: Vec<[u32; 4]> = self.tets.iter().map(|t| [t[0], t[1], t[2], t[3]]).collect();
        let mut m = Blocks::pattern(self.corners, &tets);
        assemble(&mut m, &tets, self.corners, |t| {
            let s = self.shape(t);
            let mut k = [[[0.0; 9]; 4]; 4];
            add_stiffness(&mut k, &s.grad, &d(t), s.volume);
            k
        });
        m
    }

    /// A multigrid for a given stiffness. `fine` and `vertex` still hold their springs but
    /// not yet their held directions.
    pub fn multigrid(&self, mut fine: Blocks, mut vertex: Blocks, fixed: &[bool]) -> Multigrid {
        fine.hold(fixed);
        vertex.hold(&fixed[..3 * self.corners]);
        Multigrid::new(
            fine,
            vertex,
            self.interpolation(fixed),
            &self.points[..self.corners],
            &fixed[..3 * self.corners],
        )
    }

    /// Corner values to all points, with held directions left out.
    fn interpolation(&self, fixed: &[bool]) -> Csr {
        let mut ends = vec![[0u32; 2]; self.points.len() - self.corners];
        for t in &self.tets {
            for (k, [i, j]) in EDGES.iter().enumerate() {
                ends[t[4 + k] as usize - self.corners] = [t[*i], t[*j]];
            }
        }
        let mut m = Csr {
            rows: self.dofs(),
            cols: 3 * self.corners,
            start: vec![0],
            ..Default::default()
        };
        for n in 0..self.points.len() {
            for a in 0..3 {
                if !fixed[3 * n + a] {
                    let mut put = |c: u32, v: f64| {
                        if !fixed[3 * c as usize + a] {
                            m.col.push(3 * c + a as u32);
                            m.val.push(v);
                        }
                    };
                    if n < self.corners {
                        put(n as u32, 1.0);
                    } else {
                        let [i, j] = ends[n - self.corners];
                        put(i.min(j), 0.5);
                        put(i.max(j), 0.5);
                    }
                }
                m.start.push(m.col.len());
            }
        }
        m
    }

    /// Adds up nodal vectors made by every tetrahedron.
    pub fn gather(&self, f: impl Fn(usize) -> [[f64; 3]; 10] + Sync) -> Vec<f64> {
        let n = self.dofs();
        self.tets
            .par_iter()
            .enumerate()
            .with_min_len(2048)
            .fold(
                || vec![0.0; n],
                |mut out, (t, e)| {
                    let v = f(t);
                    for (k, i) in e.iter().enumerate() {
                        for a in 0..3 {
                            out[3 * *i as usize + a] += v[k][a];
                        }
                    }
                    out
                },
            )
            .reduce(
                || vec![0.0; n],
                |mut a, b| {
                    super::sparse::add(&mut a, 1.0, &b);
                    a
                },
            )
    }

    /// Nodal forces that balance stresses given at the integration points.
    pub fn internal(
        &self,
        stress: impl Fn(usize, usize, &Sym) -> Sym + Sync,
        u: &[f64],
    ) -> Vec<f64> {
        self.gather(|t| {
            let v = self.local(t, u);
            let mut out = [[0.0; 3]; 10];
            for q in 0..4 {
                let (g, w) = self.at(t, q);
                let sig = stress(t, q, &strain(&g, &v)).map(|x| x * w);
                for n in 0..10 {
                    let f = pull(&g[n], &sig);
                    for a in 0..3 {
                        out[n][a] += f[a];
                    }
                }
            }
            out
        })
    }

    /// Force of an acceleration field that varies linearly over each tetrahedron.
    pub fn body_force(
        &self,
        density: f64,
        accel: impl Fn([f64; 3]) -> [f64; 3] + Sync,
    ) -> Vec<f64> {
        self.gather(|t| {
            if self.is_bent(t) {
                let mut out = [[0.0; 3]; 10];
                for q in 0..4 {
                    let (_, w) = self.at(t, q);
                    let n = values(gauss(q));
                    let x: [f64; 3] = std::array::from_fn(|a| {
                        (0..10)
                            .map(|i| n[i] * self.points[self.tets[t][i] as usize][a])
                            .sum()
                    });
                    let b = accel(x);
                    for i in 0..10 {
                        for a in 0..3 {
                            out[i][a] += density * w * n[i] * b[a];
                        }
                    }
                }
                return out;
            }
            let m = density * self.shape(t).volume;
            let a: [[f64; 3]; 4] =
                std::array::from_fn(|i| accel(self.points[self.tets[t][i] as usize]));
            let mut out = [[0.0; 3]; 10];
            for c in 0..3 {
                let total: f64 = a.iter().map(|v| v[c]).sum();
                for i in 0..4 {
                    out[i][c] = -m * (total - a[i][c]) / 60.0;
                }
                for (k, [i, j]) in EDGES.iter().enumerate() {
                    let ends = a[*i][c] + a[*j][c];
                    out[4 + k][c] = m * (ends / 15.0 + (total - ends) / 30.0);
                }
            }
            out
        })
    }

    /// Adds a constant pull per area over faces.
    pub fn traction(&self, out: &mut [f64], faces: &[usize], t: impl Fn(&Face) -> [f64; 3]) {
        for &i in faces {
            let f = &self.faces[i];
            let v = t(f);
            for n in &f.nodes[3..] {
                for a in 0..3 {
                    out[3 * *n as usize + a] += f.area / 3.0 * v[a];
                }
            }
        }
    }

    /// Integration-point values carried to the corners and averaged by volume.
    pub fn corner_average<const K: usize>(
        &self,
        value: impl Fn(usize) -> [[f64; K]; 4] + Sync,
    ) -> Vec<[f64; K]> {
        let per: Vec<([[f64; K]; 4], f64)> = (0..self.tets.len())
            .into_par_iter()
            .map(|t| {
                let v = value(t);
                let mut out = [[0.0; K]; 4];
                for k in 0..K {
                    let sum: f64 = v.iter().map(|q| q[k]).sum();
                    // Exact for values that vary linearly; a badly shaped element is kept from
                    // throwing a corner far outside its own points.
                    let lo = v.iter().map(|q| q[k]).fold(f64::INFINITY, f64::min);
                    let hi = v.iter().map(|q| q[k]).fold(f64::NEG_INFINITY, f64::max);
                    let reach = 1.5 * (hi - lo);
                    for i in 0..4 {
                        out[i][k] =
                            ((v[i][k] - GB * sum) / (GA - GB)).clamp(lo - reach, hi + reach);
                    }
                }
                (out, self.shape(t).volume)
            })
            .collect();
        let mut sum = vec![[0.0; K]; self.corners];
        let mut weight = vec![0.0; self.corners];
        for (t, (v, w)) in self.tets.iter().zip(&per) {
            for i in 0..4 {
                let n = t[i] as usize;
                weight[n] += w;
                for k in 0..K {
                    sum[n][k] += w * v[i][k];
                }
            }
        }
        for (s, w) in sum.iter_mut().zip(weight) {
            s.iter_mut().for_each(|v| *v /= w.max(1e-300));
        }
        sum
    }

    pub fn elastic_stress(&self, d: &Dmat, u: &[f64], t: usize) -> [Sym; 4] {
        let v = self.local(t, u);
        std::array::from_fn(|q| times(d, &strain(&self.at(t, q).0, &v)))
    }

    /// Faces meeting a box. A box flat in one direction takes the faces lying along it; one
    /// thin in two or three directions takes every face near it.
    pub fn faces_in(&self, min: [f64; 3], max: [f64; 3], cell: f64) -> Vec<usize> {
        let lo: [f64; 3] = std::array::from_fn(|a| min[a].min(max[a]));
        let hi: [f64; 3] = std::array::from_fn(|a| min[a].max(max[a]));
        let thin: Vec<usize> = (0..3).filter(|&a| hi[a] - lo[a] < cell).collect();
        let pad = 0.6 * self.spacing.max(cell);
        let flat = thin.len() == 1;
        (0..self.faces.len())
            .filter(|&i| {
                let f = &self.faces[i];
                let inside = (0..3).all(|a| {
                    // A flat box reaches no further along itself than its own edges.
                    let p = if flat && a != thin[0] {
                        1e-6 * self.spacing
                    } else {
                        pad
                    };
                    f.centre[a] >= lo[a] - p && f.centre[a] <= hi[a] + p
                });
                inside && (!flat || f.normal[thin[0]].abs() > 0.8)
            })
            .collect()
    }

    /// Points inside a box. Thin directions are widened step by step until something is found:
    /// a rounded-off edge can leave the line it was on.
    pub fn points_in(&self, min: [f64; 3], max: [f64; 3], cell: f64) -> Vec<usize> {
        for k in [0.01, 0.26, 0.6] {
            let found = self.points_within(min, max, cell, k * self.spacing);
            if found.len() >= 3 || (k > 0.5 && !found.is_empty()) {
                return found;
            }
        }
        vec![]
    }

    fn points_within(&self, min: [f64; 3], max: [f64; 3], cell: f64, wide: f64) -> Vec<usize> {
        let tiny = 1e-6 * self.spacing;
        (0..self.points.len())
            .filter(|&n| {
                (0..3).all(|a| {
                    let (lo, hi) = (min[a].min(max[a]), min[a].max(max[a]));
                    let pad = if hi - lo < cell { wide } else { tiny };
                    let x = self.points[n][a];
                    x >= lo - pad && x <= hi + pad
                })
            })
            .collect()
    }
}

fn add_stiffness<const N: usize>(k: &mut [[[f64; 9]; N]; N], g: &[[f64; 3]; N], d: &Dmat, w: f64) {
    for b in 0..N {
        let gb = g[b];
        // D B for node b: six rows, three columns.
        let mut db = [[0.0; 3]; 6];
        for r in 0..6 {
            db[r][0] = d[r][0] * gb[0] + d[r][3] * gb[1] + d[r][5] * gb[2];
            db[r][1] = d[r][1] * gb[1] + d[r][3] * gb[0] + d[r][4] * gb[2];
            db[r][2] = d[r][2] * gb[2] + d[r][4] * gb[1] + d[r][5] * gb[0];
        }
        for a in 0..N {
            let ga = g[a].map(|v| v * w);
            let m = &mut k[a][b];
            for c in 0..3 {
                m[c] += ga[0] * db[0][c] + ga[1] * db[3][c] + ga[2] * db[5][c];
                m[3 + c] += ga[1] * db[1][c] + ga[0] * db[3][c] + ga[2] * db[4][c];
                m[6 + c] += ga[2] * db[2][c] + ga[1] * db[4][c] + ga[0] * db[5][c];
            }
        }
    }
}

/// Adds element matrices. The rows are shared out, and an element whose points belong to
/// several shares is computed by each of them, so no two threads write the same place.
pub fn assemble<const N: usize>(
    m: &mut Blocks,
    tets: &[[u32; N]],
    corners: usize,
    element: impl Fn(usize) -> [[[f64; 9]; N]; N] + Sync,
) {
    let n = m.points();
    let shares = rayon::current_num_threads().max(1);
    let cut = |k: usize, size: usize| k * size / shares;
    let owner: Vec<u16> = (0..n)
        .map(|i| {
            let (i, size) = if i < corners {
                (i, corners)
            } else {
                (i - corners, n - corners)
            };
            let guess = (i * shares / size).min(shares - 1);
            // Integer rounding can put a border one off.
            (guess.saturating_sub(1)..(guess + 2).min(shares))
                .find(|&k| i >= cut(k, size) && i < cut(k + 1, size))
                .unwrap_or(guess) as u16
        })
        .collect();
    let (start, col) = (&m.start, &m.col);
    let slices: Vec<Vec<(usize, &mut [[f64; 9]])>> = {
        let mut out: Vec<Vec<(usize, &mut [[f64; 9]])>> = (0..shares).map(|_| vec![]).collect();
        let mut rest = &mut m.val[..];
        for i in 0..n {
            let (a, b) = rest.split_at_mut(start[i + 1] - start[i]);
            out[owner[i] as usize].push((i, a));
            rest = b;
        }
        out
    };
    slices
        .into_par_iter()
        .enumerate()
        .for_each(|(k, mut rows)| {
            let mut place = vec![u32::MAX; n];
            for (r, (i, _)) in rows.iter().enumerate() {
                place[*i] = r as u32;
            }
            for (t, e) in tets.iter().enumerate() {
                if !e.iter().any(|i| owner[*i as usize] as usize == k) {
                    continue;
                }
                let ke = element(t);
                for (a, i) in e.iter().enumerate() {
                    let r = place[*i as usize];
                    if r == u32::MAX {
                        continue;
                    }
                    let (i, row) = &mut rows[r as usize];
                    let cols = &col[start[*i]..start[*i + 1]];
                    for (b, j) in e.iter().enumerate() {
                        let at = cols.binary_search(j).expect("entry is in the pattern");
                        for c in 0..9 {
                            row[at][c] += ke[a][b][c];
                        }
                    }
                }
            }
        });
}

/// A model ready to be solved for many loads.
pub struct Elastic {
    pub d: Dmat,
    pub fixed: Vec<bool>,
    pub multigrid: Multigrid,
}

impl Elastic {
    pub fn new(model: &Model, e: f64, nu: f64, fixed: Vec<bool>) -> Self {
        Self::with_springs(model, e, nu, fixed, &[])
    }

    /// Also tied to the ground by springs at some points (stiffness per direction), as
    /// contact will do; the springs make a better multigrid for such solves.
    pub fn with_springs(
        model: &Model,
        e: f64,
        nu: f64,
        fixed: Vec<bool>,
        springs: &[(usize, [f64; 3])],
    ) -> Self {
        let d = elasticity(e, nu);
        let mut fine = model.stiffness(|_, _| d);
        let mut vertex = model.vertex_stiffness(&d);
        for (n, k) in springs {
            let at = fine.find(*n, *n as u32);
            for a in 0..3 {
                fine.val[at][4 * a] += k[a];
            }
            // Edge middles share their spring with the corners about them, roughly.
            if *n < model.corners {
                let at = vertex.find(*n, *n as u32);
                for a in 0..3 {
                    vertex.val[at][4 * a] += k[a];
                }
            }
        }
        fine.hold(&fixed);
        vertex.hold(&fixed[..3 * model.corners]);
        let up = model.interpolation(&fixed);
        let multigrid = Multigrid::new(
            fine,
            vertex,
            up,
            &model.points[..model.corners],
            &fixed[..3 * model.corners],
        );
        Self {
            d,
            fixed,
            multigrid,
        }
    }

    /// Displacements for a load. `u` holds the start, and the wanted values where held.
    pub fn solve(
        &self,
        model: &Model,
        force: &[f64],
        u: &mut [f64],
        tolerance: f64,
        cancel: &AtomicBool,
    ) -> CgReport {
        let held: Vec<f64> = u
            .iter()
            .zip(&self.fixed)
            .map(|(u, f)| if *f { *u } else { 0.0 })
            .collect();
        let mut b = force.to_vec();
        if held.iter().any(|v| *v != 0.0) {
            let d = self.d;
            let back = model.internal(|_, _, e| times(&d, e), &held);
            super::sparse::add(&mut b, -1.0, &back);
        }
        let mut x = u.to_vec();
        for i in 0..b.len() {
            if self.fixed[i] {
                b[i] = 0.0;
                x[i] = 0.0;
            }
        }
        let m = self.multigrid.matrix();
        let r = conjugate_gradients(
            |x, y| m.multiply(x, y),
            &self.multigrid,
            &b,
            &mut x,
            tolerance,
            2000,
            cancel,
        );
        for i in 0..x.len() {
            u[i] = if self.fixed[i] { held[i] } else { x[i] };
        }
        r
    }

    /// Force the supports put on the part, at held directions.
    pub fn reactions(&self, model: &Model, u: &[f64], force: &[f64]) -> Vec<f64> {
        let d = self.d;
        let mut f = model.internal(|_, _, e| times(&d, e), u);
        for i in 0..f.len() {
            f[i] = if self.fixed[i] { f[i] - force[i] } else { 0.0 };
        }
        f
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tet::mesh::fill;

    pub fn bar(size: [f64; 3], s: f64) -> Model {
        let f = move |x: [f64; 3]| {
            (0..3)
                .map(|a| x[a].min(size[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        Model::new(&fill([0.0; 3], size, s, &f))
    }
    fn fix(m: &Model, f: impl Fn([f64; 3]) -> [bool; 3]) -> Vec<bool> {
        m.points.iter().flat_map(|p| f(*p)).collect()
    }
    fn go(m: &Model, el: &Elastic, f: &[f64], tol: f64) -> Vec<f64> {
        let mut u = vec![0.0; m.dofs()];
        let r = el.solve(m, f, &mut u, tol, &AtomicBool::new(false));
        assert!(r.converged, "{r:?}");
        assert!(r.iterations < 80, "{r:?}");
        u
    }

    #[test]
    fn linear_and_quadratic_displacements_are_reproduced() {
        // u = quadratic field: strains are linear, so nodal strains must be exact everywhere.
        let m = bar([0.3, 0.2, 0.1], 0.05);
        let field = |p: [f64; 3]| {
            [
                0.1 * p[0] + 0.2 * p[1] * p[2] + 0.3 * p[0] * p[0],
                -0.2 * p[1] + 0.1 * p[0] * p[2],
                0.05 * p[2] + 0.4 * p[1] * p[1],
            ]
        };
        let u: Vec<f64> = m.points.iter().flat_map(|p| field(*p)).collect();
        let d = elasticity(1.0, 0.3);
        let s = m.corner_average(|t| m.elastic_stress(&d, &u, t));
        for (p, s) in m.points.iter().zip(&s) {
            let e = [
                0.1 + 0.6 * p[0],
                -0.2,
                0.05,
                0.2 * p[2] + 0.1 * p[2],
                0.1 * p[0] + 0.8 * p[1],
                0.2 * p[1],
            ];
            // yz shear: duy/dz + duz/dy; zx shear: duz/dx + dux/dz.
            let want = times(&d, &e);
            for k in 0..6 {
                assert!((s[k] - want[k]).abs() < 1e-10, "{k}: {} {}", s[k], want[k]);
            }
        }
    }

    #[test]
    fn bent_edges_follow_a_sphere_and_pass_the_patch_test() {
        let f = |x: [f64; 3]| 1.0 - x.iter().map(|v| v * v).sum::<f64>().sqrt();
        let mut m = Model::new(&fill([-1.0; 3], [1.0; 3], 0.4, &f));
        let want = 4.0 / 3.0 * std::f64::consts::PI;
        let straight = (m.volume() / want - 1.0).abs();
        m.bend(&f);
        let bent = (m.volume() / want - 1.0).abs();
        assert!(bent < 0.06 * straight, "{bent} {straight}");
        // Constant strain stays exact on bent elements.
        let u: Vec<f64> = m
            .points
            .iter()
            .flat_map(|p| {
                [
                    0.1 * p[0] + 0.3 * p[1],
                    -0.2 * p[1],
                    0.05 * p[2] + 0.1 * p[0],
                ]
            })
            .collect();
        let d = elasticity(1.0, 0.3);
        let want = times(&d, &[0.1, -0.2, 0.05, 0.3, 0.0, 0.1]);
        for s in m.corner_average(|t| m.elastic_stress(&d, &u, t)) {
            for k in 0..6 {
                assert!((s[k] - want[k]).abs() < 1e-9, "{s:?}");
            }
        }
        let weight: f64 = m.body_force(2.0, |_| [1.0, 0.0, 0.0]).iter().sum();
        assert!((weight / (2.0 * m.volume()) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn body_force_totals_and_moments_are_exact() {
        let m = bar([0.3, 0.2, 0.1], 0.05);
        let f = m.body_force(10.0, |x| [x[0], 0.0, 0.0]);
        let total: f64 = f.iter().step_by(3).sum();
        // Integral of x over the box times density.
        assert!((total - 10.0 * 0.3 * 0.3 / 2.0 * 0.02).abs() < 1e-12);
        let moment: f64 = m
            .points
            .iter()
            .zip(f.chunks(3))
            .map(|(p, f)| p[0] * f[0])
            .sum();
        assert!((moment - 10.0 * 0.3f64.powi(3) / 3.0 * 0.02).abs() < 1e-12);
    }

    #[test]
    fn cantilever_matches_beam_theory_and_reactions_balance() {
        let (l, t) = (0.4, 0.04);
        let m = bar([l, t, t], 0.02);
        let el = Elastic::new(&m, 210e9, 0.3, fix(&m, |p| [p[0] < 1e-9; 3]));
        let mut f = vec![0.0; m.dofs()];
        let end = m.faces_in([l, 0.0, 0.0], [l, t, t], 0.01);
        let area: f64 = end.iter().map(|i| m.faces[*i].area).sum();
        assert!((area - t * t).abs() < 1e-12);
        m.traction(&mut f, &end, |_| [0.0, -1000.0 / area, 0.0]);
        let u = go(&m, &el, &f, 1e-10);
        let tip = m
            .points
            .iter()
            .enumerate()
            .filter(|(_, p)| p[0] > l - 1e-9)
            .map(|(n, _)| -u[3 * n + 1])
            .fold(0.0, f64::max);
        let i = t.powi(4) / 12.0;
        let g = 210e9 / 2.6;
        let want = 1000.0 * l.powi(3) / (3.0 * 210e9 * i) + 1000.0 * l / (5.0 / 6.0 * g * t * t);
        assert!((tip / want - 1.0).abs() < 0.01, "{tip} {want}");
        let r = el.reactions(&m, &u, &f);
        let up: f64 = r.iter().skip(1).step_by(3).sum();
        assert!((up - 1000.0).abs() < 1e-4, "{up}");
        // Bending stress half way along.
        let s = m.corner_average(|t| m.elastic_stress(&el.d, &u, t));
        let top = m
            .points
            .iter()
            .zip(&s)
            .filter(|(p, _)| (p[0] - 0.2).abs() < 1e-9 && p[1] > t - 1e-9)
            .map(|(_, s)| s[0])
            .fold(0.0, f64::max);
        let bend = 1000.0 * 0.2 * (t / 2.0) / i;
        assert!((top / bend - 1.0).abs() < 0.02, "{top} {bend}");
    }

    #[test]
    fn prescribed_stretch_gives_uniaxial_stress() {
        let m = bar([0.2, 0.1, 0.1], 0.05);
        let el = Elastic::new(
            &m,
            1e9,
            0.3,
            fix(&m, |p| {
                let end = p[0] < 1e-9 || p[0] > 0.2 - 1e-9;
                [end, p[1] < 1e-9, p[2] < 1e-9]
            }),
        );
        let mut u = vec![0.0; m.dofs()];
        for (n, p) in m.points.iter().enumerate() {
            if p[0] > 0.2 - 1e-9 {
                u[3 * n] = 1e-3;
            }
        }
        let r = el.solve(
            &m,
            &vec![0.0; m.dofs()],
            &mut u,
            1e-11,
            &AtomicBool::new(false),
        );
        assert!(r.converged);
        let s = m.corner_average(|t| m.elastic_stress(&el.d, &u, t));
        for s in s {
            assert!((s[0] - 5e6).abs() < 10.0 && s[1].abs() < 10.0 && s[3].abs() < 10.0);
        }
    }

    #[test]
    fn a_long_slender_bar_still_solves_quickly() {
        let m = bar([2.0, 0.05, 0.05], 0.025);
        let el = Elastic::new(&m, 70e9, 0.33, fix(&m, |p| [p[0] < 1e-9; 3]));
        let f = m.body_force(2700.0, |_| [0.0, -9.81, 0.0]);
        go(&m, &el, &f, 1e-7);
    }

    #[test]
    fn multigrid_keeps_iterations_low_on_a_finer_mesh() {
        // About 120,000 unknowns: 16 iterations with smoothed groups, over 40 without.
        let m = bar([0.4, 0.1, 0.1], 0.0125);
        let el = Elastic::new(&m, 70e9, 0.33, fix(&m, |p| [p[0] < 1e-9; 3]));
        let f = m.body_force(2700.0, |_| [0.0, -9.81, 0.0]);
        let mut u = vec![0.0; m.dofs()];
        let r = el.solve(&m, &f, &mut u, 1e-8, &AtomicBool::new(false));
        assert!(r.converged && r.iterations <= 25, "{r:?}");
    }

    #[test]
    fn edge_middles_never_jump_to_a_far_surface() {
        // Mesh of a radius-1 ball bent towards a radius-1.25 ball: every outer middle is a
        // quarter away, far more than 0.15 of an edge, so nothing may move.
        let f = |x: [f64; 3]| 1.0 - x.iter().map(|v| v * v).sum::<f64>().sqrt();
        let mut m = Model::new(&fill([-1.0; 3], [1.0; 3], 0.4, &f));
        let before = m.points.clone();
        m.bend(&|x| 0.25 + f(x));
        for t in &m.tets {
            for k in 0..6 {
                let [i, j] = EDGES[k];
                let (p, q) = (before[t[i] as usize], before[t[j] as usize]);
                let edge = (0..3).map(|a| (p[a] - q[a]).powi(2)).sum::<f64>().sqrt();
                let (now, was) = (m.points[t[4 + k] as usize], before[t[4 + k] as usize]);
                let moved = (0..3)
                    .map(|a| (now[a] - was[a]).powi(2))
                    .sum::<f64>()
                    .sqrt();
                assert!(moved <= 0.15 * edge, "{moved} {edge}");
            }
        }
    }
}
