//! `topo-bench converge [example]`: how every kind of optimization ends on the examples.
use std::sync::Arc;
use topo_core::design::{BuildDir, Goal, StressLimit};
use topo_core::Design;
use topo_solver::gpu::{GpuContext, GpuSolver};
use topo_solver::optimize::{Optimizer, RunState, Settings};

pub fn run(only: Option<&str>) {
    let gpu = Arc::new(GpuContext::new().expect("graphics card"));
    let flag = |n: &str| std::env::var(n).is_ok();
    for d in Design::examples() {
        if only.is_some_and(|o| !d.name.contains(o)) {
            continue;
        }
        let p = d.build(4_000_000).unwrap().problem;
        let yield_ = d.material.yield_strength.as_ref().unwrap().value;
        let base = Settings {
            volume_fraction: d.optimize.volume_fraction,
            radius: d.optimize.radius,
            max_iterations: 300,
            sharpen: true,
            ..Default::default()
        };
        let up = BuildDir {
            axis: 1,
            positive: true,
        };
        let stress = Some(StressLimit {
            limit: yield_ / 2.0,
            skip: 2.5,
        });
        let kinds: Vec<(&str, Settings)> = vec![
            ("stiff", base.clone()),
            (
                "bone",
                Settings {
                    local: Some((0.6, 6.0)),
                    ..base.clone()
                },
            ),
            (
                "overhang",
                Settings {
                    overhang: Some(up),
                    ..base.clone()
                },
            ),
            (
                "stress",
                Settings {
                    stress,
                    ..base.clone()
                },
            ),
            (
                "light",
                Settings {
                    stress,
                    goal: Goal::Light,
                    ..base.clone()
                },
            ),
        ];
        for (name, s) in kinds {
            if let Ok(k) = std::env::var("KIND") {
                if k != name {
                    continue;
                }
            }
            let t = std::time::Instant::now();
            let solver = Box::new(GpuSolver::new(gpu.clone()));
            let h = Optimizer::spawn(p.clone(), s, solver);
            let mut seen = 0;
            let end = loop {
                let state = h.state();
                if let Some(l) = h.latest() {
                    if l.iteration != seen && flag("TRACE") {
                        seen = l.iteration;
                        println!(
                            "  {:3} b{:2} C {:.5e} V {:.4} ch {:.3} grey {:.3} cg {} {:?}",
                            l.iteration,
                            l.beta,
                            l.compliance,
                            l.volume,
                            l.change,
                            l.grey,
                            l.solver_iterations,
                            l.limits
                                .iter()
                                .map(|l| format!("{:.3}", l.value / l.limit))
                                .collect::<Vec<_>>()
                        );
                    }
                }
                if state != RunState::Running {
                    break state;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            };
            let l = h.latest().unwrap();
            println!(
                "{:20} {name:9} {:4} steps {:5.1} s C {:.4e} V {:.4} grey {:.3} unsupported {} {:?} {:?}",
                d.name,
                l.iteration,
                t.elapsed().as_secs_f64(),
                l.compliance,
                l.volume,
                l.grey,
                l.unsupported,
                l.limits.iter().map(|l| format!("{} {:.3}", l.kind.name(), l.value / l.limit)).collect::<Vec<_>>(),
                end
            );
        }
    }
}
