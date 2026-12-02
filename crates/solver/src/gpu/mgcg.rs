//! Multigrid-preconditioned conjugate gradients on the GPU (32-bit), wrapped in a
//! 64-bit correction loop so the reported error is the true one.
use super::context::{GpuContext, GpuError};
use super::shaders;
use crate::cpu::{residual, LinearSolver, SolveError, SolveOpts, SolveReport};
use crate::element::{h8_stiffness, Ke};
use rayon::prelude::*;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use topo_core::{Grid, Problem};
use wgpu::{BindGroup, Buffer, ComputePipeline};

const SMOOTH_STEPS: usize = 3;
const COARSEST_STEPS: usize = 24;
/// CG steps between looking at the error (and at the cancel flag).
const BATCH: usize = 4;

struct Step {
    pipeline: ComputePipeline,
    group: BindGroup,
    size: [u32; 3],
}

struct System {
    grid: Grid,
    nu: f64,
    fixed: Vec<bool>,
    modulus: Buffer,
    scalars: Buffer,
    x: Buffer,
    r: Buffer,
    p: Buffer,
    setup: Vec<Step>,
    start: Vec<Step>,
    iterate: Vec<Step>,
    ke: Ke,
    #[cfg(test)]
    product: Step,
    #[cfg(test)]
    q: Buffer,
}

pub struct GpuSolver {
    gpu: Arc<GpuContext>,
    system: Option<System>,
}

struct Level {
    n: [u32; 3],
    nodes: u32,
    dims: Buffer,
    stiff: Buffer,
    mask: Buffer,
    dinv: Buffer,
    x: Buffer,
    b: Buffer,
    r: Buffer,
    d: Buffer,
}

fn node_count(n: [u32; 3]) -> u32 {
    (n[0] + 1) * (n[1] + 1) * (n[2] + 1)
}
fn half(n: [u32; 3]) -> [u32; 3] {
    n.map(|v| v.div_ceil(2))
}

/// weight[child][child node][coarse node]
fn transfer_weights() -> [[[f64; 8]; 8]; 8] {
    std::array::from_fn(|c| {
        std::array::from_fn(|a| {
            std::array::from_fn(|i| {
                (0..3)
                    .map(|t| {
                        let pos = ((c >> t & 1) + (a >> t & 1)) as f64 / 2.0;
                        if i >> t & 1 == 1 {
                            pos
                        } else {
                            1.0 - pos
                        }
                    })
                    .product()
            })
        })
    })
}

/// Flat order used by coarse matrices: node pair, then row, then column.
fn flat(m: &Ke) -> Vec<f32> {
    let mut out = Vec::with_capacity(576);
    for c in 0..8 {
        for n in 0..8 {
            for r in 0..3 {
                for q in 0..3 {
                    out.push(m[3 * c + r][3 * n + q] as f32);
                }
            }
        }
    }
    out
}

/// Matrices of one coarse element contributed by each of its eight children.
fn child_matrices(ke: &Ke) -> Vec<f32> {
    let w = transfer_weights();
    let mut out = vec![];
    for wc in &w {
        let mut t = [[0.0; 24]; 24];
        for (i, row) in t.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                for a in 0..8 {
                    for b in 0..8 {
                        *v += wc[a][i / 3] * ke[3 * a + i % 3][3 * b + j % 3] * wc[b][j / 3];
                    }
                }
            }
        }
        out.extend(flat(&t));
    }
    out
}

/// Upper bound on the eigenvalues of diag(Ke)^-1 Ke, which also bounds the assembled
/// system for any mix of element stiffnesses. Gershgorin rows are exact upper bounds.
fn eigen_bound(ke: &Ke) -> f64 {
    let gershgorin = (0..24)
        .map(|i| ke[i].iter().map(|v| v.abs()).sum::<f64>() / ke[i][i])
        .fold(0.0, f64::max);
    // All 24 diagonal entries are equal for a cube, so Ke/diag is symmetric and the
    // Frobenius norm of a power gives a tighter bound that is still proven.
    let mut m: Ke = std::array::from_fn(|i| std::array::from_fn(|j| ke[i][j] / ke[i][i]));
    let mut scale = 0.0f64; // log of the bound's removed factor
    let mut power = 1.0f64;
    for _ in 0..5 {
        let norm = m.iter().flatten().fold(0.0f64, |a, v| a.max(v.abs()));
        m.iter_mut().flatten().for_each(|v| *v /= norm);
        scale += norm.ln() / power;
        m = std::array::from_fn(|i| {
            std::array::from_fn(|j| (0..24).map(|k| m[i][k] * m[k][j]).sum())
        });
        power *= 2.0;
    }
    let frob = m.iter().flatten().map(|v| v * v).sum::<f64>().sqrt();
    gershgorin.min((scale + frob.ln() / power).exp()) * 1.001
}

impl GpuSolver {
    pub fn new(gpu: Arc<GpuContext>) -> Self {
        Self { gpu, system: None }
    }

    fn build(&self, p: &Problem) -> Result<System, GpuError> {
        let gpu = &*self.gpu;
        let g = p.grid;
        // Work in units of e0 and h so 32-bit numbers stay near 1.
        let ke = h8_stiffness(p.nu, 1.0);
        let mut levels: Vec<Level> = vec![];
        let mut n = [g.nx as u32, g.ny as u32, g.nz as u32];
        let mut mask: Vec<u32> = (0..g.nodes())
            .map(|i| (0..3).map(|a| (p.fixed[3 * i + a] as u32) << a).sum())
            .collect();
        loop {
            let nodes = node_count(n);
            let elems = (n[0] * n[1] * n[2]) as u64;
            let c = half(n);
            let vec4 = || gpu.zeroed(16 * nodes as u64);
            levels.push(Level {
                n,
                nodes,
                dims: gpu.uniform(&[n[0], n[1], n[2], 0, c[0], c[1], c[2], 0]),
                stiff: gpu.zeroed(if levels.is_empty() { 4 } else { 576 * 4 } * elems)?,
                mask: gpu.filled(&mask),
                dinv: vec4()?,
                x: vec4()?,
                b: vec4()?,
                r: vec4()?,
                d: vec4()?,
            });
            if n.iter().all(|&v| v <= 4) || levels.len() == 8 {
                break;
            }
            let fine = n;
            mask = (0..node_count(c))
                .map(|i| {
                    let (a, b) = (c[0] + 1, c[1] + 1);
                    let q = [i % a, i / a % b, i / (a * b)].map(|v| 2 * v);
                    if (0..3).all(|t| q[t] <= fine[t]) {
                        mask[(q[0] + (fine[0] + 1) * (q[1] + (fine[1] + 1) * q[2])) as usize]
                    } else {
                        0
                    }
                })
                .collect();
            n = c;
        }

        let columns: Vec<f32> = flat(&ke)
            .chunks(9)
            .flat_map(|m| {
                [
                    m[0], m[3], m[6], 0.0, m[1], m[4], m[7], 0.0, m[2], m[5], m[8], 0.0,
                ]
            })
            .collect();
        let ke_buf = gpu.filled(&columns);
        let bound = gpu.uniform(&[eigen_bound(&ke) as f32, 0.0, 0.0, 0.0]);

        let apply = gpu.pipeline(&shaders::apply_fine(&flat(&ke), false));
        let resid = [
            gpu.pipeline(&shaders::apply_fine(&flat(&ke), true)),
            gpu.pipeline(&shaders::residual_coarse()),
        ];
        let diag: [ComputePipeline; 2] = [true, false].map(|f| gpu.pipeline(&shaders::diagonal(f)));
        let cheb = gpu.pipeline(&shaders::chebyshev());
        let restrict = gpu.pipeline(&shaders::restrict());
        let prolong = gpu.pipeline(&shaders::prolong());
        let coarsen = [
            gpu.pipeline(&shaders::coarsen_fine()),
            gpu.pipeline(&shaders::coarsen_coarse()),
        ];
        let step = |pl: &ComputePipeline, size: [u32; 3], b: &[(u32, &Buffer)]| Step {
            pipeline: pl.clone(),
            group: gpu.bind(pl, b),
            size,
        };

        // Coarse matrices and diagonals, rebuilt whenever the stiffness changes.
        let child = gpu.filled(&child_matrices(&ke));
        let weights: Vec<f32> = transfer_weights()
            .iter()
            .flatten()
            .flatten()
            .map(|&v| v as f32)
            .collect();
        let weights = gpu.filled(&weights);
        let mut setup = vec![];
        for (i, pair) in levels.windows(2).enumerate() {
            let (f, c) = (&pair[0], &pair[1]);
            let (pl, table) = if i == 0 {
                (&coarsen[0], &child)
            } else {
                (&coarsen[1], &weights)
            };
            let b = [(0, &f.dims), (1, &f.stiff), (2, table), (3, &c.stiff)];
            let elems = c.n[0] * c.n[1] * c.n[2];
            let per = if i == 0 { 576 } else { 64 };
            setup.push(step(pl, gpu.groups(elems * per), &b));
        }
        for (i, l) in levels.iter().enumerate() {
            let mut b = vec![(0, &l.dims), (1, &l.stiff), (2, &l.mask), (3, &l.dinv)];
            if i == 0 {
                b.extend([(4, &ke_buf), (5, &bound)]);
            }
            setup.push(step(&diag[(i > 0) as usize], gpu.groups(l.nodes), &b));
        }

        let residual_step = |i: usize, l: &Level, x: &Buffer, rhs: &Buffer, y: &Buffer| {
            let b = [
                (0, &l.dims),
                (1, &l.stiff),
                (2, &l.mask),
                (3, x),
                (4, y),
                (6, rhs),
            ];
            step(&resid[(i > 0) as usize], gpu.groups(l.nodes), &b)
        };
        // Chebyshev on [low, 1]; `zero` starts from x = 0.
        let smooth =
            |out: &mut Vec<Step>, i: usize, l: &Level, steps: usize, low: f64, zero: bool| {
                let (theta, delta) = ((1.0 + low) / 2.0, (1.0 - low) / 2.0);
                let sigma = theta / delta;
                let mut rho = 1.0 / sigma;
                for k in 0..steps {
                    let first = k == 0;
                    let (a, c) = if first {
                        (0.0, 1.0 / theta)
                    } else {
                        let next = 1.0 / (2.0 * sigma - rho);
                        let v = (next * rho, 2.0 * next / delta);
                        rho = next;
                        v
                    };
                    let start_zero = first && zero;
                    if !start_zero {
                        out.push(residual_step(i, l, &l.x, &l.b, &l.r));
                    }
                    let flags = [
                        a as f32,
                        c as f32,
                        first as u8 as f32,
                        start_zero as u8 as f32,
                    ];
                    let coef = gpu.uniform(&flags);
                    let r = if start_zero { &l.b } else { &l.r };
                    let b = [(0, &coef), (1, &l.dinv), (2, r), (3, &l.d), (4, &l.x)];
                    out.push(step(&cheb, gpu.groups(l.nodes), &b));
                }
            };
        // One V-cycle: level 0's `b` in, its `x` out.
        let mut cycle = vec![];
        let last = levels.len() - 1;
        for i in 0..last {
            let (l, c) = (&levels[i], &levels[i + 1]);
            smooth(&mut cycle, i, l, SMOOTH_STEPS, 0.1, true);
            cycle.push(residual_step(i, l, &l.x, &l.b, &l.r));
            let b = [(0, &l.dims), (1, &l.r), (2, &c.mask), (3, &c.b)];
            cycle.push(step(&restrict, gpu.groups(c.nodes), &b));
        }
        smooth(&mut cycle, last, &levels[last], COARSEST_STEPS, 0.005, true);
        for i in (0..last).rev() {
            let (l, c) = (&levels[i], &levels[i + 1]);
            let b = [(0, &l.dims), (1, &c.x), (2, &l.mask), (3, &l.x)];
            cycle.push(step(&prolong, gpu.groups(l.nodes), &b));
            smooth(&mut cycle, i, l, SMOOTH_STEPS, 0.1, false);
        }

        // Conjugate gradients. The preconditioner reads r as level 0's b.
        let f = &levels[0];
        let vec4 = || gpu.zeroed(16 * f.nodes as u64);
        let (x, p_buf, q) = (vec4()?, vec4()?, vec4()?);
        let scalars = gpu.zeroed(32)?;
        let chunks = f.nodes.div_ceil(64);
        let part = gpu.zeroed(4 * chunks as u64)?;
        let dot_a = gpu.pipeline(&shaders::dot_chunks());
        let dot_b = gpu.pipeline(&shaders::dot_total());
        let dot = |out: &mut Vec<Step>, a: &Buffer, b: &Buffer, slot: u32| {
            let s = gpu.uniform(&[slot, chunks, 0, 0]);
            out.push(step(
                &dot_a,
                gpu.groups(f.nodes),
                &[(0, a), (1, b), (2, &part)],
            ));
            out.push(step(
                &dot_b,
                [1, 1, 1],
                &[(0, &s), (1, &part), (2, &scalars)],
            ));
        };
        let update_xr = gpu.pipeline(&shaders::update_x_r());
        let update_p = gpu.pipeline(&shaders::update_p());
        let product = step(
            &apply,
            gpu.groups(f.nodes),
            &[
                (0, &f.dims),
                (1, &f.stiff),
                (2, &f.mask),
                (3, &p_buf),
                (4, &q),
            ],
        );
        let finish = |out: &mut Vec<Step>| {
            dot(out, &f.b, &f.x, 5);
            let b = [(0, &scalars), (1, &f.x), (2, &p_buf)];
            out.push(step(&update_p, gpu.groups(f.nodes), &b));
        };
        let copy = |s: &Step| Step {
            pipeline: s.pipeline.clone(),
            group: s.group.clone(),
            size: s.size,
        };
        let mut start: Vec<Step> = vec![];
        dot(&mut start, &f.b, &f.b, 4);
        start.extend(cycle.iter().map(copy));
        finish(&mut start);
        let mut iterate = vec![copy(&product)];
        dot(&mut iterate, &p_buf, &q, 1);
        iterate.push(step(
            &update_xr,
            gpu.groups(f.nodes),
            &[(0, &scalars), (1, &p_buf), (2, &q), (3, &x), (4, &f.b)],
        ));
        dot(&mut iterate, &f.b, &f.b, 4);
        iterate.extend(cycle.iter().map(copy));
        finish(&mut iterate);

        gpu.check()?;
        Ok(System {
            grid: g,
            nu: p.nu,
            fixed: p.fixed.clone(),
            modulus: f.stiff.clone(),
            r: f.b.clone(),
            scalars,
            x,
            p: p_buf,
            setup,
            start,
            iterate,
            ke,
            #[cfg(test)]
            product,
            #[cfg(test)]
            q,
        })
    }

    fn prepare(&mut self, p: &Problem) -> Result<(), GpuError> {
        let same = self
            .system
            .as_ref()
            .is_some_and(|s| s.grid == p.grid && s.nu == p.nu && s.fixed == p.fixed);
        if !same {
            self.system = None; // free the old buffers first
            self.system = Some(self.build(p)?);
        }
        Ok(())
    }

    fn run(&self, steps: &[Step], repeat: usize) {
        let mut enc = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            for _ in 0..repeat {
                for s in steps {
                    pass.set_pipeline(&s.pipeline);
                    pass.set_bind_group(0, &s.group, &[]);
                    pass.dispatch_workgroups(s.size[0], s.size[1], s.size[2]);
                }
            }
        }
        self.gpu.queue.submit([enc.finish()]);
    }

    fn write(&self, to: &Buffer, data: &[f32]) {
        self.gpu
            .queue
            .write_buffer(to, 0, bytemuck::cast_slice(data));
    }
}

/// One vec4 per node.
fn pack(v: &[f64], scale: f64) -> Vec<f32> {
    let mut out = vec![0.0f32; v.len() / 3 * 4];
    out.par_chunks_mut(4)
        .zip(v.par_chunks(3))
        .for_each(|(o, v)| {
            for a in 0..3 {
                o[a] = (v[a] * scale) as f32;
            }
        });
    out
}

impl From<GpuError> for SolveError {
    fn from(e: GpuError) -> Self {
        Self::Gpu(e.to_string())
    }
}

impl LinearSolver for GpuSolver {
    fn solve(
        &mut self,
        p: &Problem,
        force: &[f64],
        modulus: &[f64],
        u: &mut [f64],
        opts: &SolveOpts,
    ) -> Result<SolveReport, SolveError> {
        p.validate()?;
        self.prepare(p)?;
        let s = self.system.as_ref().unwrap();
        let h = p.grid.h;
        let ke64: Ke = std::array::from_fn(|i| std::array::from_fn(|j| s.ke[i][j] * h));
        let scaled: Vec<f32> = modulus.par_iter().map(|m| (m / p.e0) as f32).collect();
        self.write(&s.modulus, &scaled);
        self.run(&s.setup, 1);
        u.par_iter_mut().zip(&p.fixed).for_each(|(u, &f)| {
            if f {
                *u = 0.0;
            }
        });
        let mut r = vec![0.0; u.len()];
        let mut rel = residual(p, &ke64, force, modulus, u, &mut r);
        let mut iterations = 0;
        let zeros = vec![0.0f32; u.len() / 3 * 4];
        while rel > opts.tolerance && iterations < opts.max_iterations {
            let size = r.par_iter().map(|v| v.abs()).reduce(|| 0.0, f64::max);
            self.write(&s.r, &pack(&r, 1.0 / size));
            self.write(&s.x, &zeros);
            self.write(&s.p, &zeros);
            self.write(&s.scalars, &[0.0; 8]);
            self.run(&s.start, 1);
            let first = self.gpu.read::<f32>(&s.scalars)?[4] as f64;
            // 32-bit CG cannot be trusted below about 1e-5 of its own right-hand side.
            let target = (0.3 * opts.tolerance / rel).max(1e-5).powi(2) * first;
            loop {
                if opts.cancel.load(Ordering::Relaxed) {
                    return Err(SolveError::Cancelled);
                }
                let n = BATCH.min(opts.max_iterations - iterations);
                self.run(&s.iterate, n);
                iterations += n;
                let rr = self.gpu.read::<f32>(&s.scalars)?[4] as f64;
                if !rr.is_finite() || rr <= target || iterations >= opts.max_iterations {
                    break;
                }
            }
            let dx = self.gpu.read::<f32>(&s.x)?;
            let back = size / (p.e0 * h);
            u.par_chunks_mut(3)
                .zip(dx.par_chunks(4))
                .for_each(|(u, d)| {
                    for a in 0..3 {
                        u[a] += d[a] as f64 * back;
                    }
                });
            let before = rel;
            rel = residual(p, &ke64, force, modulus, u, &mut r);
            if !rel.is_finite() || rel > 0.9 * before {
                break; // no longer improving
            }
        }
        if !rel.is_finite() || rel > opts.tolerance {
            return Err(SolveError::NotConverged {
                iterations,
                rel_residual: rel,
            });
        }
        Ok(SolveReport {
            iterations,
            rel_residual: rel,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::{apply, CpuSolver};
    use std::time::{Duration, Instant};

    fn solver() -> GpuSolver {
        GpuSolver::new(Arc::new(GpuContext::new().unwrap()))
    }
    fn noise(n: usize, seed: f64) -> Vec<f64> {
        (0..n)
            .map(|i| ((i as f64 + seed) * 12.9898).sin() * 43758.5453 % 1.0)
            .collect()
    }
    fn compare(p: &Problem, modulus: &[f64]) -> SolveReport {
        compare_with(solver(), p, modulus)
    }
    fn compare_with(mut gpu: GpuSolver, p: &Problem, modulus: &[f64]) -> SolveReport {
        let opts = SolveOpts {
            tolerance: 1e-8,
            ..Default::default()
        };
        let mut a = vec![0.0; p.grid.dofs()];
        let mut b = a.clone();
        CpuSolver
            .solve(
                p,
                &p.cases[0].force,
                modulus,
                &mut a,
                &SolveOpts {
                    max_iterations: 200_000,
                    ..opts.clone()
                },
            )
            .unwrap();
        let rep = gpu
            .solve(p, &p.cases[0].force, modulus, &mut b, &opts)
            .unwrap();
        let top = a.iter().fold(0.0f64, |m, v| m.max(v.abs()));
        let worst = a
            .iter()
            .zip(&b)
            .fold(0.0f64, |m, (x, y)| m.max((x - y).abs()));
        assert!(worst < 1e-5 * top, "displacement error {:e}", worst / top);
        let work = |u: &[f64]| {
            u.iter()
                .zip(&p.cases[0].force)
                .map(|(u, f)| u * f)
                .sum::<f64>()
        };
        assert!((work(&a) / work(&b) - 1.0).abs() < 1e-5);
        rep
    }

    #[test]
    fn picks_the_dedicated_card() {
        assert!(GpuContext::with(&crate::gpu::Choice::Best)
            .unwrap()
            .is_discrete());
    }

    /// Long dispatches wrap onto more rows on adapters that allow only 65,535 groups a side.
    /// A row of 7 groups forces every program through that path.
    #[test]
    fn many_row_dispatch_matches_cpu() {
        let mut gpu = GpuContext::new().unwrap();
        gpu.cap_row(7);
        let p = Problem::cantilever(Grid::new(20, 10, 6, 0.01));
        let m: Vec<f64> = noise(p.grid.elements(), 5.0)
            .iter()
            .map(|v| p.e0 * (v.abs() + 0.05))
            .collect();
        compare_with(GpuSolver::new(Arc::new(gpu)), &p, &m);
    }

    /// The integrated chip and Windows' software renderer give the same answers.
    #[test]
    fn other_adapters_match_cpu() {
        use crate::gpu::{AdapterKind, Choice};
        let p = Problem::cantilever(Grid::new(16, 8, 6, 0.01));
        let m = vec![p.e0; p.grid.elements()];
        let mut ran = 0;
        for kind in [AdapterKind::Integrated, AdapterKind::Software] {
            let Ok(gpu) = GpuContext::with(&Choice::Kind(kind)) else {
                continue;
            };
            if gpu.kind() != kind {
                eprintln!("no {} adapter here", kind.name());
                continue;
            }
            eprintln!(
                "{}: {} ({})",
                kind.name(),
                gpu.adapter_name(),
                gpu.backend()
            );
            compare_with(GpuSolver::new(Arc::new(gpu)), &p, &m);
            ran += 1;
        }
        // Windows always has the software renderer.
        assert!(ran >= 1);
    }

    #[test]
    fn product_matches_cpu_with_nonzero_supported_dofs() {
        let p = Problem::cantilever(Grid::new(12, 10, 7, 1.0));
        let mut s = solver();
        s.prepare(&p).unwrap();
        let sys = s.system.as_ref().unwrap();
        let m: Vec<f64> = noise(p.grid.elements(), 3.0)
            .iter()
            .map(|v| v.abs() + 1e-3)
            .collect();
        let x = noise(p.grid.dofs(), 7.0);
        let mut want = vec![0.0; x.len()];
        apply(&p, &sys.ke, &m, &x, &mut want);
        let m32: Vec<f32> = m.iter().map(|&v| v as f32).collect();
        s.write(&sys.modulus, &m32);
        s.write(&sys.p, &pack(&x, 1.0));
        s.run(std::slice::from_ref(&sys.product), 1);
        let got = s.gpu.read::<f32>(&sys.q).unwrap();
        let top = want.iter().fold(0.0f64, |a, v| a.max(v.abs()));
        for (d, w) in want.iter().enumerate() {
            let v = got[d / 3 * 4 + d % 3] as f64;
            assert!((v - w).abs() < 1e-5 * top, "dof {d}: {v} vs {w}");
        }
    }

    #[test]
    fn uniform_solve_matches_cpu() {
        let p = Problem::cantilever(Grid::new(32, 16, 16, 0.01));
        let rep = compare(&p, &vec![p.e0; p.grid.elements()]);
        assert!(rep.iterations <= 80, "{rep:?}");
    }

    #[test]
    fn awkward_grid_matches_cpu() {
        let p = Problem::cantilever(Grid::new(12, 10, 7, 0.01));
        compare(&p, &vec![p.e0; p.grid.elements()]);
    }

    #[test]
    fn extreme_contrast_matches_cpu_or_says_so() {
        // Solid frame with 1e-9 void inside.
        let g = Grid::new(24, 12, 8, 0.01);
        let p = Problem::cantilever(g);
        let m: Vec<f64> = (0..g.elements())
            .map(|e| {
                let [_, j, _] = g.elem_ijk(e);
                let i = g.elem_ijk(e)[0];
                let solid = !(2..10).contains(&j) || i % 8 < 2 || i >= 22;
                p.e0 * if solid { 1.0 } else { 1e-9 }
            })
            .collect();
        let rep = compare(&p, &m);
        assert!(rep.iterations <= 400, "{rep:?}");
    }

    #[test]
    fn cap_is_an_error() {
        let p = Problem::cantilever(Grid::new(16, 8, 8, 0.01));
        let mut u = vec![0.0; p.grid.dofs()];
        let opts = SolveOpts {
            max_iterations: 1,
            tolerance: 1e-10,
            ..Default::default()
        };
        let r = solver().solve(
            &p,
            &p.cases[0].force,
            &vec![p.e0; p.grid.elements()],
            &mut u,
            &opts,
        );
        assert!(matches!(r, Err(SolveError::NotConverged { .. })), "{r:?}");
    }

    #[test]
    fn cancel_is_fast() {
        let p = Problem::cantilever(Grid::new(128, 64, 32, 0.01));
        let opts = SolveOpts {
            tolerance: 1e-300, // never reached
            max_iterations: 1_000_000,
            ..Default::default()
        };
        let mut s = solver();
        s.prepare(&p).unwrap();
        let flag = opts.cancel.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            flag.store(true, Ordering::Relaxed);
            Instant::now()
        });
        let m = vec![p.e0; p.grid.elements()];
        let r = s.solve(
            &p,
            &p.cases[0].force,
            &m,
            &mut vec![0.0; p.grid.dofs()],
            &opts,
        );
        let asked = t.join().unwrap();
        assert!(asked.elapsed() < Duration::from_millis(250));
        assert_eq!(r.unwrap_err(), SolveError::Cancelled);
    }

    #[test]
    fn too_large_mesh_is_a_clear_error() {
        let gpu = GpuContext::new().unwrap();
        assert!(matches!(
            gpu.zeroed(1 << 42),
            Err(GpuError::TooLarge { .. })
        ));
    }

    #[test]
    fn part_with_a_hole_matches_cpu() {
        use topo_core::Cell;
        let g = Grid::new(24, 12, 8, 0.01);
        let mut p = Problem::cantilever(g);
        for (e, cell) in p.cells.iter_mut().enumerate() {
            let [i, j, _] = g.elem_ijk(e);
            if (8..14).contains(&i) && (4..9).contains(&j) {
                *cell = Cell::Void;
            }
        }
        // Points with no material around them are held, as `Design::build` does.
        let mut alive = vec![false; g.nodes()];
        for e in (0..g.elements()).filter(|&e| p.active(e)) {
            g.elem_nodes(e).iter().for_each(|&n| alive[n] = true);
        }
        for n in (0..g.nodes()).filter(|&n| !alive[n]) {
            p.fixed[3 * n..3 * n + 3].fill(true);
        }
        let m: Vec<f64> = (0..g.elements())
            .map(|e| if p.active(e) { p.e0 } else { 0.0 })
            .collect();
        let rep = compare(&p, &m);
        assert!(rep.iterations <= 200, "{rep:?}");
    }

    #[test]
    fn thin_slab_matches_cpu() {
        let p = Problem::cantilever(Grid::new(48, 24, 1, 0.01));
        compare(&p, &vec![p.e0; p.grid.elements()]);
    }
}

#[cfg(test)]
mod profile {
    use super::*;
    use std::time::Instant;

    fn wait(g: &GpuContext) {
        g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }

    /// Time of each solver phase on the chosen adapter (TOPO_GPU). Run by hand.
    #[test]
    #[ignore]
    fn profile_phases() {
        let gpu = Arc::new(GpuContext::new().unwrap());
        eprintln!("{}", gpu.adapter_name());
        let p = Problem::cantilever(Grid::new(64, 32, 32, 0.01));
        let mut s = GpuSolver::new(gpu.clone());
        s.prepare(&p).unwrap();
        let sys = s.system.as_ref().unwrap();
        let m = vec![1.0f32; p.grid.elements()];
        s.write(&sys.modulus, &m);
        let time = |name: &str, steps: &[Step], n: usize| {
            s.run(steps, 1);
            wait(&gpu);
            let t = Instant::now();
            s.run(steps, n);
            wait(&gpu);
            eprintln!(
                "{name}: {:.2} ms",
                t.elapsed().as_secs_f64() * 1e3 / n as f64
            );
        };
        for (i, st) in sys.setup.iter().enumerate() {
            time(
                &format!("setup {i} size {:?}", st.size),
                std::slice::from_ref(st),
                3,
            );
        }
        time("setup all", &sys.setup, 3);
        time("product", std::slice::from_ref(&sys.product), 20);
        time("iterate", &sys.iterate, 10);
        for (i, st) in sys.iterate.iter().enumerate() {
            time(
                &format!("iter step {i} size {:?}", st.size),
                std::slice::from_ref(st),
                10,
            );
        }
    }
}
