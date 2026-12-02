//! Measures whole optimization steps. Prints one table row per mesh.
use std::sync::Arc;
use std::time::{Duration, Instant};
use topo_core::{Grid, Problem};
use topo_solver::gpu::{GpuContext, GpuSolver};
use topo_solver::optimize::{Optimizer, RunState, Settings, Snapshot};

mod converge;
mod verify;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|a| a == "verify") {
        return verify::run();
    }
    if args.get(1).is_some_and(|a| a == "converge") {
        return converge::run(args.get(2).map(|s| s.as_str()));
    }
    let gpu = Arc::new(GpuContext::new().unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    }));
    println!("GPU: {} ({})", gpu.adapter_name(), gpu.backend());
    let steps: usize = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(40);
    for (nx, ny, nz) in [(64, 32, 32), (128, 64, 32), (128, 64, 64)] {
        let p = Problem::cantilever(Grid::new(nx, ny, nz, 0.64 / nx as f64));
        let s = Settings {
            max_iterations: steps,
            change_tolerance: 0.0,
            ..Default::default()
        };
        let run = Optimizer::spawn(p, s, Box::new(GpuSolver::new(gpu.clone())));
        let mut seen: Vec<Arc<Snapshot>> = vec![];
        let start = Instant::now();
        while run.state() == RunState::Running {
            if let Some(s) = run.latest() {
                if seen.last().is_none_or(|l| l.iteration != s.iteration) {
                    seen.push(s);
                }
            }
            std::thread::sleep(Duration::from_micros(500));
        }
        println!(
            "\n{nx}x{ny}x{nz} = {} elements: {:?}, {} steps seen, {:.1} s total",
            nx * ny * nz,
            run.state(),
            seen.len(),
            start.elapsed().as_secs_f64()
        );
        let show = |name: &str, part: &[Arc<Snapshot>]| {
            if part.is_empty() {
                return;
            }
            let mut t: Vec<f64> = part.iter().map(|s| s.step_time.as_secs_f64()).collect();
            t.sort_by(f64::total_cmp);
            let it = part.iter().map(|s| s.solver_iterations).max().unwrap();
            let res = part.iter().map(|s| s.rel_residual).fold(0.0, f64::max);
            println!(
                "  {name}: median {:.3} s, worst {:.3} s, max CG {it}, worst 64-bit residual {res:.1e}",
                t[t.len() / 2],
                t[t.len() - 1]
            );
        };
        // Step 1 includes building the GPU programs.
        show("early (2-11)", &seen[1.min(seen.len())..11.min(seen.len())]);
        show(
            "last 10     ",
            &seen[seen.len().saturating_sub(10).max(1.min(seen.len()))..],
        );
        if let Some(l) = seen.last() {
            println!(
                "  compliance {:.6e} J, volume {:.5}",
                l.compliance, l.volume
            );
        }
    }
}
