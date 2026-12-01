//! Runs an analysis or optimization on its own thread. The interface only reads snapshots.
use crate::cpu::{LinearSolver, SolveError, SolveOpts};
use crate::element::h8_stiffness;
use crate::filter::DensityFilter;
use crate::oc::{compliance_and_gradient, oc_update, Simp};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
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
    Failed(String),
}

/// One finished step. All values belong to the density stored here.
#[derive(Clone, Debug)]
pub struct Snapshot {
    pub iteration: usize,
    /// Weighted over the load cases.
    pub compliance: f64,
    pub volume: f64,
    pub change: f64,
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

fn run(p: &Problem, s: &Settings, solver: &mut dyn LinearSolver, shared: &Shared) -> RunState {
    if let Err(e) = p.validate() {
        return RunState::Failed(e.to_string());
    }
    if !s.analyze_only && !(s.volume_fraction > 0.0 && s.volume_fraction < 1.0) {
        return RunState::Failed("Volume fraction must be between 0 and 1.".into());
    }
    let n = p.grid.elements();
    let part = p.cells.iter().filter(|c| **c != Cell::Void).count() as f64;
    let keep = p.cells.iter().filter(|c| **c == Cell::Keep).count() as f64;
    let design: Vec<usize> = (0..n).filter(|&e| p.cells[e] == Cell::Design).collect();
    let ke = h8_stiffness(p.nu, p.grid.h);
    let filter = DensityFilter::new(p.grid, s.radius, &p.cells);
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
    let dv = compact(&filter.transpose(&vec![1.0; n]));
    // Volume the design cells may use, less what keep cells already spread into them.
    let spread = filter.apply(&fill(0.0)).iter().sum::<f64>() - keep;
    let target = s.volume_fraction * part - keep - spread;
    let mut x = if s.analyze_only {
        fill(1.0)
    } else {
        let start = target / dv.iter().sum::<f64>();
        if !(start > 0.0 && start <= 1.0) {
            return RunState::Failed(
                "The volume limit cannot be reached: the keep regions alone need more material."
                    .into(),
            );
        }
        fill(start)
    };
    let mut u = vec![vec![0.0; p.grid.dofs()]; p.cases.len()];
    let cancelled = || shared.cancel.load(Ordering::Relaxed);
    let steps = if s.analyze_only { 1 } else { s.max_iterations };
    for iteration in 1..=steps {
        while shared.paused.load(Ordering::Relaxed) && !cancelled() {
            thread::sleep(Duration::from_millis(20));
        }
        if cancelled() {
            return RunState::Stopped;
        }
        let start = Instant::now();
        let rho = filter.apply(&x);
        let modulus = s.simp.modulus(p, &rho);
        let (mut compliance, mut dc) = (0.0, vec![0.0; n]);
        let (mut residual, mut cg) = (0.0f64, 0);
        for (i, u) in u.iter_mut().enumerate() {
            let force = p.case_force(i, &rho);
            let report = match solver.solve(p, &force, &modulus, u, &s.solve) {
                Ok(r) => r,
                Err(SolveError::Cancelled) => return RunState::Stopped,
                Err(e) => return RunState::Failed(e.to_string()),
            };
            residual = residual.max(report.rel_residual);
            cg += report.iterations;
            let (c, d) = compliance_and_gradient(p, i, &ke, s.simp, &rho, u);
            let w = p.cases[i].weight;
            compliance += w * c;
            dc.iter_mut().zip(&d).for_each(|(a, b)| *a += w * b);
        }
        let mut snapshot = Snapshot {
            iteration,
            compliance,
            volume: rho.iter().sum::<f64>() / part,
            change: 0.0,
            rel_residual: residual,
            solver_iterations: cg,
            step_time: Duration::ZERO,
            density: rho.iter().map(|&r| r as f32).collect(),
            displacement: u
                .iter()
                .map(|u| u.iter().map(|&v| v as f32).collect())
                .collect(),
        };
        let mut next = None;
        if !s.analyze_only {
            let old = compact(&x);
            let Some(new) = oc_update(&old, &compact(&filter.transpose(&dc)), &dv, target) else {
                return RunState::Failed("The volume limit cannot be reached.".into());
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
        shared
            .history
            .lock()
            .unwrap()
            .push((compliance, snapshot.volume));
        *shared.latest.lock().unwrap() = Some(Arc::new(snapshot));
        match next {
            None => return RunState::Converged,
            Some(_) if change < s.change_tolerance => return RunState::Converged,
            Some(new) => design.iter().zip(new).for_each(|(&e, v)| x[e] = v),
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
        assert!((last.volume - 0.3).abs() < 1e-4);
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
