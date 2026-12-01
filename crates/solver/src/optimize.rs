//! Runs an optimization on its own thread. The interface only reads snapshots.
use crate::cpu::{LinearSolver, SolveError, SolveOpts};
use crate::element::h8_stiffness;
use crate::filter::DensityFilter;
use crate::oc::{compliance_and_gradient, oc_update, Simp};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use topo_core::Problem;

#[derive(Clone)]
pub struct Settings {
    pub volume_fraction: f64,
    /// Filter radius in elements.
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
    pub compliance: f64,
    pub volume: f64,
    pub change: f64,
    pub rel_residual: f64,
    pub solver_iterations: usize,
    pub step_time: Duration,
    pub density: Vec<f32>,
}

struct Shared {
    latest: Mutex<Option<Arc<Snapshot>>>,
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
    if !(s.volume_fraction > 0.0 && s.volume_fraction < 1.0) {
        return RunState::Failed("Volume fraction must be between 0 and 1.".into());
    }
    let n = p.grid.elements();
    let ke = h8_stiffness(p.nu, p.grid.h);
    let filter = DensityFilter::new(p.grid, s.radius);
    let dv = filter.transpose(&vec![1.0; n]);
    let mut x = vec![s.volume_fraction; n];
    let mut u = vec![0.0; p.grid.dofs()];
    let cancelled = || shared.cancel.load(Ordering::Relaxed);
    for iteration in 1..=s.max_iterations {
        while shared.paused.load(Ordering::Relaxed) && !cancelled() {
            thread::sleep(Duration::from_millis(20));
        }
        if cancelled() {
            return RunState::Stopped;
        }
        let start = Instant::now();
        let rho = filter.apply(&x);
        let report = match solver.solve(p, &s.simp.modulus(p.e0, &rho), &mut u, &s.solve) {
            Ok(r) => r,
            Err(SolveError::Cancelled) => return RunState::Stopped,
            Err(e) => return RunState::Failed(e.to_string()),
        };
        let (compliance, dc) = compliance_and_gradient(p, &ke, s.simp, &filter, &rho, &u);
        let Some(next) = oc_update(&x, &dc, &dv, s.volume_fraction * n as f64) else {
            return RunState::Failed("The volume limit cannot be reached.".into());
        };
        let change = x
            .iter()
            .zip(&next)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f64::max);
        let snapshot = Snapshot {
            iteration,
            compliance,
            volume: rho.iter().sum::<f64>() / n as f64,
            change,
            rel_residual: report.rel_residual,
            solver_iterations: report.iterations,
            step_time: start.elapsed(),
            density: rho.iter().map(|&r| r as f32).collect(),
        };
        *shared.latest.lock().unwrap() = Some(Arc::new(snapshot));
        if change < s.change_tolerance {
            return RunState::Converged;
        }
        x = next;
    }
    RunState::Stopped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::CpuSolver;
    use topo_core::Grid;

    fn problem() -> Problem {
        Problem::cantilever(Grid::new(16, 8, 4, 0.01))
    }

    #[test]
    fn beats_uniform_start_and_keeps_volume() {
        let run = |max_iterations| {
            let s = Settings {
                max_iterations,
                ..Default::default()
            };
            let h = Optimizer::spawn(problem(), s, Box::new(CpuSolver));
            let shared = h.shared.clone();
            assert!(!matches!(h.wait(), RunState::Failed(_)));
            let snap = shared.latest.lock().unwrap().clone().unwrap();
            snap
        };
        let (first, last) = (run(1), run(30));
        assert!(last.compliance < 0.5 * first.compliance);
        assert!((last.volume - 0.3).abs() < 1e-4);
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
        use crate::gpu::{GpuContext, GpuSolver};
        let run = |solver: Box<dyn LinearSolver + Send>| {
            let s = Settings {
                max_iterations: 25,
                ..Default::default()
            };
            let h = Optimizer::spawn(problem(), s, solver);
            let shared = h.shared.clone();
            let end = h.wait();
            assert!(!matches!(end, RunState::Failed(_)), "{end:?}");
            let snap = shared.latest.lock().unwrap().clone().unwrap();
            snap
        };
        let gpu = GpuSolver::new(Arc::new(GpuContext::new().unwrap()));
        let (a, b) = (run(Box::new(CpuSolver)), run(Box::new(gpu)));
        assert_eq!(a.iteration, b.iteration);
        assert!((a.compliance / b.compliance - 1.0).abs() < 1e-3);
    }
}
