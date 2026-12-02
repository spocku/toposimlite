//! `topo-bench verify`: how long each part of the final-shape analysis takes.
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Instant;
use topo_core::Design;
use topo_solver::tet::shape::{verify, BUDGET};

pub fn run() {
    for d in Design::examples() {
        let p = d.build(4_000_000).unwrap().problem;
        let last = Mutex::new((Instant::now(), String::from("start")));
        let progress = |t: &str, _: f32| {
            let mut l = last.lock().unwrap();
            println!("  {:6.2} s  {}", l.0.elapsed().as_secs_f64(), l.1);
            *l = (Instant::now(), t.to_owned());
        };
        println!("{}", d.name);
        match verify(&d, &p, None, BUDGET, &AtomicBool::new(false), &progress) {
            Ok(v) => println!(
                "  total {:.1} s, {} elements, {} points, {} its, error {:?}, peak {:.1} MPa {:?}",
                v.seconds,
                v.part.model.tets.len(),
                v.part.model.points.len(),
                v.cases[0].iterations,
                v.error(0),
                v.cases[0].peak / 1e6,
                v.peak_place(0)
            ),
            Err(e) => println!("  {e}"),
        }
    }
}
