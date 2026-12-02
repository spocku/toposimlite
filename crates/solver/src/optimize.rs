//! Runs an analysis or optimization on its own thread. The interface only reads snapshots.
use crate::chain::{unsupported, Chain};
use crate::cpu::{LinearSolver, SolveError, SolveOpts};
use crate::element::h8_stiffness;
use crate::limits::{LocalVolume, Rescale, StressCheck};
use crate::mma::Mma;
use crate::oc::{compliance_and_gradient, oc_update, stiffness_change, Simp};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use topo_core::design::{BuildDir, Goal, StressLimit};
use topo_core::{Cell, Problem};

#[derive(Clone)]
pub struct Settings {
    /// Solve the solid part once instead of removing material.
    pub analyze_only: bool,
    /// Of the whole part, keep regions included.
    pub volume_fraction: f64,
    /// Filter radius in cells.
    pub radius: f64,
    pub simp: Simp,
    pub max_iterations: usize,
    pub goal: Goal,
    /// Raise the sharpening step by step.
    pub sharpen: bool,
    pub stress: Option<StressLimit>,
    /// Largest share of material in any neighbourhood, and its radius in cells.
    pub local: Option<(f64, f64)>,
    pub overhang: Option<BuildDir>,
    /// Converged when no density changes by more than this in a step.
    pub change_tolerance: f64,
    pub solve: SolveOpts,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            analyze_only: false,
            volume_fraction: 0.3,
            radius: 1.5,
            simp: Simp::default(),
            max_iterations: 200,
            goal: Goal::Stiff,
            sharpen: false,
            stress: None,
            local: None,
            overhang: None,
            change_tolerance: 0.01,
            solve: SolveOpts::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    Running,
    Converged,
    /// Cancelled, or reached the iteration limit before converging.
    Stopped,
    /// A limit is missed and has stopped getting closer.
    Infeasible(String),
    Failed(String),
}

/// How far one limit is from being kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub kind: LimitKind,
    pub value: f64,
    pub limit: f64,
    pub met: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitKind {
    /// Share of the part.
    Volume,
    /// Pa, on cubes, away from supports and loads.
    Stress,
    /// Share of the fullest neighbourhood.
    Local,
}

impl LimitKind {
    pub fn name(self) -> &'static str {
        match self {
            LimitKind::Volume => "material",
            LimitKind::Stress => "stress",
            LimitKind::Local => "local material",
        }
    }
}

/// One finished step. All values belong to the density stored here.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub iteration: usize,
    /// Weighted over the load cases.
    pub compliance: f64,
    pub volume: f64,
    pub change: f64,
    pub limits: Vec<Limit>,
    /// Sharpening level now, and the last one planned.
    pub beta: f64,
    pub beta_last: f64,
    /// 0 when every cell is full or empty, 1 when all are half full.
    pub grey: f64,
    /// Design cells with nothing under them, when a build direction is set.
    pub unsupported: usize,
    /// Worst over the load cases.
    pub rel_residual: f64,
    pub solver_iterations: usize,
    pub step_time: Duration,
    pub density: Vec<f32>,
    /// Displacement in metres, one per load case.
    pub displacement: Vec<Vec<f32>>,
}

struct Shared {
    latest: Mutex<Option<Arc<Snapshot>>>,
    history: Mutex<Vec<(f64, f64)>>,
    state: Mutex<RunState>,
    paused: AtomicBool,
    cancel: Arc<AtomicBool>,
}

pub struct RunHandle {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl RunHandle {
    pub fn latest(&self) -> Option<Arc<Snapshot>> {
        self.shared.latest.lock().unwrap().clone()
    }
    /// Compliance and volume of every step so far.
    pub fn history(&self) -> Vec<(f64, f64)> {
        self.shared.history.lock().unwrap().clone()
    }
    pub fn state(&self) -> RunState {
        self.shared.state.lock().unwrap().clone()
    }
    pub fn pause(&self, on: bool) {
        self.shared.paused.store(on, Ordering::Relaxed);
    }
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
    pub fn wait(mut self) -> RunState {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.state()
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Lets the interface run first when both want the processor.
pub fn lower_priority() {
    #[cfg(windows)]
    use thread_priority::ThreadPriority;
    // Best effort: a refusal only costs smoothness.
    #[cfg(windows)]
    let _ = thread_priority::set_current_thread_priority(ThreadPriority::Os(
        thread_priority::windows::WinAPIThreadPriority::BelowNormal.into(),
    ));
}

pub struct Optimizer;

impl Optimizer {
    pub fn spawn(
        problem: Problem,
        mut settings: Settings,
        mut solver: Box<dyn LinearSolver + Send>,
    ) -> RunHandle {
        let cancel = Arc::new(AtomicBool::new(false));
        settings.solve.cancel = cancel.clone();
        let shared = Arc::new(Shared {
            latest: Mutex::new(None),
            history: Mutex::default(),
            state: Mutex::new(RunState::Running),
            paused: AtomicBool::new(false),
            cancel,
        });
        let inner = shared.clone();
        let thread = thread::spawn(move || {
            lower_priority();
            // A panic must show up as a failed run, not as one that never ends.
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&problem, &settings, solver.as_mut(), &inner)
            }))
            .unwrap_or_else(|_| RunState::Failed("The solver stopped unexpectedly.".into()));
            *inner.state.lock().unwrap() = end;
        });
        RunHandle {
            shared,
            thread: Some(thread),
        }
    }
}

const SHARPEN: [f64; 6] = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0];
/// Allowed miss of a limit, as a share of it.
const VOLUME_SLACK: f64 = 1e-3;
const LIMIT_SLACK: f64 = 1e-2;

/// Largest difference over the last values, as a share of their size.
fn spread(v: &[f64], last: usize) -> f64 {
    if v.len() < last {
        return f64::INFINITY;
    }
    let v = &v[v.len() - last..];
    let (lo, hi) = v
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    (hi - lo) / hi.abs().max(1e-300)
}

/// Goes half way back to the sharpening before the last raise. False when that was tried enough.
fn soften(chain: &mut Chain, raised: &mut Option<(f64, f64, usize)>, x: &[f64]) -> bool {
    let Some((beta, eta, tries)) = *raised else {
        return false;
    };
    let half = 0.5 * (beta + chain.beta);
    (chain.beta, chain.eta) = (beta, eta);
    *raised = Some((beta, eta, tries + 1));
    if tries >= 5 {
        return false;
    }
    chain.raise(half, x);
    true
}

fn run(p: &Problem, s: &Settings, solver: &mut dyn LinearSolver, shared: &Shared) -> RunState {
    if let Err(e) = p.validate() {
        return RunState::Failed(e.to_string());
    }
    let fail = |m: &str| RunState::Failed(m.into());
    let optimize = !s.analyze_only;
    let light = s.goal == Goal::Light;
    if optimize {
        if !light && !(s.volume_fraction > 0.0 && s.volume_fraction < 1.0) {
            return fail("Volume fraction must be between 0 and 1.");
        }
        if light && s.stress.is_none() {
            return fail("The lightest part needs a stress limit. Set one first.");
        }
        if s.stress
            .is_some_and(|l| !(l.limit > 0.0 && l.limit.is_finite()))
        {
            return fail("The stress limit must be a positive number.");
        }
        if s.local
            .is_some_and(|(f, r)| !(f > 0.0 && f < 1.0 && r >= 1.0))
        {
            return fail(
                "The bone-like share must be between 0 and 1, and the pores larger than two cells.",
            );
        }
        if s.overhang.is_some_and(|d| p.grid.nz == 1 && d.axis == 2) {
            return fail("A plate cannot be printed along its thickness. Pick x or y.");
        }
    }
    let n = p.grid.elements();
    let part = p.cells.iter().filter(|c| **c != Cell::Void).count() as f64;
    let design: Vec<usize> = (0..n).filter(|&e| p.cells[e] == Cell::Design).collect();
    if optimize && design.is_empty() {
        return fail(
            "The volume limit cannot be reached: the keep regions alone need more material.",
        );
    }
    let ke = h8_stiffness(p.nu, p.grid.h);
    let overhang = s.overhang.filter(|_| optimize);
    let mut chain = Chain::new(p.grid, s.radius, &p.cells, overhang);
    let fill = |v: f64| -> Vec<f64> {
        p.cells
            .iter()
            .map(|c| match c {
                Cell::Void => 0.0,
                Cell::Keep => 1.0,
                Cell::Design => v,
            })
            .collect()
    };
    let compact = |v: &[f64]| -> Vec<f64> { design.iter().map(|&e| v[e]).collect() };
    let target = s.volume_fraction * part;
    let mut x = if !optimize {
        fill(1.0)
    } else if light {
        fill(0.9)
    } else {
        let mut total = |v: f64| chain.apply(&fill(v)).iter().sum::<f64>();
        if total(0.0) >= target {
            return fail(
                "The volume limit cannot be reached: the keep regions alone need more material.",
            );
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        for _ in 0..30 {
            let mid = 0.5 * (lo + hi);
            if total(mid) > target {
                hi = mid;
            } else {
                lo = mid;
            }
        }
        fill(lo)
    };
    let check = s
        .stress
        .filter(|_| optimize)
        .map(|l| StressCheck::new(p, l.limit, l.skip));
    if check.as_ref().is_some_and(|c| c.checked() == 0) {
        return fail("Every cell is near a support or load, so there is no stress to limit.");
    }
    let local = s
        .local
        .filter(|_| optimize)
        .map(|(f, r)| (f, LocalVolume::new(p.grid, &p.cells, r)));
    let simple = !light && check.is_none() && local.is_none();
    let levels: &[f64] = if s.sharpen && optimize {
        &SHARPEN
    } else {
        &SHARPEN[..1]
    };
    let (mut level, mut in_level) = (0, 0);
    let (mut scale_stress, mut scale_local) = (Rescale::default(), Rescale::default());
    // Stress answers sharply to missing material, so the lightest part is approached slowly.
    let step_for = |beta: f64| match (light, beta < 8.0) {
        (true, _) => 0.05,
        (false, true) => 0.2,
        (false, false) => 0.1,
    };
    let mut step = step_for(0.0);
    let mut before: Option<Vec<f64>> = None;
    let mut retreats = 0;
    // Sharpening before the last raise, and how often it was softened since.
    let mut raised: Option<(f64, f64, usize)> = None;
    let mut mma = Mma::new(step);
    let mut goals: Vec<f64> = vec![];
    let mut misses: Vec<f64> = vec![];
    let mut u = vec![vec![0.0; p.grid.dofs()]; p.cases.len()];
    let mut adjoint = u.clone();
    // A gradient needs fewer digits than a result.
    let adjoint_opts = SolveOpts {
        tolerance: s.solve.tolerance.max(1e-5),
        ..s.solve.clone()
    };
    let cancelled = || shared.cancel.load(Ordering::Relaxed);
    let steps = if optimize { s.max_iterations } else { 1 };
    'steps: for iteration in 1..=steps {
        while shared.paused.load(Ordering::Relaxed) && !cancelled() {
            thread::sleep(Duration::from_millis(20));
        }
        if cancelled() {
            return RunState::Stopped;
        }
        let start = Instant::now();
        mma.move_limit = step;
        let rho = chain.apply(&x).to_vec();
        let modulus = s.simp.modulus(p, &rho);
        let (mut compliance, mut dc) = (0.0, vec![0.0; n]);
        let (mut residual, mut cg) = (0.0f64, 0);
        for (i, u) in u.iter_mut().enumerate() {
            let force = p.case_force(i, &rho);
            let report = match solver.solve(p, &force, &modulus, u, &s.solve) {
                Ok(r) => r,
                Err(SolveError::Cancelled) => return RunState::Stopped,
                // Sharpening that cut a thin path: sharpen less.
                Err(SolveError::NotConverged { .. }) if raised.is_some() => {
                    match soften(&mut chain, &mut raised, &x) {
                        true => {
                            u.fill(0.0);
                            continue 'steps;
                        }
                        false => return RunState::Stopped,
                    }
                }
                // A step that tore the part open: go half way back and take smaller steps.
                Err(SolveError::NotConverged { .. }) if before.is_some() && retreats < 4 => {
                    retreats += 1;
                    step = (0.5 * step).max(0.005);
                    let old = before.as_ref().unwrap();
                    x.iter_mut().zip(old).for_each(|(x, o)| *x = 0.5 * (*x + o));
                    u.fill(0.0);
                    mma.restart();
                    continue 'steps;
                }
                Err(e) => return RunState::Failed(e.to_string()),
            };
            residual = residual.max(report.rel_residual);
            cg += report.iterations;
            let (c, d) = compliance_and_gradient(p, i, &ke, s.simp, &rho, u);
            let w = p.cases[i].weight;
            compliance += w * c;
            dc.iter_mut().zip(&d).for_each(|(a, b)| *a += w * b);
        }
        let total = rho.iter().sum::<f64>();
        // Limits as g <= 0 with gradients by density.
        let mut limits = vec![];
        let (mut g, mut dg): (Vec<f64>, Vec<Vec<f64>>) = (vec![], vec![]);
        if optimize && !light {
            limits.push(Limit {
                kind: LimitKind::Volume,
                value: total / part,
                limit: s.volume_fraction,
                met: total <= target * (1.0 + VOLUME_SLACK),
            });
            g.push(total / target - 1.0);
            dg.push(
                p.cells
                    .iter()
                    .map(|c| (*c == Cell::Design) as u8 as f64 / target)
                    .collect(),
            );
        }
        if let Some((share, l)) = &local {
            let (largest, smooth, d) = l.evaluate(&rho);
            let k = scale_local.next(largest, smooth) / share;
            limits.push(Limit {
                kind: LimitKind::Local,
                value: largest,
                limit: *share,
                met: largest <= share * (1.0 + LIMIT_SLACK),
            });
            g.push(k * smooth - 1.0);
            dg.push(d.iter().map(|v| v * k).collect());
        }
        if let Some(c) = &check {
            let v = c.evaluate(p, &rho, &u);
            let mut d = v.by_rho;
            for (i, rhs) in v.by_u.iter().enumerate() {
                if rhs.iter().all(|r| *r == 0.0) {
                    continue;
                }
                let l = &mut adjoint[i];
                match solver.solve(p, rhs, &modulus, l, &adjoint_opts) {
                    Ok(r) => cg += r.iterations,
                    Err(SolveError::Cancelled) => return RunState::Stopped,
                    Err(e) => return RunState::Failed(e.to_string()),
                }
                let part = stiffness_change(p, i, &ke, s.simp, &rho, &u[i], l);
                d.iter_mut().zip(part).for_each(|(d, v)| *d += v);
            }
            let k = scale_stress.next(v.largest, v.smooth);
            limits.push(Limit {
                kind: LimitKind::Stress,
                value: v.largest * c.limit,
                limit: c.limit,
                met: v.largest <= 1.0 + LIMIT_SLACK,
            });
            g.push(k * v.smooth - 1.0);
            dg.push(d.iter().map(|v| v * k).collect());
        }
        // A step that broke a limit badly went further than its gradient could see.
        let over = limits
            .iter()
            .map(|l| l.value / l.limit - 1.0)
            .fold(0.0, f64::max);
        let was = misses.last().copied().unwrap_or(f64::MAX);
        if over > 0.5 && over > 2.0 * was.max(0.05) && raised.is_some() {
            if soften(&mut chain, &mut raised, &x) {
                continue;
            }
        } else if over > 0.5 && over > 2.0 * was.max(0.05) && retreats < 4 {
            if let Some(old) = &before {
                retreats += 1;
                step = (0.5 * step).max(0.005);
                x.iter_mut().zip(old).for_each(|(x, o)| *x = 0.5 * (*x + o));
                mma.restart();
                continue;
            }
        }
        retreats = 0;
        raised = None;
        if optimize && level + 1 < levels.len() && over < 0.1 {
            step = (1.15 * step).min(step_for(chain.beta));
        }
        let grey = if design.is_empty() {
            0.0
        } else {
            design
                .iter()
                .map(|&e| 4.0 * rho[e] * (1.0 - rho[e]))
                .sum::<f64>()
                / design.len() as f64
        };
        let density: Vec<f32> = rho.iter().map(|&r| r as f32).collect();
        let mut snapshot = Snapshot {
            iteration,
            compliance,
            volume: total / part,
            change: 0.0,
            beta: chain.beta,
            beta_last: levels[levels.len() - 1],
            grey,
            unsupported: overhang.map_or(0, |d| unsupported(p.grid, &p.cells, &density, d)),
            rel_residual: residual,
            solver_iterations: cg,
            step_time: Duration::ZERO,
            density,
            limits,
            displacement: u
                .iter()
                .map(|u| u.iter().map(|&v| v as f32).collect())
                .collect(),
        };
        let mut next = None;
        if optimize {
            let old = compact(&x);
            let back = |d: &[f64]| compact(&chain.transpose(d));
            let new = if simple {
                let dv = back(&vec![1.0; n]);
                let now: f64 = dv.iter().zip(&old).map(|(a, b)| a * b).sum();
                match oc_update(&old, &back(&dc), &dv, now + target - total, step) {
                    Some(new) => new,
                    None => {
                        return fail("The load does not bend the part, so nothing can be improved.")
                    }
                }
            } else {
                let df = if light {
                    back(&vec![1.0; n])
                } else {
                    back(&dc)
                };
                let dg: Vec<Vec<f64>> = dg.iter().map(|d| back(d)).collect();
                mma.update(&old, &df, &g, &dg)
            };
            snapshot.change = old
                .iter()
                .zip(&new)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            next = Some(new);
        }
        snapshot.step_time = start.elapsed();
        let change = snapshot.change;
        goals.push(if light { total / part } else { compliance });
        let miss = snapshot
            .limits
            .iter()
            .filter(|l| !l.met)
            .map(|l| l.value / l.limit - 1.0)
            .fold(0.0, f64::max);
        misses.push(miss);
        let missed: Vec<String> = snapshot
            .limits
            .iter()
            .filter(|l| !l.met)
            .map(|l| {
                let over = 100.0 * (l.value / l.limit - 1.0);
                format!("the {} limit is passed by {over:.1} %", l.kind.name())
            })
            .collect();
        shared
            .history
            .lock()
            .unwrap()
            .push((compliance, snapshot.volume));
        *shared.latest.lock().unwrap() = Some(Arc::new(snapshot));
        let Some(new) = next else {
            return RunState::Converged;
        };
        in_level += 1;
        let last = level + 1 == levels.len() && chain.beta == levels[level];
        let mut raise = false;
        let recent = &goals[goals.len() - in_level..];
        if last {
            // Going back and forth: take smaller steps until it settles.
            if recent.len() > 1 && recent[recent.len() - 1] > recent[recent.len() - 2] {
                step = (0.85 * step).max(0.01);
            }
            let still = change < s.change_tolerance || (s.sharpen && spread(recent, 10) < 1e-3);
            if still && miss == 0.0 {
                return RunState::Converged;
            }
            let w = &misses[misses.len() - in_level..];
            if w.len() >= 40 {
                let best = |v: &[f64]| v.iter().copied().fold(f64::MAX, f64::min);
                let (early, late) = (
                    best(&w[w.len() - 40..w.len() - 20]),
                    best(&w[w.len() - 20..]),
                );
                if early > 0.0 && late > 0.95 * early {
                    return RunState::Infeasible(format!(
                        "No design found that keeps every limit: {}.",
                        missed.join(", ")
                    ));
                }
            }
        } else {
            let settled = change < 0.02 || spread(recent, 6) < 5e-3;
            let limit = if level == 0 { 40 } else { 25 };
            let close = miss < 0.05 || in_level >= 2 * limit;
            if close && (in_level >= limit || (in_level >= 8 && settled)) {
                if chain.beta == levels[level] {
                    level += 1;
                }
                in_level = 0;
                raise = true;
                mma.restart();
                step = step.min(step_for(levels[level]));
            }
        }
        before = Some(x.clone());
        design.iter().zip(new).for_each(|(&e, v)| x[e] = v);
        if raise {
            raised = Some((chain.beta, chain.eta, 0));
            chain.raise(levels[level], &x);
            before = None;
        }
    }
    RunState::Stopped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::CpuSolver;
    use crate::gpu::{GpuContext, GpuSolver};
    use topo_core::Grid;

    fn problem() -> Problem {
        Problem::cantilever(Grid::new(16, 8, 4, 0.01))
    }
    fn gpu() -> Box<dyn LinearSolver + Send> {
        Box::new(GpuSolver::new(Arc::new(GpuContext::new().unwrap())))
    }
    fn finish(p: Problem, s: Settings, solver: Box<dyn LinearSolver + Send>) -> Arc<Snapshot> {
        let h = Optimizer::spawn(p, s, solver);
        let shared = h.shared.clone();
        let end = h.wait();
        assert!(!matches!(end, RunState::Failed(_)), "{end:?}");
        let snap = shared.latest.lock().unwrap().clone().unwrap();
        snap
    }
    fn steps(max_iterations: usize) -> Settings {
        Settings {
            max_iterations,
            ..Default::default()
        }
    }

    #[test]
    fn beats_uniform_start_and_keeps_volume() {
        let first = finish(problem(), steps(1), Box::new(CpuSolver));
        let last = finish(problem(), steps(30), Box::new(CpuSolver));
        assert!(last.compliance < 0.5 * first.compliance);
        assert!((last.volume - 0.3).abs() < 1e-3);
    }

    #[test]
    fn holes_and_keep_regions_are_respected() {
        let mut p = problem();
        let g = p.grid;
        for k in 0..4 {
            p.cells[g.elem(8, 4, k)] = Cell::Void;
            p.cells[g.elem(15, 0, k)] = Cell::Keep;
        }
        let s = finish(p.clone(), steps(15), gpu());
        assert!((s.volume - 0.3).abs() < 1e-4);
        assert_eq!(s.density[g.elem(8, 4, 1)], 0.0);
        assert_eq!(s.density[g.elem(15, 0, 1)], 1.0);
        let c = finish(p, steps(15), Box::new(CpuSolver));
        assert!((c.compliance / s.compliance - 1.0).abs() < 1e-3);
    }

    #[test]
    fn too_much_keep_fails_clearly() {
        let mut p = problem();
        let n = p.cells.len();
        p.cells[..n / 2].fill(Cell::Keep);
        let end = Optimizer::spawn(p, steps(3), Box::new(CpuSolver)).wait();
        assert!(matches!(end, RunState::Failed(m) if m.contains("keep regions")));
    }

    #[test]
    fn all_keep_fails_clearly() {
        let mut p = problem();
        p.cells.fill(Cell::Keep);
        let end = Optimizer::spawn(p, steps(3), Box::new(CpuSolver)).wait();
        assert!(matches!(end, RunState::Failed(_)));
    }

    #[test]
    fn analysis_uses_the_whole_part() {
        let s = Settings {
            analyze_only: true,
            ..Default::default()
        };
        let a = finish(problem(), s, Box::new(CpuSolver));
        assert_eq!((a.iteration, a.volume), (1, 1.0));
        assert!(a.density.iter().all(|d| *d == 1.0));
    }

    #[test]
    fn unconverged_solve_fails_the_run_without_a_result() {
        let s = Settings {
            solve: SolveOpts {
                max_iterations: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        let h = Optimizer::spawn(problem(), s, Box::new(CpuSolver));
        let shared = h.shared.clone();
        assert!(matches!(h.wait(), RunState::Failed(_)));
        assert!(shared.latest.lock().unwrap().is_none());
    }

    #[test]
    fn unsupported_part_fails_clearly() {
        let mut p = problem();
        p.fixed.fill(false);
        let h = Optimizer::spawn(p, Settings::default(), Box::new(CpuSolver));
        assert_eq!(
            h.wait(),
            RunState::Failed("The part can still move or spin freely. Add supports.".into())
        );
    }

    #[test]
    fn cancel_stops_the_run() {
        let s = Settings {
            max_iterations: 100_000,
            change_tolerance: 0.0,
            ..Default::default()
        };
        let h = Optimizer::spawn(problem(), s, Box::new(CpuSolver));
        thread::sleep(Duration::from_millis(50));
        let t = Instant::now();
        h.cancel();
        assert_eq!(h.wait(), RunState::Stopped);
        assert!(t.elapsed() < Duration::from_millis(250));
    }

    #[test]
    fn gpu_and_cpu_reach_the_same_design() {
        let a = finish(problem(), steps(25), Box::new(CpuSolver));
        let b = finish(problem(), steps(25), gpu());
        assert_eq!(a.iteration, b.iteration);
        assert!((a.compliance / b.compliance - 1.0).abs() < 1e-3);
    }

    fn plate(nx: usize, ny: usize) -> Problem {
        let g = Grid::new(nx, ny, 1, 0.3 / nx as f64);
        let mut p = Problem::cantilever(g);
        for n in 0..(nx + 1) * (ny + 1) {
            p.fixed[3 * n + 2] = true;
        }
        // Load spread over the end, so it has no single-point peak.
        p.cases[0].force.fill(0.0);
        for j in 0..=ny {
            for k in 0..2 {
                let w = if j == 0 || j == ny { 0.5 } else { 1.0 };
                p.cases[0].force[3 * g.node(nx, j, k) + 1] = -500.0 * w / ny as f64;
            }
        }
        for j in 0..ny {
            p.cells[g.elem(nx - 1, j, 0)] = Cell::Keep;
        }
        p
    }
    fn end_of(p: Problem, s: Settings) -> (RunState, Arc<Snapshot>) {
        let h = Optimizer::spawn(p, s, gpu());
        let shared = h.shared.clone();
        let end = h.wait();
        let last = shared.latest.lock().unwrap().clone().unwrap();
        (end, last)
    }
    fn sharp() -> Settings {
        Settings {
            sharpen: true,
            radius: 1.8,
            volume_fraction: 0.4,
            max_iterations: 400,
            ..Default::default()
        }
    }

    #[test]
    fn sharpened_runs_converge_to_solid_and_empty() {
        let (end, s) = end_of(Problem::cantilever(Grid::new(32, 16, 8, 0.01)), sharp());
        assert_eq!(end, RunState::Converged);
        assert!(s.grey < 0.05, "{}", s.grey);
        assert!((s.volume - 0.4).abs() < 1e-3);
        assert!(s.limits.iter().all(|l| l.met));
    }

    #[test]
    fn bone_like_run_keeps_its_limit_everywhere() {
        let p = plate(40, 20);
        let g = p.grid;
        let settings = Settings {
            local: Some((0.5, 3.0)),
            volume_fraction: 0.6,
            ..sharp()
        };
        let (end, s) = end_of(p.clone(), settings);
        assert!(
            matches!(end, RunState::Converged | RunState::Stopped),
            "{end:?}"
        );
        // Counted again from the result itself.
        let mut worst = 0.0f64;
        for e in (0..g.elements()).filter(|&e| p.cells[e] == Cell::Design) {
            let a = g.elem_ijk(e);
            let (mut sum, mut n) = (0.0, 0.0);
            for f in (0..g.elements()).filter(|&f| p.cells[f] == Cell::Design) {
                let b = g.elem_ijk(f);
                let d: f64 = (0..3).map(|t| (a[t] as f64 - b[t] as f64).powi(2)).sum();
                if d <= 9.0 {
                    sum += s.density[f] as f64;
                    n += 1.0;
                }
            }
            worst = worst.max(sum / n);
        }
        let limit = s
            .limits
            .iter()
            .find(|l| l.kind == LimitKind::Local)
            .unwrap();
        assert!((limit.value - worst).abs() < 1e-6);
        assert_eq!(limit.met, worst <= 0.505);
        if end == RunState::Converged {
            assert!(limit.met);
        }
        assert!(worst < 0.53, "{worst}");
    }

    #[test]
    fn overhang_run_prints_without_supports() {
        let up = BuildDir {
            axis: 1,
            positive: true,
        };
        let plain = end_of(plate(40, 20), sharp()).1;
        let count = |s: &Snapshot| {
            let p = plate(40, 20);
            unsupported(p.grid, &p.cells, &s.density, up)
        };
        assert!(count(&plain) > 5);
        let settings = Settings {
            overhang: Some(up),
            ..sharp()
        };
        let s = end_of(plate(40, 20), settings).1;
        assert_eq!((count(&s), s.unsupported), (0, 0));
        assert!((s.volume - 0.4).abs() < 0.01);
    }

    #[test]
    fn stress_limit_is_kept_or_reported() {
        let base = end_of(plate(40, 20), sharp()).1;
        let p = plate(40, 20);
        let check = StressCheck::new(&p, 1.0, 2.5);
        let u: Vec<Vec<f64>> = base
            .displacement
            .iter()
            .map(|u| u.iter().map(|v| *v as f64).collect())
            .collect();
        let rho: Vec<f64> = base.density.iter().map(|v| *v as f64).collect();
        let peak = check.evaluate(&p, &rho, &u).largest;
        let limit = |limit| Some(StressLimit { limit, skip: 2.5 });
        // A little less than the stiffest part needs: possible.
        let settings = Settings {
            stress: limit(0.85 * peak),
            ..sharp()
        };
        let (end, s) = end_of(plate(40, 20), settings);
        let l = s
            .limits
            .iter()
            .find(|l| l.kind == LimitKind::Stress)
            .unwrap();
        assert_eq!(l.met, l.value <= 1.01 * l.limit);
        assert!(l.value < 0.9 * peak, "{} {peak}", l.value);
        if end == RunState::Converged {
            assert!(l.met);
        }
        // Far less than any design can reach: never claimed.
        let settings = Settings {
            stress: limit(0.02 * peak),
            ..sharp()
        };
        let (end, s) = end_of(plate(40, 20), settings);
        assert!(matches!(end, RunState::Infeasible(_)), "{end:?}");
        assert!(s.limits.iter().any(|l| !l.met));
    }

    #[test]
    fn settled_but_over_a_limit_is_never_converged() {
        // Any change counts as settled, so only the missed limit can stop "Converged".
        let settings = Settings {
            stress: Some(StressLimit {
                limit: 1.0,
                skip: 2.5,
            }),
            change_tolerance: 1.0,
            max_iterations: 800,
            ..sharp()
        };
        let (end, s) = end_of(plate(24, 12), settings);
        // Infeasible is only decided at the last sharpening level, so the run got there.
        assert!(matches!(end, RunState::Infeasible(_)), "{end:?}");
        assert!(s
            .limits
            .iter()
            .any(|l| l.kind == LimitKind::Stress && !l.met));
    }

    #[test]
    fn lightest_part_under_a_stress_limit() {
        let base = end_of(plate(40, 20), sharp()).1;
        let p = plate(40, 20);
        let check = StressCheck::new(&p, 1.0, 2.5);
        let u: Vec<Vec<f64>> = base
            .displacement
            .iter()
            .map(|u| u.iter().map(|v| *v as f64).collect())
            .collect();
        let rho: Vec<f64> = base.density.iter().map(|v| *v as f64).collect();
        let peak = check.evaluate(&p, &rho, &u).largest;
        let settings = Settings {
            goal: Goal::Light,
            stress: Some(StressLimit {
                limit: 1.5 * peak,
                skip: 2.5,
            }),
            ..sharp()
        };
        let (end, s) = end_of(plate(40, 20), settings);
        assert!(s.volume < 0.35, "{}", s.volume);
        if end == RunState::Converged {
            assert!(s.limits[0].met);
        }
    }

    #[test]
    fn every_example_optimizes() {
        for d in topo_core::Design::examples() {
            let b = d.build(2_000_000).unwrap();
            let s = Settings {
                volume_fraction: d.optimize.volume_fraction,
                radius: d.optimize.radius,
                max_iterations: 4,
                ..Default::default()
            };
            let r = finish(b.problem, s, gpu());
            let off = (r.volume - d.optimize.volume_fraction).abs();
            assert!(off < 1e-3, "{}", d.name);
        }
    }
}
