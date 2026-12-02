//! Closed surface of a density field (marching tetrahedra), checks, and STL.
use topo_core::Grid;

#[derive(Clone, Debug, Default)]
pub struct Surface {
    /// Metres.
    pub points: Vec<[f32; 3]>,
    pub triangles: Vec<[u32; 3]>,
    /// The solid cell each point touches, for colouring.
    pub cell: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshReport {
    /// Edges whose triangles do not pair up running opposite ways.
    pub open_edges: usize,
    /// Edges where the solid only touches itself: closed, but with four triangles or more.
    pub touching: usize,
    pub degenerate: usize,
    /// Separate pieces.
    pub bodies: usize,
    /// m^3
    pub volume: f64,
}

impl MeshReport {
    pub fn problem(&self) -> Option<String> {
        if self.volume <= 0.0 || self.bodies == 0 {
            return Some("There is no solid to export.".into());
        }
        if self.open_edges > 0 {
            return Some(format!(
                "The surface has {} open or flipped edges.",
                self.open_edges
            ));
        }
        if self.degenerate > 0 {
            return Some(format!(
                "The surface has {} collapsed triangles.",
                self.degenerate
            ));
        }
        None
    }
}

/// Edge directions leaving a sample point, as corner bits 1..=7.
const PERMUTATIONS: [([usize; 3], bool); 6] = [
    ([0, 1, 2], true),
    ([1, 2, 0], true),
    ([2, 0, 1], true),
    ([0, 2, 1], false),
    ([1, 0, 2], false),
    ([2, 1, 0], false),
];

/// Cells with density of at least `iso` are solid. `depth_scale` stretches z (2D slabs).
/// Every tetrahedron is cut on its own and shares its edge points with its neighbours, and the
/// field is padded with empty cells, so the surface is always closed and never crosses itself.
pub fn surface(grid: Grid, density: &[f32], iso: f32, depth_scale: f64) -> Surface {
    let n = [grid.nx + 2, grid.ny + 2, grid.nz + 2];
    let total = n[0] * n[1] * n[2];
    let at = |p: [usize; 3]| p[0] + n[0] * (p[1] + n[1] * p[2]);
    let mut field = vec![0.0f32; total];
    for (e, d) in density.iter().enumerate() {
        let [i, j, k] = grid.elem_ijk(e);
        field[at([i + 1, j + 1, k + 1])] = *d;
    }
    let mut ids = vec![u32::MAX; total * 8];
    let mut out = Surface::default();
    // Point on the edge from sample `p` along corner bits `dir`.
    let mut point = |out: &mut Surface, p: [usize; 3], dir: usize| -> u32 {
        let a = at(p);
        let slot = &mut ids[a * 8 + dir];
        if *slot != u32::MAX {
            return *slot;
        }
        let step: [usize; 3] = std::array::from_fn(|t| dir >> t & 1);
        let q: [usize; 3] = std::array::from_fn(|t| p[t] + step[t]);
        let (fa, fb) = (field[a], field[at(q)]);
        // Kept off the ends so no two points ever coincide.
        let t = ((iso - fa) / (fb - fa)).clamp(0.02, 0.98);
        let mut x: [f32; 3] = std::array::from_fn(|s| {
            ((p[s] as f64 - 0.5 + t as f64 * step[s] as f64) * grid.h) as f32
        });
        x[2] *= depth_scale as f32;
        let s = if fa >= iso { p } else { q };
        out.points.push(x);
        out.cell
            .push(grid.elem(s[0] - 1, s[1] - 1, s[2] - 1) as u32);
        *slot = out.points.len() as u32 - 1;
        *slot
    };
    for k in 0..n[2] - 1 {
        for j in 0..n[1] - 1 {
            for i in 0..n[0] - 1 {
                let base = [i, j, k];
                let mut mask = 0u32;
                for c in 0..8usize {
                    let q = [i + (c & 1), j + (c >> 1 & 1), k + (c >> 2)];
                    mask |= ((field[at(q)] >= iso) as u32) << c;
                }
                if mask == 0 || mask == 255 {
                    continue;
                }
                for (perm, even) in PERMUTATIONS {
                    // Corner bits along one path from corner 0 to corner 7.
                    let v1 = 1 << perm[0];
                    let v2 = v1 | 1 << perm[1];
                    let v = [0usize, v1, v2, 7];
                    let inside = v.map(|c| mask >> c & 1 == 1);
                    let count = inside.iter().filter(|b| **b).count();
                    if count == 0 || count == 4 {
                        continue;
                    }
                    let mut edge = |out: &mut Surface, a: usize, b: usize| {
                        let (a, b) = (v[a.min(b)], v[a.max(b)]);
                        let p = std::array::from_fn(|t| base[t] + (a >> t & 1));
                        point(out, p, b & !a)
                    };
                    // Order the four corners: inside first (or the lone one first).
                    let lone = match count {
                        1 => inside.iter().position(|b| *b),
                        3 => inside.iter().position(|b| !*b),
                        _ => None,
                    };
                    let mut o: Vec<usize> = match lone {
                        Some(l) => {
                            let mut o = vec![l];
                            o.extend((0..4).filter(|x| *x != l));
                            o
                        }
                        None => {
                            let mut o: Vec<usize> = (0..4).filter(|x| inside[*x]).collect();
                            o.extend((0..4).filter(|x| !inside[*x]));
                            o
                        }
                    };
                    let mut swaps = 0;
                    for a in 0..4 {
                        for b in a + 1..4 {
                            swaps += (o[a] > o[b]) as usize;
                        }
                    }
                    // Make the order right-handed.
                    if (swaps % 2 == 0) != even {
                        o.swap(2, 3);
                    }
                    if lone.is_some() {
                        let a = edge(&mut out, o[0], o[1]);
                        let b = edge(&mut out, o[0], o[2]);
                        let c = edge(&mut out, o[0], o[3]);
                        out.triangles
                            .push(if count == 1 { [a, b, c] } else { [a, c, b] });
                    } else {
                        let ik = edge(&mut out, o[0], o[2]);
                        let il = edge(&mut out, o[0], o[3]);
                        let jl = edge(&mut out, o[1], o[3]);
                        let jk = edge(&mut out, o[1], o[2]);
                        out.triangles.push([ik, il, jl]);
                        out.triangles.push([ik, jl, jk]);
                    }
                }
            }
        }
    }
    out
}

impl Surface {
    pub fn normals(&self) -> Vec<[f32; 3]> {
        let mut n = vec![[0.0f32; 3]; self.points.len()];
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.points[i as usize]);
            let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
            let x = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            for i in t {
                for s in 0..3 {
                    n[*i as usize][s] += x[s];
                }
            }
        }
        for v in &mut n {
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-30);
            v.iter_mut().for_each(|x| *x /= l);
        }
        n
    }

    pub fn check(&self) -> MeshReport {
        // Each directed edge must appear once, and once the other way round.
        let mut edges: Vec<(u64, bool)> = Vec::with_capacity(self.triangles.len() * 3);
        let mut degenerate = 0;
        let mut volume = 0.0f64;
        let mut parent: Vec<u32> = (0..self.points.len() as u32).collect();
        fn root(p: &mut [u32], mut i: u32) -> u32 {
            while p[i as usize] != i {
                p[i as usize] = p[p[i as usize] as usize];
                i = p[i as usize];
            }
            i
        }
        for t in &self.triangles {
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                degenerate += 1;
            }
            for s in 0..3 {
                let (a, b) = (t[s], t[(s + 1) % 3]);
                edges.push((((a.min(b) as u64) << 32) | a.max(b) as u64, a < b));
                let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                parent[ra as usize] = rb;
            }
            let [a, b, c] = t.map(|i| self.points[i as usize].map(|v| v as f64));
            volume += (a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0])
                + a[2] * (b[0] * c[1] - b[1] * c[0]))
                / 6.0;
        }
        edges.sort_unstable();
        let (mut open_edges, mut touching) = (0, 0);
        for c in edges.chunk_by(|a, b| a.0 == b.0) {
            let up = c.iter().filter(|e| e.1).count();
            if 2 * up != c.len() {
                open_edges += 1;
            } else if c.len() > 2 {
                touching += 1;
            }
        }
        let mut roots: Vec<u32> = self
            .triangles
            .iter()
            .map(|t| root(&mut parent, t[0]))
            .collect();
        roots.sort_unstable();
        roots.dedup();
        MeshReport {
            open_edges,
            touching,
            degenerate,
            bodies: roots.len(),
            volume,
        }
    }

    /// Wavefront OBJ in millimetres: points, then triangles numbered from one.
    pub fn obj(&self) -> String {
        let mut out = String::with_capacity(40 * (self.points.len() + self.triangles.len()));
        out.push_str("# toposimlite, units: mm\n");
        for p in &self.points {
            out.push_str(&format!(
                "v {} {} {}\n",
                p[0] * 1000.0,
                p[1] * 1000.0,
                p[2] * 1000.0
            ));
        }
        for t in &self.triangles {
            out.push_str(&format!("f {} {} {}\n", t[0] + 1, t[1] + 1, t[2] + 1));
        }
        out
    }

    /// Binary STL in millimetres.
    pub fn stl(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(84 + 50 * self.triangles.len());
        let mut head = [b' '; 80];
        let text = b"toposimlite, units: mm";
        head[..text.len()].copy_from_slice(text);
        out.extend(head);
        out.extend((self.triangles.len() as u32).to_le_bytes());
        for t in &self.triangles {
            let [a, b, c] = t.map(|i| self.points[i as usize].map(|v| v * 1000.0));
            let u: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let v: [f32; 3] = std::array::from_fn(|i| c[i] - a[i]);
            let n = [
                u[1] * v[2] - u[2] * v[1],
                u[2] * v[0] - u[0] * v[2],
                u[0] * v[1] - u[1] * v[0],
            ];
            let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-30);
            for x in n.map(|v| v / l).iter().chain(&a).chain(&b).chain(&c) {
                out.extend(x.to_le_bytes());
            }
            out.extend([0, 0]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obj_lists_points_in_mm_and_triangles_from_one() {
        let s = Surface {
            points: vec![[0.0, 0.0, 0.0], [0.001, 0.0, 0.0], [0.0, 0.002, 0.0]],
            triangles: vec![[0, 1, 2]],
            cell: vec![0; 3],
        };
        let text = s.obj();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[2], "v 1 0 0");
        assert_eq!(lines[3], "v 0 2 0");
        assert_eq!(lines[4], "f 1 2 3");
    }

    #[test]
    fn block_is_closed_with_the_right_size() {
        let g = Grid::new(10, 6, 4, 0.01);
        let s = surface(g, &[1.0; 240], 0.5, 1.0);
        let r = s.check();
        assert_eq!((r.open_edges, r.degenerate, r.bodies), (0, 0, 1));
        // Faces sit exactly on the block; edges are slightly rounded off.
        assert!(
            r.volume > 0.9 * 240e-6 && r.volume <= 240e-6,
            "{}",
            r.volume
        );
        let top = s.points.iter().fold(0.0f32, |m, p| m.max(p[0]));
        assert!((top - 0.1).abs() < 1e-6);
        assert!(s.points.iter().all(|p| p.iter().all(|v| *v > -1e-6)));
    }

    #[test]
    fn sphere_volume() {
        let g = Grid::new(40, 40, 40, 0.01);
        let d: Vec<f32> = (0..g.elements())
            .map(|e| {
                let p = g.elem_ijk(e).map(|v| v as f32 + 0.5 - 20.0);
                let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
                (15.0 - r + 0.5).clamp(0.0, 1.0)
            })
            .collect();
        let r = surface(g, &d, 0.5, 1.0).check();
        let want = 4.0 / 3.0 * std::f64::consts::PI * 0.15f64.powi(3);
        assert!((r.volume / want - 1.0).abs() < 0.02, "{} {want}", r.volume);
        assert_eq!((r.open_edges, r.bodies), (0, 1));
    }

    #[test]
    fn random_fields_are_always_closed() {
        let g = Grid::new(14, 11, 9, 1.0);
        for seed in 0..12 {
            let d: Vec<f32> = (0..g.elements())
                .map(|e| ((e * 7919 + seed * 104729) as f32 * 0.618_034).fract())
                .collect();
            for iso in [0.3, 0.5, 0.8] {
                let r = surface(g, &d, iso, 1.0).check();
                assert_eq!((r.open_edges, r.degenerate), (0, 0));
                assert!(r.volume > 0.0);
            }
        }
    }

    #[test]
    fn values_exactly_at_the_threshold_stay_closed() {
        let g = Grid::new(8, 8, 8, 1.0);
        let d: Vec<f32> = (0..512).map(|e| [0.0, 0.5, 1.0][e * 31 % 3]).collect();
        assert_eq!(surface(g, &d, 0.5, 1.0).check().open_edges, 0);
    }

    #[test]
    fn separate_pieces_are_counted_and_depth_scales() {
        let g = Grid::new(9, 3, 1, 1.0);
        let d: Vec<f32> = (0..27)
            .map(|e| if g.elem_ijk(e)[0] == 4 { 0.0 } else { 1.0 })
            .collect();
        let s = surface(g, &d, 0.5, 10.0);
        assert_eq!(s.check().bodies, 2);
        let top = s.points.iter().fold(0.0f32, |m, p| m.max(p[2]));
        assert!((top - 10.0).abs() < 1e-5);
    }

    #[test]
    fn broken_meshes_are_blocked() {
        let g = Grid::new(4, 4, 4, 1.0);
        let good = surface(g, &[1.0; 64], 0.5, 1.0);
        assert_eq!(good.check().problem(), None);
        let mut hole = good.clone();
        hole.triangles.pop();
        assert!(hole.check().problem().is_some());
        let mut flipped = good.clone();
        flipped.triangles[3].swap(0, 1);
        assert!(flipped.check().problem().is_some());
        assert!(Surface::default().check().problem().is_some());
    }

    #[test]
    fn stl_layout() {
        let s = surface(Grid::new(2, 2, 2, 0.01), &[1.0; 8], 0.5, 1.0);
        let b = s.stl();
        assert_eq!(b.len(), 84 + 50 * s.triangles.len());
        let n = u32::from_le_bytes(b[80..84].try_into().unwrap());
        assert_eq!(n as usize, s.triangles.len());
        let mut top = 0.0f32;
        for t in b[84..].chunks(50) {
            for v in t[12..48].chunks(4) {
                top = top.max(f32::from_le_bytes(v.try_into().unwrap()));
            }
        }
        assert!((top - 20.0).abs() < 1e-3); // 2 cells of 10 mm
    }
}
