//! Dual contouring of the distance tree: one vertex per cell the surface passes through,
//! placed by a least-squares fit to the surface planes found on the cell's edges.
#![allow(clippy::needless_range_loop)]
use crate::field::{add, cross, dot, norm, scale, sub, Tree, V3};
use rayon::prelude::*;
use std::collections::HashMap;
use topo_core::mesh::Tri;

/// Cells per side of a block in the coarse pass.
const BLOCK: usize = 8;
/// Pull of the vertex towards the middle of the crossings, against the surface planes.
const MASS_BIAS: f64 = 0.05;
/// Largest cells along the longest side, to bound memory.
const MAX_RESOLUTION: usize = 400;
/// Grid shift in cells, so flat faces on round numbers do not fall on grid points.
const SHIFT: f64 = 0.293;
/// Faces meeting more sharply than this many degrees make an edge.
const EDGE_ANGLE: f64 = 30.0;

struct Grid {
    origin: V3,
    h: f64,
    /// Cells per axis.
    n: [usize; 3],
    blocks: [usize; 3],
}

impl Grid {
    fn np(&self) -> [usize; 3] {
        self.n.map(|v| v + 1)
    }
    fn pidx(&self, i: usize, j: usize, k: usize) -> usize {
        let np = self.np();
        (k * np[1] + j) * np[0] + i
    }
    fn cidx(&self, i: usize, j: usize, k: usize) -> usize {
        (k * self.n[1] + j) * self.n[0] + i
    }
    fn point(&self, i: usize, j: usize, k: usize) -> V3 {
        let p = [i, j, k];
        std::array::from_fn(|a| self.origin[a] + p[a] as f64 * self.h)
    }
    /// Cell ranges of a block.
    fn block_cells(&self, b: [usize; 3]) -> [std::ops::Range<usize>; 3] {
        std::array::from_fn(|a| b[a] * BLOCK..((b[a] + 1) * BLOCK).min(self.n[a]))
    }
}

fn clean(v: f64) -> f32 {
    if v.is_nan() {
        1e6
    } else {
        v.clamp(-1e6, 1e6) as f32
    }
}

/// The closed, outward-facing surface of the tree, with `resolution` cells along the longest
/// side of its bounds. Empty when the tree has no material or no finite bounds.
pub fn contour(tree: &Tree, resolution: usize) -> Vec<Tri> {
    let b = tree.bounds();
    if b.is_empty() || !b.is_finite() {
        return vec![];
    }
    let ext = sub(b.hi, b.lo);
    let longest = ext.iter().fold(0.0f64, |m, v| m.max(*v));
    if !(longest > 0.0 && longest.is_finite()) {
        return vec![];
    }
    let res = resolution.clamp(8, MAX_RESOLUTION);
    let h = longest / res as f64;
    let origin = b.lo.map(|v| v - (2.0 + SHIFT) * h);
    let n = ext.map(|e| ((e / h + 4.0 + 2.0 * SHIFT).ceil() as usize).max(1));
    let g = Grid {
        origin,
        h,
        n,
        blocks: n.map(|v| v.div_ceil(BLOCK)),
    };
    let nblocks = g.blocks[0] * g.blocks[1] * g.blocks[2];
    let bid = |b: [usize; 3]| (b[2] * g.blocks[1] + b[1]) * g.blocks[0] + b[0];
    let of_bid = |id: usize| {
        [
            id % g.blocks[0],
            id / g.blocks[0] % g.blocks[1],
            id / (g.blocks[0] * g.blocks[1]),
        ]
    };

    // Coarse pass: a block is skipped when its middle is farther from the surface than its
    // diagonal; all its points then take the middle's value (same side of the surface).
    let coarse: Vec<(bool, f32)> = (0..nblocks)
        .into_par_iter()
        .map(|id| {
            let r = g.block_cells(of_bid(id));
            let lo = [r[0].start, r[1].start, r[2].start].map(|v| v as f64);
            let hi = [r[0].end, r[1].end, r[2].end].map(|v| v as f64);
            let mid: V3 = std::array::from_fn(|a| origin[a] + 0.5 * (lo[a] + hi[a]) * h);
            let diag = norm(sub(hi, lo)) * h;
            let d = tree.eval(mid);
            // NaN counts as near: those blocks are sampled in full.
            (d.is_nan() || d.abs() <= diag, clean(d))
        })
        .collect();

    // Samples at every grid point, one z layer per task.
    let np = g.np();
    let mut s = vec![0f32; np[0] * np[1] * np[2]];
    s.par_chunks_mut(np[0] * np[1])
        .enumerate()
        .for_each(|(k, layer)| {
            let bk = (k / BLOCK).min(g.blocks[2] - 1);
            for j in 0..np[1] {
                let bj = (j / BLOCK).min(g.blocks[1] - 1);
                for i in 0..np[0] {
                    let bi = (i / BLOCK).min(g.blocks[0] - 1);
                    let (on, v) = coarse[bid([bi, bj, bk])];
                    layer[j * np[0] + i] = if on {
                        clean(tree.eval(g.point(i, j, k)))
                    } else {
                        v
                    };
                }
            }
        });
    let inside = |i: usize, j: usize, k: usize| s[g.pidx(i, j, k)] < 0.0;
    // Every block whose points (with the far faces) are on both sides: also skipped blocks
    // the coarse pass got wrong, so no sign change goes without its quad.
    let mixed: Vec<usize> = (0..nblocks)
        .into_par_iter()
        .filter(|&id| {
            let r = g.block_cells(of_bid(id));
            let first = inside(r[0].start, r[1].start, r[2].start);
            (r[2].start..=r[2].end).any(|k| {
                (r[1].start..=r[1].end)
                    .any(|j| (r[0].start..=r[0].end).any(|i| inside(i, j, k) != first))
            })
        })
        .collect();
    let corners = |i: usize, j: usize, k: usize| -> [f32; 8] {
        std::array::from_fn(|c| s[g.pidx(i + (c & 1), j + (c >> 1 & 1), k + (c >> 2 & 1))])
    };

    // One vertex per cell with corners on both sides.
    let found: Vec<Vec<(usize, V3)>> = mixed
        .par_iter()
        .map(|&id| {
            let r = g.block_cells(of_bid(id));
            let mut out = vec![];
            for k in r[2].clone() {
                for j in r[1].clone() {
                    for i in r[0].clone() {
                        let corner = corners(i, j, k);
                        let neg = corner.iter().filter(|v| **v < 0.0).count();
                        if neg == 0 || neg == 8 {
                            continue;
                        }
                        out.push((g.cidx(i, j, k), vertex(tree, &g, [i, j, k], &corner)));
                    }
                }
            }
            out
        })
        .collect();
    let mut vid = vec![u32::MAX; g.n[0] * g.n[1] * g.n[2]];
    let mut verts: Vec<V3> = vec![];
    for (c, v) in found.into_iter().flatten() {
        vid[c] = verts.len() as u32;
        verts.push(v);
    }

    // A quad around every grid edge the surface crosses, facing from inside to outside.
    let quads: Vec<Vec<Tri>> = mixed
        .par_iter()
        .map(|&id| {
            let r = g.block_cells(of_bid(id));
            let mut out = vec![];
            for k in r[2].clone() {
                for j in r[1].clone() {
                    for i in r[0].clone() {
                        let p = [i, j, k];
                        let here = inside(i, j, k);
                        for a in 0..3 {
                            let (b, c) = ((a + 1) % 3, (a + 2) % 3);
                            let mut q = p;
                            q[a] += 1;
                            if q[a] > g.n[a] || p[b] == 0 || p[c] == 0 {
                                continue;
                            }
                            if p[b] >= g.n[b] || p[c] >= g.n[c] {
                                continue;
                            }
                            if here == inside(q[0], q[1], q[2]) {
                                continue;
                            }
                            let cell = |db: usize, dc: usize| {
                                let mut x = p;
                                x[b] -= db;
                                x[c] -= dc;
                                match vid[g.cidx(x[0], x[1], x[2])] {
                                    // Not found by the cell pass: made here the same way, so
                                    // every quad using the cell gets the same point.
                                    u32::MAX => vertex(tree, &g, x, &corners(x[0], x[1], x[2])),
                                    id => verts[id as usize],
                                }
                            };
                            let mut v = [cell(0, 0), cell(1, 0), cell(1, 1), cell(0, 1)];
                            if !here {
                                v.reverse();
                            }
                            let d02 = norm(sub(v[0], v[2]));
                            let d13 = norm(sub(v[1], v[3]));
                            if d02 <= d13 {
                                out.push([v[0], v[1], v[2]]);
                                out.push([v[0], v[2], v[3]]);
                            } else {
                                out.push([v[0], v[1], v[3]]);
                                out.push([v[1], v[2], v[3]]);
                            }
                        }
                    }
                }
            }
            out
        })
        .collect();
    quads
        .into_iter()
        .flatten()
        .filter(|t| t.iter().flatten().all(|v| v.is_finite()))
        .collect()
}

/// The cell's vertex: least squares over the planes at the edge crossings (Hermite data with
/// central-difference normals), biased towards their middle, kept inside the cell.
fn vertex(tree: &Tree, g: &Grid, c: [usize; 3], corner: &[f32; 8]) -> V3 {
    let lo = g.point(c[0], c[1], c[2]);
    let h = g.h;
    let eps = h * 1e-3;
    let mut pts: Vec<(V3, Option<V3>)> = Vec::with_capacity(12);
    for a in 0..3 {
        let (b, cc) = ((a + 1) % 3, (a + 2) % 3);
        for m in 0..4 {
            let mut o0 = [0usize; 3];
            o0[b] = m & 1;
            o0[cc] = m >> 1;
            let mut o1 = o0;
            o1[a] = 1;
            let ci = |o: [usize; 3]| o[0] | o[1] << 1 | o[2] << 2;
            let (v0, v1) = (corner[ci(o0)] as f64, corner[ci(o1)] as f64);
            if (v0 < 0.0) == (v1 < 0.0) {
                continue;
            }
            let t = (v0 / (v0 - v1)).clamp(0.0, 1.0);
            let mut p = lo;
            for x in 0..3 {
                p[x] += o0[x] as f64 * h;
            }
            p[a] += t * h;
            let grad: V3 = std::array::from_fn(|x| {
                let mut e = [0.0; 3];
                e[x] = eps;
                tree.eval(add(p, e)) - tree.eval(sub(p, e))
            });
            pts.push((p, crate::field::unit(grad)));
        }
    }
    if pts.is_empty() {
        return add(lo, [0.5 * h; 3]);
    }
    let mass = scale(
        pts.iter().fold([0.0; 3], |s, (p, _)| add(s, *p)),
        1.0 / pts.len() as f64,
    );
    // (AᵀA + λI) y = Aᵀ b with y = x - mass, rows n·y = n·(p - mass).
    let mut m = [[0.0; 3]; 3];
    let mut rhs = [0.0; 3];
    for (p, n) in &pts {
        let Some(n) = n else { continue };
        let d = dot(*n, sub(*p, mass));
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += n[i] * n[j];
            }
            rhs[i] += n[i] * d;
        }
    }
    for i in 0..3 {
        m[i][i] += MASS_BIAS;
    }
    let det = |m: &[[f64; 3]; 3]| dot(m[0], cross(m[1], m[2]));
    let dm = det(&m);
    let mut x = mass;
    if dm.abs() > 1e-300 {
        // Cramer's rule, columns replaced by rhs.
        let y: V3 = std::array::from_fn(|col| {
            let mut mm = m;
            for r in 0..3 {
                mm[r][col] = rhs[r];
            }
            det(&mm) / dm
        });
        let cand = add(mass, y);
        if cand.iter().all(|v| v.is_finite()) {
            x = cand;
        }
    }
    std::array::from_fn(|a| x[a].clamp(lo[a], lo[a] + h))
}

/// Mesh edges where the two faces meet at more than 30 degrees.
pub fn sharp_edges(tris: &[Tri]) -> Vec<[V3; 2]> {
    type K = [u64; 3];
    let key = |p: V3| p.map(|v| v.to_bits());
    let mut map: HashMap<(K, K), Vec<V3>> = HashMap::with_capacity(tris.len() * 2);
    for t in tris {
        let Some(nrm) = crate::field::unit(cross(sub(t[1], t[0]), sub(t[2], t[0]))) else {
            continue;
        };
        for e in 0..3 {
            let (a, b) = (key(t[e]), key(t[(e + 1) % 3]));
            let k = if a < b { (a, b) } else { (b, a) };
            map.entry(k).or_default().push(nrm);
        }
    }
    let cos = EDGE_ANGLE.to_radians().cos();
    let back = |k: K| k.map(f64::from_bits);
    let mut out: Vec<[V3; 2]> = map
        .into_iter()
        .filter(|(_, n)| n.len() == 2 && dot(n[0], n[1]) < cos)
        .map(|((a, b), _)| [back(a), back(b)])
        .collect();
    out.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    out
}
