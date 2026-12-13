//! Imported parts: reading STL and OBJ files, checking them, and deciding which points are
//! inside. A part is a closed surface of triangles; the solid is what it encloses.
use rayon::prelude::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::sync::{Arc, OnceLock};

pub type Tri = [[f64; 3]; 3];

#[derive(Clone, Debug, PartialEq)]
pub enum MeshError {
    Empty,
    Unreadable(String),
    /// A face points at a vertex that does not exist (OBJ), at this line.
    BadIndex(usize),
    TooBig(usize),
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("The file has no triangles."),
            Self::Unreadable(m) => write!(f, "The file could not be read: {m}"),
            Self::BadIndex(line) => write!(f, "Line {line} uses a vertex that does not exist."),
            Self::TooBig(n) => write!(
                f,
                "The file has {n} triangles; the limit is {MAX_TRIANGLES}. Simplify it first."
            ),
        }
    }
}
impl std::error::Error for MeshError {}

pub const MAX_TRIANGLES: usize = 2_000_000;

/// Reads binary or text STL, or OBJ, by content (the name only breaks a tie).
pub fn read(bytes: &[u8], name: &str) -> Result<Vec<Tri>, MeshError> {
    let lower = name.to_lowercase();
    let tris = if lower.ends_with(".obj") {
        obj(&String::from_utf8_lossy(bytes))?
    } else if binary_stl_size(bytes) {
        stl_binary(bytes)
    } else {
        stl_text(&String::from_utf8_lossy(bytes))?
    };
    let tris: Vec<Tri> = tris.into_iter().filter(|t| area(t) > 0.0).collect();
    if tris.is_empty() {
        return Err(MeshError::Empty);
    }
    if tris.len() > MAX_TRIANGLES {
        return Err(MeshError::TooBig(tris.len()));
    }
    Ok(tris)
}

/// A binary STL's length is fixed by the count in its header.
fn binary_stl_size(b: &[u8]) -> bool {
    if b.len() < 84 {
        return false;
    }
    let n = u32::from_le_bytes([b[80], b[81], b[82], b[83]]) as usize;
    b.len() == 84 + 50 * n || (b.len() > 84 + 50 * n && !b.starts_with(b"solid"))
}

fn stl_binary(b: &[u8]) -> Vec<Tri> {
    let n = u32::from_le_bytes([b[80], b[81], b[82], b[83]]) as usize;
    let f = |o: usize| f32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as f64;
    (0..n)
        .filter(|i| 84 + 50 * i + 50 <= b.len())
        .map(|i| {
            let o = 84 + 50 * i + 12;
            std::array::from_fn(|v| std::array::from_fn(|a| f(o + 12 * v + 4 * a)))
        })
        .collect()
}

fn numbers<const N: usize>(words: &[&str]) -> Option<[f64; N]> {
    if words.len() < N {
        return None;
    }
    let mut out = [0.0f64; N];
    for (o, w) in out.iter_mut().zip(words) {
        *o = w.parse().ok()?;
        if !o.is_finite() {
            return None;
        }
    }
    Some(out)
}

fn stl_text(t: &str) -> Result<Vec<Tri>, MeshError> {
    let mut v = vec![];
    for (i, line) in t.lines().enumerate() {
        let w: Vec<&str> = line.split_whitespace().collect();
        if w.first() == Some(&"vertex") {
            let p = numbers::<3>(&w[1..])
                .ok_or_else(|| MeshError::Unreadable(format!("line {} is not a vertex", i + 1)))?;
            v.push(p);
        }
    }
    if v.is_empty() {
        return Err(MeshError::Unreadable(
            "no triangles found; is this an STL file?".into(),
        ));
    }
    Ok(v.as_chunks::<3>().0.to_vec())
}

fn obj(t: &str) -> Result<Vec<Tri>, MeshError> {
    let mut v: Vec<[f64; 3]> = vec![];
    let mut tris = vec![];
    for (i, line) in t.lines().enumerate() {
        let w: Vec<&str> = line.split_whitespace().collect();
        match w.first() {
            Some(&"v") => {
                v.push(numbers::<3>(&w[1..]).ok_or_else(|| {
                    MeshError::Unreadable(format!("line {} is not a vertex", i + 1))
                })?)
            }
            Some(&"f") => {
                let mut idx = vec![];
                for part in &w[1..] {
                    let first = part.split('/').next().unwrap_or("");
                    let k: i64 = first.parse().map_err(|_| MeshError::BadIndex(i + 1))?;
                    // 1 is the first vertex; -1 is the latest one.
                    let at = if k > 0 { k - 1 } else { v.len() as i64 + k };
                    if at < 0 || at >= v.len() as i64 {
                        return Err(MeshError::BadIndex(i + 1));
                    }
                    idx.push(at as usize);
                }
                // Polygons become fans of triangles.
                for j in 1..idx.len().saturating_sub(1) {
                    tris.push([v[idx[0]], v[idx[j]], v[idx[j + 1]]]);
                }
            }
            _ => {}
        }
    }
    Ok(tris)
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn area(t: &Tri) -> f64 {
    let c = cross(sub(t[1], t[0]), sub(t[2], t[0]));
    0.5 * dot(c, c).sqrt()
}

pub fn bounds(tris: &[Tri]) -> ([f64; 3], [f64; 3]) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in tris.iter().flatten() {
        for a in 0..3 {
            lo[a] = lo[a].min(p[a]);
            hi[a] = hi[a].max(p[a]);
        }
    }
    (lo, hi)
}

/// Signed volume enclosed (positive when the faces point outwards).
pub fn volume(tris: &[Tri]) -> f64 {
    tris.iter()
        .map(|t| dot(t[0], cross(t[1], t[2])) / 6.0)
        .sum()
}

/// What a check of the surface found.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub triangles: usize,
    /// Edges used by only one triangle: holes in the surface.
    pub open_edges: usize,
    /// Edges used by more than two triangles.
    pub shared_edges: usize,
    /// Edges both neighbours walk in the same direction: a face turned inside out.
    pub flipped_edges: usize,
    pub size: [f64; 3],
    pub volume: f64,
}

impl Check {
    pub fn closed(&self) -> bool {
        self.open_edges == 0 && self.shared_edges == 0
    }
    /// Warnings in plain words; empty when the surface is clean.
    pub fn warnings(&self) -> Vec<String> {
        let mut w = vec![];
        if self.open_edges > 0 {
            w.push(format!(
                "The surface has {} open edges (holes). Inside is decided by a vote of three directions, so small holes are tolerated, but check the result.",
                self.open_edges
            ));
        }
        if self.shared_edges > 0 {
            w.push(format!(
                "{} edges are shared by more than two faces (touching or overlapping bodies).",
                self.shared_edges
            ));
        }
        if self.flipped_edges > 0 {
            w.push(format!(
                "{} edges join faces that point opposite ways; inside and outside are still found by counting crossings.",
                self.flipped_edges
            ));
        }
        w
    }
}

pub fn check(tris: &[Tri]) -> Check {
    use std::collections::HashMap;
    // Points closer than a millionth of the size are the same point.
    let (lo, hi) = bounds(tris);
    let size = [0, 1, 2].map(|a| hi[a] - lo[a]);
    let tol = size.iter().fold(0.0f64, |m, v| m.max(*v)) * 1e-6;
    let key = |p: [f64; 3]| p.map(|v| ((v / tol.max(1e-300)).round()) as i64);
    let mut edges: HashMap<([i64; 3], [i64; 3]), (u32, i32)> = HashMap::new();
    for t in tris {
        for k in 0..3 {
            let (a, b) = (key(t[k]), key(t[(k + 1) % 3]));
            if a == b {
                continue;
            }
            let (e, dir) = if a < b { ((a, b), 1) } else { ((b, a), -1) };
            let s = edges.entry(e).or_insert((0, 0));
            s.0 += 1;
            s.1 += dir;
        }
    }
    let mut c = Check {
        triangles: tris.len(),
        open_edges: 0,
        shared_edges: 0,
        flipped_edges: 0,
        size,
        volume: volume(tris).abs(),
    };
    for (n, d) in edges.values() {
        match n {
            1 => c.open_edges += 1,
            2 if *d != 0 => c.flipped_edges += 1,
            2 => {}
            _ => c.shared_edges += 1,
        }
    }
    c
}

/// Crossings of the line along axis `a` through (u, v) in the other two axes (in order).
/// Returns the positions along `a`, sorted.
fn crossings(tris: &[Tri], list: &[u32], a: usize, u: f64, v: f64) -> Vec<(f64, u32)> {
    let (b, c) = ((a + 1) % 3, (a + 2) % 3);
    let (b, c) = (b.min(c), b.max(c));
    let mut out = vec![];
    for &i in list {
        let t = &tris[i as usize];
        // Barycentric coordinates of (u, v) in the triangle projected on the (b, c) plane.
        let (p0, p1, p2) = (t[0], t[1], t[2]);
        let d = (p1[b] - p0[b]) * (p2[c] - p0[c]) - (p2[b] - p0[b]) * (p1[c] - p0[c]);
        if d.abs() < 1e-300 {
            continue; // edge-on
        }
        let w1 = ((u - p0[b]) * (p2[c] - p0[c]) - (p2[b] - p0[b]) * (v - p0[c])) / d;
        let w2 = ((p1[b] - p0[b]) * (v - p0[c]) - (u - p0[b]) * (p1[c] - p0[c])) / d;
        let w0 = 1.0 - w1 - w2;
        if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
            out.push((w0 * p0[a] + w1 * p1[a] + w2 * p2[a], i));
        }
    }
    out.sort_by(|x, y| x.0.total_cmp(&y.0));
    out
}

/// Triangles binned on a regular grid over the plane across axis `a`.
struct Bins {
    a: usize,
    lo: [f64; 2],
    cell: [f64; 2],
    n: [usize; 2],
    lists: Vec<Vec<u32>>,
}

impl Bins {
    fn new(tris: &[Tri], a: usize) -> Self {
        let (lo3, hi3) = bounds(tris);
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        let (b, c) = (b.min(c), b.max(c));
        let side = (tris.len() as f64).sqrt().clamp(1.0, 256.0) as usize;
        let lo = [lo3[b], lo3[c]];
        let span = [(hi3[b] - lo3[b]).max(1e-12), (hi3[c] - lo3[c]).max(1e-12)];
        let n = [side, side];
        let cell = [span[0] / side as f64, span[1] / side as f64];
        let mut lists = vec![vec![]; side * side];
        for (i, t) in tris.iter().enumerate() {
            let r = |k: usize, axis: usize| {
                let (mn, mx) = t
                    .iter()
                    .fold((f64::INFINITY, f64::NEG_INFINITY), |(m, x), p| {
                        (m.min(p[axis]), x.max(p[axis]))
                    });
                let f = |x: f64| (((x - lo[k]) / cell[k]).floor().max(0.0) as usize).min(n[k] - 1);
                (f(mn), f(mx))
            };
            let ((b0, b1), (c0, c1)) = (r(0, b), r(1, c));
            for j in c0..=c1 {
                for k in b0..=b1 {
                    lists[k + n[0] * j].push(i as u32);
                }
            }
        }
        Self {
            a,
            lo,
            cell,
            n,
            lists,
        }
    }

    fn list(&self, u: f64, v: f64) -> &[u32] {
        let f = |x: f64, k: usize| {
            let q = ((x - self.lo[k]) / self.cell[k]).floor();
            if q < 0.0 || q >= self.n[k] as f64 {
                None
            } else {
                Some(q as usize)
            }
        };
        match (f(u, 0), f(v, 1)) {
            (Some(i), Some(j)) => &self.lists[i + self.n[0] * j],
            _ => &[],
        }
    }
}

/// The smooth face around `seed`: the triangle nearest the point, and every triangle reached
/// from it across edges where the faces turn by less than `angle` degrees. A cylinder's side is
/// one face; its flat ends, 90 degrees away, are not part of it. `spread` also keeps out faces
/// turned further than that from the first one, for parts of a smooth surface.
pub fn patch(tris: &[Tri], seed: [f64; 3], angle: f64, spread: f64) -> Vec<usize> {
    if tris.is_empty() {
        return vec![];
    }
    Adjacency::new(tris).patch(tris, nearest(tris, seed), angle, spread)
}

/// The triangle nearest `p` (0 when there are none).
pub fn nearest(tris: &[Tri], p: [f64; 3]) -> usize {
    (0..tris.len())
        .min_by(|a, b| distance(p, &tris[*a]).total_cmp(&distance(p, &tris[*b])))
        .unwrap_or(0)
}

/// Which triangles share each edge of a surface, found once for many [`Adjacency::patch`]
/// queries on the same triangles.
#[derive(Clone, Debug, Default)]
pub struct Adjacency {
    /// For each triangle and each of its edges, the other triangles on that edge.
    next: Vec<[Vec<u32>; 3]>,
}

impl Adjacency {
    pub fn new(tris: &[Tri]) -> Self {
        use std::collections::HashMap;
        if tris.is_empty() {
            return Self::default();
        }
        let (lo, hi) = bounds(tris);
        let size = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max);
        let tol = (size * 1e-6).max(1e-300);
        let key = |p: [f64; 3]| p.map(|v| (v / tol).round() as i64);
        let mut edges: HashMap<([i64; 3], [i64; 3]), Vec<u32>> = HashMap::new();
        let ends = |t: &Tri, k: usize| {
            let (a, b) = (key(t[k]), key(t[(k + 1) % 3]));
            (a != b).then_some(if a < b { (a, b) } else { (b, a) })
        };
        for (i, t) in tris.iter().enumerate() {
            for k in 0..3 {
                if let Some(e) = ends(t, k) {
                    edges.entry(e).or_default().push(i as u32);
                }
            }
        }
        let next = tris
            .iter()
            .enumerate()
            .map(|(i, t)| {
                std::array::from_fn(|k| {
                    ends(t, k)
                        .map(|e| {
                            edges[&e]
                                .iter()
                                .copied()
                                .filter(|&j| j as usize != i)
                                .collect()
                        })
                        .unwrap_or_default()
                })
            })
            .collect();
        Self { next }
    }

    /// The smooth face around triangle `start`: see [`patch`].
    pub fn patch(&self, tris: &[Tri], start: usize, angle: f64, spread: f64) -> Vec<usize> {
        if start >= tris.len() || self.next.len() != tris.len() {
            return vec![];
        }
        let normal = |t: &Tri| {
            let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
            let l = dot(n, n).sqrt().max(1e-300);
            n.map(|v| v / l)
        };
        let cos = angle.to_radians().cos();
        let cos_spread = spread.min(180.0).to_radians().cos();
        let first = normal(&tris[start]);
        let mut seen = vec![false; tris.len()];
        let mut out = vec![start];
        seen[start] = true;
        let mut k = 0;
        while k < out.len() {
            let i = out[k];
            k += 1;
            let n = normal(&tris[i]);
            for e in &self.next[i] {
                for &j in e {
                    let j = j as usize;
                    let nj = normal(&tris[j]);
                    if !seen[j] && dot(n, nj) >= cos && dot(first, nj) >= cos_spread - 1e-12 {
                        seen[j] = true;
                        out.push(j);
                    }
                }
            }
        }
        out.sort_unstable();
        out
    }
}

/// Lines along the axes through a set of triangles, for repeated queries (hidden lines in
/// drawings). Binned once per axis.
pub struct Lines<'a> {
    tris: &'a [Tri],
    bins: [Bins; 3],
}

impl<'a> Lines<'a> {
    pub fn new(tris: &'a [Tri]) -> Self {
        Self {
            tris,
            bins: [0, 1, 2].map(|a| Bins::new(tris, a)),
        }
    }
    /// Where the line along `axis` through (u, v) in the other two axes (lower one first)
    /// crosses the surface, sorted.
    pub fn hits(&self, axis: usize, u: f64, v: f64) -> Vec<f64> {
        self.hits_by(axis, u, v).into_iter().map(|h| h.0).collect()
    }
    /// The same crossings with the triangle crossed at each.
    pub fn hits_by(&self, axis: usize, u: f64, v: f64) -> Vec<(f64, u32)> {
        crossings(self.tris, self.bins[axis].list(u, v), axis, u, v)
    }
}

/// Inside flags for every point of a box grid with coordinates `xs`, `ys`, `zs`
/// (x fastest). Lines along each axis count crossings; the three directions vote.
pub fn inside_grid(tris: &[Tri], axes: [&[f64]; 3]) -> Vec<bool> {
    let n = [axes[0].len(), axes[1].len(), axes[2].len()];
    let total = n[0] * n[1] * n[2];
    if tris.is_empty() || total == 0 {
        return vec![false; total];
    }
    let (lo, hi) = bounds(tris);
    let ext = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max);
    // A tiny odd offset keeps lines off edges and corners shared by triangles.
    let jitter = [1.0e-7 * ext * 0.7548776662, 1.0e-7 * ext * 0.5698402910];
    let votes: Vec<Vec<bool>> = (0..3)
        .map(|a| {
            let bins = Bins::new(tris, a);
            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
            let (b, c) = (b.min(c), b.max(c));
            let mut out = vec![false; total];
            let lines: Vec<(usize, usize)> = (0..n[c])
                .flat_map(|j| (0..n[b]).map(move |i| (i, j)))
                .collect();
            let filled: Vec<Vec<(usize, bool)>> = lines
                .par_iter()
                .map(|&(i, j)| {
                    let (u, v) = (axes[b][i] + jitter[0], axes[c][j] + jitter[1]);
                    let hits = crossings(tris, bins.list(u, v), bins.a, u, v);
                    let mut row = Vec::with_capacity(n[a]);
                    let mut k = 0;
                    for (s, &x) in axes[a].iter().enumerate() {
                        while k < hits.len() && hits[k].0 < x {
                            k += 1;
                        }
                        // Inside when an odd number of crossings lies beyond the point.
                        row.push((s, (hits.len() - k) % 2 == 1));
                    }
                    row
                })
                .collect();
            for (&(i, j), row) in lines.iter().zip(filled) {
                for (s, inside) in row {
                    let mut idx = [0; 3];
                    idx[a] = s;
                    idx[b] = i;
                    idx[c] = j;
                    out[idx[0] + n[0] * (idx[1] + n[1] * idx[2])] = inside;
                }
            }
            out
        })
        .collect();
    (0..total)
        .map(|i| votes.iter().filter(|v| v[i]).count() >= 2)
        .collect()
}

/// Distance from a point to a triangle.
pub fn distance(p: [f64; 3], t: &Tri) -> f64 {
    // Ericson, Real-Time Collision Detection, 5.1.5.
    let (a, b, c) = (t[0], t[1], t[2]);
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let at = |q: [f64; 3]| {
        let d = sub(p, q);
        dot(d, d).sqrt()
    };
    let mix = |u: f64, v: f64| [0, 1, 2].map(|k| a[k] + u * ab[k] + v * ac[k]);
    if d1 <= 0.0 && d2 <= 0.0 {
        return at(a);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return at(b);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return at(mix(d1 / (d1 - d3), 0.0));
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return at(c);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return at(mix(0.0, d2 / (d2 - d6)));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        let bc = sub(c, b);
        return at([0, 1, 2].map(|k| b[k] + w * bc[k]));
    }
    let s = 1.0 / (va + vb + vc);
    at(mix(vb * s, vc * s))
}

/// Signed distance on a grid around the part (positive inside), exact within a band of
/// three samples of the surface and clamped beyond it. Read by trilinear interpolation.
pub struct Field {
    lo: [f64; 3],
    step: f64,
    n: [usize; 3],
    band: f64,
    d: Vec<f32>,
}

impl Field {
    pub fn new(tris: &[Tri], samples: usize) -> Self {
        let (lo, hi) = bounds(tris);
        let ext = (0..3).map(|a| hi[a] - lo[a]).fold(0.0, f64::max).max(1e-9);
        let step = ext / samples.max(8) as f64;
        let band = 3.0 * step;
        let lo = lo.map(|v| v - 2.0 * step);
        let n = [0, 1, 2].map(|a| ((hi[a] + 2.0 * step - lo[a]) / step).ceil() as usize + 1);
        let axes: Vec<Vec<f64>> = (0..3)
            .map(|a| (0..n[a]).map(|i| lo[a] + i as f64 * step).collect())
            .collect();
        let inside = inside_grid(tris, [&axes[0], &axes[1], &axes[2]]);
        // Triangles binned in cubes as wide as the band.
        let m = n.map(|v| v.div_ceil(3));
        let mut cubes: Vec<Vec<u32>> = vec![vec![]; m[0] * m[1] * m[2]];
        let cube = 3.0 * step;
        let at = |x: f64, a: usize| (((x - lo[a]) / cube).floor().max(0.0) as usize).min(m[a] - 1);
        for (i, t) in tris.iter().enumerate() {
            let (tl, th) = bounds(std::slice::from_ref(t));
            let r = [0, 1, 2].map(|a| (at(tl[a], a), at(th[a], a)));
            for z in r[2].0..=r[2].1 {
                for y in r[1].0..=r[1].1 {
                    for x in r[0].0..=r[0].1 {
                        cubes[x + m[0] * (y + m[1] * z)].push(i as u32);
                    }
                }
            }
        }
        let d: Vec<f32> = (0..n[0] * n[1] * n[2])
            .into_par_iter()
            .map(|i| {
                let ijk = [i % n[0], i / n[0] % n[1], i / (n[0] * n[1])];
                let p = [0, 1, 2].map(|a| axes[a][ijk[a]]);
                let c = [0, 1, 2].map(|a| at(p[a], a));
                let mut best = band;
                for z in c[2].saturating_sub(1)..=(c[2] + 1).min(m[2] - 1) {
                    for y in c[1].saturating_sub(1)..=(c[1] + 1).min(m[1] - 1) {
                        for x in c[0].saturating_sub(1)..=(c[0] + 1).min(m[0] - 1) {
                            for &t in &cubes[x + m[0] * (y + m[1] * z)] {
                                best = best.min(distance(p, &tris[t as usize]));
                            }
                        }
                    }
                }
                (if inside[i] { best } else { -best }) as f32
            })
            .collect();
        Self {
            lo,
            step,
            n,
            band,
            d,
        }
    }

    /// Depth below the surface: positive inside, at most the band either way.
    pub fn depth(&self, x: [f64; 3]) -> f64 {
        let mut lo = [0usize; 3];
        let mut t = [0.0; 3];
        for a in 0..3 {
            let q = (x[a] - self.lo[a]) / self.step;
            if q < 0.0 || q > (self.n[a] - 1) as f64 {
                return -self.band;
            }
            lo[a] = (q as usize).min(self.n[a] - 2);
            t[a] = q - lo[a] as f64;
        }
        let mut s = 0.0;
        for c in 0..8usize {
            let mut w = 1.0;
            let mut i = [0; 3];
            for a in 0..3 {
                let up = c >> a & 1;
                w *= if up == 1 { t[a] } else { 1.0 - t[a] };
                i[a] = lo[a] + up;
            }
            s += w * self.d[i[0] + self.n[0] * (i[1] + self.n[1] * i[2])] as f64;
        }
        s
    }
}

/// An imported solid, in metres, placed in the design box. The triangles never change once
/// made, so the field used for depth is built once and shared by copies.
#[derive(Clone)]
pub struct Part {
    pub name: String,
    tris: Arc<Vec<Tri>>,
    field: Arc<OnceLock<Field>>,
}

impl Part {
    pub fn new(name: impl Into<String>, tris: Vec<Tri>) -> Self {
        Self {
            name: name.into(),
            tris: Arc::new(tris),
            field: Arc::default(),
        }
    }
    pub fn triangles(&self) -> &[Tri] {
        &self.tris
    }
    pub fn field(&self) -> &Field {
        self.field.get_or_init(|| Field::new(&self.tris, 160))
    }

    /// Scales by `k`, then moves by `d`: a new part.
    pub fn moved(&self, k: f64, d: [f64; 3]) -> Self {
        let t = self
            .tris
            .iter()
            .map(|t| t.map(|p| [0, 1, 2].map(|a| p[a] * k + d[a])))
            .collect();
        Self::new(self.name.clone(), t)
    }
}

impl PartialEq for Part {
    fn eq(&self, o: &Self) -> bool {
        self.name == o.name && (Arc::ptr_eq(&self.tris, &o.tris) || self.tris == o.tris)
    }
}

impl fmt::Debug for Part {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Part({:?}, {} triangles)", self.name, self.tris.len())
    }
}

/// In project files, triangles are 32-bit numbers in base64: about a third of the size of
/// writing them out, and the same numbers come back.
#[derive(Serialize, Deserialize)]
struct Stored {
    name: String,
    triangles: usize,
    data: String,
}

impl Serialize for Part {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut bytes = Vec::with_capacity(self.tris.len() * 36);
        for p in self.tris.iter().flatten().flatten() {
            bytes.extend((*p as f32).to_le_bytes());
        }
        Stored {
            name: self.name.clone(),
            triangles: self.tris.len(),
            data: base64::encode(&bytes),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for Part {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = Stored::deserialize(d)?;
        let bytes = base64::decode(&s.data)
            .ok_or_else(|| serde::de::Error::custom("part data is not base64"))?;
        if bytes.len() != s.triangles * 36 {
            return Err(serde::de::Error::custom("part data has the wrong length"));
        }
        let f: Vec<f64> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f64)
            .collect();
        let tris = f
            .as_chunks::<9>()
            .0
            .iter()
            .map(|c| [[c[0], c[1], c[2]], [c[3], c[4], c[5]], [c[6], c[7], c[8]]])
            .collect();
        Ok(Part::new(s.name, tris))
    }
}

pub mod base64 {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for c in bytes.chunks(3) {
            let n = (c[0] as u32) << 16
                | (*c.get(1).unwrap_or(&0) as u32) << 8
                | *c.get(2).unwrap_or(&0) as u32;
            for k in 0..4 {
                out.push(if k <= c.len() {
                    T[(n >> (18 - 6 * k)) as usize & 63] as char
                } else {
                    '='
                });
            }
        }
        out
    }

    pub fn decode(s: &str) -> Option<Vec<u8>> {
        let val = |c: u8| T.iter().position(|&t| t == c).map(|v| v as u32);
        let s = s.trim().as_bytes();
        if !s.len().is_multiple_of(4) {
            return None;
        }
        let mut out = Vec::with_capacity(s.len() / 4 * 3);
        for c in s.chunks(4) {
            let pad = c.iter().rev().take_while(|&&b| b == b'=').count();
            if pad > 2 {
                return None;
            }
            let mut n = 0u32;
            for &b in &c[..4 - pad] {
                n = n << 6 | val(b)?;
            }
            n <<= 6 * pad as u32;
            let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
            out.extend(&bytes[..3 - pad]);
        }
        Some(out)
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A closed box from `lo` to `hi`, faces pointing out.
    pub fn cube(lo: [f64; 3], hi: [f64; 3]) -> Vec<Tri> {
        let p = |i: usize| [0, 1, 2].map(|a| if i >> a & 1 == 1 { hi[a] } else { lo[a] });
        let quads = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        quads
            .iter()
            .flat_map(|q| [[p(q[0]), p(q[1]), p(q[2])], [p(q[0]), p(q[2]), p(q[3])]])
            .collect()
    }

    /// A sphere from a subdivided octahedron.
    pub fn sphere(c: [f64; 3], r: f64, levels: usize) -> Vec<Tri> {
        let mut t: Vec<Tri> = vec![];
        let v = [
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        ];
        for &(a, b, cc) in &[
            (0, 2, 4),
            (2, 1, 4),
            (1, 3, 4),
            (3, 0, 4),
            (2, 0, 5),
            (1, 2, 5),
            (3, 1, 5),
            (0, 3, 5),
        ] {
            t.push([v[a], v[b], v[cc]]);
        }
        let norm = |p: [f64; 3]| {
            let l = dot(p, p).sqrt();
            p.map(|x| x / l)
        };
        let mid = |a: [f64; 3], b: [f64; 3]| norm([0, 1, 2].map(|k| (a[k] + b[k]) / 2.0));
        for _ in 0..levels {
            t = t
                .iter()
                .flat_map(|&[a, b, cc]| {
                    let (ab, bc, ca) = (mid(a, b), mid(b, cc), mid(cc, a));
                    [[a, ab, ca], [ab, b, bc], [ca, bc, cc], [ab, bc, ca]]
                })
                .collect();
        }
        t.iter()
            .map(|tr| tr.map(|p| [0, 1, 2].map(|k| c[k] + r * p[k])))
            .collect()
    }

    fn binary_stl(tris: &[Tri]) -> Vec<u8> {
        let mut b = vec![0u8; 80];
        b.extend((tris.len() as u32).to_le_bytes());
        for t in tris {
            b.extend([0u8; 12]);
            for p in t {
                for v in p {
                    b.extend((*v as f32).to_le_bytes());
                }
            }
            b.extend([0u8; 2]);
        }
        b
    }

    fn fraction(tris: &[Tri], n: usize, box_: f64) -> f64 {
        let axis: Vec<f64> = (0..n).map(|i| (i as f64 + 0.5) * box_ / n as f64).collect();
        let f = inside_grid(tris, [&axis, &axis, &axis]);
        f.iter().filter(|&&b| b).count() as f64 / f.len() as f64
    }

    #[test]
    fn cube_fills_its_share_exactly() {
        let t = cube([0.25, 0.25, 0.25], [0.75, 0.75, 0.75]);
        assert_eq!(fraction(&t, 40, 1.0), 0.125);
        let c = check(&t);
        assert!(c.closed() && c.flipped_edges == 0, "{c:?}");
        assert!((c.volume - 0.125).abs() < 1e-12);
    }

    #[test]
    fn sphere_fills_close_to_its_volume() {
        let t = sphere([0.5; 3], 0.4, 4);
        let want = 4.0 / 3.0 * std::f64::consts::PI * 0.4f64.powi(3);
        let got = fraction(&t, 60, 1.0);
        assert!((got / want - 1.0).abs() < 0.03, "{got} vs {want}");
        assert!(check(&t).closed());
    }

    #[test]
    fn a_hole_stays_empty() {
        // A box with a smaller box inside, faces turned inward: a hollow.
        let mut t = cube([0.1; 3], [0.9; 3]);
        let mut inner = cube([0.4; 3], [0.6; 3]);
        inner.iter_mut().for_each(|tr| tr.swap(1, 2));
        t.extend(inner);
        let axis: Vec<f64> = (0..20).map(|i| (i as f64 + 0.5) / 20.0).collect();
        let f = inside_grid(&t, [&axis, &axis, &axis]);
        let at = |i: usize, j: usize, k: usize| f[i + 20 * (j + 20 * k)];
        assert!(!at(10, 10, 10), "middle of the hollow");
        assert!(at(4, 4, 4) && at(15, 10, 10));
        assert!(!at(0, 0, 0));
    }

    #[test]
    fn a_small_hole_in_the_surface_is_outvoted() {
        // One triangle missing: lines along one axis see it, the other two outvote them.
        let mut t = cube([0.2; 3], [0.8; 3]);
        t.remove(0);
        assert!(check(&t).open_edges > 0);
        let got = fraction(&t, 30, 1.0);
        assert!((got - 0.216).abs() < 0.01, "{got}");
    }

    #[test]
    fn reads_binary_and_text_stl_and_obj() {
        let t = cube([0.0; 3], [1.0, 2.0, 3.0]);
        let b = read(&binary_stl(&t), "part.stl").unwrap();
        assert_eq!(b, t);
        let mut s = String::from("solid x\n");
        for tr in &t {
            s += "facet normal 0 0 0\nouter loop\n";
            for p in tr {
                s += &format!("vertex {} {} {}\n", p[0], p[1], p[2]);
            }
            s += "endloop\nendfacet\n";
        }
        s += "endsolid x\n";
        assert_eq!(read(s.as_bytes(), "part.stl").unwrap(), t);
        // A unit square as one polygon, with relative and slash-style indices.
        let o = "v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1/1/1 2/2/2 3 4\nf -4 -2 -1\n";
        let q = read(o.as_bytes(), "sq.obj").unwrap();
        assert_eq!(q.len(), 3);
        assert_eq!(q[2], [[0.0; 3], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]]);
    }

    #[test]
    fn broken_files_say_what_is_wrong() {
        assert!(matches!(
            read(b"hello", "a.stl"),
            Err(MeshError::Unreadable(_))
        ));
        assert_eq!(
            read(b"v 0 0 0\nf 1 2 3\n", "a.obj"),
            Err(MeshError::BadIndex(2))
        );
        assert_eq!(
            read(b"v 0 0 0\nv 0 0 0\nv 0 0 0\nf 1 2 3\n", "a.obj"),
            Err(MeshError::Empty)
        );
        assert!(read(b"solid\nvertex 1 2 x\n", "a.stl").is_err());
    }

    #[test]
    fn depth_matches_the_distance_to_a_face() {
        let p = Part::new("box", cube([0.0; 3], [1.0; 3]));
        let f = p.field();
        // Near a face, depth is the distance to it; outside it is negative.
        assert!((f.depth([0.5, 0.5, 0.02]) - 0.02).abs() < 2e-3);
        assert!((f.depth([0.5, 0.5, -0.01]) + 0.01).abs() < 2e-3);
        assert!(f.depth([5.0, 5.0, 5.0]) < 0.0);
        assert!(f.depth([0.5; 3]) > 0.0);
    }

    #[test]
    fn parts_survive_a_project_file() {
        let p = Part::new("sphere", sphere([0.01; 3], 0.01, 2));
        let j = serde_json::to_string(&p).unwrap();
        let back: Part = serde_json::from_str(&j).unwrap();
        // 32-bit storage: equal to within a 32-bit step.
        for (a, b) in p.triangles().iter().zip(back.triangles()) {
            for (x, y) in a.iter().flatten().zip(b.iter().flatten()) {
                assert!((x - y).abs() <= x.abs() * 1e-7);
            }
        }
        assert!(
            serde_json::from_str::<Part>(r#"{"name":"x","triangles":2,"data":"AAAA"}"#).is_err()
        );
    }

    /// A closed cylinder along z: `n` sides, flat ends.
    pub fn cylinder(r: f64, h: f64, n: usize) -> Vec<Tri> {
        let p = |k: usize, z: f64| {
            let a = std::f64::consts::TAU * k as f64 / n as f64;
            [r * a.cos(), r * a.sin(), z]
        };
        let mut t = vec![];
        for k in 0..n {
            let (a0, a1, b0, b1) = (p(k, 0.0), p(k + 1, 0.0), p(k, h), p(k + 1, h));
            t.push([a0, a1, b1]);
            t.push([a0, b1, b0]);
            t.push([[0.0, 0.0, 0.0], a1, a0]);
            t.push([[0.0, 0.0, h], b0, b1]);
        }
        t
    }

    #[test]
    fn a_picked_face_stops_at_sharp_edges() {
        let t = cylinder(0.01, 0.02, 32);
        let side = patch(&t, [0.0101, 0.0, 0.01], 30.0, 180.0);
        // Every side triangle (two per facet), no end triangle.
        assert_eq!(side.len(), 64);
        assert!(side.iter().all(|&i| i % 4 < 2));
        let end = patch(&t, [0.0, 0.0, 0.0201], 30.0, 180.0);
        assert_eq!(end.len(), 32);
        assert!(end.iter().all(|&i| i % 4 == 3));
        // A tiny angle stops at the first facet edge.
        assert_eq!(patch(&t, [0.0101, 0.0, 0.01], 1.0, 180.0).len(), 2);
        // A limited spread keeps the side's facets within 50 degrees of the picked one:
        // 9 facets of 11.25 degrees, two triangles each.
        assert_eq!(patch(&t, [0.0101, 0.0, 0.01], 30.0, 50.0).len(), 18);
    }

    #[test]
    fn base64_round_trips() {
        for n in 0..10 {
            let b: Vec<u8> = (0..n).map(|i| (i * 37 + 11) as u8).collect();
            assert_eq!(base64::decode(&base64::encode(&b)).unwrap(), b);
        }
        assert_eq!(base64::encode(b"foo"), "Zm9v");
        assert!(base64::decode("Zm9").is_none());
    }
}
