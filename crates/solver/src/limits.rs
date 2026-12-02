//! Limits on stress and on the share of material in every neighbourhood. Both are one
//! smooth number standing for a maximum, rescaled so the true maximum is what is limited.
use crate::element::{elasticity, strain_matrix};
use crate::recover::von_mises;
use rayon::prelude::*;
use topo_core::{Cell, Grid, Problem};

/// Power of the smooth maximum.
const P: f64 = 8.0;
/// Stress of half-empty material is scaled by about `rho^0.5`, so thin material can vanish.
const RELAX: f64 = 0.5;
const SHIFT: f64 = 1e-3;
/// Share of the stress that counts close to supports and loads.
const NEAR: f64 = 0.5;

fn relax(r: f64) -> f64 {
    (r.max(0.0) + SHIFT).powf(RELAX) - SHIFT.powf(RELAX)
}
fn relax_slope(r: f64) -> f64 {
    RELAX * (r.max(0.0) + SHIFT).powf(RELAX - 1.0)
}

/// Keeps `factor * smooth maximum` close to the true maximum.
#[derive(Clone, Copy, Default)]
pub struct Rescale(Option<f64>);

impl Rescale {
    pub fn next(&mut self, largest: f64, smooth: f64) -> f64 {
        let now = largest / smooth.max(1e-300);
        let c = match self.0 {
            Some(old) => 0.5 * old + 0.5 * now,
            None => now,
        };
        self.0 = Some(c);
        c
    }
}

pub struct StressCheck {
    /// Share of a cell's stress that counts: 0 for cells not taking part, less than 1 near
    /// supports and loads.
    pub on: Vec<f64>,
    pub limit: f64,
    /// Stress from corner displacements: D B.
    db: [[f64; 24]; 6],
}

/// Values for all load cases at once.
pub struct StressValue {
    /// Largest relaxed stress, as a share of the limit.
    pub largest: f64,
    /// Smooth maximum, as a share of the limit.
    pub smooth: f64,
    /// Derivative of the smooth maximum by each case's displacements.
    pub by_u: Vec<Vec<f64>>,
    /// Direct derivative by density, without the displacement part.
    pub by_rho: Vec<f64>,
}

impl StressCheck {
    /// `skip`: cells this close to a support or load point may carry twice the limit. Leaving
    /// them out altogether would let the optimizer remove the part there.
    pub fn new(p: &Problem, limit: f64, skip: f64) -> Self {
        let g = &p.grid;
        let mut near = vec![false; g.elements()];
        // In a plate the middle plane is held in z everywhere, which is not a support.
        let plate = g.nz == 1;
        let special: Vec<usize> = (0..g.nodes())
            .filter(|&n| {
                let alive = around(g, n).any(|e| p.active(e));
                let held = (0..3).any(|a| p.fixed[3 * n + a] && !(plate && a == 2));
                let loaded = p
                    .cases
                    .iter()
                    .any(|c| (0..3).any(|a| c.force[3 * n + a] != 0.0));
                alive && (held || loaded)
            })
            .collect();
        let reach = skip.ceil() as isize + 1;
        let n = [g.nx as isize, g.ny as isize, g.nz as isize];
        for m in special {
            let q = g.node_ijk(m).map(|v| v as isize);
            for k in (q[2] - reach).max(0)..(q[2] + reach).min(n[2]) {
                for j in (q[1] - reach).max(0)..(q[1] + reach).min(n[1]) {
                    for i in (q[0] - reach).max(0)..(q[0] + reach).min(n[0]) {
                        let d: f64 = [i - q[0], j - q[1], k - q[2]]
                            .iter()
                            .enumerate()
                            .filter(|(a, _)| !(plate && *a == 2))
                            .map(|(_, v)| (*v as f64 + 0.5).powi(2))
                            .sum();
                        if d.sqrt() < skip {
                            near[g.elem(i as usize, j as usize, k as usize)] = true;
                        }
                    }
                }
            }
        }
        let b = strain_matrix([0.0; 3], g.h);
        let d = elasticity(p.e0, p.nu);
        let db = std::array::from_fn(|r| {
            std::array::from_fn(|i| (0..6).map(|k| d[r][k] * b[k][i]).sum())
        });
        Self {
            on: (0..g.elements())
                .map(|e| match (p.active(e), near[e]) {
                    (false, _) => 0.0,
                    (true, true) => NEAR,
                    (true, false) => 1.0,
                })
                .collect(),
            limit,
            db,
        }
    }

    pub fn checked(&self) -> usize {
        self.on.iter().filter(|v| **v == 1.0).count()
    }

    fn stress(&self, g: &Grid, e: usize, u: &[f64]) -> ([f64; 6], [usize; 8]) {
        let nodes = g.elem_nodes(e);
        let s = std::array::from_fn(|r| {
            (0..24)
                .map(|i| self.db[r][i] * u[3 * nodes[i / 3] + i % 3])
                .sum()
        });
        (s, nodes)
    }

    pub fn evaluate(&self, p: &Problem, rho: &[f64], u: &[Vec<f64>]) -> StressValue {
        let g = &p.grid;
        let n = g.elements();
        // Relaxed stress over limit, per case and cell.
        let values: Vec<Vec<f64>> = u
            .iter()
            .map(|u| {
                (0..n)
                    .into_par_iter()
                    .map(|e| {
                        if self.on[e] == 0.0 {
                            return 0.0;
                        }
                        self.on[e] * relax(rho[e]) * von_mises(&self.stress(g, e, u).0) / self.limit
                    })
                    .collect()
            })
            .collect();
        let largest = values.iter().flatten().fold(0.0f64, |m, v| m.max(*v));
        // Scaled by the largest so powers neither overflow nor vanish.
        let scale = largest.max(1e-300);
        let sum: f64 = values
            .iter()
            .map(|v| v.par_iter().map(|v| (v / scale).powf(P)).sum::<f64>())
            .sum::<f64>()
            .max(1e-300);
        let smooth = scale * sum.powf(1.0 / P);
        let front = sum.powf(1.0 / P - 1.0);
        let mut by_rho = vec![0.0; n];
        let mut by_u = vec![];
        for (value, u) in values.iter().zip(u) {
            let parts: Vec<Option<([f64; 24], f64)>> = (0..n)
                .into_par_iter()
                .map(|e| {
                    if value[e] <= 1e-6 * scale {
                        return None;
                    }
                    let weight = self.on[e] * front * (value[e] / scale).powf(P - 1.0) / self.limit;
                    let (s, _) = self.stress(g, e, u);
                    let vm = von_mises(&s).max(1e-300);
                    let m = (s[0] + s[1] + s[2]) / 3.0;
                    // d(von Mises)/d(stress)
                    let dv: [f64; 6] = std::array::from_fn(|i| {
                        if i < 3 {
                            1.5 * (s[i] - m) / vm
                        } else {
                            3.0 * s[i] / vm
                        }
                    });
                    let k = weight * relax(rho[e]);
                    let f = std::array::from_fn(|i| {
                        k * (0..6).map(|r| dv[r] * self.db[r][i]).sum::<f64>()
                    });
                    Some((f, weight * relax_slope(rho[e]) * vm))
                })
                .collect();
            let mut d = vec![0.0; g.dofs()];
            for (e, part) in parts.iter().enumerate() {
                if let Some((f, r)) = part {
                    by_rho[e] += r;
                    let nodes = g.elem_nodes(e);
                    for i in 0..24 {
                        d[3 * nodes[i / 3] + i % 3] += f[i];
                    }
                }
            }
            for (d, fixed) in d.iter_mut().zip(&p.fixed) {
                if *fixed {
                    *d = 0.0;
                }
            }
            by_u.push(d);
        }
        StressValue {
            largest,
            smooth,
            by_u,
            by_rho,
        }
    }
}

fn around(g: &Grid, node: usize) -> impl Iterator<Item = usize> + '_ {
    let [i, j, k] = g.node_ijk(node);
    (0..8).filter_map(move |c| {
        let (a, b, d) = (c & 1, c >> 1 & 1, c >> 2);
        (i >= a && j >= b && k >= d && i - a < g.nx && j - b < g.ny && k - d < g.nz)
            .then(|| g.elem(i - a, j - b, k - d))
    })
}

/// Mean density of the design cells within a radius (cells) of every design cell.
pub struct LocalVolume {
    grid: Grid,
    design: Vec<bool>,
    /// Rows of the ball: offsets in y and z, half length in x.
    rows: Vec<([isize; 2], isize)>,
    count: Vec<f64>,
    cells: f64,
}

/// Power of the smooth maximum of neighbourhood shares (Wu et al. 2018).
const LOCAL_P: f64 = 16.0;

impl LocalVolume {
    pub fn new(grid: Grid, cells: &[Cell], radius: f64) -> Self {
        let r = radius.floor() as isize;
        let mut rows = vec![];
        for z in -r..=r {
            for y in -r..=r {
                let left = radius * radius - (y * y + z * z) as f64;
                if left >= 0.0 {
                    rows.push(([y, z], left.sqrt().floor() as isize));
                }
            }
        }
        let design: Vec<bool> = cells.iter().map(|c| *c == Cell::Design).collect();
        let mut l = Self {
            grid,
            rows,
            count: vec![],
            cells: design.iter().filter(|d| **d).count() as f64,
            design,
        };
        let ones: Vec<f64> = l.design.iter().map(|d| *d as u8 as f64).collect();
        l.count = l.sum(&ones);
        l
    }

    /// Sum over the ball around every design cell; `x` is ignored elsewhere.
    fn sum(&self, x: &[f64]) -> Vec<f64> {
        let g = &self.grid;
        // Running totals along x turn every row of the ball into one subtraction.
        let mut total = vec![0.0; (g.nx + 1) * g.ny * g.nz];
        total
            .par_chunks_mut(g.nx + 1)
            .enumerate()
            .for_each(|(row, t)| {
                for i in 0..g.nx {
                    let e = row * g.nx + i;
                    t[i + 1] = t[i] + if self.design[e] { x[e] } else { 0.0 };
                }
            });
        (0..g.elements())
            .into_par_iter()
            .map(|e| {
                if !self.design[e] {
                    return 0.0;
                }
                let [i, j, k] = g.elem_ijk(e);
                let mut s = 0.0;
                for ([dy, dz], half) in &self.rows {
                    let (y, z) = (j as isize + dy, k as isize + dz);
                    if y < 0 || z < 0 || y >= g.ny as isize || z >= g.nz as isize {
                        continue;
                    }
                    let row = (y as usize + g.ny * z as usize) * (g.nx + 1);
                    let lo = (i as isize - half).max(0) as usize;
                    let hi = (i as isize + half + 1).min(g.nx as isize) as usize;
                    s += total[row + hi] - total[row + lo];
                }
                s
            })
            .collect()
    }

    /// Largest share, smooth maximum share, and the latter's gradient by density.
    pub fn evaluate(&self, rho: &[f64]) -> (f64, f64, Vec<f64>) {
        let share: Vec<f64> = self
            .sum(rho)
            .par_iter()
            .zip(&self.count)
            .map(|(s, n)| if *n > 0.0 { s / n } else { 0.0 })
            .collect();
        let largest = share.iter().fold(0.0f64, |m, v| m.max(*v));
        let scale = largest.max(1e-300);
        let mean = share
            .par_iter()
            .map(|v| (v / scale).powf(LOCAL_P))
            .sum::<f64>()
            / self.cells.max(1.0);
        let mean = mean.max(1e-300);
        let smooth = scale * mean.powf(1.0 / LOCAL_P);
        let front = mean.powf(1.0 / LOCAL_P - 1.0) / self.cells.max(1.0);
        let by_share: Vec<f64> = share
            .par_iter()
            .zip(&self.count)
            .map(|(v, n)| {
                if *n > 0.0 {
                    front * (v / scale).powf(LOCAL_P - 1.0) / n
                } else {
                    0.0
                }
            })
            .collect();
        // The ball is symmetric, so its transpose is itself.
        (largest, smooth, self.sum(&by_share))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::{CpuSolver, LinearSolver, SolveOpts};
    use crate::element::h8_stiffness;
    use crate::oc::{stiffness_change, Simp};

    fn solve(p: &Problem, rho: &[f64], force: &[f64]) -> Vec<f64> {
        let opts = SolveOpts {
            tolerance: 1e-11,
            ..Default::default()
        };
        let mut u = vec![0.0; p.grid.dofs()];
        let m = Simp::default().modulus(p, rho);
        CpuSolver.solve(p, force, &m, &mut u, &opts).unwrap();
        u
    }

    #[test]
    fn stress_gradient_with_two_cases_weight_spin_holes_and_keep_cells() {
        let mut p = Problem::cantilever(Grid::new(6, 4, 3, 0.1));
        p.cells[p.grid.elem(3, 2, 1)] = Cell::Void;
        p.cells[p.grid.elem(5, 0, 1)] = Cell::Keep;
        let mut second = p.cases[0].clone();
        second.force.iter_mut().for_each(|f| *f *= -0.7);
        second.gravity = [1.0, -9.81, 3.0];
        second.spin = Some(topo_core::Spin {
            axis: [0.0, 1.0, 0.0],
            point: [0.0; 3],
            omega: 30.0,
        });
        p.cases.push(second);
        let check = StressCheck::new(&p, 1e6, 1.2);
        assert!(check.checked() > 20 && check.checked() < 71);
        let rho: Vec<f64> = (0..72)
            .map(|e| match p.cells[e] {
                Cell::Void => 0.0,
                Cell::Keep => 1.0,
                Cell::Design => 0.25 + 0.6 * (e as f64 * 12.9898).sin().abs(),
            })
            .collect();
        let eval = |rho: &[f64]| {
            let u: Vec<Vec<f64>> = (0..2)
                .map(|c| solve(&p, rho, &p.case_force(c, rho)))
                .collect();
            (check.evaluate(&p, rho, &u), u)
        };
        let (v, u) = eval(&rho);
        let ke = h8_stiffness(p.nu, p.grid.h);
        let mut grad = v.by_rho.clone();
        for c in 0..2 {
            let l = solve(&p, &rho, &v.by_u[c]);
            let d = stiffness_change(&p, c, &ke, Simp::default(), &rho, &u[c], &l);
            grad.iter_mut().zip(d).for_each(|(g, d)| *g += d);
        }
        let top = grad.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        for e in (0..72).filter(|&e| p.cells[e] == Cell::Design) {
            let h = 1e-5;
            let (mut a, mut b) = (rho.clone(), rho.clone());
            a[e] += h;
            b[e] -= h;
            let fd = (eval(&a).0.smooth - eval(&b).0.smooth) / (2.0 * h);
            let tol = 1e-4 * fd.abs().max(1e-3 * top);
            assert!((grad[e] - fd).abs() < tol, "cell {e}: {} vs {fd}", grad[e]);
        }
    }

    #[test]
    fn smooth_stress_is_never_below_the_largest() {
        let p = Problem::cantilever(Grid::new(8, 4, 2, 0.01));
        let rho = vec![0.6; 64];
        let u = solve(&p, &rho, &p.cases[0].force);
        let v = StressCheck::new(&p, 1e6, 0.0).evaluate(&p, &rho, &[u]);
        assert!(v.smooth >= v.largest && v.smooth < 2.0 * v.largest);
    }

    #[test]
    fn local_share_matches_a_direct_count_and_its_gradient() {
        let g = Grid::new(7, 6, 5, 1.0);
        let mut cells = vec![Cell::Design; g.elements()];
        cells[g.elem(3, 3, 2)] = Cell::Void;
        cells[g.elem(4, 1, 3)] = Cell::Keep;
        let radius = 2.3;
        let l = LocalVolume::new(g, &cells, radius);
        let rho: Vec<f64> = (0..g.elements())
            .map(|e| 0.2 + 0.7 * (e as f64 * 7.13).sin().abs())
            .collect();
        let mut want = 0.0f64;
        for e in (0..g.elements()).filter(|&e| cells[e] == Cell::Design) {
            let p = g.elem_ijk(e);
            let (mut s, mut n) = (0.0, 0.0);
            for f in (0..g.elements()).filter(|&f| cells[f] == Cell::Design) {
                let q = g.elem_ijk(f);
                let d: f64 = (0..3).map(|a| (p[a] as f64 - q[a] as f64).powi(2)).sum();
                if d <= radius * radius {
                    s += rho[f];
                    n += 1.0;
                }
            }
            want = want.max(s / n);
        }
        let (largest, smooth, grad) = l.evaluate(&rho);
        assert!((largest - want).abs() < 1e-12);
        assert!(smooth <= largest);
        for e in (0..g.elements()).filter(|&e| cells[e] == Cell::Design) {
            let h = 1e-6;
            let (mut a, mut b) = (rho.clone(), rho.clone());
            a[e] += h;
            b[e] -= h;
            let fd = (l.evaluate(&a).1 - l.evaluate(&b).1) / (2.0 * h);
            assert!((grad[e] - fd).abs() < 1e-7, "cell {e}: {} {fd}", grad[e]);
        }
    }

    #[test]
    fn cells_near_supports_and_loads_may_carry_twice_as_much() {
        let p = Problem::cantilever(Grid::new(10, 4, 4, 1.0));
        let c = StressCheck::new(&p, 1.0, 2.0);
        let at = |i, j| c.on[p.grid.elem(i, j, 2)];
        assert_eq!((at(0, 2), at(1, 2), at(2, 2)), (NEAR, NEAR, 1.0));
        assert_eq!((at(9, 0), at(9, 3)), (NEAR, 1.0));
    }
}
