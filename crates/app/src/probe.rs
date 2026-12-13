//! A uniform grid over the drawn part's triangles, built with the scene on the builder
//! thread, so the probe finds the triangle under the pointer in well under a frame.
use crate::scene::Vertex;

pub struct Grid {
    lo: [f32; 3],
    cell: f32,
    n: [usize; 3],
    /// Start of each cell's triangle list in `items`, one more than there are cells.
    start: Vec<u32>,
    items: Vec<u32>,
    /// Corners of each triangle as drawn (deformation at full share).
    tris: Vec<[[f32; 3]; 3]>,
}

impl Grid {
    /// The part's triangles: the first `part` indices, at full deformation.
    pub fn build(vertices: &[Vertex], indices: &[u32]) -> Self {
        let place = |i: u32| -> [f32; 3] {
            let v = &vertices[i as usize];
            [v[0] + v[7], v[1] + v[8], v[2] + v[9]]
        };
        let tris: Vec<[[f32; 3]; 3]> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| c.map(place))
            .collect();
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in tris.iter().flatten() {
            for a in 0..3 {
                lo[a] = lo[a].min(p[a]);
                hi[a] = hi[a].max(p[a]);
            }
        }
        if tris.is_empty() {
            return Self {
                lo: [0.0; 3],
                cell: 1.0,
                n: [1; 3],
                start: vec![0, 0],
                items: vec![],
                tris,
            };
        }
        // A little room round the part, so rays through its outer corners and faces still
        // enter the grid.
        let pad = 1e-3 * (0..3).fold(1e-9f32, |m, a| m.max(hi[a] - lo[a]));
        for a in 0..3 {
            lo[a] -= pad;
            hi[a] += pad;
        }
        // About two triangles per cell, at most 128 cells along a side.
        let size: [f32; 3] = std::array::from_fn(|a| (hi[a] - lo[a]).max(1e-9));
        let volume = size[0] * size[1] * size[2];
        let cell = (volume / (tris.len() as f32 / 2.0).max(1.0))
            .cbrt()
            .max(size.iter().fold(0.0f32, |m, s| m.max(*s)) / 128.0);
        let n: [usize; 3] = std::array::from_fn(|a| ((size[a] / cell).ceil() as usize).max(1));
        let index = |c: [usize; 3]| (c[2] * n[1] + c[1]) * n[0] + c[0];
        let span = |t: &[[f32; 3]; 3]| -> ([usize; 3], [usize; 3]) {
            let mut a = [usize::MAX; 3];
            let mut b = [0; 3];
            for p in t {
                for k in 0..3 {
                    let c = (((p[k] - lo[k]) / cell) as usize).min(n[k] - 1);
                    a[k] = a[k].min(c);
                    b[k] = b[k].max(c);
                }
            }
            (a, b)
        };
        let cells = n[0] * n[1] * n[2];
        let mut count = vec![0u32; cells + 1];
        let each = |t: &[[f32; 3]; 3], f: &mut dyn FnMut(usize)| {
            let (a, b) = span(t);
            for z in a[2]..=b[2] {
                for y in a[1]..=b[1] {
                    for x in a[0]..=b[0] {
                        f(index([x, y, z]));
                    }
                }
            }
        };
        for t in &tris {
            each(t, &mut |c| count[c + 1] += 1);
        }
        for c in 0..cells {
            count[c + 1] += count[c];
        }
        let mut fill = count.clone();
        let mut items = vec![0u32; count[cells] as usize];
        for (i, t) in tris.iter().enumerate() {
            each(t, &mut |c| {
                items[fill[c] as usize] = i as u32;
                fill[c] += 1;
            });
        }
        Self {
            lo,
            cell,
            n,
            start: count,
            items,
            tris,
        }
    }

    pub fn tri(&self, i: usize) -> [[f64; 3]; 3] {
        self.tris[i].map(|p| p.map(|v| v as f64))
    }

    /// The nearest triangle the ray meets: distance along the unit `dir` and its index.
    pub fn hit(&self, origin: [f64; 3], dir: [f64; 3]) -> Option<(f64, usize)> {
        if self.tris.is_empty() {
            return None;
        }
        let lo: [f64; 3] = self.lo.map(|v| v as f64);
        let cell = self.cell as f64;
        let hi: [f64; 3] = std::array::from_fn(|a| lo[a] + cell * self.n[a] as f64);
        // Where the ray enters and leaves the grid's box.
        let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
        for a in 0..3 {
            if dir[a].abs() < 1e-30 {
                if origin[a] < lo[a] || origin[a] > hi[a] {
                    return None;
                }
            } else {
                let (u, v) = ((lo[a] - origin[a]) / dir[a], (hi[a] - origin[a]) / dir[a]);
                t0 = t0.max(u.min(v));
                t1 = t1.min(u.max(v));
            }
        }
        if t0 > t1 {
            return None;
        }
        let p: [f64; 3] = std::array::from_fn(|a| origin[a] + dir[a] * (t0 + 1e-12));
        let mut c: [i64; 3] = std::array::from_fn(|a| {
            (((p[a] - lo[a]) / cell).floor() as i64).clamp(0, self.n[a] as i64 - 1)
        });
        let step: [i64; 3] = std::array::from_fn(|a| if dir[a] >= 0.0 { 1 } else { -1 });
        let mut next: [f64; 3] = std::array::from_fn(|a| {
            if dir[a].abs() < 1e-30 {
                f64::INFINITY
            } else {
                let edge = lo[a] + cell * (c[a] + (step[a] > 0) as i64) as f64;
                (edge - origin[a]) / dir[a]
            }
        });
        let delta: [f64; 3] = std::array::from_fn(|a| {
            if dir[a].abs() < 1e-30 {
                f64::INFINITY
            } else {
                cell / dir[a].abs()
            }
        });
        let mut best: Option<(f64, usize)> = None;
        loop {
            let k = (c[2] as usize * self.n[1] + c[1] as usize) * self.n[0] + c[0] as usize;
            for &i in &self.items[self.start[k] as usize..self.start[k + 1] as usize] {
                if let Some(d) = crossing(&self.tri(i as usize), origin, dir) {
                    if best.is_none_or(|b| d < b.0) {
                        best = Some((d, i as usize));
                    }
                }
            }
            // A hit inside this cell cannot be beaten by a later cell.
            let leave = next[0].min(next[1]).min(next[2]);
            if best.is_some_and(|b| b.0 <= leave) {
                return best;
            }
            let a = if next[0] <= next[1] && next[0] <= next[2] {
                0
            } else if next[1] <= next[2] {
                1
            } else {
                2
            };
            c[a] += step[a];
            if c[a] < 0 || c[a] >= self.n[a] as i64 || next[a] > t1 {
                return best;
            }
            next[a] += delta[a];
        }
    }
}

/// Distance along the ray to the triangle, if it meets it in front.
fn crossing(t: &[[f64; 3]; 3], o: [f64; 3], d: [f64; 3]) -> Option<f64> {
    use crate::pick::{cross, dot, sub};
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let p = cross(d, e2);
    let det = dot(e1, p);
    if det.abs() < 1e-24 {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(o, t[0]);
    let u = dot(s, p) * inv;
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(d, q) * inv;
    if v < -1e-9 || u + v > 1.0 + 1e-9 {
        return None;
    }
    let dist = dot(e2, q) * inv;
    (dist > 0.0).then_some(dist)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bumpy sheet of `n` x `n` squares (2 n^2 triangles) in the x-y plane.
    fn sheet(n: usize) -> (Vec<Vertex>, Vec<u32>) {
        let mut v = vec![];
        for j in 0..=n {
            for i in 0..=n {
                let (x, y) = (i as f32 / n as f32, j as f32 / n as f32);
                let z = 0.02 * (x * 40.0).sin() * (y * 30.0).cos();
                v.push([x, y, z, 0.0, 0.0, 1.0, 0.5, 0.0, 0.0, 0.0]);
            }
        }
        let at = |i: usize, j: usize| (j * (n + 1) + i) as u32;
        let mut idx = vec![];
        for j in 0..n {
            for i in 0..n {
                idx.extend([at(i, j), at(i + 1, j), at(i + 1, j + 1)]);
                idx.extend([at(i, j), at(i + 1, j + 1), at(i, j + 1)]);
            }
        }
        (v, idx)
    }

    #[test]
    fn grid_finds_what_a_full_scan_finds() {
        let (v, idx) = sheet(60);
        let g = Grid::build(&v, &idx);
        let tris: Vec<[[f64; 3]; 3]> = (0..idx.len() / 3).map(|i| g.tri(i)).collect();
        for k in 0..200 {
            let a = k as f64 * 0.731;
            let origin = [0.5 + 0.6 * a.cos(), 0.5 + 0.6 * (1.3 * a).sin(), 2.0];
            let to = [
                0.5 + 0.45 * (0.7 * a).sin(),
                0.5 + 0.45 * (1.1 * a).cos(),
                0.0,
            ];
            let d = crate::pick::unit(crate::pick::sub(to, origin));
            let want = crate::pick::hit_tri(&tris, origin, d);
            let got = g.hit(origin, d);
            match (want, got) {
                (Some((p, _, _)), Some((t, _))) => {
                    let q: [f64; 3] = std::array::from_fn(|i| origin[i] + d[i] * t);
                    let gap = crate::pick::sub(p, q);
                    assert!(crate::pick::dot(gap, gap).sqrt() < 1e-6, "ray {k}");
                }
                (None, None) => {}
                other => panic!("ray {k}: {:?}", other.0.map(|w| w.2)),
            }
        }
    }

    #[test]
    fn rays_through_outer_corners_hit() {
        let (v, idx) = sheet(20);
        let g = Grid::build(&v, &idx);
        for corner in [0usize, 20, 440] {
            let p = v[corner];
            let target = [p[0] as f64, p[1] as f64, p[2] as f64];
            let origin = [target[0] + 0.3, target[1] + 0.2, target[2] + 2.0];
            let d = crate::pick::unit(crate::pick::sub(target, origin));
            assert!(g.hit(origin, d).is_some(), "corner {corner}");
        }
    }

    /// 600 000 triangles, as on the largest voxel results: a hover must cost well under a
    /// frame. Prints the times (run with --nocapture).
    #[test]
    fn a_hover_on_a_large_part_is_quick() {
        let (v, idx) = sheet(548); // 2 x 548^2 = 600 608 triangles
        let start = std::time::Instant::now();
        let g = Grid::build(&v, &idx);
        let built = start.elapsed();
        let start = std::time::Instant::now();
        let mut hits = 0;
        for k in 0..1000 {
            let a = k as f64 * 0.37;
            let origin = [0.5 + 0.4 * a.cos(), 0.5 + 0.4 * a.sin(), 3.0];
            let d = crate::pick::unit([0.03 * a.sin(), -0.02, -1.0]);
            hits += g.hit(origin, d).is_some() as usize;
        }
        let each = start.elapsed() / 1000;
        // The full scan the grid replaced, for comparison.
        let tris: Vec<[[f64; 3]; 3]> = (0..idx.len() / 3).map(|i| g.tri(i)).collect();
        let start = std::time::Instant::now();
        let d = crate::pick::unit([0.0, -0.02, -1.0]);
        let scan = crate::pick::hit_tri(&tris, [0.5, 0.5, 3.0], d).is_some();
        let scanned = start.elapsed();
        println!(
            "600k triangles: grid built in {built:?}, one probe {each:?}, {hits} hits; \
             a full scan took {scanned:?} (hit {scan})"
        );
        assert_eq!(hits, 1000);
        assert!(each < std::time::Duration::from_millis(2), "{each:?}");
    }
}
