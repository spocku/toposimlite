//! How many cells thick the struts of a result are.
use rayon::prelude::*;
use topo_core::Grid;

/// Squared distance (cells) from every cell to the nearest one that is not solid. Outside the
/// grid counts as not solid, except across the faces of a plate.
pub fn distance_squared(g: &Grid, solid: &[bool]) -> Vec<f32> {
    let n = [g.nx, g.ny, g.nz];
    let far = (g.nx + g.ny + g.nz) as f32 * 4.0;
    let mut d: Vec<f32> = solid
        .iter()
        .map(|s| if *s { far * far } else { 0.0 })
        .collect();
    let stride = [1, g.nx, g.nx * g.ny];
    for a in 0..3 {
        if n[a] == 1 {
            continue;
        }
        let (b, c) = ((a + 1) % 3, (a + 2) % 3);
        let lines: Vec<(usize, Vec<f32>)> = (0..n[b] * n[c])
            .into_par_iter()
            .map(|i| {
                let start = (i % n[b]) * stride[b] + (i / n[b]) * stride[c];
                // One empty cell beyond each end.
                let mut line = vec![0.0f32; n[a] + 2];
                for k in 0..n[a] {
                    line[k + 1] = d[start + k * stride[a]];
                }
                (start, lower_envelope(&line))
            })
            .collect();
        for (start, line) in lines {
            for k in 0..n[a] {
                d[start + k * stride[a]] = line[k + 1];
            }
        }
    }
    d
}

/// Felzenszwalb and Huttenlocher's one-dimensional squared-distance transform.
fn lower_envelope(f: &[f32]) -> Vec<f32> {
    let n = f.len();
    let mut v = vec![0usize; n];
    let mut z = vec![0.0f32; n + 1];
    let mut k = 0;
    z[0] = f32::NEG_INFINITY;
    z[1] = f32::INFINITY;
    let cross = |p: usize, q: usize| {
        ((f[q] + (q * q) as f32) - (f[p] + (p * p) as f32)) / (2.0 * (q as f32 - p as f32))
    };
    for q in 1..n {
        let mut s = cross(v[k], q);
        while s <= z[k] {
            k -= 1;
            s = cross(v[k], q);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f32::INFINITY;
    }
    k = 0;
    (0..n)
        .map(|q| {
            while z[k + 1] < q as f32 {
                k += 1;
            }
            (q as f32 - v[k] as f32).powi(2) + f[v[k]]
        })
        .collect()
}

/// Thickness in cells along the middle of every strut or wall, smallest first.
pub fn struts(g: &Grid, density: &[f32], threshold: f32) -> Vec<f32> {
    let solid: Vec<bool> = density.iter().map(|d| *d >= threshold).collect();
    let d = distance_squared(g, &solid);
    let n = [g.nx as isize, g.ny as isize, g.nz as isize];
    let mut out: Vec<f32> = (0..g.elements())
        .into_par_iter()
        .filter(|&e| solid[e])
        .filter_map(|e| {
            let p = g.elem_ijk(e).map(|v| v as isize);
            // The middle of a strut is as deep as anything next to it.
            for k in -1..=1isize {
                for j in -1..=1isize {
                    for i in -1..=1isize {
                        let q = [p[0] + i, p[1] + j, p[2] + k];
                        if (0..3).all(|a| q[a] >= 0 && q[a] < n[a]) {
                            let f = g.elem(q[0] as usize, q[1] as usize, q[2] as usize);
                            if d[f] > d[e] + 1e-3 {
                                return None;
                            }
                        }
                    }
                }
            }
            Some(2.0 * d[e].sqrt() - 1.0)
        })
        .collect();
    out.sort_by(f32::total_cmp);
    out
}

/// The thickness that nine tenths of the struts reach.
pub fn thin_end(g: &Grid, density: &[f32], threshold: f32) -> Option<f32> {
    let s = struts(g, density, threshold);
    (!s.is_empty()).then(|| s[s.len() / 10])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances_match_a_direct_search() {
        let g = Grid::new(9, 7, 5, 1.0);
        let solid: Vec<bool> = (0..g.elements())
            .map(|e| (e as f64 * 91.7).sin() > -0.8)
            .collect();
        let d = distance_squared(&g, &solid);
        for e in 0..g.elements() {
            let p = g.elem_ijk(e).map(|v| v as f32);
            let n = [9.0f32, 7.0, 5.0];
            let mut want = f32::MAX;
            for a in 0..3 {
                want = want.min((p[a] + 1.0).powi(2)).min((n[a] - p[a]).powi(2));
            }
            for f in (0..g.elements()).filter(|f| !solid[*f]) {
                let q = g.elem_ijk(f).map(|v| v as f32);
                want = want.min((0..3).map(|a| (p[a] - q[a]).powi(2)).sum());
            }
            if !solid[e] {
                want = 0.0;
            }
            assert!((d[e] - want).abs() < 1e-3, "{e}: {} {want}", d[e]);
        }
    }

    #[test]
    fn a_bar_five_cells_thick_measures_five() {
        let g = Grid::new(30, 15, 15, 1.0);
        let rho: Vec<f32> = (0..g.elements())
            .map(|e| {
                let [_, j, k] = g.elem_ijk(e);
                ((5..10).contains(&j) && (5..10).contains(&k)) as u8 as f32
            })
            .collect();
        assert_eq!(thin_end(&g, &rho, 0.5), Some(5.0));
    }

    #[test]
    fn a_plate_strut_ignores_the_plate_thickness() {
        let g = Grid::new(30, 12, 1, 1.0);
        let rho: Vec<f32> = (0..g.elements())
            .map(|e| (3..6).contains(&g.elem_ijk(e)[1]) as u8 as f32)
            .collect();
        assert_eq!(thin_end(&g, &rho, 0.5), Some(3.0));
    }
}
