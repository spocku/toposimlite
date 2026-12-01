//! Material model, compliance gradient and the optimality-criteria update.
use crate::element::Ke;
use crate::filter::DensityFilter;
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
            void_ratio: 1e-9,
        }
    }
}

impl Simp {
    pub fn modulus(&self, e0: f64, rho: &[f64]) -> Vec<f64> {
        let lo = self.void_ratio;
        rho.par_iter()
            .map(|r| e0 * (lo + r.powf(self.penalty) * (1.0 - lo)))
            .collect()
    }
}

/// Compliance and its gradient with respect to the unfiltered design `x`.
pub fn compliance_and_gradient(
    p: &Problem,
    ke: &Ke,
    simp: Simp,
    filter: &DensityFilter,
    rho: &[f64],
    u: &[f64],
) -> (f64, Vec<f64>) {
    let g = &p.grid;
    let energy: Vec<f64> = (0..g.elements())
        .into_par_iter()
        .map(|e| {
            let nodes = g.elem_nodes(e);
            let v: [f64; 24] = std::array::from_fn(|i| u[3 * nodes[i / 3] + i % 3]);
            (0..24)
                .map(|i| v[i] * (0..24).map(|j| ke[i][j] * v[j]).sum::<f64>())
                .sum()
        })
        .collect();
    let modulus = simp.modulus(p.e0, rho);
    let c = modulus.par_iter().zip(&energy).map(|(m, e)| m * e).sum();
    let d: Vec<f64> = rho
        .par_iter()
        .zip(&energy)
        .map(|(r, e)| {
            -simp.penalty * r.powf(simp.penalty - 1.0) * p.e0 * (1.0 - simp.void_ratio) * e
        })
        .collect();
    (c, filter.transpose(&d))
}

/// `dv` is the gradient of total filtered volume; `target` is that volume (element count units).
/// Returns None when the bounds cannot reach the target volume.
pub fn oc_update(x: &[f64], dc: &[f64], dv: &[f64], target: f64) -> Option<Vec<f64>> {
    const MOVE: f64 = 0.2;
    let next = |x: f64, dc: f64, dv: f64, lambda: f64| -> f64 {
        let want = x * ((-dc).max(0.0) / (dv * lambda)).sqrt();
        want.clamp((x - MOVE).max(0.0), (x + MOVE).min(1.0))
    };
    let volume = |lambda: f64| -> f64 {
        x.par_iter()
            .zip(dc.par_iter().zip(dv))
            .with_min_len(4096)
            .map(|(&x, (&dc, &dv))| dv * next(x, dc, dv, lambda))
            .sum()
    };
    // Bracket in log space so the units of compliance do not matter.
    let scale = dc.iter().zip(dv).map(|(c, v)| -c / v).fold(0.0, f64::max);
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
    let y = x
        .par_iter()
        .zip(dc.par_iter().zip(dv))
        .map(|(&x, (&dc, &dv))| next(x, dc, dv, lambda))
        .collect();
    ((volume(lambda) - target).abs() <= 1e-4 * target).then_some(y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::{CpuSolver, LinearSolver, SolveOpts};
    use crate::element::h8_stiffness;
    use topo_core::Grid;

    fn eval(p: &Problem, f: &DensityFilter, x: &[f64]) -> (f64, Vec<f64>) {
        let simp = Simp::default();
        let rho = f.apply(x);
        let mut u = vec![0.0; p.grid.dofs()];
        let opts = SolveOpts {
            tolerance: 1e-12,
            ..Default::default()
        };
        CpuSolver
            .solve(p, &simp.modulus(p.e0, &rho), &mut u, &opts)
            .unwrap();
        compliance_and_gradient(p, &h8_stiffness(p.nu, p.grid.h), simp, f, &rho, &u)
    }

    #[test]
    fn gradient_matches_finite_differences_everywhere() {
        let p = Problem::cantilever(Grid::new(6, 4, 3, 0.01));
        let f = DensityFilter::new(p.grid, 1.5);
        let x: Vec<f64> = (0..72)
            .map(|e| 0.3 + 0.5 * (e as f64 * 12.9898).sin().abs())
            .collect();
        let (_, grad) = eval(&p, &f, &x);
        for e in 0..72 {
            let h = 1e-5;
            let mut a = x.clone();
            a[e] += h;
            let mut b = x.clone();
            b[e] -= h;
            let fd = (eval(&p, &f, &a).0 - eval(&p, &f, &b).0) / (2.0 * h);
            assert!(
                (grad[e] / fd - 1.0).abs() < 1e-4,
                "element {e}: {} vs {fd}",
                grad[e]
            );
        }
    }

    #[test]
    fn oc_hits_filtered_volume() {
        let p = Problem::cantilever(Grid::new(6, 4, 3, 0.01));
        let f = DensityFilter::new(p.grid, 1.5);
        let x = vec![0.4; 72];
        let (_, dc) = eval(&p, &f, &x);
        let dv = f.transpose(&vec![1.0; 72]);
        let y = oc_update(&x, &dc, &dv, 0.4 * 72.0).unwrap();
        let mean = f.apply(&y).iter().sum::<f64>() / 72.0;
        assert!((mean - 0.4).abs() < 1e-4);
        assert!(y.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn unreachable_volume_is_reported() {
        let y = oc_update(&[0.1; 8], &[-1.0; 8], &[1.0; 8], 7.9);
        assert!(y.is_none());
    }
}
