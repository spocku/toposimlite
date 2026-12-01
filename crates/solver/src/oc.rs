//! Material model, compliance gradient and the optimality-criteria update.
use crate::element::Ke;
use rayon::prelude::*;
use topo_core::Problem;

#[derive(Clone, Copy, Debug)]
pub struct Simp {
    pub penalty: f64,
    /// Void stiffness as a fraction of solid.
    pub void_ratio: f64,
}

impl Default for Simp {
    fn default() -> Self {
        Self {
            penalty: 3.0,
            void_ratio: 1e-6,
        }
    }
}

impl Simp {
    /// Stiffness of every cell; exactly zero outside the part.
    pub fn modulus(&self, p: &Problem, rho: &[f64]) -> Vec<f64> {
        let lo = self.void_ratio;
        rho.par_iter()
            .enumerate()
            .map(|(e, r)| {
                if p.active(e) {
                    p.e0 * (lo + r.powf(self.penalty) * (1.0 - lo))
                } else {
                    0.0
                }
            })
            .collect()
    }
}

/// Change of `l . u` with density when K(rho) u = f(rho), for a fixed adjoint `l`:
/// `l . (df/drho - dK/drho u)`.
pub fn stiffness_change(
    p: &Problem,
    case: usize,
    ke: &Ke,
    simp: Simp,
    rho: &[f64],
    u: &[f64],
    l: &[f64],
) -> Vec<f64> {
    let g = &p.grid;
    let weight = p.density * g.h.powi(3) / 8.0;
    (0..g.elements())
        .into_par_iter()
        .map(|e| {
            if !p.active(e) {
                return 0.0;
            }
            let nodes = g.elem_nodes(e);
            let at =
                |v: &[f64]| -> [f64; 24] { std::array::from_fn(|i| v[3 * nodes[i / 3] + i % 3]) };
            let (v, w) = (at(u), at(l));
            let energy: f64 = (0..24)
                .map(|i| w[i] * (0..24).map(|j| ke[i][j] * v[j]).sum::<f64>())
                .sum();
            let pull = p.body(case, e);
            let body: f64 = (0..24).map(|i| weight * pull[i % 3] * w[i]).sum();
            let stiff = simp.penalty * rho[e].powf(simp.penalty - 1.0);
            body - stiff * p.e0 * (1.0 - simp.void_ratio) * energy
        })
        .collect()
}

/// Compliance of one case, and its gradient by physical density.
pub fn compliance_and_gradient(
    p: &Problem,
    case: usize,
    ke: &Ke,
    simp: Simp,
    rho: &[f64],
    u: &[f64],
) -> (f64, Vec<f64>) {
    let g = &p.grid;
    let weight = p.density * g.h.powi(3) / 8.0;
    let d: Vec<f64> = (0..g.elements())
        .into_par_iter()
        .map(|e| {
            if !p.active(e) {
                return 0.0;
            }
            let nodes = g.elem_nodes(e);
            let v: [f64; 24] = std::array::from_fn(|i| u[3 * nodes[i / 3] + i % 3]);
            let energy: f64 = (0..24)
                .map(|i| v[i] * (0..24).map(|j| ke[i][j] * v[j]).sum::<f64>())
                .sum();
            let pull = p.body(case, e);
            // Self-weight grows with density, so the load changes too.
            let body: f64 = (0..24).map(|i| weight * pull[i % 3] * v[i]).sum();
            let stiff = simp.penalty * rho[e].powf(simp.penalty - 1.0);
            2.0 * body - stiff * p.e0 * (1.0 - simp.void_ratio) * energy
        })
        .collect();
    let f = p.case_force(case, rho);
    (crate::cpu::dot(&f, u), d)
}

/// `dv` is the gradient of total volume; `target` is the wanted `dv . x`. Goes as far towards it
/// as one step may. None when nothing pulls the design anywhere.
pub fn oc_update(x: &[f64], dc: &[f64], dv: &[f64], target: f64, step: f64) -> Option<Vec<f64>> {
    let next = |x: f64, dc: f64, dv: f64, lambda: f64| -> f64 {
        if dv <= 0.0 {
            return x; // fully sharpened: this variable has no say any more
        }
        let want = x * ((-dc).max(0.0) / (dv * lambda)).sqrt();
        want.clamp((x - step).max(0.0), (x + step).min(1.0))
    };
    let volume = |lambda: f64| -> f64 {
        x.par_iter()
            .zip(dc.par_iter().zip(dv))
            .with_min_len(4096)
            .map(|(&x, (&dc, &dv))| dv * next(x, dc, dv, lambda))
            .sum()
    };
    // Bracket in log space so the units of compliance do not matter.
    let scale = dc
        .iter()
        .zip(dv)
        .filter(|(_, v)| **v > 0.0)
        .map(|(c, v)| -c / v)
        .fold(0.0, f64::max);
    if !(scale.is_finite() && scale > 0.0) {
        return None;
    }
    let (mut lo, mut hi) = ((scale * 1e-30).ln(), (scale * 1e6).ln());
    for _ in 0..60 {
        let mid = 0.5 * (lo + hi);
        if volume(mid.exp()) > target {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let lambda = (0.5 * (lo + hi)).exp();
    Some(
        x.par_iter()
            .zip(dc.par_iter().zip(dv))
            .map(|(&x, (&dc, &dv))| next(x, dc, dv, lambda))
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::{CpuSolver, LinearSolver, SolveOpts};
    use crate::element::h8_stiffness;
    use crate::filter::DensityFilter;
    use topo_core::{Cell, Grid};

    fn eval(p: &Problem, f: &DensityFilter, x: &[f64]) -> (f64, Vec<f64>) {
        let simp = Simp::default();
        let rho = f.apply(x);
        let opts = SolveOpts {
            tolerance: 1e-12,
            ..Default::default()
        };
        let (mut c, mut d) = (0.0, vec![0.0; x.len()]);
        for i in 0..p.cases.len() {
            let mut u = vec![0.0; p.grid.dofs()];
            let force = p.case_force(i, &rho);
            CpuSolver
                .solve(p, &force, &simp.modulus(p, &rho), &mut u, &opts)
                .unwrap();
            let ke = h8_stiffness(p.nu, p.grid.h);
            let (ci, di) = compliance_and_gradient(p, i, &ke, simp, &rho, &u);
            c += p.cases[i].weight * ci;
            d.iter_mut()
                .zip(&di)
                .for_each(|(d, v)| *d += p.cases[i].weight * v);
        }
        (c, f.transpose(&d))
    }

    fn check_gradient(p: &Problem) {
        let f = DensityFilter::new(p.grid, 1.5, &p.cells);
        let x: Vec<f64> = (0..72)
            .map(|e| match p.cells[e] {
                Cell::Void => 0.0,
                Cell::Keep => 1.0,
                Cell::Design => 0.3 + 0.5 * (e as f64 * 12.9898).sin().abs(),
            })
            .collect();
        let (_, grad) = eval(p, &f, &x);
        let top = grad.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        for e in (0..72).filter(|&e| p.cells[e] == Cell::Design) {
            let h = 1e-5;
            let mut a = x.clone();
            a[e] += h;
            let mut b = x.clone();
            b[e] -= h;
            let fd = (eval(p, &f, &a).0 - eval(p, &f, &b).0) / (2.0 * h);
            let tol = 1e-4 * fd.abs().max(1e-3 * top);
            assert!((grad[e] - fd).abs() < tol, "cell {e}: {} vs {fd}", grad[e]);
        }
    }

    #[test]
    fn gradient_matches_finite_differences_everywhere() {
        check_gradient(&Problem::cantilever(Grid::new(6, 4, 3, 0.01)));
    }

    #[test]
    fn gradient_with_holes_keep_cells_two_cases_and_self_weight() {
        let mut p = Problem::cantilever(Grid::new(6, 4, 3, 0.1));
        p.cells[p.grid.elem(3, 2, 1)] = Cell::Void;
        p.cells[p.grid.elem(4, 2, 1)] = Cell::Void;
        for k in 0..3 {
            let e = p.grid.elem(5, 0, k);
            p.cells[e] = Cell::Keep;
        }
        let mut second = p.cases[0].clone();
        second.weight = 0.65;
        second.force.iter_mut().for_each(|f| *f *= -0.3);
        second.gravity = [1.0, -9.81, 3.0];
        second.spin = Some(topo_core::Spin {
            axis: [0.0, 0.6, 0.8],
            point: [0.1, 0.05, 0.2],
            omega: 20.0,
        });
        p.cases.push(second);
        check_gradient(&p);
    }

    #[test]
    fn oc_hits_filtered_volume() {
        let p = Problem::cantilever(Grid::new(6, 4, 3, 0.01));
        let f = DensityFilter::new(p.grid, 1.5, &p.cells);
        let x = vec![0.4; 72];
        let (_, dc) = eval(&p, &f, &x);
        let dv = f.transpose(&vec![1.0; 72]);
        let y = oc_update(&x, &dc, &dv, 0.4 * 72.0, 0.2).unwrap();
        let mean = f.apply(&y).iter().sum::<f64>() / 72.0;
        assert!((mean - 0.4).abs() < 1e-4);
        assert!(y.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn a_far_target_is_approached_by_one_step() {
        let y = oc_update(&[0.1; 8], &[-1.0; 8], &[1.0; 8], 7.9, 0.2).unwrap();
        assert!(y.iter().all(|v| (v - 0.3).abs() < 1e-9));
        assert!(oc_update(&[0.1; 8], &[0.0; 8], &[1.0; 8], 7.9, 0.2).is_none());
    }
}
