//! Tetrahedra that follow a surface: a body-centred lattice, snapped and cut where the field
//! changes sign (after Labelle and Shewchuk 2007, isosurface stuffing).
use crate::surface::Surface;
use rayon::prelude::*;
use std::collections::HashMap;

/// Lattice points closer than these shares of an edge to the surface are moved onto it.
const SNAP_LONG: f64 = 0.24999;
const SNAP_SHORT: f64 = 0.41189;

#[derive(Clone, Debug, Default)]
pub struct TetMesh {
    pub points: Vec<[f64; 3]>,
    /// Positive volume: the fourth corner is on the side the first three turn anticlockwise to.
    pub tets: Vec<[u32; 4]>,
    /// Lattice spacing, m.
    pub spacing: f64,
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn volume(p: [[f64; 3]; 4]) -> f64 {
    dot(cross(sub(p[1], p[0]), sub(p[2], p[0])), sub(p[3], p[0])) / 6.0
}

struct Lattice {
    n: [usize; 3],
    origin: [f64; 3],
    s: [f64; 3],
}

impl Lattice {
    fn corners(&self) -> usize {
        (self.n[0] + 1) * (self.n[1] + 1) * (self.n[2] + 1)
    }
    fn corner(&self, p: [usize; 3]) -> u32 {
        (p[0] + (self.n[0] + 1) * (p[1] + (self.n[1] + 1) * p[2])) as u32
    }
    fn centre(&self, p: [usize; 3]) -> u32 {
        (self.corners() + p[0] + self.n[0] * (p[1] + self.n[1] * p[2])) as u32
    }
    fn total(&self) -> usize {
        self.corners() + self.n[0] * self.n[1] * self.n[2]
    }
    fn place(&self, id: usize) -> ([usize; 3], bool) {
        let c = self.corners();
        let (i, m) = if id < c {
            (id, [self.n[0] + 1, self.n[1] + 1])
        } else {
            (id - c, [self.n[0], self.n[1]])
        };
        ([i % m[0], i / m[0] % m[1], i / (m[0] * m[1])], id >= c)
    }
    fn position(&self, id: usize) -> [f64; 3] {
        let (p, mid) = self.place(id);
        let o = if mid { 0.5 } else { 0.0 };
        std::array::from_fn(|a| self.origin[a] + self.s[a] * (p[a] as f64 + o))
    }
    /// Joined lattice points, and whether the joint is a long edge.
    fn neighbours(&self, id: usize, mut f: impl FnMut(u32, bool)) {
        let (p, mid) = self.place(id);
        let top = |a: usize| if mid { self.n[a] - 1 } else { self.n[a] };
        let at = |q: [usize; 3]| {
            if mid {
                self.centre(q)
            } else {
                self.corner(q)
            }
        };
        for a in 0..3 {
            if p[a] > 0 {
                let mut q = p;
                q[a] -= 1;
                f(at(q), true);
            }
            if p[a] < top(a) {
                let mut q = p;
                q[a] += 1;
                f(at(q), true);
            }
        }
        for c in 0..8usize {
            let bit = |a: usize| c >> a & 1;
            if mid {
                f(self.corner(std::array::from_fn(|a| p[a] + bit(a))), false);
            } else if (0..3).all(|a| p[a] >= bit(a) && p[a] - bit(a) < self.n[a]) {
                f(self.centre(std::array::from_fn(|a| p[a] - bit(a))), false);
            }
        }
    }
}

/// Point where the field is zero between `a` (positive) and `b` (negative).
fn crossing(
    field: &(dyn Fn([f64; 3]) -> f64 + Sync),
    a: [f64; 3],
    b: [f64; 3],
    fa: f64,
    fb: f64,
) -> f64 {
    let (mut lo, mut hi, mut flo, mut fhi) = (0.0, 1.0, fa, fb);
    let mut t = 0.5;
    for _ in 0..8 {
        // False position, pulled towards the middle when it stalls at one end.
        let u = flo / (flo - fhi);
        t = lo + (hi - lo) * u.clamp(0.05, 0.95);
        let v = field(std::array::from_fn(|i| a[i] + t * (b[i] - a[i])));
        if v.abs() < 1e-9 * (fa - fb) {
            break;
        }
        if v > 0.0 {
            lo = t;
            flo = v;
        } else {
            hi = t;
            fhi = v;
        }
    }
    t
}

/// Fills the region where `field > 0` inside the box. The spacing is stretched a little along
/// each axis so the box is a whole number of steps; its faces and edges come out exact.
pub fn fill(
    lo: [f64; 3],
    hi: [f64; 3],
    spacing: f64,
    field: &(dyn Fn([f64; 3]) -> f64 + Sync),
) -> TetMesh {
    let steps = |a: usize| (((hi[a] - lo[a]) / spacing).round() as usize).max(1);
    let size = |a: usize| (hi[a] - lo[a]) / steps(a) as f64;
    let l = Lattice {
        // One empty layer all round.
        n: std::array::from_fn(|a| steps(a) + 2),
        origin: std::array::from_fn(|a| lo[a] - size(a)),
        s: std::array::from_fn(size),
    };
    let total = l.total();
    let mut points: Vec<[f64; 3]> = (0..total).into_par_iter().map(|i| l.position(i)).collect();
    let tiny = 1e-6 * spacing;
    let mut value: Vec<f64> = points
        .par_iter()
        .map(|p| {
            let v = field(*p);
            // Close enough to count as on the surface.
            if v.abs() < tiny {
                0.0
            } else {
                v
            }
        })
        .collect();
    // Cut points of every edge that changes sign, as the share of the way from the solid end.
    let cuts: Vec<((u32, u32), f64)> = (0..total)
        .into_par_iter()
        .flat_map_iter(|i| {
            let mut out = vec![];
            if value[i] > 0.0 {
                l.neighbours(i, |j, _| {
                    let j = j as usize;
                    if value[j] < 0.0 {
                        let t = crossing(field, points[i], points[j], value[i], value[j]);
                        out.push(((i as u32, j as u32), t));
                    }
                });
            }
            out
        })
        .collect();
    let mut cut: HashMap<(u32, u32), f64> = cuts.into_iter().collect();
    // Snap in a fixed order so a mesh is always the same.
    let mut near: Vec<u32> = cut.keys().flat_map(|k| [k.0, k.1]).collect();
    near.sort_unstable();
    near.dedup();
    let start = points.clone();
    for id in near {
        let i = id as usize;
        if value[i] == 0.0 {
            continue;
        }
        let mut best: Option<(f64, [f64; 3])> = None;
        l.neighbours(i, |j, long| {
            let key = if value[i] > 0.0 { (id, j) } else { (j, id) };
            if value[j as usize] == 0.0 {
                return;
            }
            let Some(&t) = cut.get(&key) else { return };
            let mine = if value[i] > 0.0 { t } else { 1.0 - t };
            let (limit, length) = if long {
                (SNAP_LONG, 1.0)
            } else {
                (SNAP_SHORT, 0.75f64.sqrt())
            };
            if mine < limit && best.is_none_or(|(d, _)| mine * length < d) {
                let (a, b) = (start[i], start[j as usize]);
                best = Some((
                    mine * length,
                    std::array::from_fn(|k| a[k] + mine * (b[k] - a[k])),
                ));
            }
        });
        if let Some((_, p)) = best {
            points[i] = p;
            value[i] = 0.0;
        }
    }
    cut.retain(|k, _| value[k.0 as usize] > 0.0 && value[k.1 as usize] < 0.0);
    let mut keys: Vec<(u32, u32)> = cut.keys().copied().collect();
    keys.sort_unstable();
    let mut cut_id: HashMap<(u32, u32), u32> = HashMap::with_capacity(keys.len());
    for k in keys {
        let t = cut[&k];
        let (a, b) = (points[k.0 as usize], points[k.1 as usize]);
        cut_id.insert(k, points.len() as u32);
        points.push(std::array::from_fn(|i| a[i] + t * (b[i] - a[i])));
    }

    let tets: Vec<[u32; 4]> = (0..l.n[2])
        .into_par_iter()
        .flat_map_iter(|k| {
            let mut out = vec![];
            for j in 0..l.n[1] {
                for i in 0..l.n[0] {
                    let c = [i, j, k];
                    for a in 0..3 {
                        if c[a] + 1 >= l.n[a] {
                            continue;
                        }
                        let mut d = c;
                        d[a] += 1;
                        let (m, n) = (l.centre(c), l.centre(d));
                        let (u, v) = ((a + 1) % 3, (a + 2) % 3);
                        let corner = |x: usize, y: usize| {
                            let mut p = d;
                            p[u] += x;
                            p[v] += y;
                            l.corner(p)
                        };
                        let ring = [corner(0, 0), corner(1, 0), corner(1, 1), corner(0, 1)];
                        for e in 0..4 {
                            // n is ahead of m along `a`, ring turns anticlockwise about `a`.
                            let t = [m, ring[e], ring[(e + 1) % 4], n];
                            clip(t, &value, &cut_id, field, &points, &mut out);
                        }
                    }
                }
            }
            out
        })
        .collect();
    let mut mesh = TetMesh {
        points,
        tets,
        spacing,
    };
    mesh.tidy();
    mesh
}

fn clip(
    t: [u32; 4],
    value: &[f64],
    cut: &HashMap<(u32, u32), u32>,
    field: &(dyn Fn([f64; 3]) -> f64 + Sync),
    points: &[[f64; 3]],
    out: &mut Vec<[u32; 4]>,
) {
    let v = t.map(|i| value[i as usize]);
    let pos: Vec<usize> = (0..4).filter(|&i| v[i] > 0.0).collect();
    let neg: Vec<usize> = (0..4).filter(|&i| v[i] < 0.0).collect();
    let zero: Vec<usize> = (0..4).filter(|&i| v[i] == 0.0).collect();
    if neg.is_empty() {
        let keep = !pos.is_empty() || {
            let c = std::array::from_fn(|a| {
                t.iter().map(|i| points[*i as usize][a]).sum::<f64>() / 4.0
            });
            field(c) > 0.0
        };
        if keep {
            out.push(t);
        }
        return;
    }
    if pos.is_empty() {
        return;
    }
    let between = |p: usize, n: usize| cut[&(t[p], t[n])];
    let mut add = |q: [u32; 4]| {
        // Orientation is set from the geometry, as corners were reordered.
        let p = q.map(|i| points[i as usize]);
        out.push(if volume(p) < 0.0 {
            [q[0], q[2], q[1], q[3]]
        } else {
            q
        });
    };
    match (pos.len(), neg.len(), zero.len()) {
        (1, _, _) => {
            let mut q = t;
            for &n in &neg {
                q[n] = between(pos[0], n);
            }
            add(q);
        }
        (2, 1, 1) => {
            let quad = [
                t[pos[0]],
                t[pos[1]],
                between(pos[1], neg[0]),
                between(pos[0], neg[0]),
            ];
            for tri in split(quad) {
                add([tri[0], tri[1], tri[2], t[zero[0]]]);
            }
        }
        (2, 2, 0) => prism(
            [
                t[pos[0]],
                between(pos[0], neg[0]),
                between(pos[0], neg[1]),
                t[pos[1]],
                between(pos[1], neg[0]),
                between(pos[1], neg[1]),
            ],
            &mut add,
        ),
        (3, 1, 0) => prism(
            [
                t[pos[0]],
                t[pos[1]],
                t[pos[2]],
                between(pos[0], neg[0]),
                between(pos[1], neg[0]),
                between(pos[2], neg[0]),
            ],
            &mut add,
        ),
        _ => unreachable!("every sign pattern is listed"),
    }
}

/// Splits a quad along the diagonal at its smallest number, so neighbours agree.
fn split(q: [u32; 4]) -> [[u32; 3]; 2] {
    let s = (0..4).min_by_key(|&i| q[i]).unwrap();
    let r: [u32; 4] = std::array::from_fn(|i| q[(s + i) % 4]);
    [[r[0], r[1], r[2]], [r[0], r[2], r[3]]]
}

/// Prism with ends (0,1,2) and (3,4,5); `i` is joined to `i + 3`.
fn prism(p: [u32; 6], add: &mut impl FnMut([u32; 4])) {
    let s = (0..6).min_by_key(|&i| p[i]).unwrap();
    // Turn it so the smallest number is corner 0.
    let order: [usize; 6] = match s {
        0 => [0, 1, 2, 3, 4, 5],
        1 => [1, 2, 0, 4, 5, 3],
        2 => [2, 0, 1, 5, 3, 4],
        3 => [3, 4, 5, 0, 1, 2],
        4 => [4, 5, 3, 1, 2, 0],
        _ => [5, 3, 4, 2, 0, 1],
    };
    let p = order.map(|i| p[i]);
    // Both quads at corner 0 are cut there; only the far quad (1,2,5,4) has a choice.
    add([p[0], p[3], p[4], p[5]]);
    for tri in split([p[1], p[2], p[5], p[4]]) {
        add([p[0], tri[0], tri[1], tri[2]]);
    }
}

impl TetMesh {
    /// Drops unused points and numbers the rest in the order they are used.
    fn tidy(&mut self) {
        let mut id = vec![u32::MAX; self.points.len()];
        let mut points = vec![];
        for t in &mut self.tets {
            for i in t {
                let slot = &mut id[*i as usize];
                if *slot == u32::MAX {
                    *slot = points.len() as u32;
                    points.push(self.points[*i as usize]);
                }
                *i = *slot;
            }
        }
        self.points = points;
    }

    pub fn corners(&self, t: usize) -> [[f64; 3]; 4] {
        self.tets[t].map(|i| self.points[i as usize])
    }

    pub fn volume(&self) -> f64 {
        (0..self.tets.len()).map(|t| volume(self.corners(t))).sum()
    }

    /// Smallest and largest angle between faces, degrees.
    pub fn angles(&self) -> (f64, f64) {
        (0..self.tets.len())
            .into_par_iter()
            .map(|t| {
                let p = self.corners(t);
                let (mut lo, mut hi) = (180.0f64, 0.0f64);
                for (a, b, c, d) in [
                    (0, 1, 2, 3),
                    (0, 2, 1, 3),
                    (0, 3, 1, 2),
                    (1, 2, 0, 3),
                    (1, 3, 0, 2),
                    (2, 3, 0, 1),
                ] {
                    // Angle at edge a-b between the faces through c and d.
                    let e = sub(p[b], p[a]);
                    let n = cross(e, sub(p[c], p[a]));
                    let m = cross(e, sub(p[d], p[a]));
                    let cos = dot(n, m) / (dot(n, n) * dot(m, m)).sqrt().max(1e-300);
                    let v = cos.clamp(-1.0, 1.0).acos().to_degrees();
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
                (lo, hi)
            })
            .reduce(|| (180.0, 0.0), |a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// Outer faces, turned outwards: (tetrahedron, face corners).
    pub fn boundary(&self) -> Vec<(u32, [u32; 3])> {
        const FACES: [[usize; 3]; 4] = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]];
        let mut faces: Vec<([u32; 3], u32, u8)> = self
            .tets
            .par_iter()
            .enumerate()
            .flat_map_iter(|(t, c)| {
                FACES.iter().enumerate().map(move |(f, k)| {
                    let mut key = k.map(|i| c[i]);
                    key.sort_unstable();
                    (key, t as u32, f as u8)
                })
            })
            .collect();
        faces.par_sort_unstable();
        let mut out: Vec<(u32, [u32; 3])> = faces
            .chunk_by(|a, b| a.0 == b.0)
            .filter(|c| c.len() == 1)
            .map(|c| {
                let (_, t, f) = c[0];
                (t, FACES[f as usize].map(|i| self.tets[t as usize][i]))
            })
            .collect();
        out.sort_unstable();
        out
    }

    /// Outer surface with its own numbering, and the mesh point of each surface point.
    pub fn surface(&self) -> (Surface, Vec<u32>) {
        let mut id = vec![u32::MAX; self.points.len()];
        let mut from = vec![];
        let mut s = Surface::default();
        for (_, f) in self.boundary() {
            s.triangles.push(f.map(|i| {
                let slot = &mut id[i as usize];
                if *slot == u32::MAX {
                    *slot = from.len() as u32;
                    from.push(i);
                    s.points.push(self.points[i as usize].map(|v| v as f32));
                    s.cell.push(0);
                }
                *slot
            }));
        }
        (s, from)
    }

    /// Number of the piece each tetrahedron belongs to (joined through faces or points), and
    /// how many pieces there are.
    pub fn pieces(&self) -> (Vec<u32>, usize) {
        let mut parent: Vec<u32> = (0..self.points.len() as u32).collect();
        fn root(p: &mut [u32], mut i: u32) -> u32 {
            while p[i as usize] != i {
                p[i as usize] = p[p[i as usize] as usize];
                i = p[i as usize];
            }
            i
        }
        for t in &self.tets {
            let a = root(&mut parent, t[0]);
            for &i in &t[1..] {
                let b = root(&mut parent, i);
                parent[b as usize] = a;
            }
        }
        let mut name = HashMap::new();
        let of: Vec<u32> = self
            .tets
            .iter()
            .map(|t| {
                let r = root(&mut parent, t[0]);
                let next = name.len() as u32;
                *name.entry(r).or_insert(next)
            })
            .collect();
        (of, name.len())
    }

    /// Keeps the tetrahedra for which `keep` is true.
    pub fn retain(&mut self, keep: impl Fn(usize) -> bool) {
        let mut i = 0;
        self.tets.retain(|_| {
            i += 1;
            keep(i - 1)
        });
        self.tidy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(m: &TetMesh) {
        for t in 0..m.tets.len() {
            assert!(volume(m.corners(t)) > 0.0);
        }
        let (s, _) = m.surface();
        let r = s.check();
        assert_eq!((r.open_edges, r.degenerate), (0, 0));
        assert!((r.volume / m.volume() - 1.0).abs() < 1e-4);
    }

    #[test]
    fn box_is_exact_with_sharp_edges() {
        let size = [0.2, 0.1, 0.05];
        let f = move |x: [f64; 3]| {
            (0..3)
                .map(|a| x[a].min(size[a] - x[a]))
                .fold(f64::INFINITY, f64::min)
        };
        let m = fill([0.0; 3], size, 0.0125, &f);
        check(&m);
        assert!((m.volume() / 1e-3 - 1.0).abs() < 1e-9, "{}", m.volume());
        let (lo, hi) = m.angles();
        assert!(lo > 25.0 && hi < 125.0, "{lo} {hi}");
    }

    #[test]
    fn sphere_converges_with_good_angles() {
        let f = |x: [f64; 3]| 1.0 - dot(x, x).sqrt();
        let want = 4.0 / 3.0 * std::f64::consts::PI;
        let mut last = 1.0;
        for s in [0.4, 0.2, 0.1] {
            let m = fill([-1.03; 3], [1.01; 3], s, &f);
            check(&m);
            let (lo, hi) = m.angles();
            assert!(lo > 8.0 && hi < 166.0, "{lo} {hi}");
            let err = (m.volume() / want - 1.0).abs();
            assert!(err < 0.35 * last, "{err} {last}");
            last = err;
        }
        assert!(last < 5e-3);
    }

    #[test]
    fn rough_fields_stay_closed_and_positive() {
        for seed in 0..6 {
            let k = 1.7 + 0.4 * seed as f64;
            let f = move |x: [f64; 3]| {
                let w = (k * x[0] + 0.3).sin()
                    + (1.3 * k * x[1]).cos() * (k * x[2]).sin()
                    + (2.1 * k * (x[0] - x[2])).sin() * 0.5;
                (w + 0.2).min(1.9 - x.iter().fold(0.0f64, |m, v| m.max(v.abs())))
            };
            let m = fill([-2.0; 3], [2.0; 3], 0.23, &f);
            check(&m);
            assert!(m.angles().0 > 3.0, "{:?}", m.angles());
        }
    }

    /// The diagonal a set of tetrahedra puts across quad (a, b, c, d), as a sorted pair.
    fn diagonal(tets: &[[u32; 4]], q: [u32; 4]) -> [u32; 2] {
        let has = |x: u32, y: u32| tets.iter().any(|t| t.contains(&x) && t.contains(&y));
        let (one, two) = (has(q[0], q[2]), has(q[1], q[3]));
        assert!(one != two, "quad {q:?} must be cut once");
        let d = if one { [q[0], q[2]] } else { [q[1], q[3]] };
        [d[0].min(d[1]), d[0].max(d[1])]
    }

    #[test]
    fn neighbours_cut_shared_quads_the_same_way() {
        // A quad face is shared by two cut cells: a prism on one side, and another prism or a
        // split pyramid on the other. Both must pick the diagonal from the numbers alone.
        let mut seed = 7u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (seed >> 33) as u32
        };
        for _ in 0..500 {
            let p: [u32; 6] = std::array::from_fn(|_| next() % 1000);
            if (0..6).any(|i| (i + 1..6).any(|j| p[i] == p[j])) {
                continue;
            }
            let mut tets = vec![];
            prism(p, &mut |t| tets.push(t));
            assert_eq!(tets.len(), 3);
            for q in [[0, 1, 4, 3], [1, 2, 5, 4], [2, 0, 3, 5]] {
                let quad = q.map(|i| p[i]);
                let s = split(quad);
                let want = [s[0][0].min(s[0][2]), s[0][0].max(s[0][2])];
                assert_eq!(diagonal(&tets, quad), want, "prism {p:?}");
            }
        }
    }

    #[test]
    fn pieces_are_counted() {
        let f = |x: [f64; 3]| {
            let d = |c: f64| 0.7 - ((x[0] - c).powi(2) + x[1] * x[1] + x[2] * x[2]).sqrt();
            d(-1.0).max(d(1.0))
        };
        let mut m = fill([-2.0, -1.0, -1.0], [2.0, 1.0, 1.0], 0.2, &f);
        let (of, n) = m.pieces();
        assert_eq!(n, 2);
        m.retain(|t| of[t] == 0);
        assert_eq!(m.pieces().1, 1);
        check(&m);
    }
}
