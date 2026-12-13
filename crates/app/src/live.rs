//! Graphs that draw while something runs: a test's curves as its samples arrive, and an
//! optimization's objective and material share per step.
use std::sync::mpsc::{channel, Receiver, Sender};
use topo_core::Quantity;
use topo_tests::Curve;

/// One live sample: curve index and point, in SI.
pub type Sample = (usize, [f64; 2]);

pub struct Live {
    rx: Receiver<Sample>,
    pub curves: Vec<Curve>,
}

impl Live {
    /// Empty graphs for a test, and the sender its samples go to.
    pub fn new(test: &str) -> (Self, Sender<Sample>) {
        let (tx, rx) = channel();
        (
            Self {
                rx,
                curves: templates(test),
            },
            tx,
        )
    }

    /// Takes every sample that has arrived; true if there were any.
    pub fn drain(&mut self) -> bool {
        let mut any = false;
        while let Ok((c, p)) = self.rx.try_recv() {
            any = true;
            while self.curves.len() <= c {
                let n = self.curves.len() + 1;
                let mut extra = Curve::new(
                    &format!("Curve {n}"),
                    ("x", Quantity::Number),
                    ("y", Quantity::Number),
                );
                extra.lines.push((String::new(), vec![]));
                self.curves.push(extra);
            }
            let curve = &mut self.curves[c];
            if curve.lines.is_empty() {
                curve.lines.push((String::new(), vec![]));
            }
            curve.lines[0].1.push(p);
        }
        any
    }
}

/// Title, x axis, y axis and line name of a live graph.
type Named = (
    &'static str,
    (&'static str, Quantity),
    (&'static str, Quantity),
    &'static str,
);

/// The curves a test's live samples belong to, by curve index, as its finished graphs name
/// them.
pub fn templates(test: &str) -> Vec<Curve> {
    use Quantity::*;
    let named: &[Named] = match test {
        "tension" | "compression" | "failure" => &[(
            "Load and movement",
            ("Movement", Length),
            ("Load", Force),
            "Load",
        )],
        "charpy" | "izod" => &[
            ("Striker force", ("Time", Time), ("Force", Force), "Striker"),
            (
                "Force and striker movement",
                ("Movement", Length),
                ("Force", Force),
                "Striker",
            ),
        ],
        "free-fall" => &[("Contact force", ("Time", Time), ("Force", Force), "Floor")],
        _ => &[],
    };
    named
        .iter()
        .map(|(title, x, y, line)| {
            let mut c = Curve::new(title, *x, *y);
            c.lines.push(((*line).into(), vec![]));
            c
        })
        .collect()
}

/// Objective and material share per step of an optimization.
pub fn optimizer_curves(history: &[(f64, f64)]) -> Vec<Curve> {
    let step = |i: usize| (i + 1) as f64;
    let mut objective = Curve::new(
        "Objective: compliance (lower is stiffer)",
        ("Step", Quantity::Number),
        ("Compliance", Quantity::Energy),
    );
    objective.lines.push((
        "Compliance".into(),
        history
            .iter()
            .enumerate()
            .map(|(i, h)| [step(i), h.0])
            .collect(),
    ));
    let mut volume = Curve::new(
        "Material share",
        ("Step", Quantity::Number),
        ("Share of the design space", Quantity::Number),
    );
    volume.lines.push((
        "Volume fraction".into(),
        history
            .iter()
            .enumerate()
            .map(|(i, h)| [step(i), h.1])
            .collect(),
    ));
    vec![objective, volume]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_curve_receives_samples_in_order() {
        let (mut live, tx) = Live::new("charpy");
        assert_eq!(live.curves.len(), 2);
        assert_eq!(live.curves[0].x.quantity, Quantity::Time);
        assert!(!live.drain());
        let worker = std::thread::spawn(move || {
            for i in 0..50 {
                let x = i as f64;
                tx.send((0, [x, 2.0 * x])).unwrap();
                tx.send((1, [x, -x])).unwrap();
            }
        });
        worker.join().unwrap();
        assert!(live.drain());
        let a = &live.curves[0].lines[0].1;
        assert_eq!(a.len(), 50);
        assert!(a.windows(2).all(|w| w[0][0] < w[1][0]));
        assert_eq!(a[7], [7.0, 14.0]);
        assert_eq!(live.curves[1].lines[0].1[3], [3.0, -3.0]);
        // A sample for a curve nobody named gets a plain graph of its own.
        let (mut other, tx) = Live::new("tension");
        tx.send((2, [1.0, 1.0])).unwrap();
        other.drain();
        assert_eq!(other.curves.len(), 3);
        assert_eq!(other.curves[2].lines[0].1, vec![[1.0, 1.0]]);
    }

    #[test]
    fn optimizer_graphs_count_steps_from_one() {
        let c = optimizer_curves(&[(5.0, 1.0), (3.0, 0.6), (2.0, 0.4)]);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].lines[0].1, vec![[1.0, 5.0], [2.0, 3.0], [3.0, 2.0]]);
        assert_eq!(c[1].lines[0].1[2], [3.0, 0.4]);
        assert_eq!(c[0].y.quantity, Quantity::Energy);
    }
}
