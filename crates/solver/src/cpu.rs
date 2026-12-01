//! Trusted 64-bit reference solver. Slow on purpose: simple enough to check by eye.
use crate::element::{h8_stiffness, Ke};
use rayon::prelude::*;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use topo_core::{Grid, Problem, ProblemError};

#[derive(Clone)]
pub struct SolveOpts {
    /// Required |f - Ku| / |f|, measured in 64-bit.
    pub tolerance: f64,
    pub max_iterations: usize,
    pub cancel: Arc<AtomicBool>,
}

impl Default for SolveOpts {
    fn default() -> Self {
        Self {
            tolerance: 1e-6,
            max_iterations: 20_000,
            cancel: Arc::default(),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SolveReport {
    pub iterations: usize,
    pub rel_residual: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum SolveError {
    Problem(ProblemError),
    NotConverged {
        iterations: usize,
        rel_residual: f64,
    },
    Cancelled,
    Gpu(String),
}

impl From<ProblemError> for SolveError {
    fn from(e: ProblemError) -> Self {
        Self::Problem(e)
    }
}

impl fmt::Display for SolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Problem(e) => e.fmt(f),
            Self::NotConverged {
                iterations,
                rel_residual,
            } => write!(
                f,
                "The solver did not converge: error {rel_residual:.1e} after {iterations} iterations."
            ),
            Self::Cancelled => f.write_str("Cancelled."),
            Self::Gpu(m) => write!(f, "Graphics card problem: {m}"),
        }
    }
}
impl std::error::Error for SolveError {}

pub trait LinearSolver {
    /// Solves K(modulus) u = force. `u` holds the starting guess and receives the result.
    fn solve(
        &mut self,
        problem: &Problem,
        force: &[f64],
        modulus: &[f64],
        u: &mut [f64],
        opts: &SolveOpts,
    ) -> Result<SolveReport, SolveError>;
}

/// Calls `f(corner of node in element, element)` for each element around a node.
fn around(g: &Grid, node: usize, mut f: impl FnMut(usize, usize)) {
    let [i, j, k] = g.node_ijk(node);
    for c in 0..8 {
        let (a, b, d) = (c & 1, c >> 1 & 1, c >> 2);
        if i >= a && j >= b && k >= d && i - a < g.nx && j - b < g.ny && k - d < g.nz {
            f(c, g.elem(i - a, j - b, k - d));
        }
    }
}

/// out = K x with supported dofs removed (zero in, zero out).
pub fn apply(p: &Problem, ke: &Ke, modulus: &[f64], x: &[f64], out: &mut [f64]) {
    let g = &p.grid;
    out.par_chunks_mut(3).enumerate().for_each(|(n, o)| {
        let mut s = [0.0; 3];
        around(g, n, |c, e| {
            let nodes = g.elem_nodes(e);
            for a in 0..3 {
                let row = &ke[3 * c + a];
                let mut t = 0.0;
                for (m, &nb) in nodes.iter().enumerate() {
                    for b in 0..3 {
                        if !p.fixed[3 * nb + b] {
                            t += row[3 * m + b] * x[3 * nb + b];
                        }
                    }
                }
                s[a] += modulus[e] * t;
            }
        });
        for a in 0..3 {
            o[a] = if p.fixed[3 * n + a] { 0.0 } else { s[a] };
        }
    });
}

pub fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.par_iter().zip(b).map(|(x, y)| x * y).sum()
}

/// r = f - K u on free dofs; returns |r| / |f|.
pub fn residual(
    p: &Problem,
    ke: &Ke,
    force: &[f64],
    modulus: &[f64],
    u: &[f64],
    r: &mut [f64],
) -> f64 {
    apply(p, ke, modulus, u, r);
    let (mut rr, mut ff) = (0.0, 0.0);
    for d in 0..r.len() {
        if !p.fixed[d] {
            r[d] = force[d] - r[d];
            rr += r[d] * r[d];
            ff += force[d] * force[d];
        }
    }
    (rr / ff).sqrt()
}

#[derive(Default)]
pub struct CpuSolver;

impl LinearSolver for CpuSolver {
    fn solve(
        &mut self,
        p: &Problem,
        force: &[f64],
        modulus: &[f64],
        u: &mut [f64],
        opts: &SolveOpts,
    ) -> Result<SolveReport, SolveError> {
        p.validate()?;
        let g = &p.grid;
        let ke = h8_stiffness(p.nu, g.h);
        let n = g.dofs();
        for d in 0..n {
            if p.fixed[d] {
                u[d] = 0.0;
            }
        }
        let inv: Vec<f64> = (0..n)
            .into_par_iter()
            .map(|d| {
                let mut s = 0.0;
                around(g, d / 3, |c, e| {
                    let i = 3 * c + d % 3;
                    s += modulus[e] * ke[i][i];
                });
                if p.fixed[d] || s <= 0.0 {
                    0.0
                } else {
                    1.0 / s
                }
            })
            .collect();
        let mut r = vec![0.0; n];
        let mut rel = residual(p, &ke, force, modulus, u, &mut r);
        let mut z: Vec<f64> = r.iter().zip(&inv).map(|(a, b)| a * b).collect();
        let mut d = z.clone();
        let mut q = vec![0.0; n];
        let mut rz = dot(&r, &z);
        let ff: f64 = (0..n)
            .filter(|&i| !p.fixed[i])
            .map(|i| force[i].powi(2))
            .sum();
        let mut it = 0;
        while rel > opts.tolerance && it < opts.max_iterations {
            if opts.cancel.load(Ordering::Relaxed) {
                return Err(SolveError::Cancelled);
            }
            apply(p, &ke, modulus, &d, &mut q);
            let dq = dot(&d, &q);
            if dq <= 0.0 || !dq.is_finite() {
                break;
            }
            let alpha = rz / dq;
            u.par_iter_mut().zip(&d).for_each(|(u, d)| *u += alpha * d);
            r.par_iter_mut().zip(&q).for_each(|(r, q)| *r -= alpha * q);
            rel = (dot(&r, &r) / ff).sqrt();
            z.par_iter_mut()
                .zip(r.par_iter().zip(&inv))
                .for_each(|(z, (r, m))| *z = r * m);
            let next = dot(&r, &z);
            let beta = next / rz;
            rz = next;
            d.par_iter_mut()
                .zip(&z)
                .for_each(|(d, z)| *d = z + beta * *d);
            it += 1;
        }
        // The running residual drifts; only the recomputed one is reported.
        rel = residual(p, &ke, force, modulus, u, &mut r);
        if !rel.is_finite() || rel > opts.tolerance * 1.01 {
            return Err(SolveError::NotConverged {
                iterations: it,
                rel_residual: rel,
            });
        }
        Ok(SolveReport {
            iterations: it,
            rel_residual: rel,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solve(p: &Problem, tol: f64) -> Vec<f64> {
        let mut u = vec![0.0; p.grid.dofs()];
        let opts = SolveOpts {
            tolerance: tol,
            ..Default::default()
        };
        CpuSolver
            .solve(
                p,
                &p.cases[0].force,
                &vec![p.e0; p.grid.elements()],
                &mut u,
                &opts,
            )
            .unwrap();
        u
    }

    #[test]
    fn uniaxial_bar_is_exact() {
        let g = Grid::new(5, 3, 3, 0.01);
        let mut p = Problem::cantilever(g);
        p.fixed.fill(false);
        p.cases[0].force.fill(0.0);
        let total = 900.0;
        for k in 0..=3 {
            for j in 0..=3 {
                let n = g.node(0, j, k);
                p.fixed[3 * n] = true;
                let w = |a: usize| if a == 0 || a == 3 { 0.5 } else { 1.0 };
                p.cases[0].force[3 * g.node(5, j, k)] = total * w(j) * w(k) / 9.0;
            }
        }
        p.fixed[1] = true;
        p.fixed[2] = true;
        p.fixed[3 * g.node(0, 3, 0) + 2] = true;
        let u = solve(&p, 1e-12);
        let strain = total / (0.03 * 0.03) / p.e0;
        for n in 0..g.nodes() {
            let [i, j, k] = g.node_ijk(n);
            let want = [
                strain * i as f64 * g.h,
                -p.nu * strain * j as f64 * g.h,
                -p.nu * strain * k as f64 * g.h,
            ];
            for a in 0..3 {
                assert!((u[3 * n + a] - want[a]).abs() < 1e-8 * strain * 0.05);
            }
        }
    }

    #[test]
    fn slender_beam_tends_to_timoshenko() {
        let (l, t) = (0.4f64, 0.04f64);
        let mut last = f64::MAX;
        for m in [2usize, 4, 8] {
            let g = Grid::new(10 * m, m, m, t / m as f64);
            let mut p = Problem::cantilever(g);
            // Spread the load over the end face so local denting does not count.
            p.cases[0].force.fill(0.0);
            for k in 0..=m {
                for j in 0..=m {
                    let w = |a: usize| if a == 0 || a == m { 0.5 } else { 1.0 };
                    p.cases[0].force[3 * g.node(g.nx, j, k) + 1] =
                        -1000.0 * w(j) * w(k) / (m * m) as f64;
                }
            }
            let u = solve(&p, 1e-9);
            let tip = -u[3 * g.node(g.nx, m / 2, m / 2) + 1];
            let i = t.powi(4) / 12.0;
            let shear = p.e0 / (2.0 * (1.0 + p.nu));
            let want =
                1000.0 * l.powi(3) / (3.0 * p.e0 * i) + 1000.0 * l / (5.0 / 6.0 * shear * t * t);
            let err = (tip / want - 1.0).abs();
            assert!(err < last, "m={m} err={err} last={last}");
            last = err;
        }
        assert!(last < 0.03, "error {last}");
    }

    #[test]
    fn iteration_cap_is_an_error() {
        let p = Problem::cantilever(Grid::new(8, 4, 4, 0.01));
        let mut u = vec![0.0; p.grid.dofs()];
        let opts = SolveOpts {
            max_iterations: 3,
            ..Default::default()
        };
        let r = CpuSolver.solve(&p, &p.cases[0].force, &vec![p.e0; 128], &mut u, &opts);
        assert!(matches!(
            r,
            Err(SolveError::NotConverged { iterations: 3, .. })
        ));
    }
}
